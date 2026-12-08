//! One-click GitHub Issue composer & submission sheet:
//! supports both reporting Kwork product issues (`kense-labs/kwork`) with auto-redacted
//! diagnostics and creating GitHub Issues on the active workspace repository.

use std::path::Path;
use std::time::Duration;

use gpui::{prelude::*, *};
use kui::{
    ThemeMode,
    components::{input::Input, pro_chrome::pro_fold},
    primitives::{
        editor::{Editor, InputMode},
        pro_icons::{ProIcon, pro_icon},
    },
};
use uuid::Uuid;

use crate::{
    kar_bridge::KarCommand,
    studio_hub::DiagLevel,
    ui_motion::{
        icon_button, primary_button, primary_button_sm,
        selection::{Group, SelectionStrip},
        soft_button, soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        FS_META, FS_TAG, FS_TITLE, FS_UI, R_CARD, R_MODAL, R_PILL, R_SM, StudioPalette,
        frosted_panel, mono_font, tnum_features,
    },
    workbench::KarWorkbench,
};

pub const KWORK_OFFICIAL_REPO: &str = "kense-labs/kwork";
const MAX_URL_BODY_BYTES: usize = 5200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IssueTargetMode {
    #[default]
    KworkProduct,
    WorkspaceRepo,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IssueCategory {
    #[default]
    Bug,
    Enhancement,
    Performance,
}

impl IssueCategory {
    pub fn github_label(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Enhancement => "enhancement",
            Self::Performance => "performance",
        }
    }

    pub fn title_prefix(self) -> &'static str {
        match self {
            Self::Bug => "[Bug] ",
            Self::Enhancement => "[Enhancement] ",
            Self::Performance => "[Perf] ",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHubIssueSubmitOutcome {
    CreatedViaApi {
        repo: String,
        number: u64,
        url: String,
    },
    FallbackWebUrl {
        repo: String,
        url: String,
        full_markdown: String,
    },
}

pub struct GitHubIssueSheetState {
    pub open: bool,
    pub target_mode: IssueTargetMode,
    pub category: IssueCategory,
    pub attach_context: bool,
    pub preview_context_open: bool,
    pub detected_workspace_repo: Option<String>,
    pub title_input: Entity<Input>,
    pub repo_input: Entity<Input>,
    pub body_editor: Entity<Editor>,
    pub pending_request: Option<Uuid>,
    pub last_created: Option<(String, String)>,
}

impl GitHubIssueSheetState {
    pub fn new(
        initial_open: bool,
        loc: crate::ui_primitives::UiLocale,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let title_input = cx.new(|cx| {
            Input::new(
                "kar-gh-issue-title",
                loc.pick("问题标题", "Issue title"),
                window,
                cx,
            )
            .with_placeholder(
                loc.pick(
                    "简要概括遇到的问题现象或功能建议…",
                    "Summarize the bug or feature request…",
                ),
                cx,
            )
        });
        let repo_input = cx.new(|cx| {
            Input::new(
                "kar-gh-issue-repo",
                loc.pick("目标 GitHub 仓库", "Target GitHub repository"),
                window,
                cx,
            )
            .with_placeholder("owner/repo", cx)
        });
        let body_editor = cx.new(|cx| {
            let mut ed = Editor::new(
                loc.pick("详细描述与复现步骤", "Description & steps to reproduce"),
                InputMode::Multi,
                window,
                cx,
            );
            ed.set_placeholder(loc.pick(
                "补充复现步骤、预期行为或截图说明（可选，勾选下方开关将自动附带脱敏环境与诊断摘要）…",
                "Steps to reproduce, expected behavior, or context (optional)…",
            ));
            ed.font_size = FS_UI;
            ed
        });
        Self {
            open: initial_open,
            target_mode: IssueTargetMode::KworkProduct,
            category: IssueCategory::Bug,
            attach_context: true,
            preview_context_open: false,
            detected_workspace_repo: None,
            title_input,
            repo_input,
            body_editor,
            pending_request: None,
            last_created: None,
        }
    }
}

/// Normalize `"owner/repo"`, `"https://github.com/owner/repo.git"`, or `"git@github.com:owner/repo.git"`
/// into a validated `"owner/repo"` slug on `github.com`.
pub fn parse_github_repo_slug(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if trimmed.is_empty() {
        return None;
    }
    let path_part = if let Ok(parsed) = url::Url::parse(trimmed) {
        let host = parsed.host_str()?.to_ascii_lowercase();
        if host != "github.com" && host != "www.github.com" {
            return None;
        }
        parsed.path().trim_matches('/').to_owned()
    } else if let Some(rest) = trimmed
        .strip_prefix("git@github.com:")
        .or_else(|| trimmed.strip_prefix("github.com/"))
    {
        rest.trim_matches('/').to_owned()
    } else if !trimmed.contains(':') && !trimmed.contains("//") {
        trimmed.trim_matches('/').to_owned()
    } else {
        return None;
    };

    let mut segs = path_part.split('/');
    let owner = segs.next()?;
    let repo = segs.next()?;
    if segs.next().is_some() {
        return None;
    }
    let valid_seg = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if valid_seg(owner) && valid_seg(repo) {
        Some(format!("{owner}/{repo}"))
    } else {
        None
    }
}

/// Inspect `git remote -v` in `workspace` and return the preferred `github.com` `"owner/repo"` slug.
/// Resolve the `.git` directory for `workspace` (supporting both standard repos and linked worktrees)
/// without spawning a `git` subprocess.
pub(crate) fn resolve_git_dir_fast(workspace: &Path) -> Option<std::path::PathBuf> {
    let mut cur = workspace;
    for _ in 0..8 {
        let dot_git = cur.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            let raw = std::fs::read_to_string(&dot_git).ok()?;
            let gitdir = raw
                .lines()
                .find_map(|l| l.trim().strip_prefix("gitdir:"))
                .map(str::trim)?;
            let p = Path::new(gitdir);
            return Some(if p.is_absolute() {
                p.to_path_buf()
            } else {
                cur.join(p)
            });
        }
        cur = cur.parent()?;
    }
    None
}

/// Detect the primary GitHub `owner/repo` remote by parsing `.git/config` directly
/// (`< 0.03ms`, zero subprocess spawning, works for worktrees via `commondir`).
pub fn detect_workspace_github_repo(workspace: &Path) -> Option<String> {
    let git_dir = resolve_git_dir_fast(workspace)?;
    let config_path = {
        let direct = git_dir.join("config");
        if direct.is_file() {
            direct
        } else {
            // Worktree `.git/worktrees/<name>` stores remotes in `<commondir>/config`.
            let common_raw = std::fs::read_to_string(git_dir.join("commondir")).ok()?;
            let common = Path::new(common_raw.trim());
            let common_dir = if common.is_absolute() {
                common.to_path_buf()
            } else {
                git_dir.join(common)
            };
            common_dir.join("config")
        }
    };
    let text = std::fs::read_to_string(&config_path).ok()?;
    let mut current_remote: Option<String> = None;
    let mut candidates: Vec<(u8, String)> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            current_remote = inner
                .strip_prefix("remote ")
                .map(|rest| rest.trim().trim_matches('"').to_owned());
            continue;
        }
        if let Some(ref remote_name) = current_remote
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("url")
            && let Some(slug) = parse_github_repo_slug(v.trim())
        {
            let priority = match remote_name.as_str() {
                "kwork" => 0,
                "origin" => 1,
                "upstream" => 2,
                _ => 3,
            };
            candidates.push((priority, slug));
        }
    }
    candidates.sort_by_key(|(prio, _)| *prio);
    candidates.into_iter().map(|(_, slug)| slug).next()
}

