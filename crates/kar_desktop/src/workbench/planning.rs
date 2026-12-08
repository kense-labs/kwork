//! A local Codex plan is reviewed in its owning chat. Only approval dispatches an implementation turn.
mod resume;
mod view;
use super::*;
use crate::kar_bridge::PlanQuestion;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Draft,
    Working,
    Ready,
    Interrupted,
    Saved,
    Submitted,
}

#[derive(Clone, Serialize, Deserialize)]
struct Plan {
    id: Uuid,
    topic: String,
    proposal: String,
    phase: Phase,
    error: Option<String>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            topic: String::new(),
            proposal: String::new(),
            phase: Phase::Draft,
            error: None,
        }
    }
}

struct Clarification {
    questions: Vec<PlanQuestion>,
    answers: BTreeMap<String, String>,
    order: Vec<String>,
}
impl Clarification {
    fn next(&self) -> Option<&PlanQuestion> {
        self.questions
            .iter()
            .find(|q| !self.answers.contains_key(&q.id))
    }

    fn step_back(&mut self) -> bool {
        let Some(last_id) = self.order.pop() else {
            return false;
        };
        self.answers.remove(&last_id).is_some()
    }
}

#[derive(Default)]
pub(super) struct Planning {
    by_chat: BTreeMap<Uuid, Plan>,
    workspace_ids: std::cell::RefCell<BTreeMap<PathBuf, Uuid>>,
    approval_lock: Option<std::fs::File>,

    creating: Option<(Uuid, PathBuf, Uuid)>,
    questions: BTreeMap<Uuid, Clarification>,
    expanded: BTreeSet<Uuid>,
    expanded_approvals: BTreeSet<Uuid>,
    progress: BTreeMap<Uuid, String>,
    previews: BTreeMap<Uuid, PlanPreview>,
    dispatching: BTreeSet<Uuid>,
}

#[derive(Default)]
struct PlanPreview {
    item: String,
    text: String,
}

impl PlanPreview {
    fn append(&mut self, item: String, delta: &str) {
        if self.item != item {
            self.item = item;
            self.text.clear();
        }
        self.text.push_str(delta);
    }
}

impl Planning {
    pub(super) fn is_creating(&self) -> bool {
        self.creating.is_some()
    }

    pub(super) fn observe_attempt(&mut self, attempt: &PendingPromptAttempt) {
        if !attempt.in_flight {
            self.dispatching.remove(&attempt.request_id);
        }
    }
}

impl KarWorkbench {
    pub(super) fn supports_planning(&self) -> bool {
        if self.hosted_writer.is_some() { return false; }
        match self.access_mode {
            ChatAccessMode::NoneSelected => {
                self.selected_runtime == "codex"
                    && self
                        .providers
                        .iter()
                        .any(|p| p.id == "codex" && p.is_ready())
            }
            ChatAccessMode::WriteController { chat_id } => {
                self.projected.chat_id == Some(chat_id)
                    && self
                        .current_chat_info()
                        .is_some_and(|i| i.protocol == kar::Protocol::Codex)
                    && !self.turn_in_progress()
            }
            _ => false,
        }
    }

    fn workspace_plan_id(&self) -> Uuid {
        // Kar chat IDs are random v4 IDs. A workspace owns one durable v5 planning draft.
        let directory = &self.config.workspace_dir;
        *self
            .planning
            .workspace_ids
            .borrow_mut()
            .entry(directory.clone())
            .or_insert_with(|| {
                let path = directory
                    .canonicalize()
                    .or_else(|_| std::path::absolute(directory))
                    .unwrap_or_else(|_| directory.clone());
                Uuid::new_v5(&Uuid::NAMESPACE_URL, path.as_os_str().as_encoded_bytes())
            })
    }

    fn plan_owner(&self) -> Option<Uuid> {
        match self.access_mode {
            ChatAccessMode::NoneSelected => Some(self.workspace_plan_id()),
            _ => self.current_chat_id(),
        }
    }

    fn current_plan(&self) -> Option<&Plan> {
        self.plan_owner()
            .and_then(|id| self.planning.by_chat.get(&id))
    }

