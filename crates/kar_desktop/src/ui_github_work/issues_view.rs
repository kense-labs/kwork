//! GitHub Copilot-parity Issues workspace (`List` / `Table` / `Board` views,
//! GitHub search qualifiers, formatted GFM Markdown descriptions, Quote Reply,
//! Close-with-reason, live Assign-to-me, and Collapsible Right `Details` rail).

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::{
    GitHubIssueItem, GitHubRepoScope, IssueFilterTab, WorkViewLayout,
    build_copilot_delegate_issue_prompt, build_copilot_triage_issue_prompt,
    filter_and_sort_issues,
    icons::{
        issue_status_icon, octicon_comment, octicon_copy, octicon_quote, octicon_repo,
        octicon_sidebar_right, relative_time_label, render_avatar_badge, render_label_pill,
    },
    markdown::render_github_markdown_body,
};
use crate::{
    ui_motion::{
        Tactile, icon_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, ICON_XS, LH_CONTROL, R_CTRL,
        R_PILL, StudioPalette, UiLocale, card_box, mono_font, section_heading, sub_card_box,
        tnum_features,
    },
    workbench::KarWorkbench,
};

impl KarWorkbench {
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
        let is_all_repos = self.github_work.repo_scope == GitHubRepoScope::AllRepos;
        let query = self
            .github_work
            .issue_search_editor
            .read(cx)
            .value()
            .to_owned();
        let filtered_owned: Vec<GitHubIssueItem> = filter_and_sort_issues(
            &self.github_work.issues,
            self.github_work.issue_filter,
            self.github_work.issue_sort,
            my_login.as_deref(),
            &query,
        )
        .into_iter()
        .cloned()
        .collect();

        let selected_issue = self
            .github_work
            .selected_issue_key
            .as_ref()
            .and_then(|k| self.github_work.issues.iter().find(|i| &i.key() == k))
            .cloned()
            .or_else(|| filtered_owned.first().cloned());

