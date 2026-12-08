use super::*;
use crate::{
    ui_motion::{Tactile, icon_button, icon_button_sm, soft_button_sm},
    ui_primitives::{
        FS_CONTROL, FS_META, FS_TAG, FS_UI, R_CTRL, grok_amber, render_plan_todo_icon,
        tnum_features,
    },
};

fn plan_todo_badge(count: usize, loc: UiLocale, s: &StudioPalette) -> Option<Div> {
    (count > 0).then(|| {
        let label = match loc {
            UiLocale::Zh => format!("{count} 步"),
            UiLocale::En => {
                if count == 1 {
                    "1 To-do".to_owned()
                } else {
                    format!("{count} To-dos")
                }
            }
        };
        div()
            .flex_none()
            .px(px(6.))
            .py(px(1.))
            .rounded_full()
            .bg(s.soft)
            .font_features(tnum_features())
            .text_size(s.font_size(FS_TAG))
            .text_color(s.muted)
            .child(label)
    })
}

impl KarWorkbench {
    pub(crate) fn render_approved_plan_turn(
        &self,
        id: Uuid,
        proposal: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let amber = grok_amber(s.dark);
        let expanded = self.planning.expanded_approvals.contains(&id);
        let title = plan_proposal_title(proposal);
        let todo_count = plan_todo_count(proposal);
        let status = loc.pick("已确认计划", "Created Plan");
        let mut header = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.))
            .child(render_plan_todo_icon(14.5, amber))
            .child(
                div()
                    .flex_none()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(amber)
                    .child(status),
            );
        if !title.is_empty() {
            header = header.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(s.font_size(FS_CONTROL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink)
                    .child(title.to_owned()),
            );
        } else {
            header = header.child(div().flex_1());
        }
        if let Some(badge) = plan_todo_badge(todo_count, loc, s) {
            header = header.child(badge);
        }
        header = header.child(pro_icon(
            if expanded {
                ProIcon::ChevronDown
            } else {
                ProIcon::ChevronRight
            },
            12.,
            s.muted,
        ));
        let bar = Tactile::ghost(format!("approved-plan-{id}"), s)
            .w_full()
            .h(px(36.))
            .px(px(11.))
            .aria(format!("{status} {title}"))
            .child(header)
            .on_press(cx, move |wb, _, cx| {
                if !wb.planning.expanded_approvals.remove(&id) {
                    wb.planning.expanded_approvals.insert(id);
                }
                cx.notify();
            });
        let mut card = div()
            .min_w_0()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(s.line_soft)
            .bg(s.soft)
            .child(bar);
        if expanded {
            let plan_body = Uuid::new_v5(&id, b"approved-plan");
            let view_title = title.to_owned();
            let view_markdown = proposal.to_owned();
            let copy_markdown = proposal.to_owned();
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .border_t_1()
                    .border_color(s.line_soft)
                    .px(px(11.))
                    .pt(px(8.))
                    .pb(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.render_assistant_markdown_blocks(
                        plan_body, 0, proposal, false, s, cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .pt(px(6.))
                            .border_t_1()
                            .border_color(s.line_soft)
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Tactile::ghost(format!("view-approved-plan-{id}"), s)
                                    .h(px(26.))
                                    .px(px(9.))
                                    .radius(R_CTRL)
                                    .gap(px(5.))
                                    .fills(s.soft, s.hover)
                                    .ink(s.text, s.ink)
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .aria(loc.pick("查看完整计划", "View Plan"))
                                    .child(pro_icon(ProIcon::PageDoc, 12.5, s.muted))
                                    .child(loc.pick("查看完整计划", "View Plan"))
                                    .on_press(cx, move |wb, win, cx| {
                                        wb.open_plan_in_right_dock(
                                            id,
                                            &view_title,
                                            &view_markdown,
                                            win,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                icon_button_sm(
                                    format!("copy-approved-plan-{id}"),
                                    ProIcon::Copy,
                                    loc.pick("复制计划", "Copy plan"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_markdown.clone(),
                                    ));
                                    wb.notify_toast(
                                        wb.ui_locale.pick("已复制计划", "Plan copied"),
                                        cx,
                                    );
                                }),
                            ),
                    ),
            );
        }
        card.into_any_element()
    }

    pub(crate) fn render_planning_panel(
        &self,
        _pane_w: f32,
        window: &mut Window,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.planning_has_panel() {
            return None;
        }
        let loc = self.ui_locale;
        let amber = grok_amber(s.dark);
        let amber_cta_ink: Hsla = if s.dark {
            rgb(0x141414).into()
        } else {
            rgb(0xffffff).into()
        };
        let chat = self.plan_owner();
        let record = self.current_plan();
        let phase = record.map_or(Phase::Draft, |p| p.phase);
        let question = record
            .and_then(|p| self.planning.questions.get(&p.id))
            .and_then(Clarification::next);
        let preview = record.and_then(|p| self.planning.previews.get(&p.id));
        let proposal_heading = record
            .map(|p| plan_proposal_title(&p.proposal))
            .unwrap_or("");
        let todo_count = record.map_or(0, |p| plan_todo_count(&p.proposal));
        let title = match phase {
            _ if question.is_some() => loc.pick("需要你确认", "A question for you"),
            Phase::Working if preview.is_some() => loc.pick("正在起草计划", "Drafting plan"),
            Phase::Working => loc.pick("正在制定计划", "Planning"),
            Phase::Ready => loc.pick("已生成计划", "Created Plan"),
            Phase::Interrupted => loc.pick("规划已中断", "Planning interrupted"),
            _ => return None,
        };
        let expanded = chat.is_some_and(|id| self.planning.expanded.contains(&id));
        let mut header = div().w_full().min_w_0().flex().items_center().gap(px(6.));
        if phase == Phase::Ready
            && let Some(cid) = chat
        {
            header = header.child(
                Tactile::ghost("plan-disclosure", s)
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .px(px(6.))
                    .gap(px(7.))
                    .aria(title)
                    .child(render_plan_todo_icon(15., amber))
                    .child(
                        div()
                            .flex_none()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(amber)
                            .child(title),
                    )
                    .when(!proposal_heading.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(proposal_heading.to_owned()),
                        )
                    })
                    .when(proposal_heading.is_empty(), |row| row.child(div().flex_1()))
                    .when_some(plan_todo_badge(todo_count, loc, s), |row, badge| {
                        row.child(badge)
                    })
                    .child(pro_icon(
                        if expanded {
                            ProIcon::ChevronDown
                        } else {
                            ProIcon::ChevronRight
                        },
                        12.,
                        s.muted,
                    ))
                    .on_press(cx, move |wb, _, cx| {
                        if !wb.planning.expanded.remove(&cid) {
                            wb.planning.expanded.insert(cid);
                        }
                        cx.notify();
                    }),
            );
        } else {
            header = header
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(render_plan_todo_icon(14.5, amber))
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(s.font_size(FS_CONTROL))
                                .text_color(s.ink)
                                .child(title),
                        ),
                )
                .child(div().flex_1());
        }
        if let Some(questions) = record.and_then(|p| self.planning.questions.get(&p.id))
            && questions.questions.len() > 1
        {
            if let (Some(cid), Some(p)) = (chat, record)
                && !questions.answers.is_empty()
            {
                let pid = p.id;
                header = header.child(
                    soft_button_sm("plan-question-back", loc.pick("← 上一题", "← Back"), s)
                        .on_press(cx, move |wb, win, cx| {
                            wb.previous_plan_question(cid, pid, win, cx);
                        }),
                );
            }
            header = header.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(s.soft)
                    .font_features(tnum_features())
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.muted)
                    .child(format!(
                        "{} / {}",
                        (questions.answers.len() + 1).min(questions.questions.len()),
                        questions.questions.len()
                    )),
            );
        }
        header = header.child(
            icon_button(
                "leave-plan-mode",
                ProIcon::Close,
                if phase == Phase::Working {
                    loc.pick("取消规划", "Cancel planning")
                } else {
                    loc.pick("退出计划模式", "Leave plan mode")
                },
                s,
            )
            .size(px(26.))
            .disabled(self.planning.creating.is_some())
            .on_press(cx, |wb, window, cx| wb.exit_plan(window, cx)),
        );

        let mut panel = div()
            .id("composer-planning")
            .w_full()
            .min_w_0()
            .mb(px(6.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(12.))
            .border_1()
            .border_color(s.line_soft)
            .bg(s.card)
            .text_color(s.ink)
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(header);

        let viewport_h = f32::from(window.viewport_size().height);
        let question_h = (viewport_h * 0.28).clamp(96., 240.);
        let ready_h = (viewport_h * 0.36).clamp(140., 340.);

        if let (Some(q), Some(chat), Some(p)) = (question, chat, record) {
            let id = p.id;
            let mut body = div()
                .id("plan-questions")
                .w_full()
                .min_w_0()
                .max_h(px(question_h))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .child(
                    div()
                        .px(px(4.))
                        .pb(px(2.))
                        .text_size(s.font_size(FS_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .child(q.prompt.clone()),
                );
            for (index, option) in q.options.iter().enumerate() {
                let question_id = q.id.clone();
                let answer = option.label.clone();
                let letter = char::from_u32(('A' as u32) + (index as u32).min(25))
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| (index + 1).to_string());
                body = body.child(
                    Tactile::ghost(("plan-answer", index), s)
                        .w_full()
                        .max_w_full()
                        .h_auto()
                        .px(px(6.))
                        .py(px(5.))
                        .gap(px(8.))
                        .items_start()
                        .radius(6.)
                        .fills(transparent_black(), s.hover)
                        .text_size(s.font_size(FS_CONTROL))
                        .ink(s.ink, s.ink)
                        .aria(answer.clone())
                        .child(
                            div()
                                .flex_none()
                                .mt(px(1.))
                                .size(px(19.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(s.line_strong)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.muted)
                                .child(letter),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.5))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(answer.clone()),
                                )
                                .when_some(option.description.clone(), |row, description| {
                                    row.child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child(description),
                                    )
                                }),
                        )
                        .on_press(cx, move |wb, w, cx| {
                            wb.answer_plan_question(chat, id, &question_id, &answer, w, cx)
                        }),
                );
            }
            body = body.child(
                div()
                    .px(px(6.))
                    .pt(px(2.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "点击选项作答，或在下方输入框直接键入自定义回答",
                        "Select an option, or type a custom answer below",
                    )),
            );
            panel = panel.child(body);
        } else if let Some((id, text, preview_open)) = match (phase, record, preview) {
            (Phase::Ready, Some(p), _) if !p.proposal.trim().is_empty() => {
                Some((p.id, p.proposal.as_str(), expanded))
            }
            (Phase::Working, Some(p), Some(draft)) => Some((p.id, draft.text.as_str(), true)),
            _ => None,
        } {
            let max_body_h = if phase == Phase::Ready {
                ready_h
            } else {
                question_h
            };
            let fold = kui::primitives::ops_surface::Fold::get(
                SharedString::from(format!("plan-proposal-fold-{id}")),
                preview_open,
                max_body_h + 18.,
                0.18,
                window,
                cx,
            );
            if fold.mounted() {
                let scroll_id = SharedString::from(format!(
                    "proposal-scroll-{id}-{}",
                    if phase == Phase::Working { "w" } else { "r" }
                ));
                panel = panel.child(
                    fold.wrap(
                        0.,
                        div()
                            .w_full()
                            .min_w_0()
                            .border_t_1()
                            .border_color(s.line_soft)
                            .child(
                                div()
                                    .id(scroll_id)
                                    .w_full()
                                    .min_w_0()
                                    .max_h(px(max_body_h))
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .py(px(8.))
                                            .px(px(4.))
                                            .child(self.render_assistant_markdown_blocks(
                                                id,
                                                0,
                                                text,
                                                phase == Phase::Working,
                                                s,
                                                cx,
                                            )),
                                    ),
                            ),
                    ),
                );
            }
        } else if phase == Phase::Interrupted
            && let (Some(p), Some(chat)) = (record, chat)
        {
            let text = p.error.clone().unwrap_or_else(|| {
                loc.pick(
                    "上次规划尚未完成。",
                    "The previous planning session ended before the plan was ready.",
                )
                .into()
            });
            let topic = p.topic.clone();
            panel = panel
                .child(
                    div()
                        .id("planning-error")
                        .w_full()
                        .min_w_0()
                        .max_h(px(question_h))
                        .overflow_y_scroll()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(text),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_end()
                        .child(
                            soft_button_sm("retry-plan", loc.pick("重新规划", "Retry planning"), s)
                                .ink(amber, amber)
                                .on_press(cx, move |wb, _, cx| {
                                    wb.generate_plan(chat, &topic, cx);
                                    wb.sync_plan_placeholder(cx);
                                }),
                        ),
                );
        } else if phase == Phase::Working
            && let Some(p) = record
        {
            let raw_status = self
                .planning
                .progress
                .get(&p.id)
                .cloned()
                .unwrap_or_else(|| {
                    p.topic
                        .lines()
                        .rev()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .unwrap_or(loc.pick("正在制定计划…", "Planning…"))
                        .to_owned()
                });
            let status_text: String = raw_status
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .filter(|ch| !ch.is_control())
                .take(160)
                .collect();
            let status_text = if status_text.is_empty() {
                loc.pick("正在制定计划…", "Planning…").to_owned()
            } else {
                status_text
            };
            panel = panel.child(
                div()
                    .px(px(4.))
                    .min_w_0()
                    .truncate()
                    .child(crate::ui_chat::activity::shimmer(
                        "plan-working-progress".into(),
                        status_text.into(),
                        FS_META,
                        window,
                        cx,
                    )),
            );
        }

        if phase == Phase::Ready
            && let (Some(cid), Some(p)) = (chat, record)
        {
            let id = p.id;
            let view_title = proposal_heading.to_owned();
            let view_markdown = p.proposal.clone();
            let copy_markdown = p.proposal.clone();
            let has_draft = !self.composer_editor.read(cx).value().trim().is_empty();
            let build_disabled =
                self.turn_in_progress() || self.planning.creating.is_some() || has_draft;
            let build_label = loc.pick("实施计划", "Build");
            let build_tip = if has_draft {
                loc.pick(
                    "请先发送输入框中的修改意见，或清空后再实施计划",
                    "Send your revision note first, or clear the composer to build",
                )
            } else {
                loc.pick(
                    "确认此计划并开始执行代码更改",
                    "Approve this plan and start implementing changes",
                )
            };
            panel = panel.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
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
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                Tactile::ghost("codex-plan-view-doc", s)
                                    .h(px(28.))
                                    .px(px(9.))
                                    .radius(R_CTRL)
                                    .gap(px(5.))
                                    .fills(s.soft, s.hover)
                                    .ink(s.text, s.ink)
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .aria(loc.pick("查看完整计划", "View Plan"))
                                    .child(pro_icon(ProIcon::PageDoc, 12.5, s.muted))
                                    .child(loc.pick("查看完整计划", "View Plan"))
                                    .on_press(cx, move |wb, win, cx| {
                                        wb.open_plan_in_right_dock(
                                            id,
                                            &view_title,
                                            &view_markdown,
                                            win,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                icon_button_sm(
                                    "codex-plan-copy",
                                    ProIcon::Copy,
                                    loc.pick("复制计划", "Copy plan"),
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_markdown.clone(),
                                    ));
                                    wb.notify_toast(
                                        wb.ui_locale.pick("已复制计划", "Plan copied"),
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(if has_draft {
                                soft_button_sm(
                                    "codex-plan-send-revision",
                                    loc.pick("发送修改", "Send revision"),
                                    s,
                                )
                                .ink(amber, amber)
                                .tip(loc.pick(
                                    "按输入框中的意见重新生成计划",
                                    "Refine the plan with your note in the composer",
                                ))
                                .on_press(cx, |wb, win, cx| {
                                    let note = wb.composer_editor.read(cx).value().to_owned();
                                    wb.submit_planning_input(&note, win, cx);
                                })
                            } else {
                                soft_button_sm(
                                    "codex-plan-refine",
                                    loc.pick("继续调整", "Refine"),
                                    s,
                                )
                                .tip(loc.pick(
                                    "收起预览并在下方输入框输入修改意见",
                                    "Collapse preview and type revision notes below",
                                ))
                                .on_press(cx, move |wb, win, cx| {
                                    wb.planning.expanded.remove(&cid);
                                    wb.sync_plan_placeholder(cx);
                                    wb.composer_editor
                                        .update(cx, |ed, cx| ed.focus(win, cx));
                                    wb.notify_toast(
                                        wb.ui_locale.pick(
                                            "请在下方输入修改意见并发送",
                                            "Type your revision below and send",
                                        ),
                                        cx,
                                    );
                                    cx.notify();
                                })
                            })
                            .child(
                                Tactile::ghost("implement-reviewed-plan", s)
                                    .h(px(28.))
                                    .px(px(12.))
                                    .radius(R_CTRL)
                                    .fills(amber, amber.opacity(0.88))
                                    .ink(amber_cta_ink, amber_cta_ink)
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .aria(build_label)
                                    .tip(build_tip)
                                    .child(build_label)
                                    .disabled(build_disabled)
                                    .on_press(cx, move |wb, _, cx| wb.implement_plan(cid, id, cx)),
                            ),
                    ),
            );
        }

        Some(
            kui::primitives::ops_surface::arrive(
                panel,
                ElementId::Name(
                    format!(
                        "plan-panel-in-{}-{:?}",
                        record.map(|p| p.id).unwrap_or_default(),
                        question.is_some()
                    )
                    .into(),
                ),
                0,
                6.,
                cx,
            )
            .into_any_element(),
        )
    }
}