    pub(crate) fn planning_here(&self) -> bool {
        let editable = matches!(self.access_mode, ChatAccessMode::WriteController { .. })
            || matches!(self.access_mode, ChatAccessMode::NoneSelected)
                && self.selected_runtime == "codex";
        editable
            && self
                .current_plan()
                .is_some_and(|p| !matches!(p.phase, Phase::Saved | Phase::Submitted))
    }

    /// True only when Codex local planning has an active card above the composer
    /// (working, ready, clarification questions, or interrupted) — never in bare `Phase::Draft`,
    /// where the Grok Build inline amber `Plan ×` pill in the composer toolbar suffices.
    pub(crate) fn planning_has_panel(&self) -> bool {
        self.planning_here()
            && self
                .current_plan()
                .is_some_and(|p| !matches!(p.phase, Phase::Draft | Phase::Saved | Phase::Submitted))
    }

    pub(super) fn restore_workspace_plan(&mut self, cx: &mut Context<Self>) -> bool {
        let owner = self.workspace_plan_id();
        self.load_saved_plan(owner, cx);
        if !self
            .planning
            .by_chat
            .get(&owner)
            .is_some_and(|p| !matches!(p.phase, Phase::Saved | Phase::Submitted))
        {
            return false;
        }
        self.selected_runtime = "codex".into();
        self.sync_plan_placeholder(cx);
        cx.notify();
        true
    }

    pub(crate) fn plan_input_blocked(&self) -> bool {
        self.planning_here()
            && (self.planning.creating.as_ref().is_some_and(|(_, path, _)| {
                matches!(self.access_mode, ChatAccessMode::NoneSelected)
                    && path == &self.config.workspace_dir
            }) || self.current_plan().is_some_and(|p| {
                p.phase == Phase::Working && !self.planning.questions.contains_key(&p.id)
            }))
    }

    fn plan_file(&self, chat: Uuid) -> PathBuf {
        self.config
            .chat_dir
            .join("desktop-plans")
            .join(format!("{chat}.json"))
    }

