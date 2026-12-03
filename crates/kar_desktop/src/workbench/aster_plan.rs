use super::*;
use crate::{
    ui_motion::{Tactile, icon_button, icon_button_sm, soft_button_sm},
    ui_primitives::{
        FS_CONTROL, FS_META, FS_TAG, R_CTRL, grok_amber, render_plan_todo_icon, tnum_features,
    },
};
use kui::primitives::ops_surface::arrive;

#[derive(Default)]
pub(super) struct AsterPlanning {
    pub(super) draft: bool,
    active: Option<(Uuid, bool)>,
    pending: Option<(Uuid, bool, Option<String>)>,
    dismissed_ready_turn: Option<Uuid>,
    expanded_ready_turn: Option<Uuid>,
}

impl KarWorkbench {
    pub(super) fn supports_aster_planning(&self) -> bool {
        if self.hosted_writer.is_some() || self.aster_switching() || self.turn_in_progress() {
            return false;
        }
        match self.access_mode {
            ChatAccessMode::NoneSelected => {
                crate::aster::is_aster(&self.selected_runtime)
                    && self
                        .providers
                        .iter()
                        .any(|p| crate::aster::is_aster(&p.id) && p.is_ready())
            }
            ChatAccessMode::WriteController { chat_id } => {
                self.projected.chat_id == Some(chat_id)
                    && self
                        .current_chat_info()
                        .is_some_and(|i| crate::aster::is_aster(&i.runtime))
            }
            _ => false,
        }
    }

    pub(crate) fn aster_switching(&self) -> bool {
        self.aster_planning
            .pending
            .as_ref()
            .is_some_and(|(id, _, _)| Some(*id) == self.current_chat_id())
    }

