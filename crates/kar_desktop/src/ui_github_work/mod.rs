//! First-class full-stage GitHub Issues & Pull Requests workspaces built to
//! GitHub Copilot Desktop architecture & polish:
//! - Multi-repo discovery (`All Repositories / My Work` + `/user/repos` + local remotes)
//! - List / Table / Board views, Sort orders, and GitHub Search Qualifiers
//! - Authentic Primer Octicons, formatted GFM Markdown, Quote Reply, and Collapsible Details rail
//! - Full 4-tab Pull Request workspace (`Overview` / `Files` with unified hunk diffs & 5-block
//!   DiffStat / `Checks` with live check-runs / `Commits`) + live Review, Ready-for-Review,
//!   Local Checkout, Merge, Create Issue, and Create PR actions
//! - Agentic Copilot flows (`Delegate → Draft PR`, `AI Triage`, `AI Review`, `Fix CI`, `Fix Reviews`,
//!   `Agent Merge`) rendered in Kwork's pure-GPUI frosted glass design language.

pub mod api;
pub mod icons;
pub mod issues_view;
pub mod markdown;
pub mod prs_view;

use std::{collections::HashSet, path::Path};

use anyhow::bail;
use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};

pub use api::{
    CheckFilter, GitHubCheckRun, GitHubCommentItem, GitHubIssueItem, GitHubLabel, GitHubPrCommit,
    GitHubPrFile, GitHubPrReview, GitHubPullItem, GitHubRepoOption, GitHubRepoScope,
    IssueFilterTab, PrDetailBundle, PrDetailTab, PrFilterTab, PrMergeMethod, PrReviewDecision,
    WorkSortOrder, WorkViewLayout, assign_issue_to_user, build_copilot_delegate_issue_prompt,
    build_copilot_fix_ci_prompt, build_copilot_fix_reviews_prompt,
    build_copilot_review_file_prompt, build_copilot_review_pr_prompt,
    build_copilot_triage_issue_prompt, checkout_pr_branch_locally, create_repo_issue,
    create_repo_pull_request, detect_local_git_branch, fetch_authenticated_login,
    fetch_issue_comments, fetch_pr_check_runs, fetch_pr_commits, fetch_pr_detail_bundle,
    fetch_pr_files, fetch_pr_inline_review_comments, fetch_pr_reviews, fetch_repo_issues,
    fetch_repo_pulls, fetch_user_repositories, filter_and_sort_issues, filter_and_sort_pulls,
    filter_issues, filter_pulls, mark_pr_ready_for_review, merge_pull_request, parse_labels,
    post_issue_or_pr_comment, resolve_github_api_token, search_my_work_issues,
    search_my_work_pulls, submit_pull_review, update_issue_state_with_reason,
};

use crate::{
    github_auth::{GITHUB_API_BASE, GitHubAuthStatus},
    ui_github_issue::detect_workspace_github_repo,
    ui_github_work::icons::{
        octicon_board, octicon_check, octicon_list, octicon_lock, octicon_repo, octicon_table,
    },
    ui_motion::{Tactile, icon_button_sm, soft_button_sm},
    ui_primitives::{
        CTRL_H, CTRL_SM_H, FS_CONTROL, FS_META, FS_TAG, R_CTRL, R_PILL, StudioPalette, UiLocale,
        card_box, mono_font, tnum_features,
    },
    workbench::{KarWorkbench, MainStageView},
};

pub struct GitHubWorkState {
    pub repo_slug: String,
    pub repo_scope: GitHubRepoScope,
    pub explicit_repo_override: bool,
    pub repo_picker_open: bool,
    pub available_repos: Vec<GitHubRepoOption>,
    pub repos_loaded_once: bool,
    pub local_repos_cache: Option<(std::path::PathBuf, usize, Vec<String>)>,
    pub issues_fetched_at: Option<std::time::Instant>,
    pub pulls_fetched_at: Option<std::time::Instant>,
    pub resolved_login: Option<String>,
    pub repo_editor: Entity<Editor>,

    pub issue_filter: IssueFilterTab,
    pub issue_layout: WorkViewLayout,
    pub issue_sort: WorkSortOrder,
    pub issue_table_detail_open: bool,
    pub issues: Vec<GitHubIssueItem>,
    pub issues_loading: bool,
    pub issues_loaded_once: bool,
    pub issues_error: Option<String>,
    pub selected_issue_key: Option<(String, u64)>,
    pub issue_comments: Vec<GitHubCommentItem>,
    pub issue_comments_loading: bool,
    pub issue_search_editor: Entity<Editor>,
    pub issue_comment_editor: Entity<Editor>,
    pub create_issue_open: bool,
    pub create_issue_title_editor: Entity<Editor>,
    pub create_issue_body_editor: Entity<Editor>,
    pub delegated_issues: HashSet<(String, u64)>,

    pub pr_filter: PrFilterTab,
    pub pr_layout: WorkViewLayout,
    pub pr_sort: WorkSortOrder,
    pub pr_table_detail_open: bool,
    pub pr_detail_tab: PrDetailTab,
    pub pr_check_filter: CheckFilter,
    pub pulls: Vec<GitHubPullItem>,
    pub pulls_loading: bool,
    pub pulls_loaded_once: bool,
    pub pulls_error: Option<String>,
    pub selected_pr_key: Option<(String, u64)>,
    pub pr_detail_loading: bool,
    pub pr_comments: Vec<GitHubCommentItem>,
    pub pr_files: Vec<GitHubPrFile>,
    pub pr_checks: Vec<GitHubCheckRun>,
    pub pr_reviews: Vec<GitHubPrReview>,
    pub pr_commits: Vec<GitHubPrCommit>,
    pub collapsed_pr_files: HashSet<String>,
    pub pr_search_editor: Entity<Editor>,
    pub pr_comment_editor: Entity<Editor>,
    pub create_pr_open: bool,
    pub create_pr_title_editor: Entity<Editor>,
    pub create_pr_body_editor: Entity<Editor>,
    pub create_pr_head_editor: Entity<Editor>,
    pub create_pr_base_editor: Entity<Editor>,
    pub create_pr_draft: bool,
    pub pr_merge_method: PrMergeMethod,
    pub agent_merge_prs: HashSet<(String, u64)>,

    pub details_sidebar_open: bool,
    pub action_busy: bool,
}

