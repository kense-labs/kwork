//! First-class full-stage GitHub Issues & Pull Requests workspaces built on
//! GitHub Copilot's agentic workflow logic (Delegate Issue → Draft PR, AI Triage,
//! Multi-pass AI PR Review, CI Auto-Heal, Agent Merge, live GitHub REST API read/write)
//! in Kwork's monochrome liquid-glass tactile design language.

use std::{
    collections::HashSet,
    path::Path,
    process::Command,
};

use anyhow::{Context as _, Result, bail};
use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    github_auth::{GITHUB_API_BASE, GitHubAuthStatus, load_persisted_account},
    ui_github_issue::detect_workspace_github_repo,
    ui_motion::{
        Tactile, icon_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, ICON_XS, LH_CONTROL,
        LH_UI, R_CTRL, R_PILL, StudioPalette, UiLocale, card_box,
        mono_font, sub_card_box, tnum_features,
    },
    workbench::{KarWorkbench, MainStageView},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IssueFilterTab {
    #[default]
    Open,
    AssignedToMe,
    CreatedByMe,
    Closed,
}

impl IssueFilterTab {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Open => loc.pick("开启中", "Open"),
            Self::AssignedToMe => loc.pick("分配给我", "Assigned"),
            Self::CreatedByMe => loc.pick("我创建的", "Created"),
            Self::Closed => loc.pick("已关闭", "Closed"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrFilterTab {
    #[default]
    Open,
    NeedsReview,
    Draft,
    Merged,
}

impl PrFilterTab {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Open => loc.pick("开启中", "Open"),
            Self::NeedsReview => loc.pick("待审查", "Needs Review"),
            Self::Draft => loc.pick("草稿", "Draft"),
            Self::Merged => loc.pick("已合并", "Merged"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrMergeMethod {
    #[default]
    Squash,
    Merge,
    Rebase,
}

impl PrMergeMethod {
    pub fn api_str(self) -> &'static str {
        match self {
            Self::Squash => "squash",
            Self::Merge => "merge",
            Self::Rebase => "rebase",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Squash => "Squash",
            Self::Merge => "Merge",
            Self::Rebase => "Rebase",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrReviewDecision {
    Approve,
    Comment,
    RequestChanges,
}

impl PrReviewDecision {
    pub fn api_event(self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::Comment => "COMMENT",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubLabel {
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubIssueItem {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub author: String,
    pub assignees: Vec<String>,
    pub labels: Vec<GitHubLabel>,
    pub comments_count: u64,
    pub html_url: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubPullItem {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub merged: bool,
    pub draft: bool,
    pub author: String,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub labels: Vec<GitHubLabel>,
    pub comments_count: u64,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub changed_files: Option<u64>,
    pub ci_status: String,
    pub html_url: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubCommentItem {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub created_at: String,
}

pub struct GitHubWorkState {
    pub repo_slug: String,
    pub repo_editing: bool,
    pub repo_editor: Entity<Editor>,

    pub issue_filter: IssueFilterTab,
    pub issues: Vec<GitHubIssueItem>,
    pub issues_loading: bool,
    pub issues_loaded_once: bool,
    pub issues_error: Option<String>,
    pub selected_issue_number: Option<u64>,
    pub issue_comments: Vec<GitHubCommentItem>,
    pub issue_search_editor: Entity<Editor>,
    pub issue_comment_editor: Entity<Editor>,
    pub create_issue_open: bool,
    pub create_issue_title_editor: Entity<Editor>,
    pub create_issue_body_editor: Entity<Editor>,
    pub delegated_issues: HashSet<u64>,

    pub pr_filter: PrFilterTab,
    pub pulls: Vec<GitHubPullItem>,
    pub pulls_loading: bool,
    pub pulls_loaded_once: bool,
    pub pulls_error: Option<String>,
    pub selected_pr_number: Option<u64>,
    pub pr_comments: Vec<GitHubCommentItem>,
    pub pr_search_editor: Entity<Editor>,
    pub pr_comment_editor: Entity<Editor>,
    pub pr_merge_method: PrMergeMethod,
    pub agent_merge_prs: HashSet<u64>,
    pub action_busy: bool,
}

impl GitHubWorkState {
    pub fn new(workspace: &Path, loc: UiLocale, window: &mut Window, cx: &mut App) -> Self {
        let detected = detect_workspace_github_repo(workspace).unwrap_or_default();
        let repo_editor = cx.new(|cx| {
            let ph = loc.pick(
                "owner/repo（如 github/copilot-plugins）",
                "owner/repo (e.g. github/copilot-plugins)",
            );
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            if !detected.is_empty() {
                ed.set_value(detected.clone(), window, cx);
            }
            ed
        });
        let issue_search_editor = cx.new(|cx| {
            let ph = loc.pick(
                "搜索 Issue 标题、#编号、标签…",
                "Filter issues by title, #num, label…",
            );
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let issue_comment_editor = cx.new(|cx| {
            let ph = loc.pick("添加评论或协作说明…", "Leave a comment…");
            let mut ed = Editor::new(ph, InputMode::InlineMulti, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let create_issue_title_editor = cx.new(|cx| {
            let ph = loc.pick("Issue 标题…", "Issue title…");
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let create_issue_body_editor = cx.new(|cx| {
            let ph = loc.pick(
                "问题描述、复现步骤与验收标准…",
                "Description, repro steps, acceptance criteria…",
            );
            let mut ed = Editor::new(ph, InputMode::InlineMulti, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let pr_search_editor = cx.new(|cx| {
            let ph = loc.pick(
                "搜索 PR 标题、分支、作者…",
                "Filter PRs by title, branch, author…",
            );
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let pr_comment_editor = cx.new(|cx| {
            let ph = loc.pick("输入评审意见或评论…", "Add review comment…");
            let mut ed = Editor::new(ph, InputMode::InlineMulti, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });

        Self {
            repo_slug: detected,
            repo_editing: false,
            repo_editor,
            issue_filter: IssueFilterTab::Open,
            issues: Vec::new(),
            issues_loading: false,
            issues_loaded_once: false,
            issues_error: None,
            selected_issue_number: None,
            issue_comments: Vec::new(),
            issue_search_editor,
            issue_comment_editor,
            create_issue_open: false,
            create_issue_title_editor,
            create_issue_body_editor,
            delegated_issues: HashSet::new(),
            pr_filter: PrFilterTab::Open,
            pulls: Vec::new(),
            pulls_loading: false,
            pulls_loaded_once: false,
            pulls_error: None,
            selected_pr_number: None,
            pr_comments: Vec::new(),
            pr_search_editor,
            pr_comment_editor,
            pr_merge_method: PrMergeMethod::Squash,
            agent_merge_prs: HashSet::new(),
            action_busy: false,
        }
    }
}

// ── Real GitHub REST API helpers ──────────────────────────────────────────────

pub fn resolve_github_api_token(chat_dir: &Path) -> Option<String> {
    if let Some(tok) = load_persisted_account(chat_dir)
        .token
        .filter(|t| !t.trim().is_empty())
    {
        return Some(tok);
    }
    if let Ok(env_tok) = std::env::var("GITHUB_TOKEN")
        && !env_tok.trim().is_empty()
    {
        return Some(env_tok);
    }
    if let Ok(out) = Command::new("gh").args(["auth", "token"]).output()
        && out.status.success()
    {
        let tok = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

fn github_http_json(
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<Value> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "--max-time",
        "12",
        "-X",
        method,
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "X-GitHub-Api-Version: 2022-11-28",
        "-H",
        "User-Agent: Kwork-Desktop",
        "-w",
        "\n%{http_code}",
    ]);
    if let Some(tok) = token.filter(|t| !t.trim().is_empty()) {
        cmd.args(["-H", &format!("Authorization: Bearer {tok}")]);
    }
    if let Some(payload) = body {
        cmd.args(["-H", "Content-Type: application/json", "-d", &payload.to_string()]);
    }
    cmd.arg(url);

    let out = cmd.output().context("failed to execute curl")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        bail!("network request failed: {stderr}");
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let (body_str, code_str) = raw.rsplit_once('\n').unwrap_or((raw.as_ref(), "0"));
    let status: u16 = code_str.trim().parse().unwrap_or(0);
    let parsed: Value = serde_json::from_str(body_str).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let msg = parsed
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("GitHub API error");
        bail!("HTTP {status}: {msg}");
    }
    Ok(parsed)
}

pub fn parse_labels(val: &Value) -> Vec<GitHubLabel> {
    val.get("labels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    let name = l.get("name")?.as_str()?.to_owned();
                    let color = l
                        .get("color")
                        .and_then(Value::as_str)
                        .unwrap_or("6e7781")
                        .to_owned();
                    Some(GitHubLabel { name, color })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn fetch_repo_issues(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<Vec<GitHubIssueItem>> {
    let url = format!("{api_base}/repos/{repo}/issues?state=all&per_page=50&sort=updated");
    let val = github_http_json("GET", &url, token, None)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected issues array"))?;
    let mut out = Vec::new();
    for item in arr {
        // GitHub `/issues` includes PRs; exclude them cleanly.
        if item.get("pull_request").is_some() {
            continue;
        }
        let Some(number) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let assignees = item
            .get("assignees")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|u| u.get("login").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        out.push(GitHubIssueItem {
            number,
            title: item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            body: item
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            state: item
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("open")
                .to_owned(),
            author: item
                .pointer("/user/login")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned(),
            assignees,
            labels: parse_labels(item),
            comments_count: item.get("comments").and_then(Value::as_u64).unwrap_or(0),
            html_url: item
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            updated_at: item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(10)
                .collect(),
        });
    }
    Ok(out)
}

pub fn fetch_repo_pulls(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<Vec<GitHubPullItem>> {
    let url = format!("{api_base}/repos/{repo}/pulls?state=all&per_page=50&sort=updated");
    let val = github_http_json("GET", &url, token, None)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected pulls array"))?;
    let mut out = Vec::new();
    for item in arr {
        let Some(number) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let merged = item
            .get("merged_at")
            .is_some_and(|m| !m.is_null());
        out.push(GitHubPullItem {
            number,
            title: item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            body: item
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            state: item
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("open")
                .to_owned(),
            merged,
            draft: item.get("draft").and_then(Value::as_bool).unwrap_or(false),
            author: item
                .pointer("/user/login")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned(),
            head_ref: item
                .pointer("/head/ref")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            head_sha: item
                .pointer("/head/sha")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            base_ref: item
                .pointer("/base/ref")
                .and_then(Value::as_str)
                .unwrap_or("main")
                .to_owned(),
            labels: parse_labels(item),
            comments_count: item.get("comments").and_then(Value::as_u64).unwrap_or(0),
            additions: item.get("additions").and_then(Value::as_u64),
            deletions: item.get("deletions").and_then(Value::as_u64),
            changed_files: item.get("changed_files").and_then(Value::as_u64),
            ci_status: "unknown".to_owned(),
            html_url: item
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            updated_at: item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(10)
                .collect(),
        });
    }
    Ok(out)
}

pub fn fetch_issue_comments(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubCommentItem>> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}/comments?per_page=30");
    let val = github_http_json("GET", &url, token, None)?;
    let Some(arr) = val.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|c| {
            Some(GitHubCommentItem {
                id: c.get("id")?.as_u64()?,
                author: c
                    .pointer("/user/login")
                    .and_then(Value::as_str)
                    .unwrap_or("user")
                    .to_owned(),
                body: c.get("body").and_then(Value::as_str).unwrap_or("").to_owned(),
                created_at: c
                    .get("created_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect(),
            })
        })
        .collect())
}

pub fn fetch_pr_detail_enrichment(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
    head_sha: &str,
) -> (Option<u64>, Option<u64>, Option<u64>, String) {
    let pr_url = format!("{api_base}/repos/{repo}/pulls/{number}");
    let (add, del, files) = match github_http_json("GET", &pr_url, token, None) {
        Ok(v) => (
            v.get("additions").and_then(Value::as_u64),
            v.get("deletions").and_then(Value::as_u64),
            v.get("changed_files").and_then(Value::as_u64),
        ),
        Err(_) => (None, None, None),
    };
    let ci = if !head_sha.is_empty() {
        let st_url = format!("{api_base}/repos/{repo}/commits/{head_sha}/status");
        github_http_json("GET", &st_url, token, None)
            .ok()
            .and_then(|v| v.get("state").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| "unknown".to_owned())
    } else {
        "unknown".to_owned()
    };
    (add, del, files, ci)
}

pub fn create_repo_issue(
    api_base: &str,
    repo: &str,
    token: &str,
    title: &str,
    body: &str,
) -> Result<GitHubIssueItem> {
    let url = format!("{api_base}/repos/{repo}/issues");
    let payload = json!({ "title": title, "body": body });
    let item = github_http_json("POST", &url, Some(token), Some(&payload))?;
    let number = item
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("missing issue number"))?;
    Ok(GitHubIssueItem {
        number,
        title: item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(title)
            .to_owned(),
        body: item
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or(body)
            .to_owned(),
        state: "open".to_owned(),
        author: item
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("you")
            .to_owned(),
        assignees: Vec::new(),
        labels: parse_labels(&item),
        comments_count: 0,
        html_url: item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        updated_at: "now".to_owned(),
    })
}

pub fn post_issue_or_pr_comment(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    body: &str,
) -> Result<GitHubCommentItem> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}/comments");
    let payload = json!({ "body": body });
    let c = github_http_json("POST", &url, Some(token), Some(&payload))?;
    Ok(GitHubCommentItem {
        id: c.get("id").and_then(Value::as_u64).unwrap_or(0),
        author: c
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("you")
            .to_owned(),
        body: c
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or(body)
            .to_owned(),
        created_at: "now".to_owned(),
    })
}

pub fn update_issue_state(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    state: &str,
) -> Result<()> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}");
    let payload = json!({ "state": state });
    let _ = github_http_json("PATCH", &url, Some(token), Some(&payload))?;
    Ok(())
}

pub fn submit_pull_review(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    decision: PrReviewDecision,
    body: &str,
) -> Result<()> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/reviews");
    let payload = json!({ "event": decision.api_event(), "body": body });
    let _ = github_http_json("POST", &url, Some(token), Some(&payload))?;
    Ok(())
}

pub fn merge_pull_request(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    method: PrMergeMethod,
) -> Result<()> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/merge");
    let payload = json!({ "merge_method": method.api_str() });
    let _ = github_http_json("PUT", &url, Some(token), Some(&payload))?;
    Ok(())
}

pub fn filter_issues<'a>(
    all: &'a [GitHubIssueItem],
    tab: IssueFilterTab,
    my_login: Option<&str>,
    query: &str,
) -> Vec<&'a GitHubIssueItem> {
    let q = query.trim().to_ascii_lowercase();
    all.iter()
        .filter(|it| {
            let tab_ok = match tab {
                IssueFilterTab::Open => it.state == "open",
                IssueFilterTab::Closed => it.state != "open",
                IssueFilterTab::AssignedToMe => {
                    it.state == "open"
                        && my_login
                            .is_some_and(|me| it.assignees.iter().any(|a| a.eq_ignore_ascii_case(me)))
                }
                IssueFilterTab::CreatedByMe => {
                    my_login.is_some_and(|me| it.author.eq_ignore_ascii_case(me))
                }
            };
            if !tab_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let num = format!("#{}", it.number);
            num.contains(&q)
                || it.title.to_ascii_lowercase().contains(&q)
                || it.author.to_ascii_lowercase().contains(&q)
                || it
                    .labels
                    .iter()
                    .any(|l| l.name.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

pub fn filter_pulls<'a>(
    all: &'a [GitHubPullItem],
    tab: PrFilterTab,
    query: &str,
) -> Vec<&'a GitHubPullItem> {
    let q = query.trim().to_ascii_lowercase();
    all.iter()
        .filter(|pr| {
            let tab_ok = match tab {
                PrFilterTab::Open => pr.state == "open",
                PrFilterTab::NeedsReview => pr.state == "open" && !pr.draft,
                PrFilterTab::Draft => pr.state == "open" && pr.draft,
                PrFilterTab::Merged => pr.merged,
            };
            if !tab_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let num = format!("#{}", pr.number);
            num.contains(&q)
                || pr.title.to_ascii_lowercase().contains(&q)
                || pr.author.to_ascii_lowercase().contains(&q)
                || pr.head_ref.to_ascii_lowercase().contains(&q)
                || pr.base_ref.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

pub fn build_copilot_delegate_issue_prompt(repo: &str, issue: &GitHubIssueItem) -> String {
    format!(
        "请作为 GitHub Copilot 编程智能体处理仓库 `{repo}` 的 Issue #{}：\n\n**标题**：{}\n**链接**：{}\n\n**需求描述**：\n{}\n\n**交付要求**：\n1. 先分析根因与受影响代码模块，给出简短实施计划；\n2. 编写最小且高质量的代码修改及对应单元测试；\n3. 运行测试与静态检查确保 100% 通过；\n4. 整理清晰的变更说明，准备提交 Draft Pull Request。",
        issue.number,
        issue.title,
        issue.html_url,
        if issue.body.trim().is_empty() {
            "(无补充描述)"
        } else {
            issue.body.trim()
        }
    )
}

pub fn build_copilot_review_pr_prompt(repo: &str, pr: &GitHubPullItem) -> String {
    format!(
        "请对仓库 `{repo}` 的 Pull Request #{} (`{} -> {}`) 进行 GitHub Copilot 多轮代码审查：\n\n**标题**：{}\n**链接**：{}\n\n**PR 说明**：\n{}\n\n**审查维度**：\n1. 正确性、边界条件与并发/空值风险；\n2. 安全隐患（凭据泄漏、路径穿越、注入）；\n3. 性能回归与架构一致性；\n4. 缺失的单元测试覆盖；\n5. 按 Blocker / Suggestion / Nitpick 给出可直接落地的修复建议。",
        pr.number,
        pr.head_ref,
        pr.base_ref,
        pr.title,
        pr.html_url,
        if pr.body.trim().is_empty() {
            "(无 PR 说明)"
        } else {
            pr.body.trim()
        }
    )
}

fn parse_label_hex_color(hex: &str, fallback: Hsla) -> Hsla {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6
        && let Ok(v) = u32::from_str_radix(clean, 16)
    {
        return Hsla::from(rgb(v));
    }
    fallback
}

impl KarWorkbench {
    fn signed_in_github_login(&self) -> Option<&str> {
        match &self.github_auth_status {
            GitHubAuthStatus::SignedIn(profile) => Some(profile.login.as_str()),
            _ => None,
        }
    }

    pub(crate) fn ensure_github_work_repo(&mut self) -> String {
        if self.github_work.repo_slug.trim().is_empty() {
            let ws = self.effective_workspace_dir();
            if let Some(det) = detect_workspace_github_repo(&ws) {
                self.github_work.repo_slug = det;
            } else if let Ok(entries) = std::fs::read_dir(&ws) {
                for entry in entries.flatten().take(16) {
                    let p = entry.path();
                    if p.is_dir()
                        && let Some(det) = detect_workspace_github_repo(&p)
                    {
                        self.github_work.repo_slug = det;
                        break;
                    }
                }
            }
            if self.github_work.repo_slug.trim().is_empty() {
                for proj in &self.project_registry.projects {
                    if let Some(det) = detect_workspace_github_repo(&proj.root_path) {
                        self.github_work.repo_slug = det;
                        break;
                    }
                }
            }
        }
        self.github_work.repo_slug.clone()
    }

    pub(crate) fn refresh_github_issues_stage(&mut self, cx: &mut Context<Self>) {
        let repo = self.ensure_github_work_repo();
        if repo.trim().is_empty() {
            self.github_work.issues_loaded_once = true;
            self.github_work.issues_error = None;
            cx.notify();
            return;
        }
        if self.github_work.issues_loading {
            return;
        }
        self.github_work.issues_loading = true;
        self.github_work.issues_loaded_once = true;
        self.github_work.issues_error = None;
        let chat_dir = self.config.chat_dir.clone();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    fetch_repo_issues(GITHUB_API_BASE, &repo, tok.as_deref())
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.issues_loading = false;
                match res {
                    Ok(items) => {
                        let filter = wb.github_work.issue_filter;
                        let my_login = wb.signed_in_github_login().map(str::to_owned);
                        let first_num = filter_issues(&items, filter, my_login.as_deref(), "")
                            .first()
                            .map(|i| i.number)
                            .or_else(|| items.first().map(|i| i.number));
                        wb.github_work.issues = items;
                        wb.github_work.issues_error = None;
                        if wb.github_work.selected_issue_number.is_none()
                            || wb.github_work.selected_issue_number.is_some_and(|sel| {
                                !wb.github_work.issues.iter().any(|i| i.number == sel)
                            })
                        {
                            wb.github_work.selected_issue_number = first_num;
                        }
                        if let Some(num) = wb.github_work.selected_issue_number {
                            wb.load_github_comments_for(num, true, cx);
                        }
                    }
                    Err(err) => {
                        wb.github_work.issues_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_github_prs_stage(&mut self, cx: &mut Context<Self>) {
        let repo = self.ensure_github_work_repo();
        if repo.trim().is_empty() {
            self.github_work.pulls_loaded_once = true;
            self.github_work.pulls_error = None;
            cx.notify();
            return;
        }
        if self.github_work.pulls_loading {
            return;
        }
        self.github_work.pulls_loading = true;
        self.github_work.pulls_loaded_once = true;
        self.github_work.pulls_error = None;
        let chat_dir = self.config.chat_dir.clone();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    fetch_repo_pulls(GITHUB_API_BASE, &repo, tok.as_deref())
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.pulls_loading = false;
                match res {
                    Ok(items) => {
                        let filter = wb.github_work.pr_filter;
                        let first_num = filter_pulls(&items, filter, "")
                            .first()
                            .map(|p| p.number)
                            .or_else(|| items.first().map(|p| p.number));
                        wb.github_work.pulls = items;
                        wb.github_work.pulls_error = None;
                        if wb.github_work.selected_pr_number.is_none()
                            || wb.github_work.selected_pr_number.is_some_and(|sel| {
                                !wb.github_work.pulls.iter().any(|p| p.number == sel)
                            })
                        {
                            wb.github_work.selected_pr_number = first_num;
                        }
                        if let Some(num) = wb.github_work.selected_pr_number {
                            wb.load_github_comments_for(num, false, cx);
                        }
                    }
                    Err(err) => {
                        wb.github_work.pulls_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_github_comments_for(&mut self, number: u64, is_issue: bool, cx: &mut Context<Self>) {
        let repo = self.github_work.repo_slug.clone();
        if repo.trim().is_empty() {
            return;
        }
        let chat_dir = self.config.chat_dir.clone();
        let head_sha = if is_issue {
            String::new()
        } else {
            self.github_work
                .pulls
                .iter()
                .find(|p| p.number == number)
                .map(|p| p.head_sha.clone())
                .unwrap_or_default()
        };
        cx.spawn(async move |weak, cx| {
            let (comments, pr_extra) = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    let cm = fetch_issue_comments(GITHUB_API_BASE, &repo, tok.as_deref(), number)
                        .unwrap_or_default();
                    let extra = if !is_issue {
                        Some(fetch_pr_detail_enrichment(
                            GITHUB_API_BASE,
                            &repo,
                            tok.as_deref(),
                            number,
                            &head_sha,
                        ))
                    } else {
                        None
                    };
                    (cm, extra)
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                if is_issue {
                    if wb.github_work.selected_issue_number == Some(number) {
                        wb.github_work.issue_comments = comments;
                    }
                } else {
                    if wb.github_work.selected_pr_number == Some(number) {
                        wb.github_work.pr_comments = comments;
                    }
                    if let Some((add, del, files, ci)) = pr_extra
                        && let Some(pr) =
                            wb.github_work.pulls.iter_mut().find(|p| p.number == number)
                    {
                        pr.additions = add;
                        pr.deletions = del;
                        pr.changed_files = files;
                        pr.ci_status = ci;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dispatch_copilot_prompt_to_chat(
        &mut self,
        prompt: String,
        toast: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.main_stage_view = MainStageView::Conversation;
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_value(prompt, window, cx);
            ed.focus(window, cx);
        });
        self.notify_toast(toast.to_owned(), cx);
        cx.notify();
    }

    fn render_github_repo_switcher(
        &self,
        is_issues: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        if self.github_work.repo_editing {
            let ed = self.github_work.repo_editor.clone();
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child({
                    let focus_ed = ed.clone();
                    let submit_ed = ed.clone();
                    div()
                        .id("gh-repo-editor-wrap")
                        .w(px(224.))
                        .h(px(crate::ui_primitives::CTRL_H))
                        .px(px(8.))
                        .rounded(px(R_CTRL))
                        .bg(s.tray)
                        .border_1()
                        .border_color(s.line_strong)
                        .flex()
                        .items_center()
                        .on_click(cx.listener(move |_, _, win, cx| {
                            focus_ed.update(cx, |e, cx| e.focus(win, cx));
                        }))
                        .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "enter" {
                                let next = submit_ed.read(cx).value().trim().to_owned();
                                wb.github_work.repo_slug = next;
                                wb.github_work.repo_editing = false;
                                wb.github_work.selected_issue_number = None;
                                wb.github_work.selected_pr_number = None;
                                if is_issues {
                                    wb.refresh_github_issues_stage(cx);
                                } else {
                                    wb.refresh_github_prs_stage(cx);
                                }
                                cx.stop_propagation();
                            } else if ev.keystroke.key == "escape" {
                                wb.github_work.repo_editing = false;
                                cx.notify();
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().flex_1().min_w_0().h(px(20.)).child(ed.clone()))
                })
                .child(
                    soft_button_sm("gh-repo-apply", loc.pick("切换", "Apply"), s).on_press(
                        cx,
                        move |wb, _, cx| {
                            let next = ed.read(cx).value().trim().to_owned();
                            wb.github_work.repo_slug = next;
                            wb.github_work.repo_editing = false;
                            wb.github_work.selected_issue_number = None;
                            wb.github_work.selected_pr_number = None;
                            if is_issues {
                                wb.refresh_github_issues_stage(cx);
                            } else {
                                wb.refresh_github_prs_stage(cx);
                            }
                        },
                    ),
                )
                .into_any_element()
        } else {
            let label = if self.github_work.repo_slug.trim().is_empty() {
                loc.pick("设置仓库 owner/repo…", "Set repo owner/repo…").to_owned()
            } else {
                self.github_work.repo_slug.clone()
            };
            Tactile::soft("gh-repo-pill", s)
                .h(px(CTRL_SM_H))
                .px(px(8.))
                .gap(px(5.))
                .font_family(mono_font(cx))
                .text_size(s.font_size(FS_TAG))
                .ink(s.muted, s.ink)
                .child(pro_icon(ProIcon::GitBranch, ICON_XS, s.muted))
                .child(label)
                .on_press(cx, |wb, win, cx| {
                    let cur = wb.github_work.repo_slug.clone();
                    wb.github_work
                        .repo_editor
                        .update(cx, |e, cx| e.set_value(cur, win, cx));
                    wb.github_work.repo_editing = true;
                    cx.notify();
                })
                .into_any_element()
        }
    }

    pub(crate) fn render_issues_stage(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.github_work.issues_loaded_once {
            self.refresh_github_issues_stage(cx);
        }
        let loc = self.ui_locale;
        let s = StudioPalette::get(cx);
        let my_login = self.signed_in_github_login().map(str::to_owned);
        let query = self
            .github_work
            .issue_search_editor
            .read(cx)
            .value()
            .to_owned();
        let filtered_owned: Vec<GitHubIssueItem> = filter_issues(
            &self.github_work.issues,
            self.github_work.issue_filter,
            my_login.as_deref(),
            &query,
        )
        .into_iter()
        .cloned()
        .collect();
        let selected_issue = self
            .github_work
            .selected_issue_number
            .and_then(|n| self.github_work.issues.iter().find(|i| i.number == n))
            .cloned()
            .or_else(|| filtered_owned.first().cloned());

        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.render_github_repo_switcher(true, &s, cx))
            .child(
                Tactile::soft("gh-issues-refresh", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(8.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_META))
                    .ink(s.ink, s.ink)
                    .disabled(self.github_work.issues_loading)
                    .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                    .child(loc.pick("刷新", "Refresh"))
                    .on_press(cx, |wb, _, cx| wb.refresh_github_issues_stage(cx)),
            )
            .child(
                Tactile::primary("gh-issues-new", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                    .child(loc.pick("新建 Issue", "New Issue"))
                    .on_press(cx, |wb, _, cx| {
                        wb.github_work.create_issue_open = !wb.github_work.create_issue_open;
                        cx.notify();
                    }),
            )
            .into_any_element();

        let toolbar = self.workspace_toolbar("Issues", Some(actions), &s, window);

        let open_cnt = self
            .github_work
            .issues
            .iter()
            .filter(|i| i.state == "open")
            .count();
        let closed_cnt = self
            .github_work
            .issues
            .iter()
            .filter(|i| i.state != "open")
            .count();

        let filter_tabs = SelectionStrip::options(
            "gh-issues-filter-tabs",
            loc.pick("Issue 筛选", "Issue filters"),
            Group::Tabs,
            [
                (
                    IssueFilterTab::Open,
                    format!("{} {open_cnt}", IssueFilterTab::Open.label(loc)),
                ),
                (
                    IssueFilterTab::AssignedToMe,
                    IssueFilterTab::AssignedToMe.label(loc).to_owned(),
                ),
                (
                    IssueFilterTab::CreatedByMe,
                    IssueFilterTab::CreatedByMe.label(loc).to_owned(),
                ),
                (
                    IssueFilterTab::Closed,
                    format!("{} {closed_cnt}", IssueFilterTab::Closed.label(loc)),
                ),
            ],
            self.github_work.issue_filter,
            &s,
            cx,
            |wb, tab, _, cx| {
                wb.github_work.issue_filter = tab;
                let my_login = wb.signed_in_github_login().map(str::to_owned);
                let first_match =
                    filter_issues(&wb.github_work.issues, tab, my_login.as_deref(), "")
                        .first()
                        .map(|i| i.number);
                if let Some(num) = first_match {
                    wb.github_work.selected_issue_number = Some(num);
                    wb.load_github_comments_for(num, true, cx);
                }
                cx.notify();
            },
        );

        let create_drawer = self.github_work.create_issue_open.then(|| {
            let t_ed = self.github_work.create_issue_title_editor.clone();
            let b_ed = self.github_work.create_issue_body_editor.clone();
            card_box(&s)
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(loc.pick("创建新的 GitHub Issue", "Create GitHub Issue")),
                        )
                        .child(
                            icon_button_sm("gh-close-create-issue", ProIcon::Close, "Close", &s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.github_work.create_issue_open = false;
                                    cx.notify();
                                }),
                        ),
                )
                .child({
                    let focus_t = t_ed.clone();
                    div()
                        .id("gh-create-issue-title-wrap")
                        .h(px(30.))
                        .px(px(9.))
                        .rounded(px(R_CTRL))
                        .bg(s.tray)
                        .border_1()
                        .border_color(s.line)
                        .flex()
                        .items_center()
                        .on_click(cx.listener(move |_, _, win, cx| {
                            focus_t.update(cx, |e, cx| e.focus(win, cx));
                        }))
                        .child(div().flex_1().min_w_0().h(px(20.)).child(t_ed.clone()))
                })
                .child(
                    div()
                        .min_h(px(64.))
                        .p(px(9.))
                        .rounded(px(R_CTRL))
                        .bg(s.tray)
                        .border_1()
                        .border_color(s.line)
                        .child(b_ed.clone()),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            Tactile::primary("gh-submit-create-issue", &s)
                                .h(px(CTRL_SM_H))
                                .px(px(11.))
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .disabled(self.github_work.action_busy)
                                .child(loc.pick("提交到 GitHub", "Submit Issue"))
                                .on_press(cx, move |wb, win, cx| {
                                    let title = t_ed.read(cx).value().trim().to_owned();
                                    let body = b_ed.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        wb.notify_toast(
                                            wb.ui_locale.pick("请填写 Issue 标题", "Issue title required"),
                                            cx,
                                        );
                                        return;
                                    }
                                    wb.submit_new_github_issue(title, body, win, cx);
                                }),
                        ),
                )
        });

        let split = avail_w >= 780.;

        // Left pane: issue list
        let mut list_col = div()
            .id("gh-issues-list-scroll")
            .when(split, |d| {
                d.w(px(332.))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(s.line_soft)
            })
            .when(!split, |d| d.w_full().max_h(px(280.)).border_b_1().border_color(s.line_soft))
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child({
                let search_ed = self.github_work.issue_search_editor.clone();
                let focus_ed = search_ed.clone();
                div()
                    .id("gh-issue-search-box")
                    .flex_none()
                    .h(px(30.))
                    .px(px(9.))
                    .rounded(px(R_CTRL))
                    .bg(s.tray)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .on_click(cx.listener(move |_, _, win, cx| {
                        focus_ed.update(cx, |e, cx| e.focus(win, cx));
                    }))
                    .child(pro_icon(ProIcon::Search, 13., s.faint))
                    .child(div().flex_1().min_w_0().h(px(20.)).child(search_ed))
            });

        if let Some(ref err) = self.github_work.issues_error {
            list_col = list_col.child(
                sub_card_box(&s)
                    .p(px(10.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.pro.red_ink)
                    .child(err.clone()),
            );
        } else if self.github_work.issues_loading && filtered_owned.is_empty() {
            list_col = list_col.child(
                div()
                    .p(px(14.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("正在从 GitHub 加载 Issues…", "Loading GitHub Issues…")),
            );
        } else if filtered_owned.is_empty() {
            list_col = list_col.child(
                div()
                    .p(px(14.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(if self.github_work.repo_slug.trim().is_empty() {
                        loc.pick(
                            "未检测到 GitHub 仓库，请在右上角输入 owner/repo 连接。",
                            "No GitHub repo detected — click the repo pill above to enter owner/repo.",
                        )
                    } else {
                        loc.pick("当前筛选条件下没有匹配的 Issue。", "No issues match this filter.")
                    }),
            );
        } else {
            for item in &filtered_owned {
                let is_sel = selected_issue.as_ref().is_some_and(|si| si.number == item.number);
                let num = item.number;
                let delegated = self.github_work.delegated_issues.contains(&num);
                let dot_col = if item.state == "open" {
                    s.pro.green
                } else {
                    s.pro.purple
                };
                list_col = list_col.child(
                    div()
                        .id(("gh-issue-row", num as usize))
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(R_CTRL))
                        .bg(if is_sel { s.active } else { transparent_black() })
                        .border_1()
                        .border_color(if is_sel { s.line_strong } else { transparent_black() })
                        .hover(|h| h.bg(s.hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.github_work.selected_issue_number = Some(num);
                            wb.github_work.issue_comments.clear();
                            wb.load_github_comments_for(num, true, cx);
                            cx.notify();
                        }))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(6.))
                                .child(div().mt(px(5.)).size(px(7.)).rounded_full().bg(dot_col).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .line_clamp(2)
                                        .text_size(s.font_size(FS_CONTROL))
                                        .line_height(s.line_height(LH_CONTROL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(item.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(13.))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(format!("#{} · {} · {}", item.number, item.author, item.updated_at))
                                .when(delegated, |r| {
                                    r.child(
                                        div()
                                            .px(px(5.))
                                            .py(px(0.5))
                                            .rounded(px(R_PILL))
                                            .bg(s.pro.accent_info.opacity(0.15))
                                            .text_color(s.pro.accent_info)
                                            .child(loc.pick("已分配智能体", "Agent")),
                                    )
                                }),
                        ),
                );
            }
        }

        // Right pane: issue detail + Copilot delegation + live comments
        let detail_pane: AnyElement = if let Some(issue) = selected_issue {
            let repo = self.github_work.repo_slug.clone();
            let issue_for_del = issue.clone();
            let issue_for_triage = issue.clone();
            let repo_del = repo.clone();
            let repo_triage = repo.clone();
            let issue_num = issue.number;
            let is_open = issue.state == "open";
            let open_url = issue.html_url.clone();
            let c_ed = self.github_work.issue_comment_editor.clone();

            let mut detail = div()
                .id("gh-issue-detail-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .when_some(create_drawer, |d, dr| d.child(dr))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(1.5))
                                        .rounded(px(R_PILL))
                                        .bg(if is_open { s.pro.green_soft } else { s.tray })
                                        .text_size(s.font_size(FS_TAG))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_open { s.pro.green_ink } else { s.muted })
                                        .child(if is_open {
                                            loc.pick("Open", "Open")
                                        } else {
                                            loc.pick("Closed", "Closed")
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font(cx))
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.faint)
                                        .child(format!("#{}", issue.number)),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(format!("{} · {}", issue.author, issue.updated_at)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(issue.title.clone()),
                        )
                        .when(!issue.labels.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .children(issue.labels.iter().map(|lbl| {
                                        let col = parse_label_hex_color(&lbl.color, s.muted);
                                        div()
                                            .px(px(7.))
                                            .py(px(1.5))
                                            .rounded(px(R_PILL))
                                            .bg(col.opacity(0.16))
                                            .border_1()
                                            .border_color(col.opacity(0.32))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(col)
                                            .child(lbl.name.clone())
                                    })),
                            )
                        }),
                )
                // Copilot Agent Action Bar
                .child(
                    card_box(&s)
                        .w_full()
                        .p(px(10.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Tactile::primary("gh-issue-delegate-agent", &s)
                                        .h(px(CTRL_SM_H))
                                        .px(px(10.))
                                        .gap(px(5.))
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                                        .child(loc.pick("交给智能体实现 → Draft PR", "Delegate to Agent → Draft PR"))
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.github_work.delegated_issues.insert(issue_for_del.number);
                                            let prompt = build_copilot_delegate_issue_prompt(
                                                &repo_del,
                                                &issue_for_del,
                                            );
                                            wb.dispatch_copilot_prompt_to_chat(
                                                prompt,
                                                wb.ui_locale.pick(
                                                    "已将该 Issue 委派给编程智能体，按回车立即开始实现",
                                                    "Delegated Issue to Agent — press Enter to start",
                                                ),
                                                win,
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    soft_button_sm(
                                        "gh-issue-ai-triage",
                                        loc.pick("AI 分诊与方案", "AI Triage & Plan"),
                                        &s,
                                    )
                                    .on_press(cx, move |wb, win, cx| {
                                        let prompt = format!(
                                            "请帮我分诊仓库 `{repo_triage}` 的 Issue #{}（{}）：分析可能根因、涉及代码文件、优先级建议与最小修改方案。\n\n{}",
                                            issue_for_triage.number,
                                            issue_for_triage.title,
                                            issue_for_triage.body
                                        );
                                        wb.dispatch_copilot_prompt_to_chat(
                                            prompt,
                                            wb.ui_locale.pick(
                                                "已生成 AI 分诊指令并填入对话",
                                                "Prepared AI triage prompt in chat",
                                            ),
                                            win,
                                            cx,
                                        );
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    soft_button_sm(
                                        "gh-issue-toggle-state",
                                        if is_open {
                                            loc.pick("关闭 Issue", "Close")
                                        } else {
                                            loc.pick("重新打开", "Reopen")
                                        },
                                        &s,
                                    )
                                    .disabled(self.github_work.action_busy)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.toggle_github_issue_state(
                                            issue_num,
                                            if is_open { "closed" } else { "open" },
                                            cx,
                                        );
                                    }),
                                )
                                .when(!open_url.is_empty(), |r| {
                                    let u = open_url.clone();
                                    r.child(
                                        text_button_sm("gh-issue-ext", "GitHub ↗", &s).on_press(
                                            cx,
                                            move |_, _, cx| cx.open_url(&u),
                                        ),
                                    )
                                }),
                        ),
                )
                // Issue Body
                .child(
                    card_box(&s)
                        .w_full()
                        .p(px(14.))
                        .text_size(s.font_size(FS_CONTROL))
                        .line_height(s.line_height(LH_UI))
                        .text_color(s.text)
                        .child(if issue.body.trim().is_empty() {
                            loc.pick("（该 Issue 暂无正文描述）", "(No description provided.)")
                                .to_owned()
                        } else {
                            issue.body.clone()
                        }),
                );

            // Comments Thread
            if !self.github_work.issue_comments.is_empty() {
                detail = detail.child(crate::ui_primitives::section_heading(
                    loc.pick("讨论记录", "Comments"),
                    Some(self.github_work.issue_comments.len()),
                    &s,
                ));
                for cm in &self.github_work.issue_comments {
                    detail = detail.child(
                        sub_card_box(&s)
                            .w_full()
                            .p(px(11.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.muted)
                                    .child(format!("@{} · {}", cm.author, cm.created_at)),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .line_height(s.line_height(LH_CONTROL))
                                    .text_color(s.text)
                                    .child(cm.body.clone()),
                            ),
                    );
                }
            }

            // Inline Comment Composer
            detail = detail.child(
                card_box(&s)
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().min_h(px(46.)).child(c_ed.clone()))
                    .child(
                        div().flex().justify_end().child(
                            soft_button_sm(
                                "gh-issue-post-comment",
                                loc.pick("发表评论", "Comment"),
                                &s,
                            )
                            .disabled(self.github_work.action_busy)
                            .on_press(cx, move |wb, win, cx| {
                                let text = c_ed.read(cx).value().trim().to_owned();
                                if !text.is_empty() {
                                    wb.submit_github_comment(issue_num, text, true, win, cx);
                                }
                            }),
                        ),
                    ),
            );
            detail.into_any_element()
        } else {
            div()
                .flex_1()
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .when_some(create_drawer, |d, dr| d.child(dr))
                .child(
                    div()
                        .text_size(s.font_size(FS_SECTION))
                        .text_color(s.muted)
                        .child(loc.pick("在左侧选择一个 Issue 查看详情与智能体协作选项。", "Select an issue on the left to inspect or delegate to an agent.")),
                )
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .px(px(14.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(filter_tabs),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!split, |d| d.flex_col())
                    .child(list_col)
                    .child(detail_pane),
            )
            .into_any_element()
    }

    pub(crate) fn render_prs_stage(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.github_work.pulls_loaded_once {
            self.refresh_github_prs_stage(cx);
        }
        let loc = self.ui_locale;
        let s = StudioPalette::get(cx);
        let query = self.github_work.pr_search_editor.read(cx).value().to_owned();
        let filtered_owned: Vec<GitHubPullItem> =
            filter_pulls(&self.github_work.pulls, self.github_work.pr_filter, &query)
                .into_iter()
                .cloned()
                .collect();
        let selected_pr = self
            .github_work
            .selected_pr_number
            .and_then(|n| self.github_work.pulls.iter().find(|p| p.number == n))
            .cloned()
            .or_else(|| filtered_owned.first().cloned());

        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.render_github_repo_switcher(false, &s, cx))
            .child(
                Tactile::soft("gh-prs-refresh", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(8.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_META))
                    .ink(s.ink, s.ink)
                    .disabled(self.github_work.pulls_loading)
                    .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                    .child(loc.pick("刷新", "Refresh"))
                    .on_press(cx, |wb, _, cx| wb.refresh_github_prs_stage(cx)),
            )
            .into_any_element();

        let toolbar = self.workspace_toolbar("Pull Requests", Some(actions), &s, window);

        let open_cnt = self
            .github_work
            .pulls
            .iter()
            .filter(|p| p.state == "open")
            .count();
        let draft_cnt = self
            .github_work
            .pulls
            .iter()
            .filter(|p| p.state == "open" && p.draft)
            .count();
        let merged_cnt = self.github_work.pulls.iter().filter(|p| p.merged).count();

        let filter_tabs = SelectionStrip::options(
            "gh-prs-filter-tabs",
            loc.pick("PR 筛选", "PR filters"),
            Group::Tabs,
            [
                (
                    PrFilterTab::Open,
                    format!("{} {open_cnt}", PrFilterTab::Open.label(loc)),
                ),
                (
                    PrFilterTab::NeedsReview,
                    PrFilterTab::NeedsReview.label(loc).to_owned(),
                ),
                (
                    PrFilterTab::Draft,
                    format!("{} {draft_cnt}", PrFilterTab::Draft.label(loc)),
                ),
                (
                    PrFilterTab::Merged,
                    format!("{} {merged_cnt}", PrFilterTab::Merged.label(loc)),
                ),
            ],
            self.github_work.pr_filter,
            &s,
            cx,
            |wb, tab, _, cx| {
                wb.github_work.pr_filter = tab;
                let first_match = filter_pulls(&wb.github_work.pulls, tab, "")
                    .first()
                    .map(|p| p.number);
                if let Some(num) = first_match {
                    wb.github_work.selected_pr_number = Some(num);
                    wb.load_github_comments_for(num, false, cx);
                }
                cx.notify();
            },
        );

        let split = avail_w >= 780.;

        // Left pane: PR list
        let mut list_col = div()
            .id("gh-prs-list-scroll")
            .when(split, |d| {
                d.w(px(338.))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(s.line_soft)
            })
            .when(!split, |d| d.w_full().max_h(px(280.)).border_b_1().border_color(s.line_soft))
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child({
                let search_ed = self.github_work.pr_search_editor.clone();
                let focus_ed = search_ed.clone();
                div()
                    .id("gh-pr-search-box")
                    .flex_none()
                    .h(px(30.))
                    .px(px(9.))
                    .rounded(px(R_CTRL))
                    .bg(s.tray)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .on_click(cx.listener(move |_, _, win, cx| {
                        focus_ed.update(cx, |e, cx| e.focus(win, cx));
                    }))
                    .child(pro_icon(ProIcon::Search, 13., s.faint))
                    .child(div().flex_1().min_w_0().h(px(20.)).child(search_ed))
            });

        if let Some(ref err) = self.github_work.pulls_error {
            list_col = list_col.child(
                sub_card_box(&s)
                    .p(px(10.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.pro.red_ink)
                    .child(err.clone()),
            );
        } else if self.github_work.pulls_loading && filtered_owned.is_empty() {
            list_col = list_col.child(
                div()
                    .p(px(14.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("正在从 GitHub 加载 Pull Requests…", "Loading Pull Requests…")),
            );
        } else if filtered_owned.is_empty() {
            list_col = list_col.child(
                div()
                    .p(px(14.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(if self.github_work.repo_slug.trim().is_empty() {
                        loc.pick(
                            "未检测到 GitHub 仓库，请在右上角输入 owner/repo 连接。",
                            "No GitHub repo detected — click the repo pill above to enter owner/repo.",
                        )
                    } else {
                        loc.pick("当前筛选条件下没有匹配的 PR。", "No pull requests match this filter.")
                    }),
            );
        } else {
            for pr in &filtered_owned {
                let is_sel = selected_pr.as_ref().is_some_and(|sp| sp.number == pr.number);
                let num = pr.number;
                let agent_merge = self.github_work.agent_merge_prs.contains(&num);
                let dot_col = if pr.merged {
                    s.pro.purple
                } else if pr.draft {
                    s.faint
                } else if pr.state == "open" {
                    s.pro.green
                } else {
                    s.pro.red
                };
                list_col = list_col.child(
                    div()
                        .id(("gh-pr-row", num as usize))
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(R_CTRL))
                        .bg(if is_sel { s.active } else { transparent_black() })
                        .border_1()
                        .border_color(if is_sel { s.line_strong } else { transparent_black() })
                        .hover(|h| h.bg(s.hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.github_work.selected_pr_number = Some(num);
                            wb.github_work.pr_comments.clear();
                            wb.load_github_comments_for(num, false, cx);
                            cx.notify();
                        }))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(6.))
                                .child(div().mt(px(5.)).size(px(7.)).rounded_full().bg(dot_col).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .line_clamp(2)
                                        .text_size(s.font_size(FS_CONTROL))
                                        .line_height(s.line_height(LH_CONTROL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(pr.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(13.))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(format!("#{} · {} → {}", pr.number, pr.head_ref, pr.base_ref))
                                .when(agent_merge, |r| {
                                    r.child(
                                        div()
                                            .px(px(5.))
                                            .py(px(0.5))
                                            .rounded(px(R_PILL))
                                            .bg(s.pro.green_soft)
                                            .text_color(s.pro.green_ink)
                                            .child("Agent Merge"),
                                    )
                                }),
                        ),
                );
            }
        }

        // Right pane: PR detail + Copilot AI Review / Fix CI / Agent Merge / Approve / Merge
        let detail_pane: AnyElement = if let Some(pr) = selected_pr {
            let repo = self.github_work.repo_slug.clone();
            let pr_num = pr.number;
            let pr_for_rev = pr.clone();
            let pr_for_fix = pr.clone();
            let repo_rev = repo.clone();
            let repo_fix = repo.clone();
            let open_url = pr.html_url.clone();
            let agent_merge_on = self.github_work.agent_merge_prs.contains(&pr_num);
            let can_merge = pr.state == "open" && !pr.merged;
            let merge_method = self.github_work.pr_merge_method;
            let c_ed = self.github_work.pr_comment_editor.clone();

            let (state_lbl, state_bg, state_fg) = if pr.merged {
                ("Merged", s.pro.purple.opacity(0.16), s.pro.purple)
            } else if pr.draft {
                ("Draft", s.tray, s.muted)
            } else if pr.state == "open" {
                ("Open", s.pro.green_soft, s.pro.green_ink)
            } else {
                ("Closed", s.pro.red_soft, s.pro.red_ink)
            };

            let (ci_lbl, ci_bg, ci_fg) = match pr.ci_status.as_str() {
                "success" => (loc.pick("CI 通过", "Checks passing"), s.pro.green_soft, s.pro.green_ink),
                "failure" | "error" => (loc.pick("CI 失败", "Checks failing"), s.pro.red_soft, s.pro.red_ink),
                "pending" => (loc.pick("CI 运行中", "Checks pending"), s.pro.amber_soft, s.pro.amber_ink),
                _ => (loc.pick("CI 未知", "Checks n/a"), s.tray, s.faint),
            };

            let mut detail = div()
                .id("gh-pr-detail-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(1.5))
                                        .rounded(px(R_PILL))
                                        .bg(state_bg)
                                        .text_size(s.font_size(FS_TAG))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(state_fg)
                                        .child(state_lbl),
                                )
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(1.5))
                                        .rounded(px(R_PILL))
                                        .bg(ci_bg)
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(ci_fg)
                                        .child(ci_lbl),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font(cx))
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(format!("{} → {}", pr.head_ref, pr.base_ref)),
                                )
                                .when(pr.additions.is_some() || pr.deletions.is_some(), |r| {
                                    r.child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_TAG))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_color(s.pro.green_ink)
                                                    .child(format!("+{}", pr.additions.unwrap_or(0))),
                                            )
                                            .child(
                                                div()
                                                    .text_color(s.pro.red_ink)
                                                    .child(format!("-{}", pr.deletions.unwrap_or(0))),
                                            )
                                            .when_some(pr.changed_files, |d, f| {
                                                d.child(
                                                    div()
                                                        .text_color(s.faint)
                                                        .child(format!("· {f} files")),
                                                )
                                            }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(format!("#{}  {}", pr.number, pr.title)),
                        ),
                )
                // Copilot PR Agent Action Bar
                .child(
                    card_box(&s)
                        .w_full()
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Tactile::primary("gh-pr-ai-review", &s)
                                                .h(px(CTRL_SM_H))
                                                .px(px(10.))
                                                .gap(px(5.))
                                                .text_size(s.font_size(FS_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                                                .child(loc.pick("AI 多轮代码审查", "AI Review"))
                                                .on_press(cx, move |wb, win, cx| {
                                                    let prompt = build_copilot_review_pr_prompt(
                                                        &repo_rev,
                                                        &pr_for_rev,
                                                    );
                                                    wb.dispatch_copilot_prompt_to_chat(
                                                        prompt,
                                                        wb.ui_locale.pick(
                                                            "已启动 PR 多轮审查指令",
                                                            "Prepared AI PR Review in chat",
                                                        ),
                                                        win,
                                                        cx,
                                                    );
                                                }),
                                        )
                                        .child(
                                            soft_button_sm(
                                                "gh-pr-fix-ci",
                                                loc.pick("自动修复 CI / 评审意见", "Fix CI / Comments"),
                                                &s,
                                            )
                                            .on_press(cx, move |wb, win, cx| {
                                                let prompt = format!(
                                                    "请检查仓库 `{repo_fix}` PR #{} (`{}`) 的失败 CI 检查与未解决审查意见，定位根因并给出最小可验证修复提交。",
                                                    pr_for_fix.number, pr_for_fix.head_ref
                                                );
                                                wb.dispatch_copilot_prompt_to_chat(
                                                    prompt,
                                                    wb.ui_locale.pick(
                                                        "已生成 CI / 评审修复任务",
                                                        "Prepared CI / review fix prompt",
                                                    ),
                                                    win,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(
                                            Tactile::soft("gh-pr-agent-merge-toggle", &s)
                                                .h(px(CTRL_SM_H))
                                                .px(px(9.))
                                                .gap(px(5.))
                                                .lit(agent_merge_on)
                                                .text_size(s.font_size(FS_META))
                                                .ink(if agent_merge_on { s.pro.green_ink } else { s.muted }, s.ink)
                                                .child(div().size(px(6.)).rounded_full().bg(if agent_merge_on { s.pro.green } else { s.faint }))
                                                .child(if agent_merge_on {
                                                    "Agent Merge: ON"
                                                } else {
                                                    "Agent Merge"
                                                })
                                                .on_press(cx, move |wb, _, cx| {
                                                    if !wb.github_work.agent_merge_prs.remove(&pr_num) {
                                                        wb.github_work.agent_merge_prs.insert(pr_num);
                                                        wb.notify_toast(
                                                            wb.ui_locale.pick(
                                                                "已开启 Agent Merge：CI 通过且审查批准后可一键合并",
                                                                "Agent Merge enabled for this PR",
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                    cx.notify();
                                                }),
                                        ),
                                )
                                .when(!open_url.is_empty(), |r| {
                                    let u = open_url.clone();
                                    r.child(
                                        text_button_sm("gh-pr-ext", "GitHub ↗", &s)
                                            .on_press(cx, move |_, _, cx| cx.open_url(&u)),
                                    )
                                }),
                        )
                        .when(can_merge, |box_d| {
                            box_d.child(
                                div()
                                    .pt(px(8.))
                                    .border_t_1()
                                    .border_color(s.line_soft)
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(
                                                soft_button_sm(
                                                    "gh-pr-approve",
                                                    loc.pick("批准 Approve", "Approve"),
                                                    &s,
                                                )
                                                .disabled(self.github_work.action_busy)
                                                .on_press(cx, move |wb, _, cx| {
                                                    wb.submit_github_pr_review(
                                                        pr_num,
                                                        PrReviewDecision::Approve,
                                                        "LGTM",
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child(
                                                soft_button_sm(
                                                    "gh-pr-req-changes",
                                                    loc.pick("请求修改", "Request changes"),
                                                    &s,
                                                )
                                                .disabled(self.github_work.action_busy)
                                                .on_press(cx, move |wb, _, cx| {
                                                    let note = wb
                                                        .github_work
                                                        .pr_comment_editor
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_owned();
                                                    let msg = if note.is_empty() {
                                                        "Please address the review items before merging.".to_owned()
                                                    } else {
                                                        note
                                                    };
                                                    wb.submit_github_pr_review(
                                                        pr_num,
                                                        PrReviewDecision::RequestChanges,
                                                        &msg,
                                                        cx,
                                                    );
                                                }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(SelectionStrip::options(
                                                "gh-pr-merge-method",
                                                "Merge strategy",
                                                Group::Choices,
                                                [
                                                    (PrMergeMethod::Squash, "Squash"),
                                                    (PrMergeMethod::Merge, "Merge"),
                                                    (PrMergeMethod::Rebase, "Rebase"),
                                                ],
                                                merge_method,
                                                &s,
                                                cx,
                                                |wb, m, _, cx| {
                                                    wb.github_work.pr_merge_method = m;
                                                    cx.notify();
                                                },
                                            ))
                                            .child(
                                                Tactile::primary("gh-pr-merge-now", &s)
                                                    .h(px(CTRL_SM_H))
                                                    .px(px(10.))
                                                    .text_size(s.font_size(FS_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .disabled(self.github_work.action_busy || pr.draft)
                                                    .child(format!(
                                                        "{} ({})",
                                                        loc.pick("合并 PR", "Merge"),
                                                        merge_method.label()
                                                    ))
                                                    .on_press(cx, move |wb, _, cx| {
                                                        wb.merge_github_pr_now(
                                                            pr_num,
                                                            merge_method,
                                                            cx,
                                                        );
                                                    }),
                                            ),
                                    ),
                            )
                        }),
                )
                // PR Body
                .child(
                    card_box(&s)
                        .w_full()
                        .p(px(14.))
                        .text_size(s.font_size(FS_CONTROL))
                        .line_height(s.line_height(LH_UI))
                        .text_color(s.text)
                        .child(if pr.body.trim().is_empty() {
                            loc.pick("（该 Pull Request 暂无说明）", "(No PR description provided.)")
                                .to_owned()
                        } else {
                            pr.body.clone()
                        }),
                );

            if !self.github_work.pr_comments.is_empty() {
                detail = detail.child(crate::ui_primitives::section_heading(
                    loc.pick("评审与讨论", "Review Comments"),
                    Some(self.github_work.pr_comments.len()),
                    &s,
                ));
                for cm in &self.github_work.pr_comments {
                    detail = detail.child(
                        sub_card_box(&s)
                            .w_full()
                            .p(px(11.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.muted)
                                    .child(format!("@{} · {}", cm.author, cm.created_at)),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .line_height(s.line_height(LH_CONTROL))
                                    .text_color(s.text)
                                    .child(cm.body.clone()),
                            ),
                    );
                }
            }

            detail = detail.child(
                card_box(&s)
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().min_h(px(46.)).child(c_ed.clone()))
                    .child(
                        div().flex().justify_end().child(
                            soft_button_sm(
                                "gh-pr-post-comment",
                                loc.pick("发表评论", "Comment"),
                                &s,
                            )
                            .disabled(self.github_work.action_busy)
                            .on_press(cx, move |wb, win, cx| {
                                let text = c_ed.read(cx).value().trim().to_owned();
                                if !text.is_empty() {
                                    wb.submit_github_comment(pr_num, text, false, win, cx);
                                }
                            }),
                        ),
                    ),
            );
            detail.into_any_element()
        } else {
            div()
                .flex_1()
                .p(px(24.))
                .text_size(s.font_size(FS_SECTION))
                .text_color(s.muted)
                .child(loc.pick(
                    "在左侧选择一个 Pull Request 进行 AI 审查、修复 CI 或合并。",
                    "Select a Pull Request on the left to run AI Review, fix CI, or merge.",
                ))
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .px(px(14.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(filter_tabs),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!split, |d| d.flex_col())
                    .child(list_col)
                    .child(detail_pane),
            )
            .into_any_element()
    }

    // ── Live GitHub write actions ─────────────────────────────────────────────

    fn submit_new_github_issue(
        &mut self,
        title: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ensure_github_work_repo();
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先在「设置 -> 账号」中登录 GitHub 账号或配置 Token");
                    };
                    create_repo_issue(GITHUB_API_BASE, &repo, &tok, &title, &body)
                })
                .await;
            let _ = weak.update_in(cx, |wb, win, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(created) => {
                        let num = created.number;
                        wb.github_work.issues.insert(0, created);
                        wb.github_work.selected_issue_number = Some(num);
                        wb.github_work.create_issue_open = false;
                        wb.github_work
                            .create_issue_title_editor
                            .update(cx, |e, cx| e.set_value("", win, cx));
                        wb.github_work
                            .create_issue_body_editor
                            .update(cx, |e, cx| e.set_value("", win, cx));
                        wb.notify_toast(format!("已创建 GitHub Issue #{num}"), cx);
                    }
                    Err(err) => wb.notify_toast(format!("创建失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_github_comment(
        &mut self,
        number: u64,
        body: String,
        is_issue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ensure_github_work_repo();
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先在「设置 -> 账号」中登录 GitHub 账号");
                    };
                    post_issue_or_pr_comment(GITHUB_API_BASE, &repo, &tok, number, &body)
                })
                .await;
            let _ = weak.update_in(cx, |wb, win, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(cm) => {
                        if is_issue {
                            wb.github_work.issue_comments.push(cm);
                            wb.github_work
                                .issue_comment_editor
                                .update(cx, |e, cx| e.set_value("", win, cx));
                        } else {
                            wb.github_work.pr_comments.push(cm);
                            wb.github_work
                                .pr_comment_editor
                                .update(cx, |e, cx| e.set_value("", win, cx));
                        }
                        wb.notify_toast("已发布评论到 GitHub", cx);
                    }
                    Err(err) => wb.notify_toast(format!("评论失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_github_issue_state(
        &mut self,
        number: u64,
        next_state: &'static str,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ensure_github_work_repo();
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    update_issue_state(GITHUB_API_BASE, &repo, &tok, number, next_state)
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(()) => {
                        if let Some(it) = wb
                            .github_work
                            .issues
                            .iter_mut()
                            .find(|i| i.number == number)
                        {
                            it.state = next_state.to_owned();
                        }
                        wb.notify_toast(
                            if next_state == "closed" {
                                format!("已关闭 Issue #{number}")
                            } else {
                                format!("已重新打开 Issue #{number}")
                            },
                            cx,
                        );
                    }
                    Err(err) => wb.notify_toast(format!("更新状态失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_github_pr_review(
        &mut self,
        number: u64,
        decision: PrReviewDecision,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ensure_github_work_repo();
        let chat_dir = self.config.chat_dir.clone();
        let msg = body.to_owned();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    submit_pull_review(GITHUB_API_BASE, &repo, &tok, number, decision, &msg)
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(()) => {
                        wb.notify_toast(format!("已提交 PR #{number} 审查结果"), cx);
                        wb.load_github_comments_for(number, false, cx);
                    }
                    Err(err) => wb.notify_toast(format!("提交审查失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn merge_github_pr_now(
        &mut self,
        number: u64,
        method: PrMergeMethod,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ensure_github_work_repo();
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    merge_pull_request(GITHUB_API_BASE, &repo, &tok, number, method)
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(()) => {
                        if let Some(pr) = wb
                            .github_work
                            .pulls
                            .iter_mut()
                            .find(|p| p.number == number)
                        {
                            pr.state = "closed".to_owned();
                            pr.merged = true;
                        }
                        wb.notify_toast(format!("已合并 PR #{number} ({})", method.label()), cx);
                    }
                    Err(err) => wb.notify_toast(format!("合并失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GitHubIssueItem, GitHubLabel, GitHubPullItem, IssueFilterTab, PrFilterTab,
        PrMergeMethod, PrReviewDecision, build_copilot_delegate_issue_prompt,
        build_copilot_review_pr_prompt, create_repo_issue, fetch_repo_issues, fetch_repo_pulls,
        filter_issues, filter_pulls, merge_pull_request, submit_pull_review,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn issue_and_pr_filters_and_copilot_prompts_work_cleanly() {
        let issues = vec![
            GitHubIssueItem {
                number: 42,
                title: "Fix Chinese IME preedit in terminal".into(),
                body: "Typing Chinese drops characters".into(),
                state: "open".into(),
                author: "leon".into(),
                assignees: vec!["leon".into()],
                labels: vec![GitHubLabel {
                    name: "bug".into(),
                    color: "d73a4a".into(),
                }],
                comments_count: 2,
                html_url: "https://github.com/acme/kwork/issues/42".into(),
                updated_at: "2026-12-01".into(),
            },
            GitHubIssueItem {
                number: 18,
                title: "Closed doc cleanup".into(),
                body: String::new(),
                state: "closed".into(),
                author: "alice".into(),
                assignees: Vec::new(),
                labels: Vec::new(),
                comments_count: 0,
                html_url: "https://github.com/acme/kwork/issues/18".into(),
                updated_at: "2026-11-28".into(),
            },
        ];

        assert_eq!(filter_issues(&issues, IssueFilterTab::Open, Some("leon"), "").len(), 1);
        assert_eq!(
            filter_issues(&issues, IssueFilterTab::AssignedToMe, Some("leon"), "ime").len(),
            1
        );
        assert_eq!(filter_issues(&issues, IssueFilterTab::Closed, Some("leon"), "").len(), 1);

        let delegate = build_copilot_delegate_issue_prompt("acme/kwork", &issues[0]);
        assert!(delegate.contains("Issue #42"));
        assert!(delegate.contains("Draft Pull Request"));

        let prs = vec![
            GitHubPullItem {
                number: 101,
                title: "feat: Grok Build Annotate overlay".into(),
                body: "Adds teardrop pins".into(),
                state: "open".into(),
                merged: false,
                draft: true,
                author: "leon".into(),
                head_ref: "feat/annotate".into(),
                head_sha: "abc123".into(),
                base_ref: "main".into(),
                labels: Vec::new(),
                comments_count: 1,
                additions: Some(320),
                deletions: Some(45),
                changed_files: Some(3),
                ci_status: "success".into(),
                html_url: "https://github.com/acme/kwork/pull/101".into(),
                updated_at: "2026-12-01".into(),
            },
            GitHubPullItem {
                number: 99,
                title: "Merged theme polish".into(),
                body: String::new(),
                state: "closed".into(),
                merged: true,
                draft: false,
                author: "leon".into(),
                head_ref: "fix/theme".into(),
                head_sha: "def456".into(),
                base_ref: "main".into(),
                labels: Vec::new(),
                comments_count: 0,
                additions: Some(12),
                deletions: Some(4),
                changed_files: Some(1),
                ci_status: "success".into(),
                html_url: "https://github.com/acme/kwork/pull/99".into(),
                updated_at: "2026-11-30".into(),
            },
        ];

        assert_eq!(filter_pulls(&prs, PrFilterTab::Draft, "annotate").len(), 1);
        assert_eq!(filter_pulls(&prs, PrFilterTab::Merged, "").len(), 1);
        let rev = build_copilot_review_pr_prompt("acme/kwork", &prs[0]);
        assert!(rev.contains("PR #101") || rev.contains("Pull Request #101"));
    }

    #[test]
    fn mock_http_e2e_covers_issues_pulls_create_review_and_merge() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");

        let server = thread::spawn(move || {
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("GET /repos/acme/demo/issues?") {
                    (
                        "200 OK",
                        r#"[{"number":7,"title":"Bug A","body":"Details","state":"open","user":{"login":"leon"},"assignees":[],"labels":[{"name":"bug","color":"d73a4a"}],"comments":1,"html_url":"https://github.com/acme/demo/issues/7","updated_at":"2026-12-01T00:00:00Z"},{"number":8,"title":"PR disguised","state":"open","pull_request":{}}]"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/pulls?") {
                    (
                        "200 OK",
                        r#"[{"number":12,"title":"PR Fix","body":"Fixes #7","state":"open","draft":false,"merged_at":null,"user":{"login":"leon"},"head":{"ref":"fix/a","sha":"111"},"base":{"ref":"main"},"labels":[],"comments":0,"html_url":"https://github.com/acme/demo/pull/12","updated_at":"2026-12-01T00:00:00Z"}]"#,
                    )
                } else if first_line.starts_with("POST /repos/acme/demo/issues ") {
                    (
                        "201 Created",
                        r#"{"number":15,"title":"New Bug","body":"Repro","state":"open","user":{"login":"leon"},"labels":[],"html_url":"https://github.com/acme/demo/issues/15"}"#,
                    )
                } else if first_line.starts_with("POST /repos/acme/demo/pulls/12/reviews") {
                    ("200 OK", r#"{"id":1,"state":"APPROVED"}"#)
                } else if first_line.starts_with("PUT /repos/acme/demo/pulls/12/merge") {
                    ("200 OK", r#"{"merged":true}"#)
                } else {
                    ("404 Not Found", r#"{"message":"not found"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let issues = fetch_repo_issues(&base, "acme/demo", Some("tok")).unwrap();
        assert_eq!(issues.len(), 1); // PR #8 filtered out!
        assert_eq!(issues[0].number, 7);

        let pulls = fetch_repo_pulls(&base, "acme/demo", Some("tok")).unwrap();
        assert_eq!(pulls.len(), 1);
        assert_eq!(pulls[0].number, 12);

        let created = create_repo_issue(&base, "acme/demo", "tok", "New Bug", "Repro").unwrap();
        assert_eq!(created.number, 15);

        submit_pull_review(&base, "acme/demo", "tok", 12, PrReviewDecision::Approve, "LGTM")
            .unwrap();
        merge_pull_request(&base, "acme/demo", "tok", 12, PrMergeMethod::Squash).unwrap();

        server.join().unwrap();
    }
}