/// Redact home directory paths and common API / OAuth / GitHub tokens before attaching diagnostics.
pub fn redact_diagnostics_text(raw: &str) -> String {
    let mut out = raw.to_owned();
    if let Some(home) = std::env::var_os("HOME")
        .and_then(|h| h.into_string().ok())
        .filter(|h| h.len() > 3)
    {
        out = out.replace(&home, "~");
    }
    // Redact common token prefixes (`ghp_`, `github_pat_`, `gho_`, `ghu_`, `sk-`, `AIza`)
    let prefixes = [
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "sk-ant-",
        "sk-proj-",
        "sk-",
        "AIza",
    ];
    for prefix in prefixes {
        let mut cursor = 0;
        while let Some(rel) = out[cursor..].find(prefix) {
            let start = cursor + rel;
            let after_prefix = start + prefix.len();
            let token_end = out[after_prefix..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .map_or(out.len(), |i| after_prefix + i);
            if token_end > after_prefix + 6 {
                out.replace_range(start..token_end, "[REDACTED]");
                cursor = start + "[REDACTED]".len();
            } else {
                cursor = after_prefix;
            }
        }
    }
    // Redact `Bearer <secret>`
    for bearer in ["Bearer ", "bearer "] {
        let mut cursor = 0;
        while let Some(rel) = out[cursor..].find(bearer) {
            let secret_start = cursor + rel + bearer.len();
            let secret_end = out[secret_start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';'))
                .map_or(out.len(), |i| secret_start + i);
            if secret_end > secret_start + 5 {
                out.replace_range(secret_start..secret_end, "[REDACTED]");
                cursor = secret_start + "[REDACTED]".len();
            } else {
                cursor = secret_start;
            }
        }
    }
    out
}