impl GitHubWorkState {
    pub fn new(workspace: &Path, loc: UiLocale, window: &mut Window, cx: &mut App) -> Self {
        let detected = detect_workspace_github_repo(workspace).unwrap_or_default();
        let initial_branch = detect_local_git_branch(workspace).unwrap_or_default();
        let repo_scope = if detected.is_empty() {
            GitHubRepoScope::AllRepos
        } else {
            GitHubRepoScope::SingleRepo(detected.clone())
        };

        let make_single = |ph: &str, init: &str, window: &mut Window, cx: &mut App| {
            let ph_owned = ph.to_owned();
            let init_owned = init.to_owned();
            cx.new(|cx| {
                let mut ed = Editor::new(ph_owned.clone(), InputMode::Single, window, cx);
                ed.set_placeholder(ph_owned);
                ed.font_size = FS_CONTROL;
                if !init_owned.is_empty() {
                    ed.set_value(init_owned, window, cx);
                }
                ed
            })
        };
        let make_multi = |ph: &str, window: &mut Window, cx: &mut App| {
            let ph_owned = ph.to_owned();
            cx.new(|cx| {
                let mut ed = Editor::new(ph_owned.clone(), InputMode::InlineMulti, window, cx);
                ed.set_placeholder(ph_owned);
                ed.font_size = FS_CONTROL;
                ed
            })
        };

        let repo_editor = make_single(
            loc.pick(
                "输入任意 owner/repo（如 github/copilot-plugins）",
                "Enter owner/repo (e.g. github/copilot-plugins)",
            ),
            &detected,
            window,
            cx,
        );
        let issue_search_editor = make_single(
            loc.pick(
                "搜索标题、#编号、is:open author: label: repo:…",
                "Filter by title, #num, is:open author: label: repo:…",
            ),
            "",
            window,
            cx,
        );
        let issue_comment_editor = make_multi(
            loc.pick("添加评论（支持 Markdown 与引用回复）…", "Leave a comment (Markdown supported)…"),
            window,
            cx,
        );
        let create_issue_title_editor = make_single(
            loc.pick("Issue 标题…", "Issue title…"),
            "",
            window,
            cx,
        );
        let create_issue_body_editor = make_multi(
            loc.pick(
                "问题描述、复现步骤与验收标准（支持 Markdown）…",
                "Description, repro steps, acceptance criteria…",
            ),
            window,
            cx,
        );
        let pr_search_editor = make_single(
            loc.pick(
                "搜索标题、分支、is:draft author: repo:…",
                "Filter PRs by title, branch, is:draft author: repo:…",
            ),
            "",
            window,
            cx,
        );
        let pr_comment_editor = make_multi(
            loc.pick(
                "输入评审意见或评论（用于评论 / Approve / Request changes）…",
                "Add review comment (used for Comment / Approve / Request changes)…",
            ),
            window,
            cx,
        );
        let create_pr_title_editor = make_single(
            loc.pick("Pull Request 标题…", "Pull request title…"),
            "",
            window,
            cx,
        );
        let create_pr_body_editor = make_multi(
            loc.pick("变更摘要、测试说明与关联 Issue…", "Summary of changes, test plan, linked issues…"),
            window,
            cx,
        );
        let create_pr_head_editor = make_single(
            loc.pick("源分支（head，如 feat/my-change）", "Head branch (e.g. feat/my-change)"),
            &initial_branch,
            window,
            cx,
        );
        let create_pr_base_editor = make_single(
            loc.pick("目标分支（base，默认 main）", "Base branch (default main)"),
            "main",
            window,
            cx,
        );

        let mut available_repos = Vec::new();
        if !detected.is_empty() {
            available_repos.push(GitHubRepoOption {
                slug: detected.clone(),
                is_private: false,
                is_local: true,
                open_issues_count: 0,
            });
        }

        Self {
            repo_slug: detected,
            repo_scope,
            explicit_repo_override: false,
            repo_picker_open: false,
            available_repos,
            repos_loaded_once: false,
            local_repos_cache: None,
            issues_fetched_at: None,
            pulls_fetched_at: None,
            resolved_login: None,
            repo_editor,
            issue_filter: IssueFilterTab::Open,
            issue_layout: WorkViewLayout::List,
            issue_sort: WorkSortOrder::UpdatedDesc,
            issue_table_detail_open: false,
            issues: Vec::new(),
            issues_loading: false,
            issues_loaded_once: false,
            issues_error: None,
            selected_issue_key: None,
            issue_comments: Vec::new(),
            issue_comments_loading: false,
            issue_search_editor,
            issue_comment_editor,
            create_issue_open: false,
            create_issue_title_editor,
            create_issue_body_editor,
            delegated_issues: HashSet::new(),
            pr_filter: PrFilterTab::Open,
            pr_layout: WorkViewLayout::List,
            pr_sort: WorkSortOrder::UpdatedDesc,
            pr_table_detail_open: false,
            pr_detail_tab: PrDetailTab::Overview,
            pr_check_filter: CheckFilter::All,
            pulls: Vec::new(),
            pulls_loading: false,
            pulls_loaded_once: false,
            pulls_error: None,
            selected_pr_key: None,
            pr_detail_loading: false,
            pr_comments: Vec::new(),
            pr_files: Vec::new(),
            pr_checks: Vec::new(),
            pr_reviews: Vec::new(),
            pr_commits: Vec::new(),
            collapsed_pr_files: HashSet::new(),
            pr_search_editor,
            pr_comment_editor,
            create_pr_open: false,
            create_pr_title_editor,
            create_pr_body_editor,
            create_pr_head_editor,
            create_pr_base_editor,
            create_pr_draft: true,
            pr_merge_method: PrMergeMethod::Squash,
            agent_merge_prs: HashSet::new(),
            details_sidebar_open: true,
            action_busy: false,
        }
    }

    pub fn set_explicit_repo(&mut self, repo: &str, window: &mut Window, cx: &mut App) {
        let trimmed = repo.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        self.repo_slug = trimmed.clone();
        self.repo_scope = GitHubRepoScope::SingleRepo(trimmed.clone());
        self.explicit_repo_override = true;
        if !self
            .available_repos
            .iter()
            .any(|r| r.slug.eq_ignore_ascii_case(&trimmed))
        {
            self.available_repos.insert(
                0,
                GitHubRepoOption {
                    slug: trimmed.clone(),
                    is_private: false,
                    is_local: false,
                    open_issues_count: 0,
                },
            );
        }
        self.repo_editor
            .update(cx, |ed, cx| ed.set_value(trimmed, window, cx));
    }

    pub fn target_write_repo(&self) -> Option<String> {
        if let Some(slug) = self.repo_scope.single_slug() {
            return Some(slug.to_owned());
        }
        if !self.repo_slug.trim().is_empty() {
            return Some(self.repo_slug.trim().to_owned());
        }
        self.available_repos.first().map(|r| r.slug.clone())
    }
}

impl KarWorkbench {
    pub(crate) fn signed_in_github_login(&self) -> Option<&str> {
        match &self.github_auth_status {
            GitHubAuthStatus::SignedIn(profile) => Some(profile.login.as_str()),
            _ => self.github_work.resolved_login.as_deref(),
        }
    }

    pub(crate) fn collect_local_github_repos(&mut self) -> Vec<String> {
        let ws = self.effective_workspace_dir();
        let proj_count = self.project_registry.projects.len();
        if let Some((ref cached_ws, cached_n, ref cached)) = self.github_work.local_repos_cache
            && *cached_ws == ws
            && cached_n == proj_count
        {
            return cached.clone();
        }
        let mut out = Vec::new();
        let mut push_unique = |slug: String| {
            if !slug.trim().is_empty() && !out.iter().any(|s: &String| s.eq_ignore_ascii_case(&slug))
            {
                out.push(slug);
            }
        };
        if let Some(det) = detect_workspace_github_repo(&ws) {
            push_unique(det);
        } else if let Ok(entries) = std::fs::read_dir(&ws) {
            for entry in entries.flatten().take(16) {
                let p = entry.path();
                if p.is_dir()
                    && let Some(det) = detect_workspace_github_repo(&p)
                {
                    push_unique(det);
                }
            }
        }
        for proj in &self.project_registry.projects {
            if let Some(det) = detect_workspace_github_repo(&proj.root_path) {
                push_unique(det);
            }
        }
        self.github_work.local_repos_cache = Some((ws, proj_count, out.clone()));
        out
    }

    pub(crate) fn ensure_github_work_repo(&mut self) -> String {
        let locals = self.collect_local_github_repos();
        for slug in &locals {
            if !self
                .github_work
                .available_repos
                .iter()
                .any(|r| r.slug.eq_ignore_ascii_case(slug))
            {
                self.github_work.available_repos.push(GitHubRepoOption {
                    slug: slug.clone(),
                    is_private: false,
                    is_local: true,
                    open_issues_count: 0,
                });
            }
        }
        if self.github_work.repo_slug.trim().is_empty()
            && let Some(first) = locals.first()
        {
            self.github_work.repo_slug = first.clone();
            if self.github_work.repo_scope == GitHubRepoScope::AllRepos
                && !self.github_work.issues_loaded_once
                && !self.github_work.pulls_loaded_once
            {
                self.github_work.repo_scope = GitHubRepoScope::SingleRepo(first.clone());
            }
        }
        self.github_work.repo_slug.clone()
    }

