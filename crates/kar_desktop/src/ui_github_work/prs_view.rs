//! GitHub Copilot-parity Pull Requests workspace (`List` / `Table` / `Board`
//! views, 4-tab PR Detail: `Overview` / `Files` with unified hunk diffs &
//! 5-block DiffStat / `Checks` with live check-runs / `Commits`, Create PR
//! drawer, live Ready-for-Review / Checkout / Review / Merge, and Collapsible
//! Right `Details` rail).

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::{
    CheckFilter, GitHubPrReview, GitHubPullItem, GitHubRepoScope, PrDetailTab, PrFilterTab,
    PrMergeMethod, PrReviewDecision, WorkViewLayout, build_copilot_fix_ci_prompt,
    build_copilot_fix_reviews_prompt, build_copilot_review_file_prompt,
    build_copilot_review_pr_prompt, detect_local_git_branch, filter_and_sort_pulls,
    icons::{
        ci_status_icon, format_duration_between, octicon_comment, octicon_commit, octicon_copy,
        octicon_file_diff, octicon_quote, octicon_repo, octicon_sidebar_right, pr_status_icon,
        relative_time_label, render_avatar_badge, render_diffstat_blocks, render_label_pill,
    },
    markdown::{render_github_markdown_body, render_unified_diff_patch},
};
use crate::{
    ui_motion::{
        Tactile, icon_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, ICON_XS, LH_CONTROL, R_CTRL,
        R_PILL, R_XS, StudioPalette, UiLocale, card_box, mono_font, section_heading, sub_card_box,
        tnum_features,
    },
    workbench::KarWorkbench,
};

impl KarWorkbench {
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
        let my_login = self.signed_in_github_login().map(str::to_owned);
        let is_all_repos = self.github_work.repo_scope == GitHubRepoScope::AllRepos;
        let query = self.github_work.pr_search_editor.read(cx).value().to_owned();
        let filtered_owned: Vec<GitHubPullItem> = filter_and_sort_pulls(
            &self.github_work.pulls,
            self.github_work.pr_filter,
            self.github_work.pr_sort,
            my_login.as_deref(),
            &query,
        )
        .into_iter()
        .cloned()
        .collect();