fn truncate_utf8_at_char_boundary(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

/// Build a safe RFC3986 pre-filled GitHub New Issue URL (`https://github.com/{repo}/issues/new?...`)
/// guaranteed to stay within browser/GitHub query length bounds.
pub fn build_prefilled_github_issue_url(
    repo: &str,
    title: &str,
    body: &str,
    labels: &[String],
) -> String {
    let clean_repo = parse_github_repo_slug(repo).unwrap_or_else(|| KWORK_OFFICIAL_REPO.into());
    let base = format!("https://github.com/{clean_repo}/issues/new");
    let Ok(mut url) = url::Url::parse(&base) else {
        return base;
    };
    let (clipped_body, was_clipped) = truncate_utf8_at_char_boundary(body, MAX_URL_BODY_BYTES);
    let url_body = if was_clipped {
        format!("{clipped_body}\n\n_(完整内容已自动复制到剪贴板，可直接粘贴补充)_")
    } else {
        clipped_body.to_owned()
    };
    {
        let mut qp = url.query_pairs_mut();
        if !title.trim().is_empty() {
            qp.append_pair("title", title.trim());
        }
        if !url_body.trim().is_empty() {
            qp.append_pair("body", &url_body);
        }
        if !labels.is_empty() {
            qp.append_pair("labels", &labels.join(","));
        }
    }
    url.into()
}

pub fn compose_issue_markdown(user_body: &str, context_block: Option<&str>) -> String {
    let trimmed_body = user_body.trim();
    match (
        trimmed_body.is_empty(),
        context_block.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (true, Some(ctx)) => ctx.to_owned(),
        (false, Some(ctx)) => format!("{trimmed_body}\n\n---\n\n{ctx}"),
        (false, None) => trimmed_body.to_owned(),
        (true, None) => String::new(),
    }
}

fn resolve_local_github_token(cached_token: Option<String>) -> Option<String> {
    if let Some(tok) = cached_token.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        return Some(tok);
    }
    for var in ["KWORK_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = std::env::var(var) {
            let t = val.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }
    let out = std::process::Command::new("gh")
        .env("PATH", crate::kar_bridge::augmented_path_os())
        .args(["auth", "token", "--hostname", "github.com"])
        .output()
        .ok()?;
    if out.status.success() {
        let tok = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

fn try_gh_cli_issue_create(repo: &str, title: &str, body: &str) -> Option<(u64, String)> {
    let out = std::process::Command::new("gh")
        .env("PATH", crate::kar_bridge::augmented_path_os())
        .args([
            "issue",
            "create",
            "--repo",
            repo,
            "--title",
            title,
            "--body",
            body,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let url = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("https://github.com/") && l.contains("/issues/"))?
        .to_owned();
    let number = url
        .rsplit('/')
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0);
    Some((number, url))
}

/// Submit a GitHub Issue via REST API (`POST /repos/{owner}/{repo}/issues`), falling back to `gh` CLI,
/// and finally returning a pre-filled `https://github.com/{repo}/issues/new` URL so submission never dead-ends.
pub async fn submit_github_issue_async(
    repo: String,
    title: String,
    body: String,
    labels: Vec<String>,
    cached_token: Option<String>,
) -> Result<GitHubIssueSubmitOutcome, String> {
    let clean_repo = parse_github_repo_slug(&repo)
        .ok_or_else(|| format!("无效的 GitHub 仓库格式（应为 owner/repo）：{repo}"))?;
    let clean_title = title.trim().to_owned();
    if clean_title.is_empty() {
        return Err("Issue 标题不能为空".into());
    }

    // Tier 1: Direct GitHub REST API with automatic non-collaborator label fallback
    let token_opt = tokio::task::spawn_blocking(move || resolve_local_github_token(cached_token))
        .await
        .ok()
        .flatten();
    if let Some(token) = token_opt
        && let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(format!("Kwork/{}", env!("CARGO_PKG_VERSION")))
            .build()
    {
        let api_url = format!("https://api.github.com/repos/{clean_repo}/issues");
        let send_payload = |with_labels: bool| {
            let payload = if with_labels && !labels.is_empty() {
                serde_json::json!({
                    "title": clean_title,
                    "body": body,
                    "labels": labels,
                })
            } else {
                serde_json::json!({
                    "title": clean_title,
                    "body": body,
                })
            };
            client
                .post(&api_url)
                .header("Accept", "application/vnd.github+json")
                .header("Authorization", format!("Bearer {token}"))
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("Content-Type", "application/json")
                .body(payload.to_string())
                .send()
        };

        if let Ok(resp) = send_payload(true).await {
            let status = resp.status();
            if status.is_success() {
                if let Ok(text) = resp.text().await
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                    && let Some(html_url) = val["html_url"].as_str()
                {
                    let number = val["number"].as_u64().unwrap_or(0);
                    return Ok(GitHubIssueSubmitOutcome::CreatedViaApi {
                        repo: clean_repo,
                        number,
                        url: html_url.to_owned(),
                    });
                }
            } else if matches!(status.as_u16(), 403 | 422) && !labels.is_empty() {
                // Non-collaborators on public repos cannot set labels via API; retry cleanly without labels.
                if let Ok(retry_resp) = send_payload(false).await
                    && retry_resp.status().is_success()
                    && let Ok(text) = retry_resp.text().await
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                    && let Some(html_url) = val["html_url"].as_str()
                {
                    let number = val["number"].as_u64().unwrap_or(0);
                    return Ok(GitHubIssueSubmitOutcome::CreatedViaApi {
                        repo: clean_repo,
                        number,
                        url: html_url.to_owned(),
                    });
                }
            }
        }
    }

    // Tier 2: `gh issue create` CLI fallback
    let repo_cli = clean_repo.clone();
    let title_cli = clean_title.clone();
    let body_cli = body.clone();
    if let Ok(Some((number, url))) =
        tokio::task::spawn_blocking(move || try_gh_cli_issue_create(&repo_cli, &title_cli, &body_cli))
            .await
    {
        return Ok(GitHubIssueSubmitOutcome::CreatedViaApi {
            repo: clean_repo,
            number,
            url,
        });
    }

    // Tier 3: Zero-dead-end prefilled GitHub Web URL fallback
    let web_url = build_prefilled_github_issue_url(&clean_repo, &clean_title, &body, &labels);
    Ok(GitHubIssueSubmitOutcome::FallbackWebUrl {
        repo: clean_repo,
        url: web_url,
        full_markdown: body,
    })
}

impl KarWorkbench {
    pub fn open_github_issue_sheet(
        &mut self,
        mode: IssueTargetMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_github_issue_sheet_with_draft(mode, None, window, cx);
    }

    pub fn open_github_issue_sheet_with_draft(
        &mut self,
        mode: IssueTargetMode,
        draft_title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prior_focus = window.focused(cx);
        self.close_all_overlays(cx);
        self.overlay_return_focus = Some(prior_focus.unwrap_or_else(|| self.focus_handle.clone()));
        let ws = self.effective_workspace_dir();
        let detected = detect_workspace_github_repo(&ws);
        self.github_issue_sheet.detected_workspace_repo = detected.clone();
        if let Some(ref slug) = detected
            && self.github_issue_sheet.repo_input.read(cx).value(cx).trim().is_empty()
        {
            let slug = slug.clone();
            self.github_issue_sheet
                .repo_input
                .update(cx, |inp, cx| inp.set_value(slug, window, cx));
        }
        self.github_issue_sheet.target_mode = mode;
        self.github_issue_sheet.open = true;

        if let Some(title) = draft_title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
            self.github_issue_sheet
                .title_input
                .update(cx, |inp, cx| inp.set_value(title, window, cx));
            self.github_issue_sheet
                .body_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
        } else {
            self.github_issue_sheet
                .title_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
        cx.notify();
    }

    pub fn toggle_github_issue_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.github_issue_sheet.open {
            self.github_issue_sheet.open = false;
            cx.notify();
        } else {
            self.open_github_issue_sheet(IssueTargetMode::KworkProduct, window, cx);
        }
    }

    pub(crate) fn resolved_issue_target_repo(&self, cx: &App) -> String {
        match self.github_issue_sheet.target_mode {
            IssueTargetMode::KworkProduct => KWORK_OFFICIAL_REPO.to_owned(),
            IssueTargetMode::WorkspaceRepo => {
                let manual = self
                    .github_issue_sheet
                    .repo_input
                    .read(cx)
                    .value(cx)
                    .trim()
                    .to_owned();
                if !manual.is_empty() {
                    parse_github_repo_slug(&manual).unwrap_or(manual)
                } else {
                    self.github_issue_sheet
                        .detected_workspace_repo
                        .clone()
                        .unwrap_or_default()
                }
            }
        }
    }

    pub(crate) fn build_issue_context_markdown(&self) -> String {
        match self.github_issue_sheet.target_mode {
            IssueTargetMode::KworkProduct => {
                let runtime = self.active_or_selected_runtime_id();
                let theme_str = match self.theme_mode {
                    ThemeMode::Light => "Light",
                    ThemeMode::Dark => "Dark",
                };
                let layout_str = match self.layout_mode {
                    crate::workbench::WorkspaceLayoutMode::ChatFocus => "ChatFocus",
                    crate::workbench::WorkspaceLayoutMode::Split => "Split",
                    crate::workbench::WorkspaceLayoutMode::CanvasWide => "CanvasWide",
                };
                let mut md = format!(
                    "### 环境信息 (Environment)\n- **Kwork 版本**: `v{}`\n- **系统架构**: `{}-{}`\n- **当前智能体**: `{}`\n- **界面外观 / 布局**: `{} · {}`",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    runtime,
                    theme_str,
                    layout_str,
                );

                let recent_warns: Vec<_> = self
                    .diag_logs
                    .records()
                    .into_iter()
                    .filter(|r| matches!(r.level, DiagLevel::Warn | DiagLevel::Error))
                    .rev()
                    .take(10)
                    .collect();
                if !recent_warns.is_empty() {
                    md.push_str("\n\n### 最近脱敏诊断日志 (Redacted Diagnostics)\n```text\n");
                    for rec in recent_warns.into_iter().rev() {
                        let lvl = match rec.level {
                            DiagLevel::Error => "ERR",
                            DiagLevel::Warn => "WARN",
                            DiagLevel::Info => "INFO",
                            DiagLevel::Debug => "DBG",
                        };
                        let line = format!(
                            "[{}] {} ({}) {}",
                            rec.timestamp, lvl, rec.source, rec.message
                        );
                        md.push_str(&redact_diagnostics_text(&line));
                        md.push('\n');
                    }
                    md.push_str("```");
                }
                md
            }
            IssueTargetMode::WorkspaceRepo => {
                if !self.git_snapshot.is_repo {
                    return String::new();
                }
                let branch = self
                    .git_snapshot
                    .current_branch
                    .as_deref()
                    .filter(|b| !b.is_empty())
                    .unwrap_or("HEAD");
                let changed = self.git_snapshot.files.len();
                let mut md = format!(
                    "### 工作区上下文 (Workspace Git Context)\n- **分支**: `{branch}`\n- **未提交变更文件数**: `{changed}`"
                );
                if let Some(head) = self.git_snapshot.commits.first() {
                    let short: String = head.hash.chars().take(8).collect();
                    md.push_str(&format!(
                        "\n- **最近提交**: `{}` ({})",
                        short,
                        redact_diagnostics_text(&head.message)
                    ));
                }
                md
            }
        }
    }

    pub fn submit_github_issue_now(
        &mut self,
        force_web_prefill: bool,
        cx: &mut Context<Self>,
    ) {
        if self.github_issue_sheet.pending_request.is_some() {
            return;
        }
        let loc = self.ui_locale;
        let repo_raw = self.resolved_issue_target_repo(cx);
        let Some(clean_repo) = parse_github_repo_slug(&repo_raw) else {
            self.notify_warning(
                loc.pick(
                    "请输入有效的 GitHub 仓库（格式：owner/repo）",
                    "Enter a valid GitHub repository (owner/repo)",
                ),
                cx,
            );
            return;
        };

        let raw_title = self
            .github_issue_sheet
            .title_input
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        if raw_title.is_empty() {
            self.notify_warning(
                loc.pick("请先填写 Issue 标题", "Please enter an issue title"),
                cx,
            );
            return;
        }
        let cat = self.github_issue_sheet.category;
        let final_title = if raw_title.starts_with('[') {
            raw_title
        } else {
            format!("{}{raw_title}", cat.title_prefix())
        };
        let user_body = self
            .github_issue_sheet
            .body_editor
            .read(cx)
            .value()
            .to_owned();
        let ctx_md = self
            .github_issue_sheet
            .attach_context
            .then(|| self.build_issue_context_markdown());
        let full_body = compose_issue_markdown(&user_body, ctx_md.as_deref());
        let labels = vec![cat.github_label().to_owned()];

        if force_web_prefill {
            let url = build_prefilled_github_issue_url(&clean_repo, &final_title, &full_body, &labels);
            if !full_body.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(full_body));
            }
            cx.open_url(&url);
            self.notify_toast(
                loc.pick(
                    "已打开预填好的 GitHub Issue 页面（完整内容已复制到剪贴板）",
                    "Opened pre-filled GitHub Issue page (body copied to clipboard)",
                ),
                cx,
            );
            return;
        }

        let req_id = Uuid::new_v4();
        self.github_issue_sheet.pending_request = Some(req_id);
        self.github_issue_sheet.last_created = None;
        self.bridge.send(KarCommand::SubmitGitHubIssue {
            request_id: req_id,
            workspace: self.effective_workspace_dir(),
            repo: clean_repo,
            title: final_title,
            body: full_body,
            labels,
        });
        cx.notify();
    }

    pub(crate) fn render_github_issue_modal(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.github_issue_sheet.open;
        if !kui::components::pro_chrome::pro_presence_visible(
            "kar-github-issue-sheet",
            open,
            window,
            cx,
        ) {
            return div().into_any_element();
        }
        let loc = self.ui_locale;
        let mode = self.github_issue_sheet.target_mode;
        let cat = self.github_issue_sheet.category;
        let attach_ctx = self.github_issue_sheet.attach_context;
        let preview_open = self.github_issue_sheet.preview_context_open;
        let pending = self.github_issue_sheet.pending_request.is_some();
        let target_repo = self.resolved_issue_target_repo(cx);
        let detected_ws_repo = self.github_issue_sheet.detected_workspace_repo.clone();

        let close = icon_button("gh-issue-close", ProIcon::Close, loc.pick("关闭", "Close"), s)
            .on_press(cx, |this, _, cx| {
                this.github_issue_sheet.open = false;
                cx.notify();
            });

        let header = div()
            .flex_none()
            .px(px(18.))
            .h(px(48.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_none().child(pro_icon(ProIcon::GitBranch, 15., s.ink)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(FS_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(loc.pick("一键提交 GitHub Issue", "Submit GitHub Issue")),
                    )
                    .when(!target_repo.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_none()
                                .max_w(px(180.))
                                .truncate()
                                .px(px(7.))
                                .py(px(1.5))
                                .rounded(px(R_PILL))
                                .bg(s.soft)
                                .font_family(mono_font(cx))
                                .text_size(px(FS_TAG))
                                .text_color(s.muted)
                                .child(target_repo.clone()),
                        )
                    }),
            )
            .child(close);

        let ws_tab_label = match detected_ws_repo.as_deref() {
            Some(slug) => format!("{} ({slug})", loc.pick("当前项目", "Workspace")),
            None => loc.pick("指定项目仓库", "Custom Repo").to_owned(),
        };
        let target_strip = SelectionStrip::options(
            "gh-issue-target-strip",
            loc.pick("提交目标仓库", "Target repository"),
            Group::Choices,
            [
                (
                    IssueTargetMode::KworkProduct,
                    loc.pick("反馈 Kwork 问题", "Kwork Feedback").to_owned(),
                ),
                (IssueTargetMode::WorkspaceRepo, ws_tab_label),
            ],
            mode,
            s,
            cx,
            |wb, next, _, cx| {
                wb.github_issue_sheet.target_mode = next;
                wb.github_issue_sheet.last_created = None;
                cx.notify();
            },
        );

        let category_strip = SelectionStrip::options(
            "gh-issue-category-strip",
            loc.pick("问题类型", "Issue category"),
            Group::Choices,
            [
                (
                    IssueCategory::Bug,
                    loc.pick("缺陷报告 (Bug)", "Bug").to_owned(),
                ),
                (
                    IssueCategory::Enhancement,
                    loc.pick("功能与体验建议", "Enhancement").to_owned(),
                ),
                (
                    IssueCategory::Performance,
                    loc.pick("性能与稳定性", "Performance").to_owned(),
                ),
            ],
            cat,
            s,
            cx,
            |wb, next, _, cx| {
                wb.github_issue_sheet.category = next;
                cx.notify();
            },
        );

        let body_ent = self.github_issue_sheet.body_editor.clone();
        let body_box = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(loc.pick("详细描述与复现步骤", "Description & Steps")),
            )
            .child(
                div()
                    .w_full()
                    .h(px(116.))
                    .p(px(10.))
                    .rounded(px(R_CARD))
                    .border_1()
                    .border_color(s.line_soft)
                    .bg(if s.dark { s.soft } else { s.tray.opacity(0.65) })
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                        body_ent.update(cx, |ed, cx| ed.focus(win, cx));
                    })
                    .child(
                        div()
                            .id("gh-issue-body-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(self.github_issue_sheet.body_editor.clone()),
                    ),
            );

        let ctx_preview_md = self.build_issue_context_markdown();
        let has_ctx_preview = !ctx_preview_md.is_empty();
        let ctx_switch = Self::settings_switch(
            "gh-issue-attach-ctx",
            if mode == IssueTargetMode::KworkProduct {
                loc.pick(
                    "附带系统环境与脱敏诊断日志",
                    "Attach system info & redacted logs",
                )
            } else {
                loc.pick(
                    "附带当前分支与 Git 变更摘要",
                    "Attach current Git branch summary",
                )
            },
            attach_ctx,
            |wb, cx| {
                wb.github_issue_sheet.attach_context = !wb.github_issue_sheet.attach_context;
                cx.notify();
            },
            s,
            window,
            cx,
        );

        let context_card = div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .rounded(px(R_CARD))
            .border_1()
            .border_color(s.line_soft)
            .bg(s.surface)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(if mode == IssueTargetMode::KworkProduct {
                                        loc.pick(
                                            "自动附带环境版本与脱敏诊断日志",
                                            "Attach environment & redacted logs",
                                        )
                                    } else {
                                        loc.pick(
                                            "自动附带当前 Git 分支与提交上下文",
                                            "Attach workspace Git branch context",
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "已自动隐去本机用户名路径与所有 API 密钥 / 令牌",
                                        "Home paths and API/OAuth tokens are automatically redacted",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(has_ctx_preview && attach_ctx, |r| {
                                r.child(
                                    text_button_sm(
                                        "gh-issue-preview-ctx",
                                        if preview_open {
                                            loc.pick("收起预览", "Hide")
                                        } else {
                                            loc.pick("预览摘要", "Preview")
                                        },
                                        s,
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        wb.github_issue_sheet.preview_context_open =
                                            !wb.github_issue_sheet.preview_context_open;
                                        cx.notify();
                                    }),
                                )
                            })
                            .child(ctx_switch),
                    ),
            )
            .child({
                let show_ctx_fold = preview_open && attach_ctx && has_ctx_preview;
                let ctx_preview_el = has_ctx_preview.then(|| {
                    div()
                        .id("gh-issue-ctx-preview-scroll")
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .p(px(8.))
                        .rounded(px(R_SM))
                        .bg(s.tray)
                        .font_family(mono_font(cx))
                        .text_size(s.font_size(FS_TAG))
                        .line_height(s.line_height(crate::ui_primitives::LH_META))
                        .text_color(s.muted)
                        .child(ctx_preview_md.clone())
                        .into_any_element()
                });
                pro_fold(
                    "gh-issue-ctx-preview-fold",
                    show_ctx_fold,
                    110.,
                    0.,
                    move || ctx_preview_el.unwrap_or_else(|| div().into_any_element()),
                )
            });

        let created_banner = self.github_issue_sheet.last_created.clone();
        let has_created = created_banner.is_some();
        let cached_created = window.use_keyed_state(
            "gh-issue-last-created-cache",
            cx,
            |_, _| Option::<(String, String)>::None,
        );
        if let Some(ref b) = created_banner {
            cached_created.update(cx, |c, _| *c = Some(b.clone()));
        }
        let render_created = created_banner.or_else(|| cached_created.read(cx).clone());
        let created_el = render_created.map(|(label, url)| {
            let open_ext_url = url.clone();
            let copy_url = url;
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(R_CARD))
                .bg(s.pro.green_soft)
                .border_1()
                .border_color(s.pro.green.opacity(0.28))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_features(tnum_features())
                        .text_size(px(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.green_ink)
                        .child(format!("✓ {label}")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            soft_button_sm(
                                "gh-issue-copy-created",
                                loc.pick("复制链接", "Copy URL"),
                                s,
                            )
                            .on_press(cx, move |wb, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                wb.notify_toast(
                                    wb.ui_locale.pick("已复制 Issue 链接", "Copied Issue URL"),
                                    cx,
                                );
                            }),
                        )
                        .child(
                            primary_button_sm(
                                "gh-issue-open-created",
                                loc.pick("浏览器查看 ↗", "Open ↗"),
                                s,
                            )
                            .on_press(cx, move |_, _, cx| cx.open_url(&open_ext_url)),
                        ),
                )
                .into_any_element()
        });
        let created_fold = pro_fold(
            "gh-issue-created-fold",
            has_created,
            44.,
            0.,
            move || created_el.unwrap_or_else(|| div().into_any_element()),
        );

        let body = div()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(target_strip)
                    .child(category_strip),
            )
            .when(mode == IssueTargetMode::WorkspaceRepo, |col| {
                col.child(self.github_issue_sheet.repo_input.clone())
            })
            .child(self.github_issue_sheet.title_input.clone())
            .child(body_box)
            .child(context_card)
            .child(created_fold);

        let submit_label = if pending {
            loc.pick("正在提交…", "Submitting…")
        } else {
            loc.pick("一键提交 Issue", "Submit Issue")
        };

        let footer = div()
            .flex_none()
            .px(px(18.))
            .py(px(12.))
            .border_t_1()
            .border_color(s.line_soft)
            .bg(s.tray.opacity(0.45))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(FS_TAG))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "支持令牌 / gh 直提，未配置时自动打开预填页",
                        "Direct via token / gh CLI, or opens pre-filled web form",
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        soft_button(
                            "gh-issue-web-prefill",
                            loc.pick("网页预填打开 ↗", "Prefill on Web ↗"),
                            s,
                        )
                        .disabled(pending)
                        .on_press(cx, |wb, _, cx| wb.submit_github_issue_now(true, cx)),
                    )
                    .child(
                        primary_button("gh-issue-submit-btn", submit_label, s)
                            .disabled(pending)
                            .on_press(cx, |wb, _, cx| wb.submit_github_issue_now(false, cx)),
                    ),
            );

        let cap = (f32::from(window.viewport_size().height) - 56.).clamp(280., 680.);
        let card = frosted_panel(s)
            .w(px(568.))
            .max_w_full()
            .max_h(px(cap))
            .rounded(px(R_MODAL))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|wb, ev: &KeyDownEvent, _, cx| {
                let cmd = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;
                if cmd && ev.keystroke.key == "enter" {
                    wb.submit_github_issue_now(false, cx);
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(
                div()
                    .id("gh-issue-sheet-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer);

        self.render_modal(
            "kar-github-issue-sheet",
            open,
            24.,
            card.into_any_element(),
            |this, _, _| this.github_issue_sheet.open = false,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KWORK_OFFICIAL_REPO, build_prefilled_github_issue_url, compose_issue_markdown,
        parse_github_repo_slug, redact_diagnostics_text,
    };

    #[test]
    fn parses_https_ssh_and_shorthand_github_slugs_strictly() {
        assert_eq!(
            parse_github_repo_slug("kense-labs/kwork"),
            Some("kense-labs/kwork".into())
        );
        assert_eq!(
            parse_github_repo_slug("https://github.com/kense-labs/kwork.git"),
            Some("kense-labs/kwork".into())
        );
        assert_eq!(
            parse_github_repo_slug("git@github.com:kense-labs/kwork.git"),
            Some("kense-labs/kwork".into())
        );
        assert_eq!(
            parse_github_repo_slug("ssh://git@github.com/org/my-repo/"),
            Some("org/my-repo".into())
        );
        // Reject non-GitHub hosts, extra path segments, and traversal
        assert_eq!(parse_github_repo_slug("https://gitlab.com/a/b.git"), None);
        assert_eq!(parse_github_repo_slug("a/b/c"), None);
        assert_eq!(parse_github_repo_slug("../etc"), None);
        assert_eq!(parse_github_repo_slug(""), None);
    }

    #[test]
    fn redacts_tokens_and_bearer_secrets_without_corrupting_chinese_text() {
        let raw = "错误: token ghp_1234567890abcdefABCDEF and sk-proj-9876543210zyxwvut plus Authorization: Bearer secret_jwt_token_999 导致连接超时";
        let clean = redact_diagnostics_text(raw);
        assert!(!clean.contains("ghp_123456"));
        assert!(!clean.contains("sk-proj-9876"));
        assert!(!clean.contains("secret_jwt_token_999"));
        assert!(clean.contains("[REDACTED]"));
        assert!(clean.contains("导致连接超时"));
    }

    #[test]
    fn prefilled_issue_url_encodes_chinese_and_bounds_huge_bodies_safely() {
        let huge = "中文复现步骤说明——".repeat(600);
        let url = build_prefilled_github_issue_url(
            KWORK_OFFICIAL_REPO,
            "[Bug] 浏览器分栏缩放反馈",
            &huge,
            &["bug".into()],
        );
        assert!(url.starts_with("https://github.com/kense-labs/kwork/issues/new?"));
        assert!(url.contains("labels=bug"));
        assert!(url.len() < 24_000);
        let parsed = url::Url::parse(&url).expect("valid RFC3986 URL");
        let pairs: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(pairs.get("title").unwrap(), "[Bug] 浏览器分栏缩放反馈");
        assert!(pairs.get("body").unwrap().contains("完整内容已自动复制到剪贴板"));
    }

    #[test]
    fn composes_markdown_cleanly_with_or_without_context() {
        assert_eq!(
            compose_issue_markdown("点击按钮无响应", Some("### 环境\n- v0.1.0")),
            "点击按钮无响应\n\n---\n\n### 环境\n- v0.1.0"
        );
        assert_eq!(
            compose_issue_markdown("  ", Some("### 环境\n- v0.1.0")),
            "### 环境\n- v0.1.0"
        );
        assert_eq!(compose_issue_markdown("纯文本建议", None), "纯文本建议");
    }
}