    pub(crate) fn aster_in_plan(&self) -> bool {
        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            return self.aster_planning.draft && crate::aster::is_aster(&self.selected_runtime);
        }
        let Some(info) = self.current_chat_info() else {
            return false;
        };
        if !crate::aster::is_aster(&info.runtime) || Some(info.id) != self.current_chat_id() {
            return false;
        }
        self.aster_planning
            .active
            .filter(|(id, _)| *id == info.id)
            .map_or(
                info.settings.acp_mode.as_deref() == Some("plan"),
                |(_, plan)| plan,
            )
    }

    pub(super) fn enter_aster_planning(
        &mut self,
        topic: &str,
        submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.supports_aster_planning() {
            return;
        }
        self.aster_planning.dismissed_ready_turn = None;
        self.aster_planning.expanded_ready_turn = None;
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_value(topic.to_owned(), window, cx);
            ed.focus(window, cx);
        });
        let topic = (submit && !topic.trim().is_empty()).then(|| topic.to_owned());
        if self.aster_in_plan() || matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
                self.aster_planning.draft = true;
            }
            if topic.is_some() {
                self.submit_composer_prompt(window, cx);
            }
        } else if let ChatAccessMode::WriteController { chat_id } = self.access_mode {
            self.aster_planning.pending = Some((chat_id, true, topic));
            self.bridge.send(KarCommand::SetAsterPlanMode {
                chat_id,
                plan: true,
            });
        }
        self.sync_plan_placeholder(cx);
        cx.notify();
    }

    pub(crate) fn leave_aster_plan(&mut self, cx: &mut Context<Self>) {
        if self.turn_in_progress() || self.aster_switching() {
            return;
        }
        if let ChatAccessMode::WriteController { chat_id } = self.access_mode {
            self.aster_planning.pending = Some((chat_id, false, None));
            self.bridge.send(KarCommand::SetAsterPlanMode {
                chat_id,
                plan: false,
            });
        } else {
            self.aster_planning.draft = false;
        }
        self.sync_plan_placeholder(cx);
        cx.notify();
    }

    /// Exit Aster read-only `plan` mode and immediately dispatch implementation of the proposed plan.
    pub(crate) fn implement_aster_plan(
        &mut self,
        turn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.turn_in_progress() || self.aster_switching() {
            return;
        }
        let ChatAccessMode::WriteController { chat_id } = self.access_mode else {
            return;
        };
        self.aster_planning.dismissed_ready_turn = Some(turn_id);
        let prompt = self
            .ui_locale
            .pick(
                "按上述确认的计划开始实施。",
                "Proceed to implement the approved plan.",
            )
            .to_owned();
        self.composer_editor
            .update(cx, |ed, cx| ed.set_value(prompt.clone(), window, cx));
        self.aster_planning.pending = Some((chat_id, false, Some(prompt)));
        self.bridge.send(KarCommand::SetAsterPlanMode {
            chat_id,
            plan: false,
        });
        self.sync_plan_placeholder(cx);
        cx.notify();
    }

    pub(super) fn aster_mode_result(
        &mut self,
        chat_id: Uuid,
        result: Result<bool, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = if self
            .aster_planning
            .pending
            .as_ref()
            .is_some_and(|p| p.0 == chat_id)
        {
            self.aster_planning
                .pending
                .take()
                .map(|(_, expected, topic)| (expected, topic))
        } else {
            None
        };
        if self.current_chat_id() != Some(chat_id) {
            return;
        }
        match result {
            Ok(plan) => {
                self.aster_planning.active = Some((chat_id, plan));
                self.sync_plan_placeholder(cx);
                if let Some((expected, Some(topic))) = pending
                    && plan == expected
                {
                    let current = self.composer_editor.read(cx).value().trim().to_owned();
                    if current == topic.trim() || (!plan && current.is_empty()) {
                        if current.is_empty() {
                            self.composer_editor
                                .update(cx, |ed, cx| ed.set_value(topic.clone(), window, cx));
                        }
                        self.submit_composer_prompt(window, cx);
                    }
                }
            }
            Err(detail) => {
                // If exiting plan mode to implement failed, restore the Ready Plan card so the
                // user doesn't lose access to their generated plan.
                if pending.as_ref().is_some_and(|(expected, _)| !*expected) {
                    self.aster_planning.dismissed_ready_turn = None;
                }
                self.notify_warning(detail, cx);
            }
        }
        self.sync_plan_placeholder(cx);
        cx.notify();
    }

    pub(crate) fn render_aster_plan_has_ready(&self) -> bool {
        self.aster_in_plan()
            && !self.turn_in_progress()
            && !self.aster_switching()
            && matches!(self.access_mode, ChatAccessMode::WriteController { .. })
            && self.projected.pending_requests.is_empty()
            && self.projected.turns.last().is_some_and(|turn| {
                turn.status == kar::chat::TurnStatus::Completed
                    && self.aster_planning.dismissed_ready_turn != Some(turn.id)
            })
    }

    /// Grok-Build-aligned Plan Ready execution card above the composer once Aster finishes
    /// a read-only plan turn (`查看完整计划` / `复制` / `继续调整` / `实施计划`).
    pub(crate) fn render_aster_plan_ready_card(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.aster_in_plan()
            || self.turn_in_progress()
            || self.aster_switching()
            || !matches!(self.access_mode, ChatAccessMode::WriteController { .. })
            || !self.projected.pending_requests.is_empty()
        {
            return None;
        }
        let turn = self.projected.turns.last()?;
        if turn.status != kar::chat::TurnStatus::Completed
            || self.aster_planning.dismissed_ready_turn == Some(turn.id)
        {
            return None;
        }
        let assistant_text = turn.items.iter().rev().find_map(|row| {
            if let kar::chat::Item::Message {
                role: kar::chat::Role::Assistant,
                text,
                ..
            } = &row.item
            {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            } else {
                None
            }
        })?;
        let heading = super::planning::plan_proposal_title(assistant_text);
        let todo_count = super::planning::plan_todo_count(assistant_text);
        let loc = self.ui_locale;
        let amber = grok_amber(s.dark);
        let amber_cta_ink: Hsla = if s.dark {
            rgb(0x141414).into()
        } else {
            rgb(0xffffff).into()
        };
        let turn_id = turn.id;
        let expanded = self.aster_planning.expanded_ready_turn == Some(turn_id);
        let has_draft = !self.composer_editor.read(cx).value().trim().is_empty();
        let todo_badge = (todo_count > 0).then(|| {
            let label = match loc {
                UiLocale::Zh => format!("{todo_count} 步"),
                UiLocale::En => {
                    if todo_count == 1 {
                        "1 To-do".to_owned()
                    } else {
                        format!("{todo_count} To-dos")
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
        });
        let view_title = heading.to_owned();
        let view_markdown = assistant_text.to_owned();
        let copy_markdown = assistant_text.to_owned();
        let build_tip = if has_draft {
            loc.pick(
                "请先发送输入框中的修改意见，或清空后再实施计划",
                "Send your revision note first, or clear the composer to build",
            )
        } else {
            loc.pick(
                "切回普通模式并按此计划开始实施",
                "Switch to Build mode and implement this plan",
            )
        };

        let header = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Tactile::ghost("aster-plan-disclosure", s)
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .px(px(6.))
                    .gap(px(7.))
                    .aria(loc.pick("展开或收起计划预览", "Toggle plan preview"))
                    .child(render_plan_todo_icon(15., amber))
                    .child(
                        div()
                            .flex_none()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(amber)
                            .child(loc.pick("已生成计划", "Created Plan")),
                    )
                    .when(!heading.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(heading.to_owned()),
                        )
                    })
                    .when(heading.is_empty(), |row| row.child(div().flex_1()))
                    .when_some(todo_badge, |row, badge| row.child(badge))
                    .child(pro_icon(
                        if expanded {
                            ProIcon::ChevronDown
                        } else {
                            ProIcon::ChevronRight
                        },
                        12.,
                        s.muted,
                    ))
                    .on_press(cx, move |this, _, cx| {
                        this.aster_planning.expanded_ready_turn =
                            if this.aster_planning.expanded_ready_turn == Some(turn_id) {
                                None
                            } else {
                                Some(turn_id)
                            };
                        cx.notify();
                    }),
            )
            .child(
                icon_button(
                    "aster-plan-dismiss",
                    ProIcon::Close,
                    loc.pick("退出计划模式", "Leave plan mode"),
                    s,
                )
                .size(px(26.))
                .on_press(cx, move |this, win, cx| {
                    this.aster_planning.dismissed_ready_turn = Some(turn_id);
                    this.leave_aster_plan(cx);
                    this.composer_editor
                        .update(cx, |ed, cx| ed.focus(win, cx));
                    cx.notify();
                }),
            );

        let footer = div()
            .w_full()
            .pt(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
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
                        Tactile::ghost("aster-plan-view-doc", s)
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
                            .on_press(cx, move |this, win, cx| {
                                this.open_plan_in_right_dock(
                                    turn_id,
                                    &view_title,
                                    &view_markdown,
                                    win,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        icon_button_sm(
                            "aster-plan-copy",
                            ProIcon::Copy,
                            loc.pick("复制计划", "Copy plan"),
                            s,
                        )
                        .on_press(cx, move |this, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                copy_markdown.clone(),
                            ));
                            this.notify_toast(
                                this.ui_locale.pick("已复制计划", "Plan copied"),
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
                            "aster-plan-send-revision",
                            loc.pick("发送修改", "Send revision"),
                            s,
                        )
                        .ink(amber, amber)
                        .tip(loc.pick(
                            "发送输入框中的意见继续调整计划",
                            "Send your revision note to refine the plan",
                        ))
                        .on_press(cx, |this, win, cx| {
                            this.aster_planning.expanded_ready_turn = None;
                            this.submit_composer_prompt(win, cx);
                        })
                    } else {
                        soft_button_sm("aster-plan-refine", loc.pick("继续调整", "Refine"), s)
                            .tip(loc.pick(
                                "收起预览并在下方输入框输入修改意见",
                                "Collapse preview and type revision notes below",
                            ))
                            .on_press(cx, |this, win, cx| {
                                this.aster_planning.expanded_ready_turn = None;
                                this.sync_plan_placeholder(cx);
                                this.composer_editor
                                    .update(cx, |ed, cx| ed.focus(win, cx));
                                this.notify_toast(
                                    this.ui_locale.pick(
                                        "请在下方输入修改意见并发送",
                                        "Type your revision below and send",
                                    ),
                                    cx,
                                );
                                cx.notify();
                            })
                    })
                    .child(
                        Tactile::ghost("aster-plan-implement", s)
                            .h(px(28.))
                            .px(px(12.))
                            .radius(R_CTRL)
                            .fills(amber, amber.opacity(0.88))
                            .ink(amber_cta_ink, amber_cta_ink)
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .disabled(has_draft)
                            .aria(loc.pick("实施计划", "Build"))
                            .tip(build_tip)
                            .child(loc.pick("实施计划", "Build"))
                            .on_press(cx, move |this, win, cx| {
                                this.implement_aster_plan(turn_id, win, cx);
                            }),
                    ),
            );

        let mut card = div()
            .id(SharedString::from(format!("aster-plan-ready-{turn_id}")))
            .w_full()
            .min_w_0()
            .mb(px(6.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(12.))
            .border_1()
            .border_color(s.line_soft)
            .bg(s.card)
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(header);

        let preview_id = Uuid::new_v5(&turn_id, b"aster-plan-preview");
        let fold = kui::primitives::ops_surface::Fold::get(
            SharedString::from(format!("aster-plan-preview-fold-{turn_id}")),
            expanded,
            258.,
            0.18,
            window,
            cx,
        );
        if fold.mounted() {
            card = card.child(
                fold.wrap(
                    0.,
                    div()
                        .w_full()
                        .min_w_0()
                        .border_t_1()
                        .border_color(s.line_soft)
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "aster-plan-preview-scroll-{turn_id}"
                                )))
                                .w_full()
                                .min_w_0()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .py(px(8.))
                                        .px(px(4.))
                                        .child(self.render_assistant_markdown_blocks(
                                            preview_id,
                                            0,
                                            assistant_text,
                                            false,
                                            s,
                                            cx,
                                        )),
                                ),
                        ),
                ),
            );
        }

        card = card.child(footer);

        Some(
            arrive(
                card,
                ElementId::Name(format!("aster-plan-ready-in-{turn_id}").into()),
                0,
                6.,
                cx,
            )
            .into_any_element(),
        )
    }

    pub(crate) fn is_plan_mode_active(&self) -> bool {
        self.aster_in_plan() || self.planning_here()
    }

    pub(crate) fn can_toggle_plan_mode(&self) -> bool {
        self.is_plan_mode_active()
            || self.supports_aster_planning()
            || self.supports_planning()
    }

    pub fn toggle_plan_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slash.close();
        if self.aster_in_plan() {
            self.leave_aster_plan(cx);
            self.composer_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
            return;
        }
        if self.planning_here() {
            if !self.planning.is_creating() {
                self.exit_plan(window, cx);
            }
            return;
        }
        if self.supports_aster_planning() || self.supports_planning() {
            let draft = self.composer_editor.read(cx).value().to_owned();
            self.enter_planning(&draft, false, window, cx);
        }
    }

    pub fn set_composer_draft(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_value(text, window, cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }
}