    pub(super) fn load_saved_plan(&mut self, chat: Uuid, cx: &mut Context<Self>) {
        if self.planning.by_chat.contains_key(&chat) {
            return;
        }
        let bytes = match std::fs::read(self.plan_file(chat)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.notify_warning(
                    format!(
                        "{} · {e}",
                        self.ui_locale.pick("计划读取失败", "Could not load plan")
                    ),
                    cx,
                );
                return;
            }
        };
        match serde_json::from_slice::<Plan>(&bytes) {
            Ok(mut p) => {
                if p.phase == Phase::Working {
                    // The temporary planning thread belonged to a previous process.
                    p.phase = Phase::Interrupted;
                    p.error = None;
                }
                if p.phase == Phase::Ready {
                    self.planning.expanded.insert(chat);
                }
                self.planning.by_chat.insert(chat, p);
            }
            Err(e) => self.notify_warning(
                format!(
                    "{} · {e}",
                    self.ui_locale.pick("计划读取失败", "Could not load plan")
                ),
                cx,
            ),
        }
    }

    fn save_plan(&mut self, chat: Uuid, plan: Plan, cx: &mut Context<Self>) -> bool {
        let file = self.plan_file(chat);
        let save = || -> std::io::Result<()> {
            std::fs::create_dir_all(file.parent().expect("plan directory"))?;
            kantor_core::fsx::write_atomic(&file, &serde_json::to_vec(&plan)?)
        };
        if let Err(e) = save() {
            self.notify_warning(
                format!(
                    "{} · {e}",
                    self.ui_locale.pick("计划保存失败", "Could not save plan")
                ),
                cx,
            );
            return false;
        }
        self.planning.by_chat.insert(chat, plan);
        cx.notify();
        true
    }

    pub(crate) fn active_composer_placeholder(&self) -> &'static str {
        let loc = self.ui_locale;
        if self.planning_here() {
            if self
                .current_plan()
                .is_some_and(|p| self.planning.questions.contains_key(&p.id))
            {
                loc.pick("输入你的回答…", "Type your answer…")
            } else if self
                .current_plan()
                .is_some_and(|p| p.phase == Phase::Working)
            {
                loc.pick("正在规划…", "Planning…")
            } else if self.current_plan().is_some_and(|p| !p.proposal.is_empty()) {
                loc.pick("想调整哪里？输入修改意见并发送…", "Describe changes and send to refine plan…")
            } else {
                loc.pick("规划更改…", "Plan changes")
            }
        } else if self.aster_in_plan() {
            if self.render_aster_plan_has_ready() {
                loc.pick("想调整哪里？输入修改意见并发送…", "Describe changes and send to refine plan…")
            } else {
                loc.pick("规划更改…", "Plan changes")
            }
        } else {
            self.composer_placeholder_for_mode(&self.access_mode)
        }
    }

    pub(super) fn sync_plan_placeholder(&self, cx: &mut Context<Self>) {
        let label = self.active_composer_placeholder();
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_placeholder(label);
            cx.notify();
        });
    }

    pub(super) fn enter_planning(
        &mut self,
        topic: &str,
        submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.supports_aster_planning() {
            self.enter_aster_planning(topic, submit, window, cx);
            return;
        }
        if !self.supports_planning() {
            return;
        }
        let Some(owner) = self.plan_owner() else {
            return;
        };
        self.load_saved_plan(owner, cx);
        let mut plan = self.current_plan().cloned().unwrap_or_default();
        if plan.phase == Phase::Submitted {
            plan = Plan::default();
        }
        if plan.phase == Phase::Saved {
            plan.phase = if plan.proposal.is_empty() {
                Phase::Draft
            } else {
                Phase::Ready
            };
        }
        if !self.save_plan(owner, plan, cx) {
            return;
        }
        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            self.remember_workspace_plan(cx);
        }
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_value(topic.to_owned(), window, cx);
            ed.focus(window, cx);
        });
        self.sync_plan_placeholder(cx);
        if submit && !topic.trim().is_empty() {
            self.submit_planning_input(topic, window, cx);
        }
        cx.notify();
    }

    pub(super) fn submit_planning_input(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.planning_here() {
            return false;
        }
        if self.plan_input_blocked() || typed.trim().is_empty() {
            return true;
        }
        if !self.pending_attachments.is_empty() || self.pinned_target.is_some() {
            self.notify_warning(self.ui_locale.pick("请在规划任务中写出工作区文件名，或移除当前附件和文档选区。","For planning, name the workspace files in your request and remove attachments or document selections."),cx);
            return true;
        }
        let Some(owner) = self.plan_owner() else {
            return true;
        };
        let accepted = if let Some(p) = self.current_plan()
            && let Some(question_id) = self
                .planning
                .questions
                .get(&p.id)
                .and_then(Clarification::next)
                .map(|q| q.id.clone())
        {
            self.answer_plan_question(owner, p.id, &question_id, typed, window, cx);
            true
        } else {
            self.generate_plan(owner, typed, cx)
        };
        if accepted {
            self.composer_editor
                .update(cx, |ed, cx| ed.set_value("", window, cx));
        }
        self.sync_plan_placeholder(cx);
        true
    }

    pub(super) fn plan_create_failed(
        &mut self,
        id: Uuid,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.planning.creating.as_ref().is_some_and(|p| p.0 == id) {
            self.planning.creating = None;
            self.planning.approval_lock = None;
            self.sync_plan_placeholder(cx);
            cx.notify();
        }
    }

    pub(super) fn plan_chat_created(
        &mut self,
        chat: Uuid,
        id: Uuid,
        _topic: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pending, _, owner)) = self.planning.creating.as_ref() else {
            return;
        };
        if *pending != id {
            return;
        }
        let owner = *owner;
        self.planning.creating = None;
        let _approval_lock = self.planning.approval_lock.take();
        let Some(plan) = self
            .planning
            .by_chat
            .get(&owner)
            .filter(|p| p.id == id && p.phase == Phase::Ready)
            .cloned()
        else {
            return;
        };
        if !self.save_plan(chat, plan.clone(), cx) {
            return;
        }
        if matches!(self.access_mode,ChatAccessMode::WriteController{chat_id} if chat_id==chat) {
            self.implement_plan(chat, id, cx);
        }
        if self
            .planning
            .by_chat
            .get(&chat)
            .is_some_and(|p| p.id == id && p.phase == Phase::Submitted)
        {
            let mut transferred = plan;
            transferred.phase = Phase::Submitted;
            self.save_plan(owner, transferred, cx);
        }
        self.planning.approval_lock = None;
        self.sync_plan_placeholder(cx);
    }

    fn generate_plan(&mut self, chat: Uuid, input: &str, cx: &mut Context<Self>) -> bool {
        let draft = matches!(self.access_mode, ChatAccessMode::NoneSelected)
            && self.workspace_plan_id() == chat;
        if self.turn_in_progress()
            || (!draft
                && !matches!(self.access_mode,ChatAccessMode::WriteController{chat_id} if chat_id==chat))
        {
            return false;
        }
        let last = self.planning.by_chat.get(&chat);
        let previous = last
            .filter(|p| !p.proposal.is_empty())
            .map(|p| p.proposal.clone());
        let original = last.map(|p| p.topic.as_str()).unwrap_or("");
        let topic = compose_plan_revision_topic(
            original,
            input,
            previous.is_some(),
            self.ui_locale.pick("修改要求", "Requested revision"),
        );
        let id = Uuid::new_v4();
        let p = Plan {
            id,
            topic: topic.clone(),
            proposal: previous.clone().unwrap_or_default(),
            phase: Phase::Working,
            error: None,
        };
        if !self.save_plan(chat, p, cx) {
            return false;
        }
        if draft {
            let program = self
                .providers
                .iter()
                .find(|p| p.id == "codex")
                .and_then(|p| match &p.availability {
                    ProviderAvailability::Available { command, .. } => command.clone(),
                    _ => None,
                });
            self.bridge.send(KarCommand::GenerateDraftPlan {
                draft_id: chat,
                request_id: id,
                topic,
                previous,
                workspace: self.config.workspace_dir.clone(),
                program,
                model: self.selected_model.clone(),
                effort: self.selected_effort().map(str::to_owned),
            });
        } else {
            self.bridge.send(KarCommand::GeneratePlan {
                chat_id: chat,
                request_id: id,
                topic,
                previous,
            });
        }
        true
    }

    pub(super) fn plan_delta(
        &mut self,
        chat: Uuid,
        id: Uuid,
        item: String,
        delta: &str,
        cx: &mut Context<Self>,
    ) {
        if self.plan_is_working(chat, id) {
            self.planning
                .previews
                .entry(id)
                .or_default()
                .append(item, delta);
            cx.notify();
        }
    }

    pub(super) fn plan_progress(
        &mut self,
        chat: Uuid,
        id: Uuid,
        label: String,
        cx: &mut Context<Self>,
    ) {
        if self.plan_is_working(chat, id) && !label.trim().is_empty() {
            self.planning.progress.insert(id, label);
            cx.notify();
        }
    }

    pub(super) fn receive_plan_questions(
        &mut self,
        chat: Uuid,
        id: Uuid,
        questions: Vec<PlanQuestion>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.plan_is_working(chat, id) || questions.is_empty() {
            return;
        }
        self.planning.questions.insert(
            id,
            Clarification {
                questions,
                answers: BTreeMap::new(),
                order: Vec::new(),
            },
        );
        if self.plan_owner() == Some(chat) {
            self.sync_plan_placeholder(cx);
        }
        cx.notify();
    }

    fn plan_is_working(&self, chat: Uuid, id: Uuid) -> bool {
        self.planning
            .by_chat
            .get(&chat)
            .is_some_and(|p| p.id == id && p.phase == Phase::Working)
    }

    fn answer_plan_question(
        &mut self,
        chat: Uuid,
        id: Uuid,
        question_id: &str,
        answer: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.plan_is_working(chat, id) || answer.trim().is_empty() {
            return;
        }
        let Some(pending) = self.planning.questions.get_mut(&id) else {
            return;
        };
        let Some(qid) = pending.next().map(|q| q.id.clone()) else {
            return;
        };
        if qid != question_id {
            return;
        }
        pending
            .answers
            .insert(qid.clone(), answer.trim().to_owned());
        pending.order.push(qid);
        if pending.next().is_none() {
            let pending = self.planning.questions.remove(&id).unwrap();
            self.bridge.send(KarCommand::AnswerPlan {
                chat_id: chat,
                request_id: id,
                answers: pending.answers,
            });
        }
        self.sync_plan_placeholder(cx);
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        cx.notify();
    }

    pub(super) fn previous_plan_question(
        &mut self,
        chat: Uuid,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.plan_is_working(chat, id) {
            return;
        }
        if let Some(pending) = self.planning.questions.get_mut(&id)
            && pending.step_back()
        {
            self.sync_plan_placeholder(cx);
            self.composer_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
            cx.notify();
        }
    }

    pub(super) fn finish_planning(
        &mut self,
        chat: Uuid,
        id: Uuid,
        result: Result<String, String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.plan_is_working(chat, id) {
            return;
        }
        self.planning.questions.remove(&id);
        self.planning.progress.remove(&id);
        self.planning.previews.remove(&id);
        let mut plan = self.planning.by_chat[&chat].clone();
        match result {
            Ok(body) if !body.trim().is_empty() => {
                plan.proposal = body;
                plan.phase = Phase::Ready;
                plan.error = None;
            }
            other => {
                plan.phase = Phase::Interrupted;
                plan.error = other.err();
            }
        }
        if self.plan_owner() == Some(chat) {
            self.planning.expanded.insert(chat);
        }
        self.save_plan(chat, plan, cx);
        if self.plan_owner() == Some(chat) {
            self.sync_plan_placeholder(cx);
        }
    }

    pub(crate) fn exit_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.plan_owner()
            && let Some(mut plan) = self.current_plan().cloned()
        {
            if plan.phase == Phase::Working {
                self.bridge.send(KarCommand::CancelPlan {
                    chat_id: chat,
                    request_id: plan.id,
                });
                self.planning.questions.remove(&plan.id);
                self.planning.progress.remove(&plan.id);
                self.planning.previews.remove(&plan.id);
            }
            plan.phase = Phase::Saved;
            self.save_plan(chat, plan, cx);
        }
        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            self.forget_workspace_plan(cx);
        }
        self.sync_plan_placeholder(cx);
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn recoverable_archived_plan(&self) -> bool {
        matches!(self.access_mode, ChatAccessMode::ArchivedReadOnly { .. })
            && self.projected.turns.is_empty()
            && self
                .current_plan()
                .is_some_and(|p| p.phase == Phase::Ready && !p.proposal.is_empty())
    }

    pub(crate) fn recover_archived_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.recoverable_archived_plan() {
            return;
        }
        let plan = self.current_plan().unwrap().clone();
        let workspace = self.effective_workspace_dir();
        self.select_project_and_new_chat(workspace, window, cx);
        let owner = self.workspace_plan_id();
        self.load_saved_plan(owner, cx);
        if self.current_plan().is_some_and(|saved| {
            saved.id != plan.id && !matches!(saved.phase, Phase::Saved | Phase::Submitted)
        }) {
            self.notify_warning(self.ui_locale.pick("此工作区已有一份待处理的计划。请先处理它，再恢复另一份。","This workspace already has an active plan. Finish it before restoring another."),cx);
            return;
        }
        self.selected_runtime = "codex".into();
        if self.save_plan(owner, plan, cx) {
            self.planning.expanded.insert(owner);
            self.remember_workspace_plan(cx);
            self.sync_plan_placeholder(cx);
        }
    }

    pub(crate) fn current_plan_was_approved(&self, chat: Option<Uuid>, turn: Uuid) -> bool {
        chat.and_then(|chat| self.planning.by_chat.get(&chat))
            .is_some_and(|plan| plan.id == turn && plan.phase == Phase::Submitted)
    }

    pub(crate) fn planning_topic(&self) -> Option<&str> {
        self.current_plan()
            .filter(|_| self.planning_here())
            .map(|p| p.topic.as_str())
            .filter(|s| !s.is_empty())
    }

    pub(super) fn reconcile_plan_submission(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self
            .current_chat_id()
            .filter(|id| self.projected.chat_id == Some(*id))
        else {
            return;
        };
        if !matches!(self.access_mode, ChatAccessMode::WriteController { .. }) {
            return;
        }
        let Some(mut plan) = self
            .current_plan()
            .filter(|p| p.phase == Phase::Submitted)
            .cloned()
        else {
            return;
        };
        if self.projected.turns.iter().any(|t| t.id == plan.id)
            || self
                .prompt_attempts
                .get(&plan.id)
                .is_some_and(|a| a.last_error.is_none())
            || self.planning.dispatching.contains(&plan.id)
        {
            return;
        }
        plan.phase = Phase::Ready;
        self.save_plan(chat, plan, cx);
    }

    fn implement_plan(&mut self, chat: Uuid, id: Uuid, cx: &mut Context<Self>) {
        if self.turn_in_progress()
            || self.planning.creating.is_some()
            || self.plan_owner() != Some(chat)
        {
            return;
        }
        let Some(mut plan) = self
            .current_plan()
            .filter(|p| p.id == id && p.phase == Phase::Ready && !p.proposal.trim().is_empty())
            .cloned()
        else {
            return;
        };
        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            // A workspace draft can be open in two windows before a Kar writer exists.
            let path = self.plan_file(chat);
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("approval-lock"));
            let lock = match lock {
                Ok(file) if file.try_lock().is_ok() => file,
                _ => {
                    self.notify_warning(
                        self.ui_locale.pick(
                            "另一窗口正在确认这份计划，或草稿目录不可写。",
                            "Another window is approving this plan, or its folder is read-only.",
                        ),
                        cx,
                    );
                    return;
                }
            };
            let saved = std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Plan>(&bytes).ok());
            if !saved.is_some_and(|p| p.id == id && p.phase == Phase::Ready) {
                self.planning.by_chat.remove(&chat);
                self.load_saved_plan(chat, cx);
                self.notify_warning(
                    self.ui_locale.pick(
                        "这份计划已更新，请查看最新版本。",
                        "This plan has changed. Review the latest version.",
                    ),
                    cx,
                );
                return;
            }
            if self.create_chat_for_composer(None, Some((id, plan.topic.clone())), cx) {
                self.planning.approval_lock = Some(lock);
                self.planning.creating = Some((id, self.config.workspace_dir.clone(), chat));
                cx.notify();
            }
            return;
        }
        if !matches!(self.access_mode,ChatAccessMode::WriteController{chat_id} if chat_id==chat) {
            return;
        }
        let text = format!(
            "{}\n\n{}",
            self.ui_locale.pick(
                "请实施以下已确认的计划。",
                "Implement the following approved plan."
            ),
            plan.proposal
        );
        plan.phase = Phase::Submitted;
        if self.save_plan(chat, plan, cx) {
            self.sync_plan_placeholder(cx);
            self.planning.dispatching.insert(id);
            self.dispatch_prompt_id(id, text, None, Vec::new(), cx);
        }
    }

    /// Materialize a plan proposal as `<slug>-<id>.plan.md` and open it side-by-side in the
    /// Right Dock's native Markdown Studio (matching Grok Build's `View Plan` workflow).
    pub(crate) fn open_plan_in_right_dock(
        &mut self,
        id: Uuid,
        title: &str,
        markdown: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = self.config.chat_dir.join("desktop-plans");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.notify_warning(
                format!(
                    "{} · {e}",
                    self.ui_locale
                        .pick("无法打开计划文档", "Could not open plan document")
                ),
                cx,
            );
            return;
        }
        let raw_slug: String = title
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
            .take(28)
            .collect();
        let slug = raw_slug.trim_matches(['-', '_']);
        let short_id = &id.simple().to_string()[..8];
        let filename = if slug.is_empty() {
            format!("plan-{short_id}.plan.md")
        } else {
            format!("{slug}-{short_id}.plan.md")
        };
        let path = dir.join(filename);
        if let Err(e) = kantor_core::fsx::write_atomic(&path, markdown.as_bytes()) {
            self.notify_warning(
                format!(
                    "{} · {e}",
                    self.ui_locale
                        .pick("无法写入计划文档", "Could not write plan document")
                ),
                cx,
            );
            return;
        }
        let canonical = path.canonicalize().unwrap_or(path);
        if let Some(idx) = self.office_tabs.iter().position(|t| {
            !t.is_demo
                && t.path(cx)
                    .map(|p| p.canonicalize().unwrap_or(p) == canonical)
                    .unwrap_or(false)
        }) {
            if !self.office_tabs[idx].is_dirty(cx) {
                let tab_id = self.office_tabs[idx].id;
                if let Ok(reloaded) =
                    OfficeTab::open_file(tab_id, canonical, false, None, window, cx)
                {
                    self.office_tabs[idx] = reloaded;
                }
            }
            self.main_stage_view = MainStageView::Conversation;
            self.ensure_split_visible(window, cx);
            self.right_surface = RightPaneSurface::Office;
            self.active_office_tab = Some(idx);
            self.office_tabs[idx].focus(window, cx);
            cx.notify();
        } else {
            self.open_office_file_tab(canonical, false, None, window, cx);
        }
    }
}