        // Toolbar actions
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.render_github_repo_pill(&s, cx))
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
        let repo_picker = self.render_github_repo_picker_drawer(true, &s, cx);

        // Filter counts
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
                    IssueFilterTab::Mentioned,
                    IssueFilterTab::Mentioned.label(loc).to_owned(),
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
                let first_match = filter_and_sort_issues(
                    &wb.github_work.issues,
                    tab,
                    wb.github_work.issue_sort,
                    my_login.as_deref(),
                    "",
                )
                .first()
                .map(|i| i.key());
                if let Some((repo, num)) = first_match {
                    wb.github_work.selected_issue_key = Some((repo.clone(), num));
                    wb.github_work.issue_comments.clear();
                    wb.load_github_issue_detail(repo, num, cx);
                }
                cx.notify();
            },
        );

        let view_controls = self.render_view_and_sort_controls(
            true,
            self.github_work.issue_layout,
            self.github_work.issue_sort,
            &s,
            cx,
        );

        let create_drawer = self.render_create_issue_drawer(&s, cx);

        let body_content: AnyElement = match self.github_work.issue_layout {
            WorkViewLayout::List => {
                let split = avail_w >= 820.;
                let list_col = self.render_issues_master_list(
                    &filtered_owned,
                    selected_issue.as_ref(),
                    is_all_repos,
                    split,
                    &query,
                    &s,
                    cx,
                );
                let detail_area = self.render_issue_detail_with_sidebar(
                    selected_issue.as_ref(),
                    create_drawer,
                    false,
                    avail_w - if split { 356. } else { 0. },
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
                if self.github_work.issue_table_detail_open && selected_issue.is_some() {
                    self.render_issue_detail_with_sidebar(
                        selected_issue.as_ref(),
                        create_drawer,
                        true,
                        avail_w,
                        &s,
                        cx,
                    )
                } else {
                    self.render_issues_table_view(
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
                if self.github_work.issue_table_detail_open && selected_issue.is_some() {
                    self.render_issue_detail_with_sidebar(
                        selected_issue.as_ref(),
                        create_drawer,
                        true,
                        avail_w,
                        &s,
                        cx,
                    )
                } else {
                    self.render_issues_board_view(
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

    fn render_issue_search_box(
        &self,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let search_ed = self.github_work.issue_search_editor.clone();
        let focus_ed = search_ed.clone();
        let clear_ed = search_ed.clone();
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
            .when(!query.trim().is_empty(), |box_d| {
                box_d.child(
                    icon_button_sm("gh-issue-search-clear", ProIcon::Close, "Clear", s).on_press(
                        cx,
                        move |wb, win, cx| {
                            clear_ed.update(cx, |e, cx| e.set_value("", win, cx));
                            wb.github_work.issue_table_detail_open = false;
                            cx.notify();
                        },
                    ),
                )
            })
    }

    fn render_create_issue_drawer(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.github_work.create_issue_open {
            return None;
        }
        let loc = self.ui_locale;
        let t_ed = self.github_work.create_issue_title_editor.clone();
        let b_ed = self.github_work.create_issue_body_editor.clone();
        let target_repo = self
            .github_work
            .target_write_repo()
            .unwrap_or_else(|| loc.pick("未选择仓库", "No repo selected").to_owned());
        let focus_t = t_ed.clone();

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
                                        .child(loc.pick("创建新的 GitHub Issue", "Create GitHub Issue")),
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
                            icon_button_sm("gh-close-create-issue", ProIcon::Close, "Close", s)
                                .on_press(cx, |wb, _, cx| {
                                    wb.github_work.create_issue_open = false;
                                    cx.notify();
                                }),
                        ),
                )
                .child(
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
                        .child(div().flex_1().min_w_0().h(px(20.)).child(t_ed.clone())),
                )
                .child(
                    div()
                        .min_h(px(68.))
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
                            Tactile::primary("gh-submit-create-issue", s)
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
                                            wb.ui_locale
                                                .pick("请填写 Issue 标题", "Issue title required"),
                                            cx,
                                        );
                                        return;
                                    }
                                    wb.submit_new_github_issue(title, body, win, cx);
                                }),
                        ),
                ),
        )
    }

    fn render_issues_empty_or_error(
        &self,
        loc: UiLocale,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(ref err) = self.github_work.issues_error {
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
                            "gh-issue-err-my-work",
                            loc.pick("切换到全部仓库 (My Work)", "Switch to All Repos (My Work)"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.switch_github_repo_scope(GitHubRepoScope::AllRepos, true, cx);
                        }),
                    ),
                );
        }
        if self.github_work.issues_loading {
            return div()
                .p(px(16.))
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child(loc.pick("正在从 GitHub 加载 Issues…", "Loading GitHub Issues…"));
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
                        "当前筛选条件下没有匹配的 Issue，可切换仓库或清空搜索条件。",
                        "No issues match this filter. Try switching repositories or clearing search.",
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
                            "gh-issue-empty-pick-repo",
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
                            "gh-issue-empty-all-repos",
                            loc.pick("全部仓库 (My Work)", "All Repos (My Work)"),
                            s,
                        )
                        .on_press(cx, |wb, _, cx| {
                            wb.switch_github_repo_scope(GitHubRepoScope::AllRepos, true, cx);
                        }),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_issues_master_list(
        &self,
        items: &[GitHubIssueItem],
        selected: Option<&GitHubIssueItem>,
        is_all_repos: bool,
        split: bool,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let mut list_col = div()
            .id("gh-issues-list-scroll")
            .when(split, |d| {
                d.w(px(356.))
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
            .child(self.render_issue_search_box(query, s, cx));

        if items.is_empty() {
            return list_col.child(self.render_issues_empty_or_error(loc, s, cx));
        }

        for (idx, item) in items.iter().enumerate() {
            let key = item.key();
            let is_sel = selected.is_some_and(|si| si.key() == key);
            let delegated = self.github_work.delegated_issues.contains(&key);
            let repo_for_sel = item.repo_slug.clone();
            let num_for_sel = item.number;
            let item_for_sess = item.clone();
            let rel = relative_time_label(&item.updated_at, loc);

            list_col = list_col.child(
                div()
                    .id(("gh-issue-row", idx))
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
                        wb.github_work.selected_issue_key =
                            Some((repo_for_sel.clone(), num_for_sel));
                        wb.github_work.issue_comments.clear();
                        wb.load_github_issue_detail(repo_for_sel.clone(), num_for_sel, cx);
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
                            .child(div().mt(px(2.5)).flex_none().child(issue_status_icon(
                                &item.state,
                                item.state_reason.as_deref(),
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
                                    .child(item.title.clone()),
                            ),
                    )
                    .when(!item.labels.is_empty(), |r| {
                        r.child(
                            div()
                                .pl(px(20.))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .children(
                                    item.labels
                                        .iter()
                                        .take(3)
                                        .map(|l| render_label_pill(&l.name, &l.color, true, s)),
                                )
                                .when(item.labels.len() > 3, |d| {
                                    d.child(
                                        div()
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(format!("+{}", item.labels.len() - 3)),
                                    )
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
                                    .child(if is_all_repos && !item.repo_slug.is_empty() {
                                        format!("{}#{}", item.repo_slug, item.number)
                                    } else {
                                        format!("#{}", item.number)
                                    })
                                    .child(format!("· {} · {rel}", item.author))
                                    .when(item.comments_count > 0, |m| {
                                        m.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.5))
                                                .font_features(tnum_features())
                                                .child(octicon_comment(10.5, s.faint))
                                                .child(item.comments_count.to_string()),
                                        )
                                    })
                                    .when(delegated, |m| {
                                        m.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(0.5))
                                                .rounded(px(R_PILL))
                                                .bg(s.pro.accent_info.opacity(0.15))
                                                .text_color(s.pro.accent_info)
                                                .child("Agent"),
                                        )
                                    }),
                            )
                            .child(
                                Tactile::ghost(("gh-issue-row-sess", idx), s)
                                    .h(px(20.))
                                    .px(px(5.))
                                    .gap(px(3.))
                                    .text_size(px(10.5))
                                    .ink(s.faint, s.ink)
                                    .child(pro_icon(ProIcon::Sparkles, 10., s.faint))
                                    .child(loc.pick("会话", "Session"))
                                    .on_press(cx, move |wb, win, cx| {
                                        let repo = item_for_sess.repo_slug.clone();
                                        wb.github_work.delegated_issues.insert(item_for_sess.key());
                                        let prompt =
                                            build_copilot_delegate_issue_prompt(&repo, &item_for_sess);
                                        wb.dispatch_copilot_prompt_to_chat(
                                            prompt,
                                            wb.ui_locale.pick(
                                                "已创建编程智能体会话草稿，按回车立即执行",
                                                "Prepared Copilot coding session — press Enter",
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
    fn render_issues_table_view(
        &self,
        items: &[GitHubIssueItem],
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
            .id("gh-issues-table-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(self.render_issue_search_box(query, s, cx));

        if items.is_empty() {
            return wrap
                .child(self.render_issues_empty_or_error(loc, s, cx))
                .into_any_element();
        }

        let mut table = card_box(s).w_full().overflow_hidden().flex().flex_col();
        // Header row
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
                .child(div().flex_1().min_w_0().child(loc.pick("标题与标签", "Title & Labels")))
                .when(is_all_repos && wide, |r| {
                    r.child(div().w(px(150.)).flex_none().child(loc.pick("仓库", "Repository")))
                })
                .child(div().w(px(110.)).flex_none().child(loc.pick("作者", "Author")))
                .when(wide, |r| {
                    r.child(div().w(px(108.)).flex_none().child(loc.pick("负责人", "Assignees")))
                })
                .child(div().w(px(54.)).flex_none().text_right().child(loc.pick("讨论", "Cmts")))
                .child(div().w(px(86.)).flex_none().text_right().child(loc.pick("更新", "Updated")))
                .child(div().w(px(70.)).flex_none()),
        );

        for (idx, item) in items.iter().enumerate() {
            let repo_sel = item.repo_slug.clone();
            let num_sel = item.number;
            let item_sess = item.clone();
            let rel = relative_time_label(&item.updated_at, loc);

            table = table.child(
                div()
                    .id(("gh-issue-tbl-row", idx))
                    .w_full()
                    .px(px(12.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .hover(|h| h.bg(s.hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        wb.github_work.selected_issue_key = Some((repo_sel.clone(), num_sel));
                        wb.github_work.issue_table_detail_open = true;
                        wb.github_work.issue_comments.clear();
                        wb.load_github_issue_detail(repo_sel.clone(), num_sel, cx);
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(22.)).flex_none().child(issue_status_icon(
                        &item.state,
                        item.state_reason.as_deref(),
                        14.,
                        s,
                    )))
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
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_family(mono_font(cx))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(format!("#{}", item.number)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(item.title.clone()),
                                    ),
                            )
                            .when(!item.labels.is_empty(), |r| {
                                r.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(
                                            item.labels
                                                .iter()
                                                .take(4)
                                                .map(|l| render_label_pill(&l.name, &l.color, true, s)),
                                        ),
                                )
                            }),
                    )
                    .when(is_all_repos && wide, |r| {
                        r.child(
                            div()
                                .w(px(150.))
                                .flex_none()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(item.repo_slug.clone()),
                        )
                    })
                    .child(
                        div()
                            .w(px(110.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(render_avatar_badge(&item.author, 17., s))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.text)
                                    .child(item.author.clone()),
                            ),
                    )
                    .when(wide, |r| {
                        r.child(
                            div()
                                .w(px(108.))
                                .flex_none()
                                .truncate()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(if item.assignees.is_empty() {
                                    "—".to_owned()
                                } else {
                                    item.assignees.join(", ")
                                }),
                        )
                    })
                    .child(
                        div()
                            .w(px(54.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(3.))
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.faint)
                            .child(octicon_comment(11., s.faint))
                            .child(item.comments_count.to_string()),
                    )
                    .child(
                        div()
                            .w(px(86.))
                            .flex_none()
                            .text_right()
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.faint)
                            .child(rel),
                    )
                    .child(
                        div().w(px(70.)).flex_none().flex().justify_end().child(
                            soft_button_sm(
                                ("gh-issue-tbl-sess", idx),
                                loc.pick("新会话", "Session"),
                                s,
                            )
                            .on_press(cx, move |wb, win, cx| {
                                wb.github_work.delegated_issues.insert(item_sess.key());
                                let prompt = build_copilot_delegate_issue_prompt(
                                    &item_sess.repo_slug,
                                    &item_sess,
                                );
                                wb.dispatch_copilot_prompt_to_chat(
                                    prompt,
                                    wb.ui_locale
                                        .pick("已委派智能体处理该 Issue", "Delegated Issue to Agent"),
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

    fn render_issues_board_view(
        &self,
        items: &[GitHubIssueItem],
        create_drawer: Option<Div>,
        is_all_repos: bool,
        query: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let open_backlog: Vec<&GitHubIssueItem> = items
            .iter()
            .filter(|i| i.state == "open" && !self.github_work.delegated_issues.contains(&i.key()))
            .collect();
        let in_progress: Vec<&GitHubIssueItem> = items
            .iter()
            .filter(|i| i.state == "open" && self.github_work.delegated_issues.contains(&i.key()))
            .collect();
        let closed_items: Vec<&GitHubIssueItem> =
            items.iter().filter(|i| i.state != "open").collect();

        let render_lane = |lane_id: &'static str,
                           title: &str,
                           accent: Hsla,
                           lane_items: &[&GitHubIssueItem],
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
                        .child(loc.pick("暂无条目", "No items")),
                );
            } else {
                for (i, it) in lane_items.iter().enumerate() {
                    let repo = it.repo_slug.clone();
                    let num = it.number;
                    let rel = relative_time_label(&it.updated_at, loc);
                    lane = lane.child(
                        sub_card_box(s)
                            .id((lane_id, i))
                            .w_full()
                            .p(px(9.))
                            .hover(|h| h.bg(s.hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.github_work.selected_issue_key = Some((repo.clone(), num));
                                wb.github_work.issue_table_detail_open = true;
                                wb.github_work.issue_comments.clear();
                                wb.load_github_issue_detail(repo.clone(), num, cx);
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
                                    .child(div().mt(px(2.)).flex_none().child(issue_status_icon(
                                        &it.state,
                                        it.state_reason.as_deref(),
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
                                            .child(it.title.clone()),
                                    ),
                            )
                            .when(!it.labels.is_empty(), |c| {
                                c.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(
                                            it.labels
                                                .iter()
                                                .take(3)
                                                .map(|l| render_label_pill(&l.name, &l.color, true, s)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.faint)
                                    .child(if is_all_repos && !it.repo_slug.is_empty() {
                                        format!("{}#{}", it.repo_slug, it.number)
                                    } else {
                                        format!("#{} · {}", it.number, it.author)
                                    })
                                    .child(rel),
                            ),
                    );
                }
            }
            lane
        };

        div()
            .id("gh-issues-board-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(self.render_issue_search_box(query, s, cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(10.))
                    .child(render_lane(
                        "gh-board-open",
                        loc.pick("待处理 Open", "Open"),
                        s.pro.green,
                        &open_backlog,
                        cx,
                    ))
                    .child(render_lane(
                        "gh-board-agent",
                        loc.pick("智能体处理中", "Agent Active"),
                        s.pro.accent_info,
                        &in_progress,
                        cx,
                    ))
                    .child(render_lane(
                        "gh-board-closed",
                        loc.pick("已完成 / 关闭", "Closed"),
                        s.pro.purple,
                        &closed_items,
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn render_issue_detail_with_sidebar(
        &self,
        selected: Option<&GitHubIssueItem>,
        create_drawer: Option<Div>,
        show_back_btn: bool,
        avail_w: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let Some(issue) = selected else {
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
                            "选择一个 Issue 查看完整详情、讨论与 Copilot 智能体委派。",
                            "Select an issue to inspect details, comments, and Copilot delegation.",
                        )),
                )
                .into_any_element();
        };

        let repo = issue.repo_slug.clone();
        let issue_num = issue.number;
        let is_open = issue.state == "open";
        let open_url = issue.html_url.clone();
        let copy_url = open_url.clone();
        let copy_md = format!("# {} (#{})\n\n{}", issue.title, issue.number, issue.body);
        let issue_for_del = issue.clone();
        let issue_for_triage = issue.clone();
        let repo_del = repo.clone();
        let repo_triage = repo.clone();
        let repo_close_done = repo.clone();
        let repo_close_skip = repo.clone();
        let repo_reopen = repo.clone();
        let repo_comment = repo.clone();
        let c_ed = self.github_work.issue_comment_editor.clone();
        let show_sidebar = self.github_work.details_sidebar_open && avail_w >= 720.;
        let rel_updated = relative_time_label(&issue.updated_at, loc);

        let (state_lbl, state_bg, state_fg) = if is_open {
            (loc.pick("Open", "Open"), s.pro.green_soft, s.pro.green_ink)
        } else if issue.state_reason.as_deref() == Some("not_planned") {
            (
                loc.pick("Closed · 不计划", "Closed · Not planned"),
                s.tray,
                s.muted,
            )
        } else {
            (
                loc.pick("Closed · 已完成", "Closed · Completed"),
                s.pro.purple.opacity(0.16),
                s.pro.purple,
            )
        };

        // Top Breadcrumb & Utility Bar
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
                            soft_button_sm(
                                "gh-issue-back-to-view",
                                loc.pick("← 返回列表", "← Back"),
                                s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.github_work.issue_table_detail_open = false;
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
                            .child(format!("{repo}  ›  #{issue_num}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(!copy_url.is_empty(), |r| {
                        r.child(
                            Tactile::ghost("gh-issue-copy-link", s)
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
                                        wb.ui_locale.pick("已复制 Issue 链接", "Copied issue URL"),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .child(
                        Tactile::ghost("gh-issue-copy-md", s)
                            .h(px(CTRL_SM_H))
                            .px(px(6.))
                            .text_size(s.font_size(FS_TAG))
                            .ink(s.muted, s.ink)
                            .child(loc.pick("复制 Markdown", "Copy MD"))
                            .on_press(cx, move |wb, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_md.clone()));
                                wb.notify_toast(
                                    wb.ui_locale.pick("已复制 Markdown", "Copied Markdown"),
                                    cx,
                                );
                            }),
                    )
                    .when(!open_url.is_empty(), |r| {
                        let u = open_url.clone();
                        r.child(
                            text_button_sm("gh-issue-ext", "GitHub ↗", s)
                                .on_press(cx, move |_, _, cx| cx.open_url(&u)),
                        )
                    })
                    .child(
                        Tactile::soft("gh-issue-toggle-details-rail", s)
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

        let mut detail = div()
            .id("gh-issue-detail-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(13.))
            .when_some(create_drawer, |d, dr| d.child(dr))
            .child(breadcrumb)
            // Title + Status + Author
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(s.font_size(FS_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(issue.title.clone()),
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
                                    .child(issue_status_icon(
                                        &issue.state,
                                        issue.state_reason.as_deref(),
                                        12.,
                                        s,
                                    ))
                                    .child(state_lbl),
                            )
                            .child(render_avatar_badge(&issue.author, 18., s))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(format!(
                                        "@{} · {} · {} {}",
                                        issue.author,
                                        rel_updated,
                                        issue.comments_count,
                                        loc.pick("条讨论", "comments")
                                    )),
                            ),
                    ),
            )
            // Copilot Agent & Lifecycle Action Bar
            .child(
                card_box(s)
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
                                Tactile::primary("gh-issue-delegate-agent", s)
                                    .h(px(CTRL_SM_H))
                                    .px(px(10.))
                                    .gap(px(5.))
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(pro_icon(ProIcon::Sparkles, ICON_XS, s.on_primary))
                                    .child(loc.pick(
                                        "交给智能体实现 → Draft PR",
                                        "Start Session → Draft PR",
                                    ))
                                    .on_press(cx, move |wb, win, cx| {
                                        wb.github_work.delegated_issues.insert(issue_for_del.key());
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
                                    s,
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    let prompt = build_copilot_triage_issue_prompt(
                                        &repo_triage,
                                        &issue_for_triage,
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
                            .when(is_open, |r| {
                                r.child(
                                    soft_button_sm(
                                        "gh-issue-close-completed",
                                        loc.pick("关闭 · 已完成", "Close as completed"),
                                        s,
                                    )
                                    .disabled(self.github_work.action_busy)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.toggle_github_issue_state(
                                            repo_close_done.clone(),
                                            issue_num,
                                            "closed",
                                            Some("completed"),
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    text_button_sm(
                                        "gh-issue-close-not-planned",
                                        loc.pick("不计划", "Not planned"),
                                        s,
                                    )
                                    .disabled(self.github_work.action_busy)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.toggle_github_issue_state(
                                            repo_close_skip.clone(),
                                            issue_num,
                                            "closed",
                                            Some("not_planned"),
                                            cx,
                                        );
                                    }),
                                )
                            })
                            .when(!is_open, |r| {
                                r.child(
                                    soft_button_sm(
                                        "gh-issue-reopen",
                                        loc.pick("重新打开 Issue", "Reopen issue"),
                                        s,
                                    )
                                    .disabled(self.github_work.action_busy)
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.toggle_github_issue_state(
                                            repo_reopen.clone(),
                                            issue_num,
                                            "open",
                                            Some("reopened"),
                                            cx,
                                        );
                                    }),
                                )
                            }),
                    ),
            )
            // Formatted GFM Markdown Body
            .child(
                card_box(s).w_full().p(px(15.)).child(
                    render_github_markdown_body(
                        &issue.body,
                        loc.pick("（该 Issue 暂无正文描述）", "No description provided."),
                        s,
                        cx,
                    ),
                ),
            );

        // Comments & Activity Timeline
        detail = detail.child(section_heading(
            loc.pick("评论与动态", "Comments and activity"),
            Some(self.github_work.issue_comments.len()),
            s,
        ));

        if self.github_work.issue_comments_loading && self.github_work.issue_comments.is_empty() {
            detail = detail.child(
                div()
                    .py(px(6.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("正在加载讨论记录…", "Loading comments…")),
            );
        } else if self.github_work.issue_comments.is_empty() {
            detail = detail.child(
                div()
                    .py(px(4.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.faint)
                    .child(loc.pick("暂无评论，在下方发表第一条协作说明。", "No comments or activity yet.")),
            );
        } else {
            for (c_idx, cm) in self.github_work.issue_comments.iter().enumerate() {
                let quote_body: String = cm
                    .body
                    .lines()
                    .take(4)
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let quote_author = cm.author.clone();
                let cm_rel = relative_time_label(&cm.created_at, loc);

                detail = detail.child(
                    sub_card_box(s)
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
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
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
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(cm_rel),
                                        ),
                                )
                                .child(
                                    Tactile::ghost(("gh-issue-quote", c_idx), s)
                                        .h(px(22.))
                                        .px(px(6.))
                                        .gap(px(3.))
                                        .text_size(s.font_size(FS_TAG))
                                        .ink(s.faint, s.ink)
                                        .child(octicon_quote(10.5, s.faint))
                                        .child(loc.pick("引用", "Quote"))
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.github_work.issue_comment_editor.update(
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

        // Inline Comment Composer
        detail = detail.child(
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
                                .child(loc.pick("支持 GitHub Markdown 语法", "Markdown supported")),
                        )
                        .child(
                            Tactile::primary("gh-issue-post-comment", s)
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
                                            issue_num,
                                            text,
                                            true,
                                            win,
                                            cx,
                                        );
                                    }
                                }),
                        ),
                ),
        );

        let right_rail = show_sidebar.then(|| self.render_issue_details_sidebar(issue, s, cx));

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(detail)
            .when_some(right_rail, |r, rail| r.child(rail))
            .into_any_element()
    }

    fn render_issue_details_sidebar(
        &self,
        issue: &GitHubIssueItem,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let repo_assign = issue.repo_slug.clone();
        let num = issue.number;
        let delegated = self.github_work.delegated_issues.contains(&issue.key());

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

        // Assignees
        let assignees_body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(issue.assignees.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.faint)
                        .child(loc.pick("暂无负责人", "No assignees")),
                )
            })
            .children(issue.assignees.iter().map(|a| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(render_avatar_badge(a, 18., s))
                    .child(
                        div()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.text)
                            .child(format!("@{a}")),
                    )
            }))
            .child(
                soft_button_sm(
                    "gh-issue-assign-me",
                    loc.pick("+ 分配给我", "+ Assign to me"),
                    s,
                )
                .disabled(self.github_work.action_busy)
                .on_press(cx, move |wb, _, cx| {
                    wb.assign_github_issue_to_me(repo_assign.clone(), num, cx);
                }),
            )
            .into_any_element();

        // Labels
        let labels_body = if issue.labels.is_empty() {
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
                    issue
                        .labels
                        .iter()
                        .map(|l| render_label_pill(&l.name, &l.color, false, s)),
                )
                .into_any_element()
        };

        // Milestone
        let milestone_body = div()
            .text_size(s.font_size(FS_META))
            .text_color(if issue.milestone.is_some() {
                s.text
            } else {
                s.faint
            })
            .child(
                issue
                    .milestone
                    .clone()
                    .unwrap_or_else(|| loc.pick("无里程碑", "No milestone").to_owned()),
            )
            .into_any_element();

        // Agent Status
        let agent_body = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(if delegated { s.pro.accent_info } else { s.faint }),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(if delegated { s.pro.accent_info } else { s.muted })
                    .child(if delegated {
                        loc.pick("已委派 Copilot 会话", "Delegated to Agent")
                    } else {
                        loc.pick("待命 · 可一键委派", "Ready to delegate")
                    }),
            )
            .into_any_element();

        // Repository
        let repo_body = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .font_family(mono_font(cx))
            .text_size(s.font_size(FS_TAG))
            .text_color(s.text)
            .child(octicon_repo(12., s.muted))
            .child(issue.repo_slug.clone())
            .into_any_element();

        div()
            .id("gh-issue-details-sidebar")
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
            .child(meta_section(loc.pick("负责人", "Assignees"), assignees_body))
            .child(meta_section(loc.pick("标签", "Labels"), labels_body))
            .child(meta_section(loc.pick("里程碑", "Milestone"), milestone_body))
            .child(meta_section(loc.pick("智能体状态", "Copilot Agent"), agent_body))
            .child(meta_section(loc.pick("所属仓库", "Repository"), repo_body))
    }
}