    fn merge_discovered_repos(&mut self, remote_repos: Vec<GitHubRepoOption>) {
        let locals = self.collect_local_github_repos();
        let mut merged = Vec::new();
        // Keep explicitly chosen repo first if present.
        if let Some(cur) = self.github_work.repo_scope.single_slug() {
            merged.push(GitHubRepoOption {
                slug: cur.to_owned(),
                is_private: false,
                is_local: locals.iter().any(|l| l.eq_ignore_ascii_case(cur)),
                open_issues_count: 0,
            });
        }
        for r in remote_repos {
            if let Some(existing) = merged
                .iter_mut()
                .find(|m| m.slug.eq_ignore_ascii_case(&r.slug))
            {
                existing.is_private = r.is_private;
                existing.open_issues_count = r.open_issues_count;
            } else {
                let is_local = locals.iter().any(|l| l.eq_ignore_ascii_case(&r.slug));
                merged.push(GitHubRepoOption {
                    is_local,
                    ..r
                });
            }
        }
        for local_slug in locals {
            if !merged
                .iter()
                .any(|m| m.slug.eq_ignore_ascii_case(&local_slug))
            {
                merged.push(GitHubRepoOption {
                    slug: local_slug,
                    is_private: false,
                    is_local: true,
                    open_issues_count: 0,
                });
            }
        }
        self.github_work.available_repos = merged;
        self.github_work.repos_loaded_once = true;
    }