/// Combine an original planning topic with a new user revision without duplicating repeated
/// trailing revisions or letting retry loops grow the persisted topic unboundedly.
pub(crate) fn compose_plan_revision_topic(
    original: &str,
    input: &str,
    has_previous_proposal: bool,
    revision_heading: &str,
) -> String {
    let orig = original.trim();
    let next = input.trim();
    if next.is_empty() {
        return orig.to_owned();
    }
    if !has_previous_proposal || orig.is_empty() || orig == next {
        return next.to_owned();
    }
    // Avoid duplicating the exact same revision if the user retried or double-submitted.
    if orig.lines().rev().map(str::trim).find(|l| !l.is_empty()) == Some(next) {
        return orig.to_owned();
    }
    // Keep at most the root topic + the 4 most recent revisions so persisted plans stay bounded.
    let mut sections: Vec<&str> = orig.split("\n\n").filter(|s| !s.trim().is_empty()).collect();
    if sections.len() > 5 {
        let root = sections[0];
        let tail = &sections[sections.len() - 4..];
        let mut bounded = Vec::with_capacity(5);
        bounded.push(root);
        bounded.extend_from_slice(tail);
        sections = bounded;
    }
    let base = sections.join("\n\n");
    format!("{base}\n\n{revision_heading}\n{next}")
}

