use super::*;
use crate::{
    ui_motion::{Tactile, icon_button, soft_button_sm},
    ui_primitives::{
        FS_CONTROL, FS_META, R_CTRL, grok_amber, grok_amber_border, render_plan_todo_icon,
    },
};
use kui::primitives::ops_surface::arrive;

#[derive(Default)]
pub(super) struct AsterPlanning {
    pub(super) draft: bool,
    active: Option<(Uuid, bool)>,
    pending: Option<(Uuid, bool, Option<String>)>,
    dismissed_ready_turn: Option<Uuid>,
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
                    && self.composer_editor.read(cx).value().trim() == topic.trim()
                {
                    self.submit_composer_prompt(window, cx);
                }
            }
            Err(detail) => self.notify_toast(detail, cx),
        }
        self.sync_plan_placeholder(cx);
        cx.notify();
    }

    /// Interactive Grok-Build-inspired Plan Ready action card above the composer once Aster
    /// completes a read-only plan turn (`实施计划` / `继续调整` / `退出计划模式`), arriving with
    /// smooth upward-glide motion.
    pub(crate) fn render_aster_plan_ready_card(
        &self,
        s: &StudioPalette,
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
        let heading = assistant_text
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().trim_start_matches('#').trim())
            .unwrap_or("");
        let loc = self.ui_locale;
        let amber = grok_amber(s.dark);
        let amber_border = grok_amber_border(s.dark);
        let amber_cta_ink: Hsla = if s.dark {
            rgb(0x141414).into()
        } else {
            rgb(0xffffff).into()
        };
        let turn_id = turn.id;
        let has_draft = !self.composer_editor.read(cx).value().trim().is_empty();
        let card = div()
            .id(SharedString::from(format!("aster-plan-ready-{turn_id}")))
            .w_full()
            .min_w_0()
            .mb(px(6.))
            .px(px(11.))
            .py(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(amber_border)
            .bg(s.card)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(render_plan_todo_icon(15., amber))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(amber)
                            .child(loc.pick("计划已就绪", "Plan ready")),
                    )
                    .when(!heading.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(heading.to_owned()),
                        )
                    }),
            )
            .child(
                soft_button_sm("aster-plan-refine", loc.pick("继续调整", "Refine"), s)
                    .on_press(cx, |this, win, cx| {
                        this.composer_editor
                            .update(cx, |ed, cx| ed.focus(win, cx));
                    }),
            )
            .child(
                Tactile::ghost("aster-plan-implement", s)
                    .h(px(27.))
                    .px(px(11.))
                    .radius(R_CTRL)
                    .fills(amber, amber.opacity(0.88))
                    .ink(amber_cta_ink, amber_cta_ink)
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .disabled(has_draft)
                    .aria(loc.pick("实施计划", "Build"))
                    .tip(loc.pick(
                        "切回普通模式并按此计划开始实施",
                        "Switch to Build mode and implement this plan",
                    ))
                    .child(loc.pick("实施计划", "Build"))
                    .on_press(cx, move |this, win, cx| {
                        this.implement_aster_plan(turn_id, win, cx);
                    }),
            )
            .child(
                icon_button(
                    "aster-plan-dismiss",
                    ProIcon::Close,
                    loc.pick("收起此提示", "Dismiss"),
                    s,
                )
                .size(px(26.))
                .on_press(cx, move |this, _, cx| {
                    this.aster_planning.dismissed_ready_turn = Some(turn_id);
                    cx.notify();
                }),
            );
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