    pub(crate) fn refresh_github_issues_stage(&mut self, cx: &mut Context<Self>) {
        let _ = self.ensure_github_work_repo();
        if self.github_work.issues_loading {
            return;
        }
        self.github_work.issues_loading = true;
        self.github_work.issues_loaded_once = true;
        self.github_work.issues_error = None;

        let scope = self.github_work.repo_scope.clone();
        let explicit = self.github_work.explicit_repo_override;
        let need_repos = !self.github_work.repos_loaded_once;
        let known_login = self.signed_in_github_login().map(str::to_owned);
        let chat_dir = self.config.chat_dir.clone();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    let tok_ref = tok.as_deref();
                    let need_login = known_login.is_none() && tok_ref.is_some();
                    let fetch_repos = need_repos && tok_ref.is_some();

                    let (fetched_login, discovered_repos, primary_res) =
                        std::thread::scope(|sc| {
                            let h_login = sc.spawn(move || {
                                if need_login {
                                    tok_ref
                                        .and_then(|t| fetch_authenticated_login(GITHUB_API_BASE, t).ok())
                                } else {
                                    None
                                }
                            });
                            let h_repos = sc.spawn(move || {
                                if fetch_repos {
                                    tok_ref
                                        .and_then(|t| fetch_user_repositories(GITHUB_API_BASE, t).ok())
                                } else {
                                    None
                                }
                            });
                            let h_primary = sc.spawn(|| match &scope {
                                GitHubRepoScope::SingleRepo(repo) => {
                                    Some(fetch_repo_issues(GITHUB_API_BASE, repo, tok_ref))
                                }
                                GitHubRepoScope::AllRepos => {
                                    if let (Some(t), Some(me)) = (tok_ref, known_login.as_deref()) {
                                        Some(search_my_work_issues(GITHUB_API_BASE, t, me))
                                    } else {
                                        None
                                    }
                                }
                            });
                            (
                                h_login.join().ok().flatten(),
                                h_repos.join().ok().flatten(),
                                h_primary.join().ok().flatten(),
                            )
                        });

                    let login = known_login.or(fetched_login);
                    let mut switched_scope: Option<GitHubRepoScope> = None;
                    let items_res = match (&scope, primary_res) {
                        (GitHubRepoScope::AllRepos, Some(res)) => res,
                        (GitHubRepoScope::AllRepos, None) => {
                            if let (Some(t), Some(me)) = (tok_ref, login.as_deref()) {
                                search_my_work_issues(GITHUB_API_BASE, t, me)
                            } else if let Some(first_repo) = discovered_repos
                                .as_ref()
                                .and_then(|v| v.first())
                                .map(|r| r.slug.clone())
                            {
                                switched_scope =
                                    Some(GitHubRepoScope::SingleRepo(first_repo.clone()));
                                fetch_repo_issues(GITHUB_API_BASE, &first_repo, tok_ref)
                            } else {
                                Ok(Vec::new())
                            }
                        }
                        (GitHubRepoScope::SingleRepo(_), Some(Ok(list))) => Ok(list),
                        (GitHubRepoScope::SingleRepo(_), Some(Err(err))) if !explicit => {
                            if let (Some(t), Some(me)) = (tok_ref, login.as_deref()) {
                                if let Ok(my_items) =
                                    search_my_work_issues(GITHUB_API_BASE, t, me)
                                {
                                    switched_scope = Some(GitHubRepoScope::AllRepos);
                                    Ok(my_items)
                                } else {
                                    Err(err)
                                }
                            } else {
                                Err(err)
                            }
                        }
                        (GitHubRepoScope::SingleRepo(_), Some(Err(err))) => Err(err),
                        (GitHubRepoScope::SingleRepo(_), None) => Ok(Vec::new()),
                    };

                    (items_res, login, discovered_repos, switched_scope)
                })
                .await;

            let _ = weak.update(cx, |wb, cx| {
                let (items_res, login, discovered_repos, switched_scope) = outcome;
                wb.github_work.issues_loading = false;
                if let Some(l) = login {
                    wb.github_work.resolved_login = Some(l);
                }
                if let Some(new_scope) = switched_scope {
                    if let GitHubRepoScope::SingleRepo(ref slug) = new_scope {
                        wb.github_work.repo_slug = slug.clone();
                    }
                    wb.github_work.repo_scope = new_scope;
                }
                if let Some(repos) = discovered_repos {
                    wb.merge_discovered_repos(repos);
                }
                match items_res {
                    Ok(items) => {
                        if wb.github_work.issue_filter == IssueFilterTab::Open
                            && !items.iter().any(|i| i.state == "open")
                            && items.iter().any(|i| i.state != "open")
                        {
                            wb.github_work.issue_filter = IssueFilterTab::Closed;
                        }
                        let filter = wb.github_work.issue_filter;
                        let sort = wb.github_work.issue_sort;
                        let my_login = wb.signed_in_github_login().map(str::to_owned);
                        let first_key =
                            filter_and_sort_issues(&items, filter, sort, my_login.as_deref(), "")
                                .first()
                                .map(|i| i.key())
                                .or_else(|| items.first().map(|i| i.key()));
                        wb.github_work.issues = items;
                        wb.github_work.issues_error = None;
                        wb.github_work.issues_fetched_at = Some(std::time::Instant::now());
                        let keep_sel = wb
                            .github_work
                            .selected_issue_key
                            .as_ref()
                            .is_some_and(|sel| wb.github_work.issues.iter().any(|i| &i.key() == sel));
                        if !keep_sel {
                            wb.github_work.selected_issue_key = first_key;
                        }
                        if let Some((repo, num)) = wb.github_work.selected_issue_key.clone() {
                            wb.load_github_issue_detail(repo, num, cx);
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
        let _ = self.ensure_github_work_repo();
        if self.github_work.pulls_loading {
            return;
        }
        self.github_work.pulls_loading = true;
        self.github_work.pulls_loaded_once = true;
        self.github_work.pulls_error = None;

        let scope = self.github_work.repo_scope.clone();
        let explicit = self.github_work.explicit_repo_override;
        let need_repos = !self.github_work.repos_loaded_once;
        let known_login = self.signed_in_github_login().map(str::to_owned);
        let chat_dir = self.config.chat_dir.clone();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    let tok_ref = tok.as_deref();
                    let need_login = known_login.is_none() && tok_ref.is_some();
                    let fetch_repos = need_repos && tok_ref.is_some();

                    let (fetched_login, discovered_repos, primary_res) =
                        std::thread::scope(|sc| {
                            let h_login = sc.spawn(move || {
                                if need_login {
                                    tok_ref
                                        .and_then(|t| fetch_authenticated_login(GITHUB_API_BASE, t).ok())
                                } else {
                                    None
                                }
                            });
                            let h_repos = sc.spawn(move || {
                                if fetch_repos {
                                    tok_ref
                                        .and_then(|t| fetch_user_repositories(GITHUB_API_BASE, t).ok())
                                } else {
                                    None
                                }
                            });
                            let h_primary = sc.spawn(|| match &scope {
                                GitHubRepoScope::SingleRepo(repo) => {
                                    Some(fetch_repo_pulls(GITHUB_API_BASE, repo, tok_ref))
                                }
                                GitHubRepoScope::AllRepos => {
                                    if let (Some(t), Some(me)) = (tok_ref, known_login.as_deref()) {
                                        Some(search_my_work_pulls(GITHUB_API_BASE, t, me))
                                    } else {
                                        None
                                    }
                                }
                            });
                            (
                                h_login.join().ok().flatten(),
                                h_repos.join().ok().flatten(),
                                h_primary.join().ok().flatten(),
                            )
                        });

                    let login = known_login.or(fetched_login);
                    let mut switched_scope: Option<GitHubRepoScope> = None;
                    let items_res = match (&scope, primary_res) {
                        (GitHubRepoScope::AllRepos, Some(res)) => res,
                        (GitHubRepoScope::AllRepos, None) => {
                            if let (Some(t), Some(me)) = (tok_ref, login.as_deref()) {
                                search_my_work_pulls(GITHUB_API_BASE, t, me)
                            } else if let Some(first_repo) = discovered_repos
                                .as_ref()
                                .and_then(|v| v.first())
                                .map(|r| r.slug.clone())
                            {
                                switched_scope =
                                    Some(GitHubRepoScope::SingleRepo(first_repo.clone()));
                                fetch_repo_pulls(GITHUB_API_BASE, &first_repo, tok_ref)
                            } else {
                                Ok(Vec::new())
                            }
                        }
                        (GitHubRepoScope::SingleRepo(_), Some(Ok(list))) => Ok(list),
                        (GitHubRepoScope::SingleRepo(_), Some(Err(err))) if !explicit => {
                            if let (Some(t), Some(me)) = (tok_ref, login.as_deref()) {
                                if let Ok(my_items) =
                                    search_my_work_pulls(GITHUB_API_BASE, t, me)
                                {
                                    switched_scope = Some(GitHubRepoScope::AllRepos);
                                    Ok(my_items)
                                } else {
                                    Err(err)
                                }
                            } else {
                                Err(err)
                            }
                        }
                        (GitHubRepoScope::SingleRepo(_), Some(Err(err))) => Err(err),
                        (GitHubRepoScope::SingleRepo(_), None) => Ok(Vec::new()),
                    };

                    (items_res, login, discovered_repos, switched_scope)
                })
                .await;

            let _ = weak.update(cx, |wb, cx| {
                let (items_res, login, discovered_repos, switched_scope) = outcome;
                wb.github_work.pulls_loading = false;
                if let Some(l) = login {
                    wb.github_work.resolved_login = Some(l);
                }
                if let Some(new_scope) = switched_scope {
                    if let GitHubRepoScope::SingleRepo(ref slug) = new_scope {
                        wb.github_work.repo_slug = slug.clone();
                    }
                    wb.github_work.repo_scope = new_scope;
                }
                if let Some(repos) = discovered_repos {
                    wb.merge_discovered_repos(repos);
                }
                match items_res {
                    Ok(items) => {
                        if wb.github_work.pr_filter == PrFilterTab::Open
                            && !items.iter().any(|p| p.state == "open")
                        {
                            if items.iter().any(|p| p.merged) {
                                wb.github_work.pr_filter = PrFilterTab::Merged;
                            } else if !items.is_empty() {
                                wb.github_work.pr_filter = PrFilterTab::Closed;
                            }
                        }
                        let filter = wb.github_work.pr_filter;
                        let sort = wb.github_work.pr_sort;
                        let my_login = wb.signed_in_github_login().map(str::to_owned);
                        let first_key =
                            filter_and_sort_pulls(&items, filter, sort, my_login.as_deref(), "")
                                .first()
                                .map(|p| p.key())
                                .or_else(|| items.first().map(|p| p.key()));
                        wb.github_work.pulls = items;
                        wb.github_work.pulls_error = None;
                        wb.github_work.pulls_fetched_at = Some(std::time::Instant::now());
                        let keep_sel = wb
                            .github_work
                            .selected_pr_key
                            .as_ref()
                            .is_some_and(|sel| wb.github_work.pulls.iter().any(|p| &p.key() == sel));
                        if !keep_sel {
                            wb.github_work.selected_pr_key = first_key;
                        }
                        if let Some((repo, num)) = wb.github_work.selected_pr_key.clone() {
                            wb.load_github_pr_detail(repo, num, cx);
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

    pub(crate) fn load_github_issue_detail(
        &mut self,
        repo: String,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        if repo.trim().is_empty() {
            return;
        }
        self.github_work.issue_comments_loading = true;
        let chat_dir = self.config.chat_dir.clone();
        let target_key = (repo.clone(), number);
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let comments = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    fetch_issue_comments(GITHUB_API_BASE, &repo, tok.as_deref(), number)
                        .unwrap_or_default()
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.issue_comments_loading = false;
                if wb.github_work.selected_issue_key.as_ref() == Some(&target_key) {
                    wb.github_work.issue_comments = comments;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_github_pr_detail(
        &mut self,
        repo: String,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        if repo.trim().is_empty() {
            return;
        }
        self.github_work.pr_detail_loading = true;
        let target_key = (repo.clone(), number);
        let head_sha = self
            .github_work
            .pulls
            .iter()
            .find(|p| p.repo_slug == repo && p.number == number)
            .map(|p| p.head_sha.clone())
            .unwrap_or_default();
        let chat_dir = self.config.chat_dir.clone();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let bundle = cx
                .background_executor()
                .spawn(async move {
                    let tok = resolve_github_api_token(&chat_dir);
                    fetch_pr_detail_bundle(
                        GITHUB_API_BASE,
                        &repo,
                        tok.as_deref(),
                        number,
                        &head_sha,
                    )
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.pr_detail_loading = false;
                if let Some(pr) = wb
                    .github_work
                    .pulls
                    .iter_mut()
                    .find(|p| p.repo_slug == target_key.0 && p.number == target_key.1)
                {
                    if bundle.additions.is_some() {
                        pr.additions = bundle.additions;
                    }
                    if bundle.deletions.is_some() {
                        pr.deletions = bundle.deletions;
                    }
                    if bundle.changed_files.is_some() {
                        pr.changed_files = bundle.changed_files;
                    }
                    if let Some(hr) = bundle.head_ref.filter(|s| !s.is_empty()) {
                        pr.head_ref = hr;
                    }
                    if let Some(hs) = bundle.head_sha.filter(|s| !s.is_empty()) {
                        pr.head_sha = hs;
                    }
                    if let Some(br) = bundle.base_ref.filter(|s| !s.is_empty()) {
                        pr.base_ref = br;
                    }
                    if let Some(d) = bundle.draft {
                        pr.draft = d;
                    }
                    if bundle.mergeable_state.is_some() {
                        pr.mergeable_state = bundle.mergeable_state;
                    }
                    if !bundle.requested_reviewers.is_empty() {
                        pr.requested_reviewers = bundle.requested_reviewers;
                    }
                    if !bundle.assignees.is_empty() {
                        pr.assignees = bundle.assignees;
                    }
                    pr.ci_status = bundle.ci_status;
                }
                if wb.github_work.selected_pr_key.as_ref() == Some(&target_key) {
                    wb.github_work.pr_comments = bundle.comments;
                    wb.github_work.pr_files = bundle.files;
                    wb.github_work.pr_checks = bundle.checks;
                    wb.github_work.pr_reviews = bundle.reviews;
                    wb.github_work.pr_commits = bundle.commits;
                    wb.github_work.collapsed_pr_files.clear();
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn switch_github_repo_scope(
        &mut self,
        next_scope: GitHubRepoScope,
        is_issues: bool,
        cx: &mut Context<Self>,
    ) {
        if let GitHubRepoScope::SingleRepo(ref slug) = next_scope {
            self.github_work.repo_slug = slug.clone();
            self.github_work.explicit_repo_override = true;
        } else {
            self.github_work.explicit_repo_override = true;
        }
        self.github_work.repo_scope = next_scope;
        self.github_work.repo_picker_open = false;
        self.github_work.selected_issue_key = None;
        self.github_work.selected_pr_key = None;
        self.github_work.issue_table_detail_open = false;
        self.github_work.pr_table_detail_open = false;
        self.github_work.issue_comments.clear();
        self.github_work.pr_comments.clear();
        self.github_work.pr_files.clear();
        self.github_work.pr_checks.clear();
        self.github_work.pr_reviews.clear();
        self.github_work.pr_commits.clear();
        if is_issues {
            self.github_work.pulls_loaded_once = false;
            self.refresh_github_issues_stage(cx);
        } else {
            self.github_work.issues_loaded_once = false;
            self.refresh_github_prs_stage(cx);
        }
    }

    pub(crate) fn dispatch_copilot_prompt_to_chat(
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

    // ── Shared Chrome: Repo Switcher, Picker Panel, View/Sort Controls ───────

    pub(crate) fn render_github_repo_pill(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let is_open = self.github_work.repo_picker_open;
        let label = match &self.github_work.repo_scope {
            GitHubRepoScope::AllRepos => loc.pick("全部仓库 · My Work", "All Repos · My Work").to_owned(),
            GitHubRepoScope::SingleRepo(slug) if !slug.trim().is_empty() => slug.clone(),
            GitHubRepoScope::SingleRepo(_) => loc.pick("选择仓库…", "Select repo…").to_owned(),
        };
        Tactile::soft("gh-repo-scope-pill", s)
            .h(px(CTRL_SM_H))
            .px(px(8.))
            .gap(px(5.))
            .lit(is_open)
            .font_family(mono_font(cx))
            .text_size(s.font_size(FS_TAG))
            .ink(if is_open { s.ink } else { s.muted }, s.ink)
            .child(octicon_repo(12., if is_open { s.ink } else { s.muted }))
            .child(label)
            .child(pro_icon(
                if is_open {
                    ProIcon::ChevronUp
                } else {
                    ProIcon::ChevronDown
                },
                10.,
                s.faint,
            ))
            .on_press(cx, |wb, win, cx| {
                wb.github_work.repo_picker_open = !wb.github_work.repo_picker_open;
                if wb.github_work.repo_picker_open {
                    let cur = wb
                        .github_work
                        .repo_scope
                        .single_slug()
                        .unwrap_or("")
                        .to_owned();
                    wb.github_work
                        .repo_editor
                        .update(cx, |e, cx| e.set_value(cur, win, cx));
                }
                cx.notify();
            })
            .into_any_element()
    }

    pub(crate) fn render_github_repo_picker_drawer(
        &self,
        is_issues: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.github_work.repo_picker_open {
            return None;
        }
        let loc = self.ui_locale;
        let ed = self.github_work.repo_editor.clone();
        let focus_ed = ed.clone();
        let submit_ed = ed.clone();
        let apply_ed = ed.clone();
        let is_all = self.github_work.repo_scope == GitHubRepoScope::AllRepos;

        let mut repo_chips = div().flex().flex_wrap().items_center().gap(px(5.));
        // All Repositories ("My Work") chip
        repo_chips = repo_chips.child(
            Tactile::soft("gh-pick-all-repos", s)
                .h(px(CTRL_SM_H))
                .px(px(9.))
                .gap(px(5.))
                .lit(is_all)
                .text_size(s.font_size(FS_META))
                .ink(if is_all { s.ink } else { s.muted }, s.ink)
                .child(octicon_repo(12., if is_all { s.ink } else { s.muted }))
                .child(loc.pick("全部仓库 (My Work)", "All Repositories (My Work)"))
                .when(is_all, |b| b.child(octicon_check(11., s.pro.green)))
                .on_press(cx, move |wb, _, cx| {
                    wb.switch_github_repo_scope(GitHubRepoScope::AllRepos, is_issues, cx);
                }),
        );

        for (idx, opt) in self.github_work.available_repos.iter().take(12).enumerate() {
            let slug = opt.slug.clone();
            let active = self
                .github_work
                .repo_scope
                .single_slug()
                .is_some_and(|c| c.eq_ignore_ascii_case(&slug));
            let is_private = opt.is_private;
            let is_local = opt.is_local;
            let open_cnt = opt.open_issues_count;
            repo_chips = repo_chips.child(
                Tactile::soft(("gh-pick-repo", idx), s)
                    .h(px(CTRL_SM_H))
                    .px(px(8.))
                    .gap(px(4.))
                    .lit(active)
                    .font_family(mono_font(cx))
                    .text_size(s.font_size(FS_TAG))
                    .ink(if active { s.ink } else { s.muted }, s.ink)
                    .when(is_private, |b| b.child(octicon_lock(10., s.faint)))
                    .child(slug.clone())
                    .when(is_local, |b| {
                        b.child(
                            div()
                                .px(px(4.))
                                .rounded(px(R_PILL))
                                .bg(s.pro.accent_info.opacity(0.14))
                                .text_size(px(9.5))
                                .text_color(s.pro.accent_info)
                                .child("local"),
                        )
                    })
                    .when(open_cnt > 0, |b| {
                        b.child(
                            div()
                                .font_features(tnum_features())
                                .text_size(px(10.))
                                .text_color(s.faint)
                                .child(open_cnt.to_string()),
                        )
                    })
                    .when(active, |b| b.child(octicon_check(11., s.pro.green)))
                    .on_press(cx, move |wb, _, cx| {
                        wb.switch_github_repo_scope(
                            GitHubRepoScope::SingleRepo(slug.clone()),
                            is_issues,
                            cx,
                        );
                    }),
            );
        }

        Some(
            div()
                .px(px(14.))
                .py(px(10.))
                .border_b_1()
                .border_color(s.line_soft)
                .flex_none()
                .child(
                    card_box(s)
                        .w_full()
                        .p(px(11.))
                        .flex()
                        .flex_col()
                        .gap(px(9.))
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
                                        .gap(px(6.))
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.ink)
                                        .child(octicon_repo(13., s.muted))
                                        .child(loc.pick("切换 GitHub 仓库范围", "Switch GitHub Repository Scope"))
                                        .when_some(
                                            self.signed_in_github_login().map(str::to_owned),
                                            |r, login| {
                                                r.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(R_PILL))
                                                        .bg(s.tray)
                                                        .font_family(mono_font(cx))
                                                        .text_size(s.font_size(FS_TAG))
                                                        .font_weight(FontWeight::NORMAL)
                                                        .text_color(s.muted)
                                                        .child(format!("@{login}")),
                                                )
                                            },
                                        ),
                                )
                                .child(
                                    icon_button_sm("gh-close-repo-picker", ProIcon::Close, "Close", s)
                                        .on_press(cx, |wb, _, cx| {
                                            wb.github_work.repo_picker_open = false;
                                            cx.notify();
                                        }),
                                ),
                        )
                        .child(repo_chips)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("gh-repo-manual-input")
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(CTRL_H))
                                        .px(px(9.))
                                        .rounded(px(R_CTRL))
                                        .bg(s.tray)
                                        .border_1()
                                        .border_color(s.line)
                                        .flex()
                                        .items_center()
                                        .on_click(cx.listener(move |_, _, win, cx| {
                                            focus_ed.update(cx, |e, cx| e.focus(win, cx));
                                        }))
                                        .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, _, cx| {
                                            if ev.keystroke.key == "enter" {
                                                let next = submit_ed.read(cx).value().trim().to_owned();
                                                let scope = if next.is_empty() {
                                                    GitHubRepoScope::AllRepos
                                                } else {
                                                    GitHubRepoScope::SingleRepo(next)
                                                };
                                                wb.switch_github_repo_scope(scope, is_issues, cx);
                                                cx.stop_propagation();
                                            } else if ev.keystroke.key == "escape" {
                                                wb.github_work.repo_picker_open = false;
                                                cx.notify();
                                                cx.stop_propagation();
                                            }
                                        }))
                                        .child(div().flex_1().min_w_0().h(px(20.)).child(ed)),
                                )
                                .child(
                                    soft_button_sm(
                                        "gh-repo-manual-apply",
                                        loc.pick("打开仓库", "Open Repo"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        let next = apply_ed.read(cx).value().trim().to_owned();
                                        let scope = if next.is_empty() {
                                            GitHubRepoScope::AllRepos
                                        } else {
                                            GitHubRepoScope::SingleRepo(next)
                                        };
                                        wb.switch_github_repo_scope(scope, is_issues, cx);
                                    }),
                                ),
                        ),
                ),
        )
    }

    pub(crate) fn render_view_and_sort_controls(
        &self,
        is_issues: bool,
        layout: WorkViewLayout,
        sort: WorkSortOrder,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let view_prefix: &'static str = if is_issues { "gh-iss-view" } else { "gh-pr-view" };
        let sort_id: &'static str = if is_issues {
            "gh-iss-sort-cycle"
        } else {
            "gh-pr-sort-cycle"
        };
        let view_btn = |mode: WorkViewLayout, idx: usize| {
            let active = layout == mode;
            let fg = if active { s.ink } else { s.muted };
            let icon = match mode {
                WorkViewLayout::List => octicon_list(12., fg),
                WorkViewLayout::Table => octicon_table(12., fg),
                WorkViewLayout::Board => octicon_board(12., fg),
            };
            Tactile::soft((view_prefix, idx), s)
                .h(px(CTRL_SM_H))
                .px(px(7.))
                .gap(px(4.))
                .lit(active)
                .text_size(s.font_size(FS_TAG))
                .ink(fg, s.ink)
                .child(icon)
                .child(mode.label(loc))
                .on_press(cx, move |wb, _, cx| {
                    if is_issues {
                        wb.github_work.issue_layout = mode;
                        wb.github_work.issue_table_detail_open = false;
                    } else {
                        wb.github_work.pr_layout = mode;
                        wb.github_work.pr_table_detail_open = false;
                    }
                    cx.notify();
                })
        };

        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .flex_none()
            .child(
                Tactile::soft(sort_id, s)
                    .h(px(CTRL_SM_H))
                    .px(px(8.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_TAG))
                    .ink(s.muted, s.ink)
                    .child(loc.pick("排序:", "Sort:"))
                    .child(div().text_color(s.ink).child(sort.label(loc)))
                    .on_press(cx, move |wb, _, cx| {
                        if is_issues {
                            wb.github_work.issue_sort = wb.github_work.issue_sort.next();
                        } else {
                            wb.github_work.pr_sort = wb.github_work.pr_sort.next();
                        }
                        cx.notify();
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(R_CTRL + 2.))
                    .bg(s.tray)
                    .border_1()
                    .border_color(s.line_soft)
                    .child(view_btn(WorkViewLayout::List, 0))
                    .child(view_btn(WorkViewLayout::Table, 1))
                    .child(view_btn(WorkViewLayout::Board, 2)),
            )
    }

    // ── Live GitHub Write Actions ────────────────────────────────────────────

    pub(crate) fn submit_new_github_issue(
        &mut self,
        title: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.github_work.target_write_repo() else {
            self.notify_toast(
                self.ui_locale
                    .pick("请先选择一个目标 GitHub 仓库", "Select a target GitHub repository first"),
                cx,
            );
            return;
        };
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先在「设置 -> 账号」中登录 GitHub 账号或运行 gh auth login");
                    };
                    create_repo_issue(GITHUB_API_BASE, &repo, &tok, &title, &body)
                })
                .await;
            let _ = weak.update_in(cx, |wb, win, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(created) => {
                        let key = created.key();
                        let num = created.number;
                        wb.github_work.issues.insert(0, created);
                        wb.github_work.selected_issue_key = Some(key);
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

    pub(crate) fn submit_new_github_pr(
        &mut self,
        title: String,
        body: String,
        head: String,
        base: String,
        draft: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.github_work.target_write_repo() else {
            self.notify_toast(
                self.ui_locale
                    .pick("请先选择一个目标 GitHub 仓库", "Select a target GitHub repository first"),
                cx,
            );
            return;
        };
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号或运行 gh auth login");
                    };
                    create_repo_pull_request(
                        GITHUB_API_BASE,
                        &repo,
                        &tok,
                        &title,
                        &body,
                        &head,
                        &base,
                        draft,
                    )
                })
                .await;
            let _ = weak.update_in(cx, |wb, win, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(created) => {
                        let key = created.key();
                        let num = created.number;
                        wb.github_work.pulls.insert(0, created);
                        wb.github_work.selected_pr_key = Some(key.clone());
                        wb.github_work.create_pr_open = false;
                        wb.github_work
                            .create_pr_title_editor
                            .update(cx, |e, cx| e.set_value("", win, cx));
                        wb.github_work
                            .create_pr_body_editor
                            .update(cx, |e, cx| e.set_value("", win, cx));
                        wb.load_github_pr_detail(key.0, key.1, cx);
                        wb.notify_toast(format!("已创建 Pull Request #{num}"), cx);
                    }
                    Err(err) => wb.notify_toast(format!("创建 PR 失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_github_comment(
        &mut self,
        repo: String,
        number: u64,
        body: String,
        is_issue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号或运行 gh auth login");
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

    pub(crate) fn toggle_github_issue_state(
        &mut self,
        repo: String,
        number: u64,
        next_state: &'static str,
        state_reason: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        let repo_for_match = repo.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    update_issue_state_with_reason(
                        GITHUB_API_BASE,
                        &repo,
                        &tok,
                        number,
                        next_state,
                        state_reason,
                    )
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
                            .find(|i| i.repo_slug == repo_for_match && i.number == number)
                        {
                            it.state = next_state.to_owned();
                            it.state_reason = state_reason.map(str::to_owned);
                        }
                        let msg = match (next_state, state_reason) {
                            ("closed", Some("not_planned")) => {
                                format!("已关闭 Issue #{number}（不计划）")
                            }
                            ("closed", _) => format!("已关闭 Issue #{number}（已完成）"),
                            _ => format!("已重新打开 Issue #{number}"),
                        };
                        wb.notify_toast(msg, cx);
                    }
                    Err(err) => wb.notify_toast(format!("更新状态失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn assign_github_issue_to_me(
        &mut self,
        repo: String,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        let known_login = self.signed_in_github_login().map(str::to_owned);
        let repo_match = repo.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    let login = match known_login {
                        Some(l) if !l.is_empty() => l,
                        _ => fetch_authenticated_login(GITHUB_API_BASE, &tok)?,
                    };
                    assign_issue_to_user(GITHUB_API_BASE, &repo, &tok, number, &login)?;
                    Ok::<String, anyhow::Error>(login)
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(login) => {
                        wb.github_work.resolved_login = Some(login.clone());
                        if let Some(it) = wb
                            .github_work
                            .issues
                            .iter_mut()
                            .find(|i| i.repo_slug == repo_match && i.number == number)
                            && !it.assignees.iter().any(|a| a.eq_ignore_ascii_case(&login))
                        {
                            it.assignees.push(login.clone());
                        }
                        wb.notify_toast(format!("已将 Issue #{number} 分配给 @{login}"), cx);
                    }
                    Err(err) => wb.notify_toast(format!("分配失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn mark_github_pr_ready(
        &mut self,
        repo: String,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        let repo_match = repo.clone();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(tok) = resolve_github_api_token(&chat_dir) else {
                        bail!("请先登录 GitHub 账号");
                    };
                    mark_pr_ready_for_review(GITHUB_API_BASE, &repo, &tok, number)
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
                            .find(|p| p.repo_slug == repo_match && p.number == number)
                        {
                            pr.draft = false;
                        }
                        wb.notify_toast(format!("已将 PR #{number} 标记为 Ready for Review"), cx);
                    }
                    Err(err) => wb.notify_toast(format!("标记失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn checkout_github_pr_in_workspace(
        &mut self,
        repo: String,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.effective_workspace_dir();
        self.github_work.action_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { checkout_pr_branch_locally(&workspace, &repo, number) })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.github_work.action_busy = false;
                match res {
                    Ok(branch) => {
                        wb.notify_toast(format!("已在本地检出 PR #{number} ({branch})"), cx);
                    }
                    Err(err) => wb.notify_toast(format!("本地检出失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_github_pr_review(
        &mut self,
        repo: String,
        number: u64,
        decision: PrReviewDecision,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        let msg = body.to_owned();
        let repo_reload = repo.clone();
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
                        wb.load_github_pr_detail(repo_reload, number, cx);
                    }
                    Err(err) => wb.notify_toast(format!("提交审查失败：{err}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn merge_github_pr_now(
        &mut self,
        repo: String,
        number: u64,
        method: PrMergeMethod,
        cx: &mut Context<Self>,
    ) {
        let chat_dir = self.config.chat_dir.clone();
        let repo_match = repo.clone();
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
                            .find(|p| p.repo_slug == repo_match && p.number == number)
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
        GitHubIssueItem, GitHubLabel, GitHubPullItem, IssueFilterTab, PrFilterTab, PrMergeMethod,
        PrReviewDecision, WorkSortOrder, assign_issue_to_user,
        build_copilot_delegate_issue_prompt, build_copilot_review_pr_prompt, create_repo_issue,
        create_repo_pull_request, fetch_pr_check_runs, fetch_pr_commits, fetch_pr_files,
        fetch_pr_reviews, fetch_repo_issues, fetch_repo_pulls, fetch_user_repositories,
        filter_and_sort_issues, filter_and_sort_pulls, filter_issues, filter_pulls,
        markdown::{DiffLineKind, MarkdownBlock, parse_github_markdown, parse_unified_diff},
        merge_pull_request, search_my_work_issues, search_my_work_pulls, submit_pull_review,
        update_issue_state_with_reason,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn issue_and_pr_qualifier_filters_sorting_and_copilot_prompts_work() {
        let issues = vec![
            GitHubIssueItem {
                repo_slug: "acme/kwork".into(),
                number: 42,
                title: "Fix Chinese IME preedit in terminal".into(),
                body: "Hey @leon typing drops chars".into(),
                state: "open".into(),
                state_reason: None,
                author: "leon".into(),
                assignees: vec!["leon".into()],
                labels: vec![GitHubLabel {
                    name: "bug".into(),
                    color: "d73a4a".into(),
                }],
                milestone: Some("v0.2".into()),
                comments_count: 5,
                html_url: "https://github.com/acme/kwork/issues/42".into(),
                created_at: "2026-11-30T10:00:00Z".into(),
                updated_at: "2026-12-01T12:00:00Z".into(),
            },
            GitHubIssueItem {
                repo_slug: "acme/docs".into(),
                number: 18,
                title: "Closed doc cleanup".into(),
                body: String::new(),
                state: "closed".into(),
                state_reason: Some("not_planned".into()),
                author: "alice".into(),
                assignees: Vec::new(),
                labels: vec![GitHubLabel {
                    name: "docs".into(),
                    color: "0075ca".into(),
                }],
                milestone: None,
                comments_count: 12,
                html_url: "https://github.com/acme/docs/issues/18".into(),
                created_at: "2026-11-28T10:00:00Z".into(),
                updated_at: "2026-11-29T10:00:00Z".into(),
            },
        ];

        assert_eq!(filter_issues(&issues, IssueFilterTab::Open, Some("leon"), "").len(), 1);
        assert_eq!(
            filter_issues(&issues, IssueFilterTab::AssignedToMe, Some("leon"), "ime").len(),
            1
        );
        assert_eq!(
            filter_issues(&issues, IssueFilterTab::Mentioned, Some("leon"), "").len(),
            1
        );
        // GitHub search qualifiers override tab state cleanly
        assert_eq!(
            filter_and_sort_issues(
                &issues,
                IssueFilterTab::Open,
                WorkSortOrder::MostCommented,
                Some("leon"),
                "is:closed author:alice label:docs repo:acme/docs"
            )
            .len(),
            1
        );

        let delegate = build_copilot_delegate_issue_prompt("acme/kwork", &issues[0]);
        assert!(delegate.contains("Issue #42"));
        assert!(delegate.contains("Draft Pull Request"));

        let prs = vec![
            GitHubPullItem {
                repo_slug: "acme/kwork".into(),
                number: 101,
                title: "feat: Grok Build Annotate overlay".into(),
                body: "Adds teardrop pins".into(),
                state: "open".into(),
                merged: false,
                draft: true,
                author: "leon".into(),
                assignees: Vec::new(),
                requested_reviewers: vec!["bob".into()],
                head_ref: "feat/annotate".into(),
                head_sha: "abc123".into(),
                base_ref: "main".into(),
                labels: Vec::new(),
                comments_count: 1,
                additions: Some(320),
                deletions: Some(45),
                changed_files: Some(3),
                mergeable_state: Some("clean".into()),
                ci_status: "success".into(),
                html_url: "https://github.com/acme/kwork/pull/101".into(),
                created_at: "2026-12-01T08:00:00Z".into(),
                updated_at: "2026-12-01T12:00:00Z".into(),
            },
            GitHubPullItem {
                repo_slug: "acme/kwork".into(),
                number: 99,
                title: "Merged theme polish".into(),
                body: String::new(),
                state: "closed".into(),
                merged: true,
                draft: false,
                author: "alice".into(),
                assignees: Vec::new(),
                requested_reviewers: Vec::new(),
                head_ref: "fix/theme".into(),
                head_sha: "def456".into(),
                base_ref: "main".into(),
                labels: Vec::new(),
                comments_count: 7,
                additions: Some(12),
                deletions: Some(4),
                changed_files: Some(1),
                mergeable_state: None,
                ci_status: "success".into(),
                html_url: "https://github.com/acme/kwork/pull/99".into(),
                created_at: "2026-11-29T08:00:00Z".into(),
                updated_at: "2026-11-30T08:00:00Z".into(),
            },
        ];

        assert_eq!(filter_pulls(&prs, PrFilterTab::Draft, "annotate").len(), 1);
        assert_eq!(filter_pulls(&prs, PrFilterTab::Merged, "").len(), 1);
        assert_eq!(
            filter_and_sort_pulls(
                &prs,
                PrFilterTab::Open,
                WorkSortOrder::MostCommented,
                Some("leon"),
                "is:merged author:alice"
            )
            .len(),
            1
        );
        let rev = build_copilot_review_pr_prompt("acme/kwork", &prs[0], &[]);
        assert!(rev.contains("Pull Request #101"));
    }

    #[test]
    fn markdown_and_unified_diff_parsers_handle_edge_cases() {
        let md = "<!-- template -->\n# Heading 1\n- [x] Done task\n- [ ] Open task\n> Quoted note\n```rust\nlet x = 1;\n```\nSee **bold** [link](https://example.com) 中文";
        let blocks = parse_github_markdown(md);
        assert!(matches!(blocks[0], MarkdownBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MarkdownBlock::TaskItem { checked: true, .. }));
        assert!(matches!(blocks[2], MarkdownBlock::TaskItem { checked: false, .. }));
        assert!(matches!(blocks[3], MarkdownBlock::Blockquote { .. }));
        assert!(matches!(blocks[4], MarkdownBlock::CodeBlock { .. }));
        assert!(matches!(blocks[5], MarkdownBlock::Paragraph { ref text } if text.contains("bold") && text.contains("link") && text.contains("中文")));

        let patch = "@@ -10,3 +10,4 @@ fn main()\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;";
        let lines = parse_unified_diff(patch);
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].kind, DiffLineKind::Hunk);
        assert_eq!(lines[1].old_line, Some(10));
        assert_eq!(lines[2].kind, DiffLineKind::Del);
        assert_eq!(lines[2].old_line, Some(11));
        assert_eq!(lines[3].kind, DiffLineKind::Add);
        assert_eq!(lines[3].new_line, Some(11));
        assert_eq!(lines[4].new_line, Some(12));
    }

    #[test]
    fn mock_http_e2e_covers_multi_repo_files_checks_reviews_commits_and_mutations() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");

        let server = thread::spawn(move || {
            for _ in 0..15 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("GET /user/repos?") {
                    (
                        "200 OK",
                        r#"[{"full_name":"acme/demo","private":false,"open_issues_count":3},{"full_name":"acme/secret","private":true,"open_issues_count":1}]"#,
                    )
                } else if first_line.starts_with("GET /search/issues?q=is%3Aissue") {
                    (
                        "200 OK",
                        r#"{"items":[{"number":7,"title":"Cross-repo issue","body":"Details","state":"open","user":{"login":"leon"},"assignees":[],"labels":[],"comments":1,"repository_url":"https://api.github.com/repos/acme/demo","html_url":"https://github.com/acme/demo/issues/7","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}]}"#,
                    )
                } else if first_line.starts_with("GET /search/issues?q=is%3Apr") {
                    (
                        "200 OK",
                        r#"{"items":[{"number":12,"title":"Cross-repo PR","body":"Fix","state":"open","draft":true,"user":{"login":"leon"},"assignees":[],"labels":[],"comments":0,"pull_request":{"merged_at":null},"repository_url":"https://api.github.com/repos/acme/demo","html_url":"https://github.com/acme/demo/pull/12","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}]}"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/issues?") {
                    (
                        "200 OK",
                        r#"[{"number":7,"title":"Bug A","body":"Details","state":"open","user":{"login":"leon"},"assignees":[],"labels":[{"name":"bug","color":"d73a4a"}],"comments":1,"html_url":"https://github.com/acme/demo/issues/7","updated_at":"2026-12-01T00:00:00Z"},{"number":8,"title":"PR disguised","state":"open","pull_request":{}}]"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/pulls?") {
                    (
                        "200 OK",
                        r#"[{"number":12,"title":"PR Fix","body":"Fixes #7","state":"open","draft":false,"merged_at":null,"user":{"login":"leon"},"head":{"ref":"fix/a","sha":"111"},"base":{"ref":"main"},"labels":[],"comments":0,"html_url":"https://github.com/acme/demo/pull/12","updated_at":"2026-12-01T00:00:00Z"}]"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/pulls/12/files") {
                    (
                        "200 OK",
                        r#"[{"filename":"src/lib.rs","status":"modified","additions":8,"deletions":2,"changes":10,"patch":"@@ -1,2 +1,3 @@\n fn a() {}\n+fn b() {}"}]"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/commits/111/check-runs") {
                    (
                        "200 OK",
                        r#"{"check_runs":[{"id":9,"name":"cargo test","status":"completed","conclusion":"failure","app":{"name":"GitHub Actions"},"html_url":"https://github.com/acme/demo/runs/9","output":{"title":"1 failed","summary":"unit test failed"},"started_at":"2026-12-01T00:00:00Z","completed_at":"2026-12-01T00:01:25Z"}]}"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/pulls/12/reviews") {
                    (
                        "200 OK",
                        r#"[{"id":5,"state":"APPROVED","body":"Ship it","user":{"login":"reviewer"},"submitted_at":"2026-12-01T00:00:00Z"}]"#,
                    )
                } else if first_line.starts_with("GET /repos/acme/demo/pulls/12/commits") {
                    (
                        "200 OK",
                        r#"[{"sha":"111222333444","commit":{"message":"fix: handle edge case\n\ndetails","author":{"name":"Leon","date":"2026-12-01T00:00:00Z"}},"author":{"login":"leon"},"html_url":"https://github.com/acme/demo/commit/1112223"}] "#,
                    )
                } else if first_line.starts_with("POST /repos/acme/demo/issues ") {
                    (
                        "201 Created",
                        r#"{"number":15,"title":"New Bug","body":"Repro","state":"open","user":{"login":"leon"},"labels":[],"html_url":"https://github.com/acme/demo/issues/15"}"#,
                    )
                } else if first_line.starts_with("PATCH /repos/acme/demo/issues/7") {
                    ("200 OK", r#"{"state":"closed","state_reason":"completed"}"#)
                } else if first_line.starts_with("POST /repos/acme/demo/issues/7/assignees") {
                    ("201 Created", r#"{"assignees":[{"login":"leon"}]}"#)
                } else if first_line.starts_with("POST /repos/acme/demo/pulls ") {
                    (
                        "201 Created",
                        r#"{"number":22,"title":"New PR","body":"Desc","state":"open","draft":true,"user":{"login":"leon"},"head":{"ref":"feat/x","sha":"999"},"base":{"ref":"main"},"labels":[],"html_url":"https://github.com/acme/demo/pull/22"}"#,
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

        let repos = fetch_user_repositories(&base, "tok").unwrap();
        assert_eq!(repos.len(), 2);
        assert!(repos[1].is_private);

        let my_issues = search_my_work_issues(&base, "tok", "leon").unwrap();
        assert_eq!(my_issues.len(), 1);
        assert_eq!(my_issues[0].repo_slug, "acme/demo");

        let my_prs = search_my_work_pulls(&base, "tok", "leon").unwrap();
        assert_eq!(my_prs.len(), 1);
        assert!(my_prs[0].draft);

        let issues = fetch_repo_issues(&base, "acme/demo", Some("tok")).unwrap();
        assert_eq!(issues.len(), 1);
        let pulls = fetch_repo_pulls(&base, "acme/demo", Some("tok")).unwrap();
        assert_eq!(pulls.len(), 1);

        let files = fetch_pr_files(&base, "acme/demo", Some("tok"), 12).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].additions, 8);

        let (ci, checks) = fetch_pr_check_runs(&base, "acme/demo", Some("tok"), "111").unwrap();
        assert_eq!(ci, "failure");
        assert_eq!(checks.len(), 1);

        let reviews = fetch_pr_reviews(&base, "acme/demo", Some("tok"), 12).unwrap();
        assert_eq!(reviews[0].state, "APPROVED");

        let commits = fetch_pr_commits(&base, "acme/demo", Some("tok"), 12).unwrap();
        assert_eq!(commits[0].short_sha, "1112223");

        let created = create_repo_issue(&base, "acme/demo", "tok", "New Bug", "Repro").unwrap();
        assert_eq!(created.number, 15);
        update_issue_state_with_reason(&base, "acme/demo", "tok", 7, "closed", Some("completed"))
            .unwrap();
        assign_issue_to_user(&base, "acme/demo", "tok", 7, "leon").unwrap();
        let created_pr = create_repo_pull_request(
            &base, "acme/demo", "tok", "New PR", "Desc", "feat/x", "main", true,
        )
        .unwrap();
        assert_eq!(created_pr.number, 22);

        submit_pull_review(&base, "acme/demo", "tok", 12, PrReviewDecision::Approve, "LGTM")
            .unwrap();
        merge_pull_request(&base, "acme/demo", "tok", 12, PrMergeMethod::Squash).unwrap();

        server.join().unwrap();
    }
}