pub(crate) fn plan_proposal_title(proposal: &str) -> &str {
    let mut in_fence = false;
    for raw in proposal.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            let cleaned = trimmed
                .trim_start_matches('#')
                .trim()
                .trim_end_matches('#')
                .trim()
                .trim_matches('*')
                .trim();
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    let mut in_fence = false;
    for raw in proposal.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches(['#', '*', '-', ' '])
            .trim_end_matches(['#', '*'])
            .trim();
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    ""
}

pub(crate) fn plan_todo_count(proposal: &str) -> usize {
    let mut in_fence = false;
    let mut checkboxes = 0usize;
    let mut numbered = 0usize;
    for raw in proposal.lines() {
        let line = raw.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || line.is_empty() {
            continue;
        }
        let after_bullet = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "));
        if let Some(rest) = after_bullet {
            let trimmed = rest.trim_start();
            if trimmed.starts_with("[ ] ")
                || trimmed.starts_with("[x] ")
                || trimmed.starts_with("[X] ")
            {
                checkboxes += 1;
                continue;
            }
        }
        let digit_len = line.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digit_len > 0 && digit_len <= 3 {
            let after_num = &line[digit_len..];
            if (after_num.starts_with(". ") || after_num.starts_with(") "))
                && raw.len().saturating_sub(line.len()) < 2
            {
                numbered += 1;
            }
        }
    }
    if checkboxes > 0 { checkboxes } else { numbered }
}