        let selected_pr = self
            .github_work
            .selected_pr_key
            .as_ref()
            .and_then(|k| self.github_work.pulls.iter().find(|p| &p.key() == k))
            .cloned()
            .or_else(|| filtered_owned.first().cloned());

        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.render_github_repo_pill(&s, cx))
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
            .child(
                Tactile::primary("gh-prs-new", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                    .child(loc.pick("新建 PR", "New PR"))
                    .on_press(cx, |wb, win, cx| {
                        wb.github_work.create_pr_open = !wb.github_work.create_pr_open;
                        if wb.github_work.create_pr_open {
                            let ws = wb.effective_workspace_dir();
                            if let Some(br) = detect_local_git_branch(&ws) {
                                wb.github_work
                                    .create_pr_head_editor
                                    .update(cx, |e, cx| {
                                        if e.value().trim().is_empty() {
                                            e.set_value(br, win, cx);
                                        }
                                    });
                            }
                        }
                        cx.notify();
                    }),
            )
            .into_any_element();

        let toolbar = self.workspace_toolbar("Pull Requests", Some(actions), &s, window);
        let repo_picker = self.render_github_repo_picker_drawer(false, &s, cx);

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
                    PrFilterTab::CreatedByMe,
                    PrFilterTab::CreatedByMe.label(loc).to_owned(),
                ),
                (
                    PrFilterTab::Draft,
                    format!("{} {draft_cnt}", PrFilterTab::Draft.label(loc)),
                ),
                (
                    PrFilterTab::Merged,
                    format!("{} {merged_cnt}", PrFilterTab::Merged.label(loc)),
                ),
                (
                    PrFilterTab::Closed,
                    PrFilterTab::Closed.label(loc).to_owned(),
                ),
            ],
            self.github_work.pr_filter,
            &s,
            cx,
            |wb, tab, _, cx| {
                wb.github_work.pr_filter = tab;
                let my_login = wb.signed_in_github_login().map(str::to_owned);
                let first_match = filter_and_sort_pulls(
                    &wb.github_work.pulls,
                    tab,
                    wb.github_work.pr_sort,
                    my_login.as_deref(),
                    "",
                )
                .first()
                .map(|p| p.key());
                if let Some((repo, num)) = first_match {
                    wb.select_and_load_pr(repo, num, false, cx);
                }
                cx.notify();
            },
        );

        let view_controls = self.render_view_and_sort_controls(
            false,
            self.github_work.pr_layout,
            self.github_work.pr_sort,
            &s,
            cx,
        );

        let create_drawer = self.render_create_pr_drawer(&s, cx);

        let body_content: AnyElement = match self.github_work.pr_layout {
            WorkViewLayout::List => {
                let split = avail_w >= 820.;
                let list_col = self.render_prs_master_list(
                    &filtered_owned,
                    selected_pr.as_ref(),
                    is_all_repos,
                    split,
                    &query,
                    &s,
                    cx,
                );
                let detail_area = self.render_pr_detail_with_sidebar(
                    selected_pr.as_ref(),
                    create_drawer,
                    false,
                    avail_w - if split { 364. } else { 0. },
                    &s,
                    cx,
                );
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!split, |d| d.flex_col())
                    .child(list_col)
                    .child(detail_area)
                    .into_any_element()
            }
            WorkViewLayout::Table => {
                if self.github_work.pr_table_detail_open && selected_pr.is_some() {
                    self.render_pr_detail_with_sidebar(
                        selected_pr.as_ref(),
                        create_drawer,
                        true,
                        avail_w,
                        &s,
                        cx,
                    )
                } else {
                    self.render_prs_table_view(
                        &filtered_owned,
                        create_drawer,
                        is_all_repos,
                        avail_w,
                        &query,
                        &s,
                        cx,
                    )
                }
            }
            WorkViewLayout::Board => {
                if self.github_work.pr_table_detail_open && selected_pr.is_some() {
                    self.render_pr_detail_with_sidebar(
                        selected_pr.as_ref(),
                        create_drawer,
                        true,
                        avail_w,
                        &s,
                        cx,
                    )
                } else {
                    self.render_prs_board_view(
                        &filtered_owned,
                        create_drawer,
                        is_all_repos,
                        &query,
                        &s,
                        cx,
                    )
                }
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .when_some(repo_picker, |d, p| d.child(p))
            .child(
                div()
                    .px(px(14.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(filter_tabs)
                    .child(view_controls),
            )
            .child(body_content)
            .into_any_element()
    }

    fn select_and_load_pr(
        &mut self,
        repo: String,
        num: u64,
        open_table_detail: bool,
        cx: &mut Context<Self>,
    ) {
        self.github_work.selected_pr_key = Some((repo.clone(), num));
        if open_table_detail {
            self.github_work.pr_table_detail_open = true;
        }
        self.github_work.pr_detail_tab = PrDetailTab::Overview;
        self.github_work.pr_comments.clear();
        self.github_work.pr_files.clear();
        self.github_work.pr_checks.clear();
        self.github_work.pr_reviews.clear();
        self.github_work.pr_commits.clear();
        self.load_github_pr_detail(repo, num, cx);
    }

    fn render_pr_search_box(
        &self,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let search_ed = self.github_work.pr_search_editor.clone();
        let focus_ed = search_ed.clone();
        let clear_ed = search_ed.clone();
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
            .when(!query.trim().is_empty(), |box_d| {
                box_d.child(
                    icon_button_sm("gh-pr-search-clear", ProIcon::Close, "Clear", s).on_press(
                        cx,
                        move |wb, win, cx| {
                            clear_ed.update(cx, |e, cx| e.set_value("", win, cx));
                            wb.github_work.pr_table_detail_open = false;
                            cx.notify();
                        },
                    ),
                )
            })
    }

    fn render_create_pr_drawer(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.github_work.create_pr_open {
            return None;
        }
        let loc = self.ui_locale;
        let t_ed = self.github_work.create_pr_title_editor.clone();
        let b_ed = self.github_work.create_pr_body_editor.clone();
        let h_ed = self.github_work.create_pr_head_editor.clone();
        let base_ed = self.github_work.create_pr_base_editor.clone();
        let is_draft = self.github_work.create_pr_draft;
        let target_repo = self
            .github_work
            .target_write_repo()
            .unwrap_or_else(|| loc.pick("未选择仓库", "No repo selected").to_owned());

        let focus_t = t_ed.clone();
        let focus_h = h_ed.clone();
        let focus_base = base_ed.clone();

        Some(
            card_box(s)
                .w_full()
                .p(px(13.))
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
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.ink)
                                        .child(loc.pick(
                                            "创建新的 Pull Request",
                                            "Create Pull Request",
                                        )),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(R_PILL))
                                        .bg(s.tray)
                                        .font_family(mono_font(cx))
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(target_repo),
                                ),
                        )
                        .child(
                            icon_button_sm("gh-close-create-pr", ProIcon::Close, "Close", s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.github_work.create_pr_open = false;
                                    cx.notify();
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("gh-create-pr-head-wrap")
                                .flex_1()
                                .min_w(px(180.))
                                .h(px(30.))
                                .px(px(9.))
                                .rounded(px(R_CTRL))
                                .bg(s.tray)
                                .border_1()
                                .border_color(s.line)
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .on_click(cx.listener(move |_, _, win, cx| {
                                    focus_h.update(cx, |e, cx| e.focus(win, cx));
                                }))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.faint)
                                        .child("head:"),
                                )
                                .child(div().flex_1().min_w_0().h(px(20.)).child(h_ed.clone())),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.faint)
                                .child("→"),
                        )
                        .child(
                            div()
                                .id("gh-create-pr-base-wrap")
                                .w(px(170.))
                                .h(px(30.))
                                .px(px(9.))
                                .rounded(px(R_CTRL))
                                .bg(s.tray)
                                .border_1()
                                .border_color(s.line)
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .on_click(cx.listener(move |_, _, win, cx| {
                                    focus_base.update(cx, |e, cx| e.focus(win, cx));
                                }))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.faint)
                                        .child("base:"),
                                )
                                .child(div().flex_1().min_w_0().h(px(20.)).child(base_ed.clone())),
                        ),
                )
                .child(
                    div()
                        .id("gh-create-pr-title-wrap")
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
                        .child(div().flex_1().min_w_0().h(px(20.)).child(t_ed.clone())),
                )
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
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            Tactile::soft("gh-create-pr-draft-toggle", s)
                                .h(px(CTRL_SM_H))
                                .px(px(8.))
                                .gap(px(5.))
                                .lit(is_draft)
                                .text_size(s.font_size(FS_META))
                                .ink(if is_draft { s.ink } else { s.muted }, s.ink)
                                .child(
                                    div()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(if is_draft { s.pro.amber } else { s.pro.green }),
                                )
                                .child(if is_draft {
                                    loc.pick("以 Draft PR 创建", "Create as Draft PR")
                                } else {
                                    loc.pick("以正式 PR 创建", "Ready for review")
                                })
                                .on_press(cx, |wb, _, cx| {
                                    wb.github_work.create_pr_draft =
                                        !wb.github_work.create_pr_draft;
                                    cx.notify();
                                }),
                        )
                        .child(
                            Tactile::primary("gh-submit-create-pr", s)
                                .h(px(CTRL_SM_H))
                                .px(px(11.))
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .disabled(self.github_work.action_busy)
                                .child(loc.pick("创建 Pull Request", "Create Pull Request"))
                                .on_press(cx, move |wb, win, cx| {
                                    let title = t_ed.read(cx).value().trim().to_owned();
                                    let body = b_ed.read(cx).value().trim().to_owned();
                                    let head = h_ed.read(cx).value().trim().to_owned();
                                    let base = base_ed.read(cx).value().trim().to_owned();
                                    if title.is_empty() || head.is_empty() {
                                        wb.notify_toast(
                                            wb.ui_locale.pick(
                                                "请填写 PR 标题和源分支 (head)",
                                                "PR title and head branch are required",
                                            ),
                                            cx,
                                        );
                                        return;
                                    }
                                    let base_eff =
                                        if base.is_empty() { "main".to_owned() } else { base };
                                    wb.submit_new_github_pr(
                                        title,
                                        body,
                                        head,
                                        base_eff,
                                        wb.github_work.create_pr_draft,
                                        win,
                                        cx,
                                    );
                                }),
                        ),
                ),
        )
    }

    fn render_prs_empty_or_error(
        &self,
        loc: UiLocale,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(ref err) = self.github_work.pulls_error {
            return sub_card_box(s)
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.pro.red_ink)
                        .child(err.clone()),
                )
                .child(
                    div().flex().items_center().gap(px(6.)).child(
                        soft_button_sm(
                            "gh-pr-err-my-work",
                            loc.pick("切换到全部仓库 (My Work)", "Switch to All Repos (My Work)"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.switch_github_repo_scope(GitHubRepoScope::AllRepos, false, cx);
                        }),
                    ),
                );
        }
        if self.github_work.pulls_loading {
            return div()
                .p(px(16.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在从 GitHub 加载 Pull Requests…", "Loading Pull Requests…"));
        }
        div()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "当前筛选条件下没有匹配的 PR，可切换仓库或清空搜索条件。",
                        "No pull requests match this filter. Try switching repositories.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        soft_button_sm(
                            "gh-pr-empty-pick-repo",
                            loc.pick("选择仓库…", "Switch repository…"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.github_work.repo_picker_open = true;
                            cx.notify();
                        }),
                    )
                    .child(
                        soft_button_sm(
                            "gh-pr-empty-all-repos",
                            loc.pick("全部仓库 (My Work)", "All Repos (My Work)"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.switch_github_repo_scope(GitHubRepoScope::AllRepos, false, cx);
                        }),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_prs_master_list(
        &self,
        items: &[GitHubPullItem],
        selected: Option<&GitHubPullItem>,
        is_all_repos: bool,
        split: bool,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let mut list_col = div()
            .id("gh-prs-list-scroll")
            .when(split, |d| {
                d.w(px(364.))
                    .flex_none()
                    .h_full()
                    .border_r_1()
                    .border_color(s.line_soft)
            })
            .when(!split, |d| {
                d.w_full()
                    .max_h(px(280.))
                    .border_b_1()
                    .border_color(s.line_soft)
            })
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.render_pr_search_box(query, s, cx));

        if items.is_empty() {
            return list_col.child(self.render_prs_empty_or_error(loc, s, cx));
        }

        for (idx, pr) in items.iter().enumerate() {
            let key = pr.key();
            let is_sel = selected.is_some_and(|sp| sp.key() == key);
            let agent_merge = self.github_work.agent_merge_prs.contains(&key);
            let repo_sel = pr.repo_slug.clone();
            let num_sel = pr.number;
            let pr_for_rev = pr.clone();
            let rel = relative_time_label(&pr.updated_at, loc);

            list_col = list_col.child(
                div()
                    .id(("gh-pr-row", idx))
                    .w_full()
                    .px(px(10.))
                    .py(px(8.5))
                    .rounded(px(R_CTRL))
                    .bg(if is_sel { s.active } else { transparent_black() })
                    .border_1()
                    .border_color(if is_sel { s.line_strong } else { transparent_black() })
                    .hover(|h| h.bg(s.hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        wb.select_and_load_pr(repo_sel.clone(), num_sel, false, cx);
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(7.))
                            .child(div().mt(px(2.5)).flex_none().child(pr_status_icon(
                                &pr.state,
                                pr.draft,
                                pr.merged,
                                13.5,
                                s,
                            )))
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
                    .when(!pr.head_ref.is_empty(), |r| {
                        r.child(
                            div()
                                .pl(px(20.))
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font(cx))
                                        .text_size(px(10.5))
                                        .text_color(s.muted)
                                        .child(format!("{} → {}", pr.head_ref, pr.base_ref)),
                                )
                                .when(pr.ci_status != "unknown", |d| {
                                    d.child(ci_status_icon(&pr.ci_status, 11.5, s))
                                }),
                        )
                    })
                    .child(
                        div()
                            .pl(px(20.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(if is_all_repos && !pr.repo_slug.is_empty() {
                                        format!("{}#{}", pr.repo_slug, pr.number)
                                    } else {
                                        format!("#{}", pr.number)
                                    })
                                    .child(format!("· {} · {rel}", pr.author))
                                    .when(pr.additions.is_some() || pr.deletions.is_some(), |m| {
                                        m.child(
                                            div()
                                                .font_family(mono_font(cx))
                                                .font_features(tnum_features())
                                                .flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .child(
                                                    div()
                                                        .text_color(s.pro.green_ink)
                                                        .child(format!(
                                                            "+{}",
                                                            pr.additions.unwrap_or(0)
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(s.pro.red_ink)
                                                        .child(format!(
                                                            "-{}",
                                                            pr.deletions.unwrap_or(0)
                                                        )),
                                                ),
                                        )
                                    })
                                    .when(pr.comments_count > 0, |m| {
                                        m.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.5))
                                                .font_features(tnum_features())
                                                .child(octicon_comment(10.5, s.faint))
                                                .child(pr.comments_count.to_string()),
                                        )
                                    })
                                    .when(agent_merge, |m| {
                                        m.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(0.5))
                                                .rounded(px(R_PILL))
                                                .bg(s.pro.green_soft)
                                                .text_color(s.pro.green_ink)
                                                .child("Agent Merge"),
                                        )
                                    }),
                            )
                            .child(
                                Tactile::ghost(("gh-pr-row-rev", idx), s)
                                    .h(px(20.))
                                    .px(px(5.))
                                    .gap(px(3.))
                                    .text_size(px(10.5))
                                    .ink(s.faint, s.ink)
                                    .child(pro_icon(ProIcon::Sparkles, 10., s.faint))
                                    .child(loc.pick("审查", "Review"))
                                    .on_press(cx, move |wb, win, cx| {
                                        let prompt = build_copilot_review_pr_prompt(
                                            &pr_for_rev.repo_slug,
                                            &pr_for_rev,
                                            &[],
                                        );
                                        wb.dispatch_copilot_prompt_to_chat(
                                            prompt,
                                            wb.ui_locale.pick(
                                                "已启动 PR AI 代码审查指令",
                                                "Prepared AI PR Review in chat",
                                            ),
                                            win,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            );
        }

        list_col
    }

    #[allow(clippy::too_many_arguments)]
    fn render_prs_table_view(
        &self,
        items: &[GitHubPullItem],
        create_drawer: Option<Div>,
        is_all_repos: bool,
        avail_w: f32,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let wide = avail_w >= 960.;
        let mut wrap = div()
            .id("gh-prs-table-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(self.render_pr_search_box(query, s, cx));

        if items.is_empty() {
            return wrap
                .child(self.render_prs_empty_or_error(loc, s, cx))
                .into_any_element();
        }

        let mut table = card_box(s).w_full().overflow_hidden().flex().flex_col();
        table = table.child(
            div()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .bg(s.tray)
                .border_b_1()
                .border_color(s.line_soft)
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(s.font_size(FS_TAG))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(s.muted)
                .child(div().w(px(22.)).flex_none())
                .child(div().flex_1().min_w_0().child(loc.pick("标题与分支", "Title & Branch")))
                .when(is_all_repos && wide, |r| {
                    r.child(div().w(px(148.)).flex_none().child(loc.pick("仓库", "Repository")))
                })
                .child(div().w(px(108.)).flex_none().child(loc.pick("作者", "Author")))
                .when(wide, |r| {
                    r.child(div().w(px(108.)).flex_none().child(loc.pick("变更 / CI", "Diff / CI")))
                })
                .child(div().w(px(52.)).flex_none().text_right().child(loc.pick("讨论", "Cmts")))
                .child(div().w(px(84.)).flex_none().text_right().child(loc.pick("更新", "Updated")))
                .child(div().w(px(74.)).flex_none()),
        );

        for (idx, pr) in items.iter().enumerate() {
            let repo_sel = pr.repo_slug.clone();
            let num_sel = pr.number;
            let pr_rev = pr.clone();
            let rel = relative_time_label(&pr.updated_at, loc);

            table = table.child(
                div()
                    .id(("gh-pr-tbl-row", idx))
                    .w_full()
                    .px(px(12.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .hover(|h| h.bg(s.hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        wb.select_and_load_pr(repo_sel.clone(), num_sel, true, cx);
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(22.)).flex_none().child(pr_status_icon(
                        &pr.state,
                        pr.draft,
                        pr.merged,
                        14.,
                        s,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_family(mono_font(cx))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(format!("#{}", pr.number)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(pr.title.clone()),
                                    ),
                            )
                            .when(!pr.head_ref.is_empty(), |r| {
                                r.child(
                                    div()
                                        .truncate()
                                        .font_family(mono_font(cx))
                                        .text_size(px(10.5))
                                        .text_color(s.faint)
                                        .child(format!("{} → {}", pr.head_ref, pr.base_ref)),
                                )
                            }),
                    )
                    .when(is_all_repos && wide, |r| {
                        r.child(
                            div()
                                .w(px(148.))
                                .flex_none()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(pr.repo_slug.clone()),
                        )
                    })
                    .child(
                        div()
                            .w(px(108.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(render_avatar_badge(&pr.author, 17., s))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.text)
                                    .child(pr.author.clone()),
                            ),
                    )
                    .when(wide, |r| {
                        r.child(
                            div()
                                .w(px(108.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .when(pr.ci_status != "unknown", |d| {
                                    d.child(ci_status_icon(&pr.ci_status, 12., s))
                                })
                                .when(pr.additions.is_some() || pr.deletions.is_some(), |d| {
                                    d.child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_TAG))
                                            .flex()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .text_color(s.pro.green_ink)
                                                    .child(format!("+{}", pr.additions.unwrap_or(0))),
                                            )
                                            .child(
                                                div()
                                                    .text_color(s.pro.red_ink)
                                                    .child(format!("-{}", pr.deletions.unwrap_or(0))),
                                            ),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .w(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(3.))
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.faint)
                            .child(octicon_comment(11., s.faint))
                            .child(pr.comments_count.to_string()),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .text_right()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(rel),
                    )
                    .child(
                        div().w(px(74.)).flex_none().flex().justify_end().child(
                            soft_button_sm(("gh-pr-tbl-rev", idx), loc.pick("AI 审查", "Review"), s)
                                .on_press(cx, move |wb, win, cx| {
                                    let prompt =
                                        build_copilot_review_pr_prompt(&pr_rev.repo_slug, &pr_rev, &[]);
                                    wb.dispatch_copilot_prompt_to_chat(
                                        prompt,
                                        wb.ui_locale
                                            .pick("已生成 PR 审查任务", "Prepared AI PR Review"),
                                        win,
                                        cx,
                                    );
                                }),
                        ),
                    ),
            );
        }

        wrap = wrap.child(table);
        wrap.into_any_element()
    }

    fn render_prs_board_view(
        &self,
        items: &[GitHubPullItem],
        create_drawer: Option<Div>,
        is_all_repos: bool,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let drafts: Vec<&GitHubPullItem> = items
            .iter()
            .filter(|p| p.state == "open" && p.draft)
            .collect();
        let in_review: Vec<&GitHubPullItem> = items
            .iter()
            .filter(|p| p.state == "open" && !p.draft)
            .collect();
        let done: Vec<&GitHubPullItem> = items
            .iter()
            .filter(|p| p.merged || p.state != "open")
            .collect();

        let render_lane = |lane_id: &'static str,
                           title: &str,
                           accent: Hsla,
                           lane_items: &[&GitHubPullItem],
                           cx: &mut Context<Self>| {
            let mut lane = card_box(s)
                .flex_1()
                .min_w(px(240.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .pb(px(6.))
                        .border_b_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().size(px(8.)).rounded_full().bg(accent))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.ink)
                                        .child(title.to_owned()),
                                ),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(R_PILL))
                                .bg(s.tray)
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(lane_items.len().to_string()),
                        ),
                );
            if lane_items.is_empty() {
                lane = lane.child(
                    div()
                        .py(px(14.))
                        .text_center()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.faint)
                        .child(loc.pick("暂无 PR", "No PRs")),
                );
            } else {
                for (i, pr) in lane_items.iter().enumerate() {
                    let repo = pr.repo_slug.clone();
                    let num = pr.number;
                    let rel = relative_time_label(&pr.updated_at, loc);
                    lane = lane.child(
                        sub_card_box(s)
                            .id((lane_id, i))
                            .w_full()
                            .p(px(9.))
                            .hover(|h| h.bg(s.hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.select_and_load_pr(repo.clone(), num, true, cx);
                                cx.notify();
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(6.))
                                    .child(div().mt(px(2.)).flex_none().child(pr_status_icon(
                                        &pr.state,
                                        pr.draft,
                                        pr.merged,
                                        13.,
                                        s,
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .line_clamp(2)
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(pr.title.clone()),
                                    ),
                            )
                            .when(!pr.head_ref.is_empty(), |c| {
                                c.child(
                                    div()
                                        .truncate()
                                        .font_family(mono_font(cx))
                                        .text_size(px(10.5))
                                        .text_color(s.muted)
                                        .child(format!("{} → {}", pr.head_ref, pr.base_ref)),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(if is_all_repos && !pr.repo_slug.is_empty() {
                                        format!("{}#{}", pr.repo_slug, pr.number)
                                    } else {
                                        format!("#{} · {}", pr.number, pr.author)
                                    })
                                    .child(rel),
                            ),
                    );
                }
            }
            lane
        };

        div()
            .id("gh-prs-board-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(self.render_pr_search_box(query, s, cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(10.))
                    .child(render_lane(
                        "gh-pr-board-draft",
                        loc.pick("草稿 Draft", "Draft"),
                        s.muted,
                        &drafts,
                        cx,
                    ))
                    .child(render_lane(
                        "gh-pr-board-review",
                        loc.pick("待审查 / 合并", "Ready for Review"),
                        s.pro.green,
                        &in_review,
                        cx,
                    ))
                    .child(render_lane(
                        "gh-pr-board-done",
                        loc.pick("已合并 / 关闭", "Merged & Closed"),
                        s.pro.purple,
                        &done,
                        cx,
                    )),
            )
            .into_any_element()
    }

    // ── 4-Tab Pull Request Detail + Collapsible Right Details Sidebar ────────

    fn render_pr_detail_with_sidebar(
        &self,
        selected: Option<&GitHubPullItem>,
        create_drawer: Option<Div>,
        show_back_btn: bool,
        avail_w: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let Some(pr) = selected else {
            return div()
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
                        .child(loc.pick(
                            "选择一个 Pull Request 查看变更文件、Checks、评审讨论与 AI 审查。",
                            "Select a Pull Request to inspect files, checks, reviews, and run AI review.",
                        )),
                )
                .into_any_element();
        };

        let repo = pr.repo_slug.clone();
        let pr_num = pr.number;
        let open_url = pr.html_url.clone();
        let copy_url = open_url.clone();
        let head_copy = pr.head_ref.clone();
        let repo_checkout = repo.clone();
        let show_sidebar = self.github_work.details_sidebar_open && avail_w >= 740.;
        let rel_updated = relative_time_label(&pr.updated_at, loc);

        let (state_lbl, state_bg, state_fg) = if pr.merged {
            ("Merged", s.pro.purple.opacity(0.16), s.pro.purple)
        } else if pr.draft {
            ("Draft", s.tray, s.muted)
        } else if pr.state == "open" {
            ("Open", s.pro.green_soft, s.pro.green_ink)
        } else {
            ("Closed", s.pro.red_soft, s.pro.red_ink)
        };

        let files_count = pr
            .changed_files
            .map(|c| c as usize)
            .unwrap_or(self.github_work.pr_files.len());
        let checks_count = self.github_work.pr_checks.len();
        let commits_count = self.github_work.pr_commits.len();
        let failed_checks_cnt = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| c.normalized_bucket() == "failure")
            .count();

        // Top Breadcrumb & Actions
        let breadcrumb = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .pb(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(show_back_btn, |r| {
                        r.child(
                            soft_button_sm("gh-pr-back-to-view", loc.pick("← 返回列表", "← Back"), s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.github_work.pr_table_detail_open = false;
                                    cx.notify();
                                }),
                        )
                    })
                    .child(octicon_repo(12., s.faint))
                    .child(
                        div()
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(format!("{repo}  ›  #{pr_num}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Tactile::ghost("gh-pr-checkout-local", s)
                            .h(px(CTRL_SM_H))
                            .px(px(6.))
                            .gap(px(4.))
                            .text_size(s.font_size(FS_TAG))
                            .ink(s.muted, s.ink)
                            .disabled(self.github_work.action_busy)
                            .child(pro_icon(ProIcon::GitBranch, 11., s.muted))
                            .child(loc.pick("本地检出", "Checkout"))
                            .on_press(cx, move |wb, _, cx| {
                                wb.checkout_github_pr_in_workspace(repo_checkout.clone(), pr_num, cx);
                            }),
                    )
                    .when(!copy_url.is_empty(), |r| {
                        r.child(
                            Tactile::ghost("gh-pr-copy-link", s)
                                .h(px(CTRL_SM_H))
                                .px(px(6.))
                                .gap(px(4.))
                                .text_size(s.font_size(FS_TAG))
                                .ink(s.muted, s.ink)
                                .child(octicon_copy(11., s.muted))
                                .child(loc.pick("复制链接", "Copy link"))
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_url.clone(),
                                    ));
                                    wb.notify_toast(
                                        wb.ui_locale.pick("已复制 PR 链接", "Copied PR URL"),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .when(!open_url.is_empty(), |r| {
                        let u = open_url.clone();
                        r.child(
                            text_button_sm("gh-pr-ext", "GitHub ↗", s)
                                .on_press(cx, move |_, _, cx| cx.open_url(&u)),
                        )
                    })
                    .child(
                        Tactile::soft("gh-pr-toggle-details-rail", s)
                            .h(px(CTRL_SM_H))
                            .px(px(6.))
                            .lit(self.github_work.details_sidebar_open)
                            .child(octicon_sidebar_right(
                                12.5,
                                if self.github_work.details_sidebar_open {
                                    s.ink
                                } else {
                                    s.muted
                                },
                            ))
                            .on_press(cx, |wb, _, cx| {
                                wb.github_work.details_sidebar_open =
                                    !wb.github_work.details_sidebar_open;
                                cx.notify();
                            }),
                    ),
            );

        // PR Header (Title + Status + Branch Flow + DiffStat)
        let header = div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .text_size(s.font_size(FS_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(pr.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(R_PILL))
                            .bg(state_bg)
                            .flex()
                            .items_center()
                            .gap(px(4.5))
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(state_fg)
                            .child(pr_status_icon(&pr.state, pr.draft, pr.merged, 12., s))
                            .child(state_lbl),
                    )
                    .child(render_avatar_badge(&pr.author, 18., s))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(format!("@{} · {rel_updated}", pr.author)),
                    )
                    .when(!pr.head_ref.is_empty(), |r| {
                        let hc = head_copy.clone();
                        r.child(
                            Tactile::soft("gh-pr-copy-branch", s)
                                .h(px(22.))
                                .px(px(7.))
                                .gap(px(4.))
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_TAG))
                                .ink(s.text, s.ink)
                                .child(format!("{} → {}", pr.head_ref, pr.base_ref))
                                .child(octicon_copy(10., s.faint))
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(hc.clone()));
                                    wb.notify_toast(
                                        wb.ui_locale.pick("已复制源分支名", "Copied head branch"),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .when(pr.additions.is_some() || pr.deletions.is_some(), |r| {
                        let add = pr.additions.unwrap_or(0);
                        let del = pr.deletions.unwrap_or(0);
                        r.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .font_family(mono_font(cx))
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_TAG))
                                .child(div().text_color(s.pro.green_ink).child(format!("+{add}")))
                                .child(div().text_color(s.pro.red_ink).child(format!("-{del}")))
                                .child(render_diffstat_blocks(add, del, s)),
                        )
                    }),
            );

        // 4 Copilot PR Sub-Tabs (`Overview` / `Files` / `Checks` / `Commits`)
        let pr_tab_strip = SelectionStrip::options(
            "gh-pr-detail-tabs",
            loc.pick("PR 视图", "PR views"),
            Group::Tabs,
            [
                (
                    PrDetailTab::Overview,
                    loc.pick("概览 Overview", "Overview").to_owned(),
                ),
                (
                    PrDetailTab::Files,
                    format!("{} ({files_count})", loc.pick("变更文件", "Files")),
                ),
                (
                    PrDetailTab::Checks,
                    if failed_checks_cnt > 0 {
                        format!(
                            "{} ({checks_count} · {failed_checks_cnt}!)",
                            loc.pick("检查", "Checks")
                        )
                    } else {
                        format!("{} ({checks_count})", loc.pick("检查", "Checks"))
                    },
                ),
                (
                    PrDetailTab::Commits,
                    format!("{} ({commits_count})", loc.pick("提交", "Commits")),
                ),
            ],
            self.github_work.pr_detail_tab,
            s,
            cx,
            |wb, tab, _, cx| {
                wb.github_work.pr_detail_tab = tab;
                cx.notify();
            },
        );

        let tab_body: AnyElement = match self.github_work.pr_detail_tab {
            PrDetailTab::Overview => self.render_pr_overview_tab(pr, s, cx),
            PrDetailTab::Files => self.render_pr_files_tab(pr, s, cx),
            PrDetailTab::Checks => self.render_pr_checks_tab(pr, s, cx),
            PrDetailTab::Commits => self.render_pr_commits_tab(s, cx),
        };

        let detail = div()
            .id("gh-pr-detail-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(breadcrumb)
            .child(header)
            .child(
                div()
                    .pb(px(8.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(pr_tab_strip)
                    .when(self.github_work.pr_detail_loading, |r| {
                        r.child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(loc.pick("同步详情中…", "Syncing…")),
                        )
                    }),
            )
            .child(tab_body);

        let right_rail = show_sidebar.then(|| self.render_pr_details_sidebar(pr, s, cx));

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(detail)
            .when_some(right_rail, |r, rail| r.child(rail))
            .into_any_element()
    }

    fn render_pr_overview_tab(
        &self,
        pr: &GitHubPullItem,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let repo = pr.repo_slug.clone();
        let pr_num = pr.number;
        let pr_key = pr.key();
        let agent_merge_on = self.github_work.agent_merge_prs.contains(&pr_key);
        let can_merge = pr.state == "open" && !pr.merged;
        let merge_method = self.github_work.pr_merge_method;

        let pr_for_rev = pr.clone();
        let files_for_rev = self.github_work.pr_files.clone();
        let pr_for_ci = pr.clone();
        let checks_for_ci = self.github_work.pr_checks.clone();
        let pr_for_fb = pr.clone();
        let comments_for_fb = self.github_work.pr_comments.clone();
        let repo_ready = repo.clone();
        let repo_approve = repo.clone();
        let repo_reqchg = repo.clone();
        let repo_merge = repo.clone();
        let repo_comment = repo.clone();
        let c_ed = self.github_work.pr_comment_editor.clone();

        // Checks summary rollup
        let passed_cnt = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| c.normalized_bucket() == "success")
            .count();
        let failed_cnt = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| c.normalized_bucket() == "failure")
            .count();
        let running_cnt = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| c.normalized_bucket() == "pending")
            .count();

        let (ci_headline, ci_status_key) = if failed_cnt > 0 {
            (
                match loc {
                    UiLocale::Zh => format!("{failed_cnt} 项检查失败 · {passed_cnt} 项通过"),
                    UiLocale::En => format!("{failed_cnt} checks failed · {passed_cnt} passed"),
                },
                "failure",
            )
        } else if running_cnt > 0 {
            (
                match loc {
                    UiLocale::Zh => format!("{running_cnt} 项检查运行中 · {passed_cnt} 项通过"),
                    UiLocale::En => format!("{running_cnt} checks running · {passed_cnt} passed"),
                },
                "pending",
            )
        } else if passed_cnt > 0 {
            (
                match loc {
                    UiLocale::Zh => format!("全部 {passed_cnt} 项 CI 检查已通过"),
                    UiLocale::En => format!("All {passed_cnt} checks have passed"),
                },
                "success",
            )
        } else {
            (
                match pr.ci_status.as_str() {
                    "success" => loc.pick("CI 检查通过", "Checks passing").to_owned(),
                    "failure" | "error" => loc.pick("CI 检查失败", "Checks failing").to_owned(),
                    "pending" => loc.pick("CI 检查运行中", "Checks pending").to_owned(),
                    _ => loc.pick("暂未检测到 CI 检查记录", "No checks reported yet").to_owned(),
                },
                pr.ci_status.as_str(),
            )
        };

        // Latest review per reviewer
        let mut latest_reviews: Vec<&GitHubPrReview> = Vec::new();
        for rev in self.github_work.pr_reviews.iter().rev() {
            if !latest_reviews
                .iter()
                .any(|existing| existing.author.eq_ignore_ascii_case(&rev.author))
            {
                latest_reviews.push(rev);
            }
        }
        latest_reviews.reverse();

        // 1. Copilot PR Agent Action Strip
        let copilot_bar = card_box(s)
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
                        Tactile::primary("gh-pr-ai-review", s)
                            .h(px(CTRL_SM_H))
                            .px(px(10.))
                            .gap(px(5.))
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                            .child(loc.pick("AI 多轮代码审查", "AI Review"))
                            .on_press(cx, move |wb, win, cx| {
                                let prompt = build_copilot_review_pr_prompt(
                                    &pr_for_rev.repo_slug,
                                    &pr_for_rev,
                                    &files_for_rev,
                                );
                                wb.dispatch_copilot_prompt_to_chat(
                                    prompt,
                                    wb.ui_locale.pick(
                                        "已启动 PR 多轮审查指令（附带变更文件列表）",
                                        "Prepared AI PR Review with changed files",
                                    ),
                                    win,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        soft_button_sm(
                            "gh-pr-fix-ci",
                            loc.pick("修复失败 CI", "Fix CI failures"),
                            s,
                        )
                        .on_press(cx, move |wb, win, cx| {
                            let prompt = build_copilot_fix_ci_prompt(
                                &pr_for_ci.repo_slug,
                                &pr_for_ci,
                                &checks_for_ci,
                            );
                            wb.dispatch_copilot_prompt_to_chat(
                                prompt,
                                wb.ui_locale.pick(
                                    "已生成 CI 失败根因修复指令",
                                    "Prepared Fix CI prompt in chat",
                                ),
                                win,
                                cx,
                            );
                        }),
                    )
                    .child(
                        soft_button_sm(
                            "gh-pr-fix-reviews",
                            loc.pick("处理评审意见", "Fix unresolved comments"),
                            s,
                        )
                        .on_press(cx, move |wb, win, cx| {
                            let prompt = build_copilot_fix_reviews_prompt(
                                &pr_for_fb.repo_slug,
                                &pr_for_fb,
                                &comments_for_fb,
                            );
                            wb.dispatch_copilot_prompt_to_chat(
                                prompt,
                                wb.ui_locale.pick(
                                    "已生成评审意见修复任务",
                                    "Prepared review-feedback fix prompt",
                                ),
                                win,
                                cx,
                            );
                        }),
                    ),
            )
            .child(
                Tactile::soft("gh-pr-agent-merge-toggle", s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(5.))
                    .lit(agent_merge_on)
                    .text_size(s.font_size(FS_META))
                    .ink(
                        if agent_merge_on {
                            s.pro.green_ink
                        } else {
                            s.muted
                        },
                        s.ink,
                    )
                    .child(div().size(px(6.5)).rounded_full().bg(if agent_merge_on {
                        s.pro.green
                    } else {
                        s.faint
                    }))
                    .child(if agent_merge_on {
                        "Agent Merge: ON"
                    } else {
                        "Agent Merge"
                    })
                    .on_press(cx, move |wb, _, cx| {
                        if !wb.github_work.agent_merge_prs.remove(&pr_key) {
                            wb.github_work.agent_merge_prs.insert(pr_key.clone());
                            wb.notify_toast(
                                wb.ui_locale.pick(
                                    "已开启 Agent Merge：CI 通过且审查批准后自动完成合并流",
                                    "Agent Merge enabled for this PR",
                                ),
                                cx,
                            );
                        }
                        cx.notify();
                    }),
            );

        // 2. Checks & Reviewers + Merge Readiness Card (Copilot Merge Box)
        let mut checks_review_box = card_box(s).w_full().overflow_hidden().flex().flex_col();

        // Checks Row
        checks_review_box = checks_review_box.child(
            div()
                .px(px(13.))
                .py(px(10.))
                .border_b_1()
                .border_color(s.line_soft)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(ci_status_icon(ci_status_key, 15., s))
                        .child(
                            div()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(ci_headline),
                        ),
                )
                .child(
                    div().flex().items_center().gap(px(6.)).child(
                        text_button_sm(
                            "gh-pr-goto-checks",
                            loc.pick("查看 Checks →", "View Checks →"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.github_work.pr_detail_tab = PrDetailTab::Checks;
                            cx.notify();
                        }),
                    ),
                ),
        );

        // Reviewers Row
        let mut rev_pills = div().flex().flex_wrap().items_center().gap(px(6.));
        if latest_reviews.is_empty() && pr.requested_reviewers.is_empty() {
            rev_pills = rev_pills.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("暂无审查记录", "No reviews yet")),
            );
        } else {
            for rev in &latest_reviews {
                let (badge_lbl, badge_bg, badge_fg) = match rev.state.as_str() {
                    "APPROVED" => (loc.pick("已批准", "Approved"), s.pro.green_soft, s.pro.green_ink),
                    "CHANGES_REQUESTED" => (
                        loc.pick("请求修改", "Changes requested"),
                        s.pro.red_soft,
                        s.pro.red_ink,
                    ),
                    _ => (loc.pick("已评论", "Commented"), s.tray, s.muted),
                };
                rev_pills = rev_pills.child(
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(R_PILL))
                        .bg(badge_bg)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(render_avatar_badge(&rev.author, 15., s))
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(badge_fg)
                                .child(format!("@{} · {badge_lbl}", rev.author)),
                        ),
                );
            }
            for req in &pr.requested_reviewers {
                if !latest_reviews
                    .iter()
                    .any(|r| r.author.eq_ignore_ascii_case(req))
                {
                    rev_pills = rev_pills.child(
                        div()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(R_PILL))
                            .bg(s.pro.amber_soft)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(render_avatar_badge(req, 15., s))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.pro.amber_ink)
                                    .child(format!("@{req} · {}", loc.pick("待审查", "Pending"))),
                            ),
                    );
                }
            }
        }

        checks_review_box = checks_review_box.child(
            div()
                .px(px(13.))
                .py(px(10.))
                .when(can_merge, |d| d.border_b_1().border_color(s.line_soft))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(rev_pills)
                .when(can_merge, |r| {
                    r.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                soft_button_sm(
                                    "gh-pr-approve",
                                    loc.pick("批准 Approve", "Approve"),
                                    s,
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
                                    let msg = if note.is_empty() { "LGTM" } else { note.as_str() };
                                    wb.submit_github_pr_review(
                                        repo_approve.clone(),
                                        pr_num,
                                        PrReviewDecision::Approve,
                                        msg,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                soft_button_sm(
                                    "gh-pr-req-changes",
                                    loc.pick("请求修改", "Request changes"),
                                    s,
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
                                        "Please address the review items before merging."
                                    } else {
                                        note.as_str()
                                    };
                                    wb.submit_github_pr_review(
                                        repo_reqchg.clone(),
                                        pr_num,
                                        PrReviewDecision::RequestChanges,
                                        msg,
                                        cx,
                                    );
                                }),
                            ),
                    )
                }),
        );

        // Merge Readiness & Draft→Ready Action Row
        if can_merge {
            checks_review_box = checks_review_box.child(
                div()
                    .px(px(13.))
                    .py(px(10.))
                    .bg(s.tray)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(if pr.draft {
                                        s.muted
                                    } else if failed_cnt > 0
                                        || pr.mergeable_state.as_deref() == Some("dirty")
                                    {
                                        s.pro.red
                                    } else if pr.mergeable_state.as_deref() == Some("blocked") {
                                        s.pro.amber
                                    } else {
                                        s.pro.green
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(if pr.draft {
                                        loc.pick(
                                            "当前为 Draft PR，需先标记 Ready 后才可合并",
                                            "Draft PR — mark ready for review before merging",
                                        )
                                    } else if pr.mergeable_state.as_deref() == Some("dirty") {
                                        loc.pick(
                                            "存在分支合并冲突，请先解决冲突后再合并",
                                            "Merge conflicts must be resolved before merging",
                                        )
                                    } else if failed_cnt > 0 {
                                        loc.pick(
                                            "存在失败的检查项，建议先使用 AI 修复后再合并",
                                            "Some checks failed — consider fixing before merging",
                                        )
                                    } else if pr.mergeable_state.as_deref() == Some("blocked") {
                                        loc.pick(
                                            "受分支保护策略限制，需等待必选审查通过",
                                            "Merging is blocked — waiting on required review or rules",
                                        )
                                    } else {
                                        loc.pick("满足合并条件，可选择策略执行合并", "Ready to merge")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .when(pr.draft, |r| {
                                r.child(
                                    soft_button_sm(
                                        "gh-pr-mark-ready",
                                        loc.pick("标记为 Ready for Review", "Ready for review"),
                                        s,
                                    )
                                    .disabled(self.github_work.action_busy)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.mark_github_pr_ready(repo_ready.clone(), pr_num, cx);
                                    }),
                                )
                            })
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
                                s,
                                cx,
                                |wb, m, _, cx| {
                                    wb.github_work.pr_merge_method = m;
                                    cx.notify();
                                },
                            ))
                            .child(
                                Tactile::primary("gh-pr-merge-now", s)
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
                                            repo_merge.clone(),
                                            pr_num,
                                            merge_method,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            );
        }

        // 3. Formatted Markdown Description + Conversation & Inline Review Comments
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(copilot_bar)
            .child(checks_review_box)
            .child(card_box(s).w_full().p(px(15.)).child(
                render_github_markdown_body(
                    &pr.body,
                    loc.pick("（该 Pull Request 暂无正文说明）", "No description provided."),
                    s,
                    cx,
                ),
            ))
            .child(section_heading(
                loc.pick("评审与讨论动态", "Comments and review threads"),
                Some(self.github_work.pr_comments.len()),
                s,
            ));

        if self.github_work.pr_comments.is_empty() {
            col = col.child(
                div()
                    .py(px(4.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.faint)
                    .child(loc.pick("暂无评论或行内评审意见。", "No comments or review threads yet.")),
            );
        } else {
            for (c_idx, cm) in self.github_work.pr_comments.iter().enumerate() {
                let cm_rel = relative_time_label(&cm.created_at, loc);
                let quote_body: String = cm
                    .body
                    .lines()
                    .take(4)
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let quote_author = cm.author.clone();

                col = col.child(
                    sub_card_box(s)
                        .w_full()
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(7.))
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
                                        .child(render_avatar_badge(&cm.author, 18., s))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(s.ink)
                                                .child(format!("@{}", cm.author)),
                                        )
                                        .when_some(cm.path.as_ref(), |r, path| {
                                            let loc_txt = match cm.line {
                                                Some(l) => format!("{path}:{l}"),
                                                None => path.clone(),
                                            };
                                            r.child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(R_XS))
                                                    .bg(s.pro.accent_info.opacity(0.14))
                                                    .font_family(mono_font(cx))
                                                    .text_size(px(10.5))
                                                    .text_color(s.pro.accent_info)
                                                    .child(loc_txt),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(cm_rel),
                                        ),
                                )
                                .child(
                                    Tactile::ghost(("gh-pr-quote", c_idx), s)
                                        .h(px(22.))
                                        .px(px(6.))
                                        .gap(px(3.))
                                        .text_size(s.font_size(FS_TAG))
                                        .ink(s.faint, s.ink)
                                        .child(octicon_quote(10.5, s.faint))
                                        .child(loc.pick("引用", "Quote"))
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.github_work.pr_comment_editor.update(
                                                cx,
                                                |ed, cx| {
                                                    let cur = ed.value().trim().to_owned();
                                                    let snippet = format!(
                                                        "@{quote_author}\n{quote_body}\n\n"
                                                    );
                                                    let next = if cur.is_empty() {
                                                        snippet
                                                    } else {
                                                        format!("{cur}\n\n{snippet}")
                                                    };
                                                    ed.set_value(next, win, cx);
                                                    ed.focus(win, cx);
                                                },
                                            );
                                            cx.notify();
                                        }),
                                ),
                        )
                        .child(render_github_markdown_body(&cm.body, "", s, cx)),
                );
            }
        }

        // Inline Comment / Review Composer
        col = col.child(
            card_box(s)
                .w_full()
                .p(px(11.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().min_h(px(52.)).child(c_ed.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(loc.pick(
                                    "评论框内容也会作为 Approve / Request changes 附言",
                                    "Also used as review body for Approve / Request changes",
                                )),
                        )
                        .child(
                            Tactile::primary("gh-pr-post-comment", s)
                                .h(px(CTRL_SM_H))
                                .px(px(11.))
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .disabled(self.github_work.action_busy)
                                .child(loc.pick("发表评论", "Add Comment"))
                                .on_press(cx, move |wb, win, cx| {
                                    let text = c_ed.read(cx).value().trim().to_owned();
                                    if !text.is_empty() {
                                        wb.submit_github_comment(
                                            repo_comment.clone(),
                                            pr_num,
                                            text,
                                            false,
                                            win,
                                            cx,
                                        );
                                    }
                                }),
                        ),
                ),
        );

        col.into_any_element()
    }

    // ── PR Tab 2: Files Changed (Unified Hunk Diffs + 5-Block DiffStat) ──────

    fn render_pr_files_tab(
        &self,
        pr: &GitHubPullItem,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        if self.github_work.pr_detail_loading && self.github_work.pr_files.is_empty() {
            return div()
                .py(px(18.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在加载变更文件与 Diff…", "Loading files and diffs…"))
                .into_any_element();
        }
        if self.github_work.pr_files.is_empty() {
            return card_box(s)
                .p(px(16.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("该 PR 暂无可展示的文件变更。", "No changed files available."))
                .into_any_element();
        }

        let total_add: u64 = self.github_work.pr_files.iter().map(|f| f.additions).sum();
        let total_del: u64 = self.github_work.pr_files.iter().map(|f| f.deletions).sum();
        let all_collapsed =
            self.github_work.collapsed_pr_files.len() == self.github_work.pr_files.len();

        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(octicon_file_diff(13., s.muted))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(format!(
                                        "{} {}",
                                        self.github_work.pr_files.len(),
                                        loc.pick("个变更文件", "files changed")
                                    )),
                            )
                            .child(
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
                                            .child(format!("+{total_add}")),
                                    )
                                    .child(
                                        div()
                                            .text_color(s.pro.red_ink)
                                            .child(format!("-{total_del}")),
                                    )
                                    .child(render_diffstat_blocks(total_add, total_del, s)),
                            ),
                    )
                    .child(
                        soft_button_sm(
                            "gh-pr-files-toggle-all",
                            if all_collapsed {
                                loc.pick("全部展开", "Expand all")
                            } else {
                                loc.pick("全部折叠", "Collapse all")
                            },
                            s,
                        )
                        .on_press(cx, move |wb, _, cx| {
                            if all_collapsed {
                                wb.github_work.collapsed_pr_files.clear();
                            } else {
                                wb.github_work.collapsed_pr_files = wb
                                    .github_work
                                    .pr_files
                                    .iter()
                                    .map(|f| f.filename.clone())
                                    .collect();
                            }
                            cx.notify();
                        }),
                    ),
            );

        for (idx, file) in self.github_work.pr_files.iter().enumerate() {
            let collapsed = self
                .github_work
                .collapsed_pr_files
                .contains(&file.filename);
            let fname_toggle = file.filename.clone();
            let pr_clone = pr.clone();
            let file_clone = file.clone();

            let (st_ch, st_bg, st_fg) = match file.status.as_str() {
                "added" => ("A", s.pro.green_soft, s.pro.green_ink),
                "removed" => ("D", s.pro.red_soft, s.pro.red_ink),
                "renamed" => ("R", s.pro.accent_info.opacity(0.16), s.pro.accent_info),
                _ => ("M", s.pro.amber_soft, s.pro.amber_ink),
            };

            let mut card = card_box(s).w_full().overflow_hidden().flex().flex_col();
            card = card.child(
                div()
                    .id(("gh-pr-file-hdr", idx))
                    .w_full()
                    .px(px(11.))
                    .py(px(8.))
                    .bg(s.tray)
                    .when(!collapsed, |d| d.border_b_1().border_color(s.line_soft))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(("gh-pr-file-toggle", idx))
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                if !wb.github_work.collapsed_pr_files.remove(&fname_toggle) {
                                    wb.github_work
                                        .collapsed_pr_files
                                        .insert(fname_toggle.clone());
                                }
                                cx.notify();
                            }))
                            .child(pro_icon(
                                if collapsed {
                                    ProIcon::ChevronRight
                                } else {
                                    ProIcon::ChevronDown
                                },
                                11.,
                                s.muted,
                            ))
                            .child(
                                div()
                                    .size(px(17.))
                                    .flex_none()
                                    .rounded(px(R_XS))
                                    .bg(st_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(mono_font(cx))
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(st_fg)
                                    .child(st_ch),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(file.filename.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .flex_none()
                            .child(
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
                                            .child(format!("+{}", file.additions)),
                                    )
                                    .child(
                                        div()
                                            .text_color(s.pro.red_ink)
                                            .child(format!("-{}", file.deletions)),
                                    )
                                    .child(render_diffstat_blocks(
                                        file.additions,
                                        file.deletions,
                                        s,
                                    )),
                            )
                            .child(
                                Tactile::ghost(("gh-pr-file-ai-rev", idx), s)
                                    .h(px(22.))
                                    .px(px(6.))
                                    .gap(px(3.))
                                    .text_size(s.font_size(FS_TAG))
                                    .ink(s.muted, s.ink)
                                    .child(pro_icon(ProIcon::Sparkles, 10., s.muted))
                                    .child(loc.pick("AI 审查", "AI Review"))
                                    .on_press(cx, move |wb, win, cx| {
                                        let prompt = build_copilot_review_file_prompt(
                                            &pr_clone.repo_slug,
                                            &pr_clone,
                                            &file_clone,
                                        );
                                        wb.dispatch_copilot_prompt_to_chat(
                                            prompt,
                                            wb.ui_locale.pick(
                                                "已生成单文件 Diff 审查指令",
                                                "Prepared single-file AI review",
                                            ),
                                            win,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            );

            if !collapsed {
                card = card.child(render_unified_diff_patch(
                    &file.patch,
                    loc.pick(
                        "（二进制文件或超大差异未返回文本 Patch，可在 GitHub 查看）",
                        "(Binary file or large patch omitted by GitHub API)",
                    ),
                    s,
                    cx,
                ));
            }
            col = col.child(card);
        }

        col.into_any_element()
    }

    // ── PR Tab 3: Checks (Live GitHub Actions / Check Runs) ──────────────────

    fn render_pr_checks_tab(
        &self,
        pr: &GitHubPullItem,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        if self.github_work.pr_detail_loading && self.github_work.pr_checks.is_empty() {
            return div()
                .py(px(18.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在加载 CI 检查项…", "Loading checks…"))
                .into_any_element();
        }

        let failed_cnt = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| c.normalized_bucket() == "failure")
            .count();
        let pr_for_fix = pr.clone();
        let checks_for_fix = self.github_work.pr_checks.clone();

        let filter_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(SelectionStrip::options(
                "gh-pr-checks-filter",
                "Checks filter",
                Group::Choices,
                [
                    (CheckFilter::All, CheckFilter::All.label(loc)),
                    (CheckFilter::Failed, CheckFilter::Failed.label(loc)),
                    (CheckFilter::Running, CheckFilter::Running.label(loc)),
                    (CheckFilter::Passed, CheckFilter::Passed.label(loc)),
                ],
                self.github_work.pr_check_filter,
                s,
                cx,
                |wb, f, _, cx| {
                    wb.github_work.pr_check_filter = f;
                    cx.notify();
                },
            ))
            .when(failed_cnt > 0, |r| {
                r.child(
                    Tactile::primary("gh-pr-checks-ai-fix", s)
                        .h(px(CTRL_SM_H))
                        .px(px(10.))
                        .gap(px(5.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                        .child(loc.pick("一键 AI 修复失败检查", "Fix failing checks with AI"))
                        .on_press(cx, move |wb, win, cx| {
                            let prompt = build_copilot_fix_ci_prompt(
                                &pr_for_fix.repo_slug,
                                &pr_for_fix,
                                &checks_for_fix,
                            );
                            wb.dispatch_copilot_prompt_to_chat(
                                prompt,
                                wb.ui_locale.pick(
                                    "已收集失败 CI 详情并生成修复任务",
                                    "Prepared Fix CI prompt in chat",
                                ),
                                win,
                                cx,
                            );
                        }),
                )
            });

        let filtered: Vec<_> = self
            .github_work
            .pr_checks
            .iter()
            .filter(|c| match self.github_work.pr_check_filter {
                CheckFilter::All => true,
                CheckFilter::Failed => c.normalized_bucket() == "failure",
                CheckFilter::Running => c.normalized_bucket() == "pending",
                CheckFilter::Passed => c.normalized_bucket() == "success",
            })
            .collect();

        let col = div().w_full().flex().flex_col().gap(px(10.)).child(filter_bar);
        if filtered.is_empty() {
            return col
                .child(
                    card_box(s)
                        .p(px(16.))
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(if self.github_work.pr_checks.is_empty() {
                            loc.pick("该 PR 暂无 GitHub Actions / Check Runs 记录。", "No check runs reported for this PR.")
                        } else {
                            loc.pick("当前筛选状态下没有匹配的检查项。", "No checks match this filter.")
                        }),
                )
                .into_any_element();
        }

        let mut list = card_box(s).w_full().overflow_hidden().flex().flex_col();
        for (idx, chk) in filtered.iter().enumerate() {
            let bucket = chk.normalized_bucket();
            let dur = format_duration_between(&chk.started_at, &chk.completed_at);
            let url = chk.details_url.clone();
            let status_txt = if !chk.conclusion.is_empty() {
                chk.conclusion.clone()
            } else {
                chk.status.clone()
            };
            list = list.child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(div().mt(px(2.)).flex_none().child(ci_status_icon(bucket, 14., s)))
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
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_CONTROL))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(s.ink)
                                                    .child(chk.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.5))
                                                    .py(px(1.))
                                                    .rounded(px(R_PILL))
                                                    .bg(s.tray)
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.muted)
                                                    .child(chk.app_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.faint)
                                                    .child(status_txt),
                                            ),
                                    )
                                    .when(!chk.title.trim().is_empty() || !chk.summary.trim().is_empty(), |d| {
                                        let preview = if !chk.title.trim().is_empty() {
                                            chk.title.trim().to_owned()
                                        } else {
                                            chk.summary
                                                .lines()
                                                .take(2)
                                                .collect::<Vec<_>>()
                                                .join(" ")
                                        };
                                        d.child(
                                            div()
                                                .line_clamp(2)
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .child(preview),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_none()
                            .when_some(dur, |r, d_str| {
                                r.child(
                                    div()
                                        .font_family(mono_font(cx))
                                        .font_features(tnum_features())
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.faint)
                                        .child(d_str),
                                )
                            })
                            .when(!url.is_empty(), |r| {
                                r.child(
                                    text_button_sm(
                                        ("gh-chk-logs", idx),
                                        loc.pick("日志 ↗", "Logs ↗"),
                                        s,
                                    )
                                    .on_press(cx, move |_, _, cx| cx.open_url(&url)),
                                )
                            }),
                    ),
            );
        }

        col.child(list).into_any_element()
    }

    // ── PR Tab 4: Commits ────────────────────────────────────────────────────

    fn render_pr_commits_tab(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let loc = self.ui_locale;
        if self.github_work.pr_detail_loading && self.github_work.pr_commits.is_empty() {
            return div()
                .py(px(18.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在加载提交记录…", "Loading commits…"))
                .into_any_element();
        }
        if self.github_work.pr_commits.is_empty() {
            return card_box(s)
                .p(px(16.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("暂无提交记录。", "No commits found."))
                .into_any_element();
        }

        let mut list = card_box(s).w_full().overflow_hidden().flex().flex_col();
        for (idx, cm) in self.github_work.pr_commits.iter().enumerate() {
            let rel = relative_time_label(&cm.committed_at, loc);
            let sha_copy = cm.sha.clone();
            let url = cm.html_url.clone();
            list = list.child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(s.line_soft)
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
                            .gap(px(8.))
                            .child(octicon_commit(13.5, s.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(cm.message_headline.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(render_avatar_badge(&cm.author, 15., s))
                                            .child(format!("{} · {rel}", cm.author)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .flex_none()
                            .child(
                                Tactile::soft(("gh-pr-commit-sha", idx), s)
                                    .h(px(22.))
                                    .px(px(7.))
                                    .gap(px(4.))
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_TAG))
                                    .ink(s.text, s.ink)
                                    .child(cm.short_sha.clone())
                                    .child(octicon_copy(10., s.faint))
                                    .on_press(cx, move |wb, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            sha_copy.clone(),
                                        ));
                                        wb.notify_toast(
                                            wb.ui_locale
                                                .pick("已复制 Commit SHA", "Copied commit hash"),
                                            cx,
                                        );
                                    }),
                            )
                            .when(!url.is_empty(), |r| {
                                r.child(
                                    text_button_sm(("gh-pr-commit-ext", idx), "↗", s)
                                        .on_press(cx, move |_, _, cx| cx.open_url(&url)),
                                )
                            }),
                    ),
            );
        }

        list.into_any_element()
    }

    // ── Collapsible Right Details Sidebar for Pull Requests ──────────────────

    fn render_pr_details_sidebar(
        &self,
        pr: &GitHubPullItem,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let repo_co = pr.repo_slug.clone();
        let num = pr.number;
        let add = pr.additions.unwrap_or(0);
        let del = pr.deletions.unwrap_or(0);
        let files_n = pr
            .changed_files
            .map(|c| c as usize)
            .unwrap_or(self.github_work.pr_files.len());

        let meta_section = |title: &str, body: AnyElement| {
            div()
                .pb(px(11.))
                .border_b_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(title.to_owned()),
                )
                .child(body)
        };

        // Reviewers section
        let mut latest_reviews: Vec<&GitHubPrReview> = Vec::new();
        for rev in self.github_work.pr_reviews.iter().rev() {
            if !latest_reviews
                .iter()
                .any(|e| e.author.eq_ignore_ascii_case(&rev.author))
            {
                latest_reviews.push(rev);
            }
        }
        latest_reviews.reverse();

        let reviewers_body = if latest_reviews.is_empty() && pr.requested_reviewers.is_empty() {
            div()
                .text_size(s.font_size(FS_META))
                .text_color(s.faint)
                .child(loc.pick("暂无审查人", "No reviewers"))
                .into_any_element()
        } else {
            let mut rcol = div().flex().flex_col().gap(px(5.));
            for r in &latest_reviews {
                let (dot_col, tag) = match r.state.as_str() {
                    "APPROVED" => (s.pro.green, "✓"),
                    "CHANGES_REQUESTED" => (s.pro.red, "!"),
                    _ => (s.muted, "·"),
                };
                rcol = rcol.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(render_avatar_badge(&r.author, 17., s))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.text)
                                        .child(format!("@{}", r.author)),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(s.font_size(FS_TAG))
                                .font_weight(FontWeight::BOLD)
                                .text_color(dot_col)
                                .child(tag),
                        ),
                );
            }
            for req in &pr.requested_reviewers {
                if !latest_reviews
                    .iter()
                    .any(|r| r.author.eq_ignore_ascii_case(req))
                {
                    rcol = rcol.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(render_avatar_badge(req, 17., s))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(format!("@{req}")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.pro.amber_ink)
                                    .child("…"),
                            ),
                    );
                }
            }
            rcol.into_any_element()
        };

        // Assignees
        let assignees_body = if pr.assignees.is_empty() {
            div()
                .text_size(s.font_size(FS_META))
                .text_color(s.faint)
                .child(loc.pick("暂无负责人", "No assignees"))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(pr.assignees.iter().map(|a| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(render_avatar_badge(a, 17., s))
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.text)
                                .child(format!("@{a}")),
                        )
                }))
                .into_any_element()
        };

        // Labels
        let labels_body = if pr.labels.is_empty() {
            div()
                .text_size(s.font_size(FS_META))
                .text_color(s.faint)
                .child(loc.pick("无标签", "No labels"))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(
                    pr.labels
                        .iter()
                        .map(|l| render_label_pill(&l.name, &l.color, false, s)),
                )
                .into_any_element()
        };

        // Diff Stat
        let changes_body = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_family(mono_font(cx))
                    .font_features(tnum_features())
                    .text_size(s.font_size(FS_META))
                    .child(div().text_color(s.pro.green_ink).child(format!("+{add}")))
                    .child(div().text_color(s.pro.red_ink).child(format!("-{del}")))
                    .child(render_diffstat_blocks(add, del, s)),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.muted)
                    .child(format!("{files_n} {}", loc.pick("个变更文件", "files changed"))),
            )
            .into_any_element();

        // Branches & Local Checkout
        let branches_body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .font_family(mono_font(cx))
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.text)
                    .child(if pr.head_ref.is_empty() {
                        "—".to_owned()
                    } else {
                        format!("{} → {}", pr.head_ref, pr.base_ref)
                    }),
            )
            .when_some(pr.mergeable_state.as_ref(), |d, ms| {
                d.child(
                    div()
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.muted)
                        .child(format!("mergeable: {ms}")),
                )
            })
            .child(
                soft_button_sm(
                    "gh-pr-rail-checkout",
                    loc.pick("在本地工作区检出", "Checkout locally"),
                    s,
                )
                .disabled(self.github_work.action_busy)
                .on_press(cx, move |wb, _, cx| {
                    wb.checkout_github_pr_in_workspace(repo_co.clone(), num, cx);
                }),
            )
            .into_any_element();

        div()
            .id("gh-pr-details-sidebar")
            .w(px(244.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(s.line_soft)
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(meta_section(loc.pick("审查人", "Reviewers"), reviewers_body))
            .child(meta_section(loc.pick("负责人", "Assignees"), assignees_body))
            .child(meta_section(loc.pick("标签", "Labels"), labels_body))
            .child(meta_section(loc.pick("代码变更", "Changes"), changes_body))
            .child(meta_section(loc.pick("分支与检出", "Branches"), branches_body))
    }
}
