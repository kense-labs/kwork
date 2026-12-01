//! GitHub REST, Search, and GraphQL API layer, multi-repo discovery,
//! GitHub query-qualifier filtering/sorting, local git PR checkout, and
//! GitHub Copilot agent prompt builders.

use std::{path::Path, process::Command};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{github_auth::load_persisted_account, ui_primitives::UiLocale};

// ── Scope, Filter, View, and Sort Enums ──────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GitHubRepoScope {
    #[default]
    AllRepos,
    SingleRepo(String),
}

impl GitHubRepoScope {
    pub fn single_slug(&self) -> Option<&str> {
        match self {
            Self::SingleRepo(s) if !s.trim().is_empty() => Some(s.trim()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubRepoOption {
    pub slug: String,
    pub is_private: bool,
    pub is_local: bool,
    pub open_issues_count: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkViewLayout {
    #[default]
    List,
    Table,
    Board,
}

impl WorkViewLayout {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::List => loc.pick("列表", "List"),
            Self::Table => loc.pick("表格", "Table"),
            Self::Board => loc.pick("看板", "Board"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkSortOrder {
    #[default]
    UpdatedDesc,
    NewestDesc,
    MostCommented,
}

impl WorkSortOrder {
    pub fn next(self) -> Self {
        match self {
            Self::UpdatedDesc => Self::NewestDesc,
            Self::NewestDesc => Self::MostCommented,
            Self::MostCommented => Self::UpdatedDesc,
        }
    }

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::UpdatedDesc => loc.pick("最近更新", "Updated"),
            Self::NewestDesc => loc.pick("最新创建", "Newest"),
            Self::MostCommented => loc.pick("讨论最多", "Most commented"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IssueFilterTab {
    #[default]
    Open,
    AssignedToMe,
    CreatedByMe,
    Mentioned,
    Closed,
}

impl IssueFilterTab {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Open => loc.pick("开启中", "Open"),
            Self::AssignedToMe => loc.pick("分配给我", "Assigned"),
            Self::CreatedByMe => loc.pick("我创建的", "Created"),
            Self::Mentioned => loc.pick("提及我", "Mentioned"),
            Self::Closed => loc.pick("已关闭", "Closed"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrFilterTab {
    #[default]
    Open,
    NeedsReview,
    CreatedByMe,
    Draft,
    Merged,
    Closed,
}

impl PrFilterTab {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Open => loc.pick("开启中", "Open"),
            Self::NeedsReview => loc.pick("待审查", "Review requested"),
            Self::CreatedByMe => loc.pick("我创建的", "Created"),
            Self::Draft => loc.pick("草稿", "Draft"),
            Self::Merged => loc.pick("已合并", "Merged"),
            Self::Closed => loc.pick("已关闭", "Closed"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrDetailTab {
    #[default]
    Overview,
    Files,
    Checks,
    Commits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckFilter {
    #[default]
    All,
    Failed,
    Running,
    Passed,
}

impl CheckFilter {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::All => loc.pick("全部", "All"),
            Self::Failed => loc.pick("失败", "Failed"),
            Self::Running => loc.pick("运行中", "Running"),
            Self::Passed => loc.pick("通过", "Passed"),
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

// ── Domain Data Models ───────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubLabel {
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubIssueItem {
    pub repo_slug: String,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub state_reason: Option<String>,
    pub author: String,
    pub assignees: Vec<String>,
    pub labels: Vec<GitHubLabel>,
    pub milestone: Option<String>,
    pub comments_count: u64,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
}

impl GitHubIssueItem {
    pub fn key(&self) -> (String, u64) {
        (self.repo_slug.clone(), self.number)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubPullItem {
    pub repo_slug: String,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub merged: bool,
    pub draft: bool,
    pub author: String,
    pub assignees: Vec<String>,
    pub requested_reviewers: Vec<String>,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub labels: Vec<GitHubLabel>,
    pub comments_count: u64,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub changed_files: Option<u64>,
    pub mergeable_state: Option<String>,
    pub ci_status: String,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
}

impl GitHubPullItem {
    pub fn key(&self) -> (String, u64) {
        (self.repo_slug.clone(), self.number)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubCommentItem {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub is_review_comment: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubPrFile {
    pub filename: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    pub changes: u64,
    pub patch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubCheckRun {
    pub id: u64,
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub app_name: String,
    pub details_url: String,
    pub title: String,
    pub summary: String,
    pub started_at: String,
    pub completed_at: String,
}

impl GitHubCheckRun {
    pub fn normalized_bucket(&self) -> &'static str {
        if self.status != "completed" {
            return "pending";
        }
        match self.conclusion.as_str() {
            "success" => "success",
            "failure" | "timed_out" | "action_required" | "startup_failure" => "failure",
            "skipped" | "neutral" | "cancelled" => "skipped",
            "" => "pending",
            _ => "failure",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubPrReview {
    pub id: u64,
    pub author: String,
    pub state: String,
    pub body: String,
    pub submitted_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubPrCommit {
    pub sha: String,
    pub short_sha: String,
    pub message_headline: String,
    pub author: String,
    pub committed_at: String,
    pub html_url: String,
}

#[derive(Clone, Debug, Default)]
pub struct PrDetailBundle {
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub changed_files: Option<u64>,
    pub head_ref: Option<String>,
    pub head_sha: Option<String>,
    pub base_ref: Option<String>,
    pub draft: Option<bool>,
    pub mergeable_state: Option<String>,
    pub requested_reviewers: Vec<String>,
    pub assignees: Vec<String>,
    pub ci_status: String,
    pub comments: Vec<GitHubCommentItem>,
    pub files: Vec<GitHubPrFile>,
    pub checks: Vec<GitHubCheckRun>,
    pub reviews: Vec<GitHubPrReview>,
    pub commits: Vec<GitHubPrCommit>,
}

// ── Token & HTTP Transport ───────────────────────────────────────────────────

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
        cmd.args([
            "-H",
            "Content-Type: application/json",
            "-d",
            &payload.to_string(),
        ]);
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

fn url_encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn repo_slug_from_item(item: &Value, fallback_repo: &str) -> String {
    if let Some(repo_url) = item.get("repository_url").and_then(Value::as_str)
        && let Some(slug) = repo_url.split("/repos/").nth(1)
        && !slug.trim().is_empty()
    {
        return slug.trim_end_matches('/').to_owned();
    }
    if let Some(html_url) = item.get("html_url").and_then(Value::as_str)
        && let Some(after) = html_url.split("github.com/").nth(1)
    {
        let parts: Vec<&str> = after.split('/').collect();
        if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
            return format!("{}/{}", parts[0], parts[1]);
        }
    }
    fallback_repo.to_owned()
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

fn parse_login_array(val: &Value, key: &str) -> Vec<String> {
    val.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|u| u.get("login").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

// ── User, Repo Discovery, and Multi-Repo Search ──────────────────────────────

pub fn fetch_authenticated_login(api_base: &str, token: &str) -> Result<String> {
    let url = format!("{api_base}/user");
    let val = github_http_json("GET", &url, Some(token), None)?;
    val.get("login")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("missing login in /user response"))
}

pub fn fetch_user_repositories(api_base: &str, token: &str) -> Result<Vec<GitHubRepoOption>> {
    let url = format!(
        "{api_base}/user/repos?sort=updated&per_page=30&affiliation=owner,collaborator,organization_member"
    );
    let val = github_http_json("GET", &url, Some(token), None)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected repositories array"))?;
    Ok(arr
        .iter()
        .filter_map(|r| {
            let slug = r.get("full_name")?.as_str()?.to_owned();
            Some(GitHubRepoOption {
                slug,
                is_private: r.get("private").and_then(Value::as_bool).unwrap_or(false),
                is_local: false,
                open_issues_count: r
                    .get("open_issues_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect())
}

fn parse_issue_value(item: &Value, fallback_repo: &str) -> Option<GitHubIssueItem> {
    let number = item.get("number")?.as_u64()?;
    let repo_slug = repo_slug_from_item(item, fallback_repo);
    Some(GitHubIssueItem {
        repo_slug,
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
        state_reason: item
            .get("state_reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
        author: item
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned(),
        assignees: parse_login_array(item, "assignees"),
        labels: parse_labels(item),
        milestone: item
            .pointer("/milestone/title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        comments_count: item.get("comments").and_then(Value::as_u64).unwrap_or(0),
        html_url: item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        created_at: item
            .get("created_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        updated_at: item
            .get("updated_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    })
}

pub fn fetch_repo_issues(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<Vec<GitHubIssueItem>> {
    let url = format!(
        "{api_base}/repos/{repo}/issues?state=all&per_page=50&sort=updated&direction=desc"
    );
    let val = github_http_json("GET", &url, token, None)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected issues array"))?;
    let mut out = Vec::new();
    for item in arr {
        if item.get("pull_request").is_some() {
            continue;
        }
        if let Some(parsed) = parse_issue_value(item, repo) {
            out.push(parsed);
        }
    }
    Ok(out)
}

pub fn search_my_work_issues(
    api_base: &str,
    token: &str,
    login: &str,
) -> Result<Vec<GitHubIssueItem>> {
    let q = url_encode_query_component(&format!("is:issue involves:{login}"));
    let url = format!("{api_base}/search/issues?q={q}&sort=updated&order=desc&per_page=50");
    let val = github_http_json("GET", &url, Some(token), None)?;
    let arr = val
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("expected search items array"))?;
    Ok(arr
        .iter()
        .filter_map(|item| parse_issue_value(item, ""))
        .collect())
}

pub fn fetch_repo_pulls(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<Vec<GitHubPullItem>> {
    let url = format!(
        "{api_base}/repos/{repo}/pulls?state=all&per_page=50&sort=updated&direction=desc"
    );
    let val = github_http_json("GET", &url, token, None)?;
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("expected pulls array"))?;
    let mut out = Vec::new();
    for item in arr {
        let Some(number) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let merged = item.get("merged_at").is_some_and(|m| !m.is_null());
        out.push(GitHubPullItem {
            repo_slug: repo.to_owned(),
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
            assignees: parse_login_array(item, "assignees"),
            requested_reviewers: parse_login_array(item, "requested_reviewers"),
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
            mergeable_state: item
                .get("mergeable_state")
                .and_then(Value::as_str)
                .map(str::to_owned),
            ci_status: "unknown".to_owned(),
            html_url: item
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            created_at: item
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            updated_at: item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        });
    }
    Ok(out)
}

pub fn search_my_work_pulls(
    api_base: &str,
    token: &str,
    login: &str,
) -> Result<Vec<GitHubPullItem>> {
    let q = url_encode_query_component(&format!("is:pr involves:{login}"));
    let url = format!("{api_base}/search/issues?q={q}&sort=updated&order=desc&per_page=50");
    let val = github_http_json("GET", &url, Some(token), None)?;
    let arr = val
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("expected search items array"))?;
    let mut out = Vec::new();
    for item in arr {
        let Some(number) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let merged = item
            .pointer("/pull_request/merged_at")
            .is_some_and(|m| !m.is_null());
        let repo_slug = repo_slug_from_item(item, "");
        out.push(GitHubPullItem {
            repo_slug,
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
            assignees: parse_login_array(item, "assignees"),
            requested_reviewers: Vec::new(),
            head_ref: String::new(),
            head_sha: String::new(),
            base_ref: String::new(),
            labels: parse_labels(item),
            comments_count: item.get("comments").and_then(Value::as_u64).unwrap_or(0),
            additions: None,
            deletions: None,
            changed_files: None,
            mergeable_state: None,
            ci_status: "unknown".to_owned(),
            html_url: item
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            created_at: item
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            updated_at: item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        });
    }
    Ok(out)
}

// ── Comments, PR Files, Checks, Reviews, Commits ─────────────────────────────

pub fn fetch_issue_comments(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubCommentItem>> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}/comments?per_page=40");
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
                    .to_owned(),
                path: None,
                line: None,
                is_review_comment: false,
            })
        })
        .collect())
}

pub fn fetch_pr_inline_review_comments(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubCommentItem>> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/comments?per_page=40");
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
                    .unwrap_or("reviewer")
                    .to_owned(),
                body: c.get("body").and_then(Value::as_str).unwrap_or("").to_owned(),
                created_at: c
                    .get("created_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                path: c.get("path").and_then(Value::as_str).map(str::to_owned),
                line: c
                    .get("line")
                    .and_then(Value::as_u64)
                    .or_else(|| c.get("original_line").and_then(Value::as_u64)),
                is_review_comment: true,
            })
        })
        .collect())
}

pub fn fetch_pr_files(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubPrFile>> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/files?per_page=100");
    let val = github_http_json("GET", &url, token, None)?;
    let Some(arr) = val.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|f| {
            Some(GitHubPrFile {
                filename: f.get("filename")?.as_str()?.to_owned(),
                status: f
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("modified")
                    .to_owned(),
                additions: f.get("additions").and_then(Value::as_u64).unwrap_or(0),
                deletions: f.get("deletions").and_then(Value::as_u64).unwrap_or(0),
                changes: f.get("changes").and_then(Value::as_u64).unwrap_or(0),
                patch: f
                    .get("patch")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            })
        })
        .collect())
}

pub fn fetch_pr_check_runs(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    head_sha: &str,
) -> Result<(String, Vec<GitHubCheckRun>)> {
    if head_sha.trim().is_empty() {
        return Ok(("unknown".to_owned(), Vec::new()));
    }
    let runs_url = format!("{api_base}/repos/{repo}/commits/{head_sha}/check-runs?per_page=50");
    let mut checks = Vec::new();
    if let Ok(val) = github_http_json("GET", &runs_url, token, None)
        && let Some(arr) = val.get("check_runs").and_then(Value::as_array)
    {
        for r in arr {
            let Some(name) = r.get("name").and_then(Value::as_str) else {
                continue;
            };
            checks.push(GitHubCheckRun {
                id: r.get("id").and_then(Value::as_u64).unwrap_or(0),
                name: name.to_owned(),
                status: r
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("queued")
                    .to_owned(),
                conclusion: r
                    .get("conclusion")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                app_name: r
                    .pointer("/app/name")
                    .and_then(Value::as_str)
                    .unwrap_or("GitHub Actions")
                    .to_owned(),
                details_url: r
                    .get("html_url")
                    .or_else(|| r.get("details_url"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                title: r
                    .pointer("/output/title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                summary: r
                    .pointer("/output/summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                started_at: r
                    .get("started_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                completed_at: r
                    .get("completed_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
        }
    }

    // Fallback or supplement with legacy Commit Statuses API if check-runs was empty.
    if checks.is_empty() {
        let st_url = format!("{api_base}/repos/{repo}/commits/{head_sha}/status");
        if let Ok(v) = github_http_json("GET", &st_url, token, None) {
            if let Some(statuses) = v.get("statuses").and_then(Value::as_array) {
                for st in statuses {
                    let state = st
                        .get("state")
                        .and_then(Value::as_str)
                        .unwrap_or("pending");
                    let (status, conclusion) = match state {
                        "success" => ("completed", "success"),
                        "failure" | "error" => ("completed", "failure"),
                        _ => ("in_progress", ""),
                    };
                    checks.push(GitHubCheckRun {
                        id: st.get("id").and_then(Value::as_u64).unwrap_or(0),
                        name: st
                            .get("context")
                            .and_then(Value::as_str)
                            .unwrap_or("status")
                            .to_owned(),
                        status: status.to_owned(),
                        conclusion: conclusion.to_owned(),
                        app_name: "Commit Status".to_owned(),
                        details_url: st
                            .get("target_url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        title: String::new(),
                        summary: st
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        started_at: st
                            .get("created_at")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        completed_at: st
                            .get("updated_at")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    });
                }
            }
            if checks.is_empty() {
                let total = v.get("total_count").and_then(Value::as_u64).unwrap_or(0);
                let rolled = if total == 0 {
                    "unknown".to_owned()
                } else {
                    v.get("state")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned()
                };
                return Ok((rolled, checks));
            }
        }
    }

    let rolled = if checks.is_empty() {
        "unknown".to_owned()
    } else if checks.iter().any(|c| c.normalized_bucket() == "failure") {
        "failure".to_owned()
    } else if checks.iter().any(|c| c.normalized_bucket() == "pending") {
        "pending".to_owned()
    } else {
        "success".to_owned()
    };

    Ok((rolled, checks))
}

pub fn fetch_pr_reviews(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubPrReview>> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/reviews?per_page=50");
    let val = github_http_json("GET", &url, token, None)?;
    let Some(arr) = val.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|r| {
            let state = r.get("state")?.as_str()?.to_owned();
            if state == "PENDING" {
                return None;
            }
            Some(GitHubPrReview {
                id: r.get("id").and_then(Value::as_u64).unwrap_or(0),
                author: r
                    .pointer("/user/login")
                    .and_then(Value::as_str)
                    .unwrap_or("reviewer")
                    .to_owned(),
                state,
                body: r.get("body").and_then(Value::as_str).unwrap_or("").to_owned(),
                submitted_at: r
                    .get("submitted_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            })
        })
        .collect())
}

pub fn fetch_pr_commits(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
) -> Result<Vec<GitHubPrCommit>> {
    let url = format!("{api_base}/repos/{repo}/pulls/{number}/commits?per_page=50");
    let val = github_http_json("GET", &url, token, None)?;
    let Some(arr) = val.as_array() else {
        return Ok(Vec::new());
    };
    Ok(arr
        .iter()
        .filter_map(|c| {
            let sha = c.get("sha")?.as_str()?.to_owned();
            let short_sha: String = sha.chars().take(7).collect();
            let msg = c
                .pointer("/commit/message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("")
                .to_owned();
            let author = c
                .pointer("/author/login")
                .or_else(|| c.pointer("/commit/author/name"))
                .and_then(Value::as_str)
                .unwrap_or("author")
                .to_owned();
            Some(GitHubPrCommit {
                sha,
                short_sha,
                message_headline: msg,
                author,
                committed_at: c
                    .pointer("/commit/author/date")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                html_url: c
                    .get("html_url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            })
        })
        .collect())
}

/// Concurrently hydrates PR metadata, comments (issue + inline review), changed
/// files with unified patches, check runs, reviews, and commits in a single
/// parallel burst so PR switching feels instant.
pub fn fetch_pr_detail_bundle(
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    number: u64,
    known_head_sha: &str,
) -> PrDetailBundle {
    let pr_url = format!("{api_base}/repos/{repo}/pulls/{number}");
    let pr_json = github_http_json("GET", &pr_url, token, None).ok();
    let effective_sha = pr_json
        .as_ref()
        .and_then(|v| v.pointer("/head/sha").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .unwrap_or(known_head_sha)
        .to_owned();

    let (issue_comments, review_comments, files, checks_res, reviews, commits) =
        std::thread::scope(|scope| {
            let h_ic = scope.spawn(|| {
                fetch_issue_comments(api_base, repo, token, number).unwrap_or_default()
            });
            let h_rc = scope.spawn(|| {
                fetch_pr_inline_review_comments(api_base, repo, token, number).unwrap_or_default()
            });
            let h_files = scope.spawn(|| {
                fetch_pr_files(api_base, repo, token, number).unwrap_or_default()
            });
            let sha_ref = effective_sha.as_str();
            let h_checks = scope.spawn(move || {
                fetch_pr_check_runs(api_base, repo, token, sha_ref)
                    .unwrap_or_else(|_| ("unknown".to_owned(), Vec::new()))
            });
            let h_reviews = scope.spawn(|| {
                fetch_pr_reviews(api_base, repo, token, number).unwrap_or_default()
            });
            let h_commits = scope.spawn(|| {
                fetch_pr_commits(api_base, repo, token, number).unwrap_or_default()
            });
            (
                h_ic.join().unwrap_or_default(),
                h_rc.join().unwrap_or_default(),
                h_files.join().unwrap_or_default(),
                h_checks
                    .join()
                    .unwrap_or_else(|_| ("unknown".to_owned(), Vec::new())),
                h_reviews.join().unwrap_or_default(),
                h_commits.join().unwrap_or_default(),
            )
        });

    let mut comments = issue_comments;
    comments.extend(review_comments);
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));

    let (ci_status, checks) = checks_res;

    PrDetailBundle {
        additions: pr_json
            .as_ref()
            .and_then(|v| v.get("additions").and_then(Value::as_u64)),
        deletions: pr_json
            .as_ref()
            .and_then(|v| v.get("deletions").and_then(Value::as_u64)),
        changed_files: pr_json
            .as_ref()
            .and_then(|v| v.get("changed_files").and_then(Value::as_u64)),
        head_ref: pr_json
            .as_ref()
            .and_then(|v| v.pointer("/head/ref").and_then(Value::as_str).map(str::to_owned)),
        head_sha: (!effective_sha.is_empty()).then_some(effective_sha),
        base_ref: pr_json
            .as_ref()
            .and_then(|v| v.pointer("/base/ref").and_then(Value::as_str).map(str::to_owned)),
        draft: pr_json
            .as_ref()
            .and_then(|v| v.get("draft").and_then(Value::as_bool)),
        mergeable_state: pr_json
            .as_ref()
            .and_then(|v| v.get("mergeable_state").and_then(Value::as_str).map(str::to_owned)),
        requested_reviewers: pr_json
            .as_ref()
            .map(|v| parse_login_array(v, "requested_reviewers"))
            .unwrap_or_default(),
        assignees: pr_json
            .as_ref()
            .map(|v| parse_login_array(v, "assignees"))
            .unwrap_or_default(),
        ci_status,
        comments,
        files,
        checks,
        reviews,
        commits,
    }
}

// ── Live GitHub Mutations ────────────────────────────────────────────────────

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
        repo_slug: repo.to_owned(),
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
        state_reason: None,
        author: item
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("you")
            .to_owned(),
        assignees: Vec::new(),
        labels: parse_labels(&item),
        milestone: None,
        comments_count: 0,
        html_url: item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        created_at: "now".to_owned(),
        updated_at: "now".to_owned(),
    })
}

pub fn create_repo_pull_request(
    api_base: &str,
    repo: &str,
    token: &str,
    title: &str,
    body: &str,
    head: &str,
    base: &str,
    draft: bool,
) -> Result<GitHubPullItem> {
    let url = format!("{api_base}/repos/{repo}/pulls");
    let payload = json!({
        "title": title,
        "body": body,
        "head": head,
        "base": base,
        "draft": draft,
    });
    let item = github_http_json("POST", &url, Some(token), Some(&payload))?;
    let number = item
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("missing pull request number"))?;
    Ok(GitHubPullItem {
        repo_slug: repo.to_owned(),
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
        merged: false,
        draft: item.get("draft").and_then(Value::as_bool).unwrap_or(draft),
        author: item
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("you")
            .to_owned(),
        assignees: Vec::new(),
        requested_reviewers: Vec::new(),
        head_ref: item
            .pointer("/head/ref")
            .and_then(Value::as_str)
            .unwrap_or(head)
            .to_owned(),
        head_sha: item
            .pointer("/head/sha")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        base_ref: item
            .pointer("/base/ref")
            .and_then(Value::as_str)
            .unwrap_or(base)
            .to_owned(),
        labels: parse_labels(&item),
        comments_count: 0,
        additions: item.get("additions").and_then(Value::as_u64),
        deletions: item.get("deletions").and_then(Value::as_u64),
        changed_files: item.get("changed_files").and_then(Value::as_u64),
        mergeable_state: item
            .get("mergeable_state")
            .and_then(Value::as_str)
            .map(str::to_owned),
        ci_status: "unknown".to_owned(),
        html_url: item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        created_at: "now".to_owned(),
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
        path: None,
        line: None,
        is_review_comment: false,
    })
}

pub fn update_issue_state_with_reason(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    state: &str,
    state_reason: Option<&str>,
) -> Result<()> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}");
    let payload = match state_reason {
        Some(reason) => json!({ "state": state, "state_reason": reason }),
        None => json!({ "state": state }),
    };
    let _ = github_http_json("PATCH", &url, Some(token), Some(&payload))?;
    Ok(())
}

pub fn assign_issue_to_user(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
    login: &str,
) -> Result<()> {
    let url = format!("{api_base}/repos/{repo}/issues/{number}/assignees");
    let payload = json!({ "assignees": [login] });
    let _ = github_http_json("POST", &url, Some(token), Some(&payload))?;
    Ok(())
}

pub fn mark_pr_ready_for_review(
    api_base: &str,
    repo: &str,
    token: &str,
    number: u64,
) -> Result<()> {
    // First try GitHub GraphQL `markPullRequestReadyForReview` via node_id.
    let pr_url = format!("{api_base}/repos/{repo}/pulls/{number}");
    let pr_val = github_http_json("GET", &pr_url, Some(token), None)?;
    let Some(node_id) = pr_val.get("node_id").and_then(Value::as_str) else {
        bail!("pull request response missing GraphQL node_id");
    };
    let gql_url = format!("{}/graphql", api_base.trim_end_matches('/'));
    let payload = json!({
        "query": "mutation($id: ID!) { markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { isDraft } } }",
        "variables": { "id": node_id },
    });
    let resp = github_http_json("POST", &gql_url, Some(token), Some(&payload))?;
    if let Some(errs) = resp.get("errors").and_then(Value::as_array)
        && !errs.is_empty()
    {
        let msg = errs[0]
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("GraphQL error");
        bail!("{msg}");
    }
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

// ── Local Git Helpers (Branch Detection & PR Checkout) ───────────────────────

pub fn detect_local_git_branch(workspace: &Path) -> Option<String> {
    let out = Command::new("git")
        .current_dir(workspace)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty() && name != "HEAD").then_some(name)
}

pub fn checkout_pr_branch_locally(workspace: &Path, repo: &str, number: u64) -> Result<String> {
    if let Ok(out) = Command::new("gh")
        .current_dir(workspace)
        .args(["pr", "checkout", &number.to_string(), "--repo", repo])
        .output()
        && out.status.success()
    {
        return Ok(format!("pr-{number}"));
    }
    let local_branch = format!("pr-{number}");
    let fetch = Command::new("git")
        .current_dir(workspace)
        .args([
            "fetch",
            "origin",
            &format!("pull/{number}/head:{local_branch}"),
        ])
        .output()
        .context("failed to run git fetch")?;
    if !fetch.status.success() {
        let stderr = String::from_utf8_lossy(&fetch.stderr).trim().to_owned();
        bail!("git fetch PR #{number} failed: {stderr}");
    }
    let co = Command::new("git")
        .current_dir(workspace)
        .args(["checkout", &local_branch])
        .output()
        .context("failed to run git checkout")?;
    if !co.status.success() {
        let stderr = String::from_utf8_lossy(&co.stderr).trim().to_owned();
        bail!("git checkout {local_branch} failed: {stderr}");
    }
    Ok(local_branch)
}

// ── GitHub Search Qualifier Parser + Sorter ──────────────────────────────────

#[derive(Default)]
struct ParsedQuery {
    is_open: bool,
    is_closed: bool,
    is_merged: bool,
    is_draft: bool,
    author: Option<String>,
    assignee: Option<String>,
    label: Option<String>,
    repo: Option<String>,
    terms: Vec<String>,
}

fn parse_search_query(raw: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    for tok in raw.split_whitespace() {
        let lower = tok.to_ascii_lowercase();
        if lower == "is:open" {
            parsed.is_open = true;
        } else if lower == "is:closed" {
            parsed.is_closed = true;
        } else if lower == "is:merged" {
            parsed.is_merged = true;
        } else if lower == "is:draft" {
            parsed.is_draft = true;
        } else if let Some(v) = lower.strip_prefix("author:") {
            if !v.is_empty() {
                parsed.author = Some(v.trim_start_matches('@').to_owned());
            }
        } else if let Some(v) = lower.strip_prefix("assignee:") {
            if !v.is_empty() {
                parsed.assignee = Some(v.trim_start_matches('@').to_owned());
            }
        } else if let Some(v) = lower.strip_prefix("label:") {
            if !v.is_empty() {
                parsed.label = Some(v.trim_matches('"').to_owned());
            }
        } else if let Some(v) = lower.strip_prefix("repo:") {
            if !v.is_empty() {
                parsed.repo = Some(v.to_owned());
            }
        } else {
            parsed.terms.push(lower);
        }
    }
    parsed
}

pub fn filter_and_sort_issues<'a>(
    all: &'a [GitHubIssueItem],
    tab: IssueFilterTab,
    sort: WorkSortOrder,
    my_login: Option<&str>,
    query: &str,
) -> Vec<&'a GitHubIssueItem> {
    let pq = parse_search_query(query);
    let mut items: Vec<&'a GitHubIssueItem> = all
        .iter()
        .filter(|it| {
            let explicit_state = pq.is_open || pq.is_closed;
            let tab_ok = if explicit_state {
                (pq.is_open && it.state == "open") || (pq.is_closed && it.state != "open")
            } else {
                match tab {
                    IssueFilterTab::Open => it.state == "open",
                    IssueFilterTab::Closed => it.state != "open",
                    IssueFilterTab::AssignedToMe => {
                        it.state == "open"
                            && my_login.is_some_and(|me| {
                                it.assignees.iter().any(|a| a.eq_ignore_ascii_case(me))
                            })
                    }
                    IssueFilterTab::CreatedByMe => {
                        my_login.is_some_and(|me| it.author.eq_ignore_ascii_case(me))
                    }
                    IssueFilterTab::Mentioned => my_login.is_some_and(|me| {
                        let pat = format!("@{}", me.to_ascii_lowercase());
                        it.body.to_ascii_lowercase().contains(&pat)
                            || it.title.to_ascii_lowercase().contains(&pat)
                            || it.assignees.iter().any(|a| a.eq_ignore_ascii_case(me))
                    }),
                }
            };
            if !tab_ok {
                return false;
            }
            if let Some(ref auth) = pq.author
                && !it.author.to_ascii_lowercase().contains(auth)
            {
                return false;
            }
            if let Some(ref assg) = pq.assignee
                && !it
                    .assignees
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(assg))
            {
                return false;
            }
            if let Some(ref lbl) = pq.label
                && !it
                    .labels
                    .iter()
                    .any(|l| l.name.to_ascii_lowercase().contains(lbl))
            {
                return false;
            }
            if let Some(ref rp) = pq.repo
                && !it.repo_slug.to_ascii_lowercase().contains(rp)
            {
                return false;
            }
            let num = format!("#{}", it.number);
            let title_l = it.title.to_ascii_lowercase();
            let author_l = it.author.to_ascii_lowercase();
            let repo_l = it.repo_slug.to_ascii_lowercase();
            pq.terms.iter().all(|t| {
                num.contains(t)
                    || title_l.contains(t)
                    || author_l.contains(t)
                    || repo_l.contains(t)
                    || it
                        .labels
                        .iter()
                        .any(|l| l.name.to_ascii_lowercase().contains(t))
            })
        })
        .collect();

    match sort {
        WorkSortOrder::UpdatedDesc => items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
        WorkSortOrder::NewestDesc => items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.number.cmp(&a.number))
        }),
        WorkSortOrder::MostCommented => items.sort_by(|a, b| {
            b.comments_count
                .cmp(&a.comments_count)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        }),
    }
    items
}

pub fn filter_issues<'a>(
    all: &'a [GitHubIssueItem],
    tab: IssueFilterTab,
    my_login: Option<&str>,
    query: &str,
) -> Vec<&'a GitHubIssueItem> {
    filter_and_sort_issues(all, tab, WorkSortOrder::UpdatedDesc, my_login, query)
}

pub fn filter_and_sort_pulls<'a>(
    all: &'a [GitHubPullItem],
    tab: PrFilterTab,
    sort: WorkSortOrder,
    my_login: Option<&str>,
    query: &str,
) -> Vec<&'a GitHubPullItem> {
    let pq = parse_search_query(query);
    let mut items: Vec<&'a GitHubPullItem> = all
        .iter()
        .filter(|pr| {
            let explicit_state = pq.is_open || pq.is_closed || pq.is_merged || pq.is_draft;
            let tab_ok = if explicit_state {
                (pq.is_open && pr.state == "open")
                    || (pq.is_closed && pr.state != "open" && !pr.merged)
                    || (pq.is_merged && pr.merged)
                    || (pq.is_draft && pr.state == "open" && pr.draft)
            } else {
                match tab {
                    PrFilterTab::Open => pr.state == "open",
                    PrFilterTab::NeedsReview => {
                        pr.state == "open"
                            && !pr.draft
                            && match my_login {
                                Some(me) if !pr.requested_reviewers.is_empty() => pr
                                    .requested_reviewers
                                    .iter()
                                    .any(|r| r.eq_ignore_ascii_case(me))
                                    || !pr.author.eq_ignore_ascii_case(me),
                                _ => true,
                            }
                    }
                    PrFilterTab::CreatedByMe => {
                        my_login.is_some_and(|me| pr.author.eq_ignore_ascii_case(me))
                    }
                    PrFilterTab::Draft => pr.state == "open" && pr.draft,
                    PrFilterTab::Merged => pr.merged,
                    PrFilterTab::Closed => pr.state != "open" && !pr.merged,
                }
            };
            if !tab_ok {
                return false;
            }
            if let Some(ref auth) = pq.author
                && !pr.author.to_ascii_lowercase().contains(auth)
            {
                return false;
            }
            if let Some(ref assg) = pq.assignee
                && !pr
                    .assignees
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(assg))
            {
                return false;
            }
            if let Some(ref lbl) = pq.label
                && !pr
                    .labels
                    .iter()
                    .any(|l| l.name.to_ascii_lowercase().contains(lbl))
            {
                return false;
            }
            if let Some(ref rp) = pq.repo
                && !pr.repo_slug.to_ascii_lowercase().contains(rp)
            {
                return false;
            }
            let num = format!("#{}", pr.number);
            let title_l = pr.title.to_ascii_lowercase();
            let author_l = pr.author.to_ascii_lowercase();
            let repo_l = pr.repo_slug.to_ascii_lowercase();
            let head_l = pr.head_ref.to_ascii_lowercase();
            let base_l = pr.base_ref.to_ascii_lowercase();
            pq.terms.iter().all(|t| {
                num.contains(t)
                    || title_l.contains(t)
                    || author_l.contains(t)
                    || repo_l.contains(t)
                    || head_l.contains(t)
                    || base_l.contains(t)
                    || pr
                        .labels
                        .iter()
                        .any(|l| l.name.to_ascii_lowercase().contains(t))
            })
        })
        .collect();

    match sort {
        WorkSortOrder::UpdatedDesc => items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
        WorkSortOrder::NewestDesc => items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.number.cmp(&a.number))
        }),
        WorkSortOrder::MostCommented => items.sort_by(|a, b| {
            b.comments_count
                .cmp(&a.comments_count)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        }),
    }
    items
}

pub fn filter_pulls<'a>(
    all: &'a [GitHubPullItem],
    tab: PrFilterTab,
    query: &str,
) -> Vec<&'a GitHubPullItem> {
    filter_and_sort_pulls(all, tab, WorkSortOrder::UpdatedDesc, None, query)
}

// ── GitHub Copilot Agent Prompt Builders ─────────────────────────────────────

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

pub fn build_copilot_triage_issue_prompt(repo: &str, issue: &GitHubIssueItem) -> String {
    format!(
        "请帮我分诊仓库 `{repo}` 的 Issue #{}（{}）：\n- 链接：{}\n- 分析可能根因、受影响文件、优先级与最小改动方案。\n\n{}",
        issue.number,
        issue.title,
        issue.html_url,
        if issue.body.trim().is_empty() {
            "(无正文描述)"
        } else {
            issue.body.trim()
        }
    )
}

pub fn build_copilot_review_pr_prompt(
    repo: &str,
    pr: &GitHubPullItem,
    files: &[GitHubPrFile],
) -> String {
    let files_summary = if files.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = files
            .iter()
            .take(15)
            .map(|f| format!("- `{}` (+{} -{}, {})", f.filename, f.additions, f.deletions, f.status))
            .collect();
        format!("\n\n**变更文件（共 {} 个）**：\n{}", files.len(), list.join("\n"))
    };
    format!(
        "请对仓库 `{repo}` 的 Pull Request #{} (`{} -> {}`) 进行 GitHub Copilot 多轮代码审查：\n\n**标题**：{}\n**链接**：{}\n\n**PR 说明**：\n{}{files_summary}\n\n**审查维度**：\n1. 正确性、边界条件与并发/空值风险；\n2. 安全隐患（凭据泄漏、路径穿越、注入）；\n3. 性能回归与架构一致性；\n4. 缺失的单元测试覆盖；\n5. 按 Blocker / Suggestion / Nitpick 给出可直接落地的修复建议。",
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

pub fn build_copilot_fix_ci_prompt(
    repo: &str,
    pr: &GitHubPullItem,
    checks: &[GitHubCheckRun],
) -> String {
    let failed: Vec<String> = checks
        .iter()
        .filter(|c| c.normalized_bucket() == "failure")
        .map(|c| {
            if c.summary.trim().is_empty() {
                format!("- **{}** ({}) — {}", c.name, c.app_name, c.details_url)
            } else {
                format!(
                    "- **{}** ({}): {} ({})",
                    c.name,
                    c.app_name,
                    c.summary.lines().next().unwrap_or(""),
                    c.details_url
                )
            }
        })
        .collect();
    let failed_block = if failed.is_empty() {
        "（暂未拉取到具体失败项，请使用 `gh pr checks` 检查）".to_owned()
    } else {
        failed.join("\n")
    };
    format!(
        "请修复仓库 `{repo}` PR #{} (`{}` → `{}`) 的失败 CI 检查：\n\n**失败检查项**：\n{failed_block}\n\n请定位失败根因、给出最小可验证修复并本地复测通过。",
        pr.number, pr.head_ref, pr.base_ref
    )
}

pub fn build_copilot_fix_reviews_prompt(
    repo: &str,
    pr: &GitHubPullItem,
    comments: &[GitHubCommentItem],
) -> String {
    let items: Vec<String> = comments
        .iter()
        .filter(|c| c.is_review_comment || !c.body.trim().is_empty())
        .take(10)
        .map(|c| {
            let loc = match (&c.path, c.line) {
                (Some(p), Some(l)) => format!(" (`{p}:{l}`)"),
                (Some(p), None) => format!(" (`{p}`)"),
                _ => String::new(),
            };
            format!("- @{} {loc}: {}", c.author, c.body.lines().next().unwrap_or(""))
        })
        .collect();
    format!(
        "请逐条处理仓库 `{repo}` PR #{} (`{}`) 的未解决评审意见并给出修复代码：\n\n{}\n\n完成后请总结每条意见的处理结果。",
        pr.number,
        pr.head_ref,
        if items.is_empty() {
            "（请拉取最新评审讨论并逐条处理）".to_owned()
        } else {
            items.join("\n")
        }
    )
}

pub fn build_copilot_review_file_prompt(
    repo: &str,
    pr: &GitHubPullItem,
    file: &GitHubPrFile,
) -> String {
    let snippet: String = file.patch.lines().take(120).collect::<Vec<_>>().join("\n");
    format!(
        "请重点审查仓库 `{repo}` PR #{} 中文件 `{}` 的改动（+{} -{}, {}）：\n\n```diff\n{snippet}\n```\n\n请指出潜在 bug、边界条件、性能或安全问题，并给出具体改进代码。",
        pr.number, file.filename, file.additions, file.deletions, file.status
    )
}