#[cfg(test)]
mod tests {
    use super::{plan_proposal_title, plan_todo_count};

    #[test]
    fn extracts_plan_heading_and_step_counts_while_ignoring_code_fences() {
        let checklist = "Overview line\n\n# Refactor Composer\n- [ ] Update status row\n- [x] Fix tests\n```\n- [ ] ignored in fence\n```\n";
        assert_eq!(plan_proposal_title(checklist), "Refactor Composer");
        assert_eq!(plan_todo_count(checklist), 2);

        let numbered = "# Plan Mode Polish\n1. Remove toolbar icon\n2. Upgrade questions\n   1. nested subitem\n3. Add View Plan\n";
        assert_eq!(plan_proposal_title(numbered), "Plan Mode Polish");
        assert_eq!(plan_todo_count(numbered), 3);
    }

    #[test]
    fn adversarial_plan_revision_topic_and_markdown_parsing() {
        use super::compose_plan_revision_topic;

        // First revision appends cleanly; repeating the exact same revision deduplicates.
        let v1 = compose_plan_revision_topic("成都吃喝玩乐", "你要让我选一下呀", true, "修改要求");
        assert_eq!(v1, "成都吃喝玩乐\n\n修改要求\n你要让我选一下呀");
        let retry_same = compose_plan_revision_topic(&v1, "你要让我选一下呀", true, "修改要求");
        assert_eq!(retry_same, v1);
        let blank = compose_plan_revision_topic(&v1, "   \n  ", true, "修改要求");
        assert_eq!(blank, v1);

        // 10 consecutive revisions stay bounded (root + most recent revisions, never unbounded).
        let mut cur = "原始规划主题".to_owned();
        for i in 1..=10 {
            cur = compose_plan_revision_topic(&cur, &format!("第{i}次调整"), true, "修改要求");
        }
        assert!(cur.starts_with("原始规划主题"));
        assert!(cur.contains("第10次调整"));
        assert!(cur.split("\n\n").count() <= 6);

        // Code-fenced fake headings and ATX closing hashes / CRLF / bold formatting.
        let tricky = "```bash\r\n# NOT A TITLE\r\n- [ ] fake todo\r\n```\r\n\r\n## **成都周末路线** ##\r\n* [x] 选茶馆\r\n+ [ ] 选展览\r\n";
        assert_eq!(plan_proposal_title(tricky), "成都周末路线");
        assert_eq!(plan_todo_count(tricky), 2);
    }

    #[test]
    fn adversarial_clarification_back_navigation_and_revision() {
        use super::{Clarification, PlanQuestion};
        use std::collections::BTreeMap;

        let mut c = Clarification {
            questions: vec![
                PlanQuestion {
                    id: "q1".into(),
                    prompt: "选择主题".into(),
                    options: vec![],
                },
                PlanQuestion {
                    id: "q2".into(),
                    prompt: "选择快捷键".into(),
                    options: vec![],
                },
            ],
            answers: BTreeMap::new(),
            order: Vec::new(),
        };
        assert!(!c.step_back());
        assert_eq!(c.next().map(|q| q.id.as_str()), Some("q1"));
        c.answers.insert("q1".into(), "Darcula".into());
        c.order.push("q1".into());
        assert_eq!(c.next().map(|q| q.id.as_str()), Some("q2"));
        // Step back and revise Q1 answer.
        assert!(c.step_back());
        assert_eq!(c.next().map(|q| q.id.as_str()), Some("q1"));
        c.answers.insert("q1".into(), "Atom One Dark".into());
        c.order.push("q1".into());
        c.answers.insert("q2".into(), "IDEA".into());
        c.order.push("q2".into());
        assert!(c.next().is_none());
        assert_eq!(c.answers.get("q1").map(String::as_str), Some("Atom One Dark"));
        assert_eq!(c.answers.get("q2").map(String::as_str), Some("IDEA"));
    }
}
