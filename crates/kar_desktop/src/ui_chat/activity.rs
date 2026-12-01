//! Compact views of the provider's public activity records.
use super::*;
use crate::types::office_mcp_summary;
use crate::ui_motion::selection::{Group, SelectionStrip};
use kar::{OutputPart, ToolStatus, observe::ToolActionKind};
use kui::components::{json_viewer::JsonViewer, text_shimmer::TextShimmer};
use serde_json::Value;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Ended,
    Unfinished,
}

pub(super) fn phase(tool: &Tool, running_turn: bool) -> Phase {
    let result = tool.result.as_ref();
    let exit = result.and_then(|r| r.exit_code);
    match result.and_then(|r| r.status.as_ref()) {
        Some(ToolStatus::Cancelled) => Phase::Cancelled,
        Some(ToolStatus::Failed) => Phase::Failed,
        _ if exit.is_some_and(|code| code != 0) => Phase::Failed,
        Some(ToolStatus::Succeeded) => Phase::Succeeded,
        _ if exit == Some(0) => Phase::Succeeded,
        _ if tool.finished || result.is_some() => Phase::Ended,
        _ if running_turn => Phase::Running,
        _ => Phase::Unfinished,
    }
}

impl Phase {
    fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Running => loc.pick("运行中", "Running"),
            Self::Succeeded => loc.pick("已完成", "Completed"),
            Self::Failed => loc.pick("失败", "Failed"),
            Self::Cancelled => loc.pick("已取消", "Cancelled"),
            Self::Ended => loc.pick("已结束", "Ended"),
            Self::Unfinished => loc.pick("未记录结果", "No result recorded"),
        }
    }
}

/// Compact Antigravity-style single-line header for a turn's collapsed activity disclosure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkHeadline {
    pub(super) label: String,
    pub(super) active: bool,
    pub(super) step_count: usize,
}

pub(super) fn file_basename(path: &str) -> &str {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
}

pub(super) fn file_line_range(input: Option<&Value>) -> Option<String> {
    let obj = input?.as_object()?;
    let get_u64 = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(Value::as_u64))
    };
    if let Some(start) = get_u64(&["StartLine", "start_line", "startLine", "line", "from_line"]) {
        let end = get_u64(&["EndLine", "end_line", "endLine", "to_line"]);
        return Some(match end {
            Some(e) if e >= start => format!("#L{start}-{e}"),
            _ => format!("#L{start}"),
        });
    }
    if let Some(offset) = get_u64(&["offset", "line_offset"]) {
        let start = offset.max(1);
        if let Some(limit) = get_u64(&["limit", "max_lines"]).filter(|&l| l > 0) {
            let end = start.saturating_add(limit.saturating_sub(1));
            return Some(format!("#L{start}-{end}"));
        }
        return Some(format!("#L{start}"));
    }
    None
}

pub(super) fn compact_duration(ms: u64, loc: UiLocale) -> String {
    let total_secs = ms / 1000;
    if total_secs == 0 {
        return loc.pick("不到 1 秒", "<1s").to_owned();
    }
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    match loc {
        UiLocale::Zh => {
            if hours > 0 {
                format!("{hours} 小时 {mins} 分")
            } else if mins > 0 {
                format!("{mins} 分 {secs} 秒")
            } else {
                format!("{secs} 秒")
            }
        }
        UiLocale::En => {
            if hours > 0 {
                format!("{hours}h {mins}m")
            } else if mins > 0 {
                format!("{mins}m {secs}s")
            } else {
                format!("{secs}s")
            }
        }
    }
}

/// Returns whether a timeline item belongs inside the turn's collapsible single-line
/// thinking/activity disclosure (rather than streaming as the visible final reply).
pub(super) fn is_activity_fold_item(
    turn: &ChatTurn,
    steps: &turn_steps::TurnSteps,
    ix: usize,
) -> bool {
    let Some(entry) = turn.items.get(ix) else {
        return false;
    };
    match &entry.item {
        // User-facing delivery errors must stay visible outside the collapsed fold.
        Item::RequestError { .. } => false,
        // Final root assistant prose streams immediately below the single-line disclosure.
        Item::Message {
            role: KarRole::Assistant,
            ..
        } if !steps.is_child(turn, ix) && steps.is_answer(ix) => false,
        // User prompts are rendered in the user bubble, not the assistant fold.
        Item::Message {
            role: KarRole::User,
            ..
        } if !steps.is_child(turn, ix) => false,
        // Reasoning, tool runs, subagent traces, diffs, retries, compactions, and superseded
        // pre-tool assistant preambles stay neatly inside the 1-line collapsible disclosure.
        _ => true,
    }
}

/// Compute the concise Antigravity-style 1-line summary for a turn's work disclosure:
/// - While actively running a tool: `正在读取 Cargo.toml` / `Reading Cargo.toml`
/// - While thinking / reasoning: `正在思考` / `Thinking`
/// - Once settled (or while final answer streams): `已思考 39 秒 · 12 步` / `Thought for 39s · 12 steps`
pub(super) fn turn_work_headline(
    turn: &ChatTurn,
    steps: &turn_steps::TurnSteps,
    runtime: &str,
    running: bool,
    loc: UiLocale,
) -> WorkHeadline {
    let mut tool_count = 0usize;
    let mut reasoning_count = 0usize;
    let mut active_tool: Option<&Tool> = None;
    let mut active_reasoning = false;

    for (ix, entry) in turn.items.iter().enumerate() {
        if !is_activity_fold_item(turn, steps, ix) {
            continue;
        }
        match &entry.item {
            Item::Tool { activity, .. } => {
                tool_count += 1;
                if running && phase(activity, true) == Phase::Running {
                    active_tool = Some(activity);
                }
            }
            Item::Message {
                role: KarRole::Reasoning,
                text,
                complete,
                ..
            } if !text.trim().is_empty() => {
                reasoning_count += 1;
                if running && !*complete {
                    active_reasoning = true;
                }
            }
            Item::Retry { .. } | Item::Compaction { .. } => {
                tool_count += 1;
            }
            _ => {}
        }
    }

    let step_count = tool_count + reasoning_count;
    let answer_streaming = running && steps.has_answer() && active_tool.is_none() && !active_reasoning;
    let work_active = running && !answer_streaming;

    if work_active {
        if let Some(tool) = active_tool {
            let item = summary(tool, runtime, loc);
            let data = args(tool);
            let input = data.as_deref();
            let file_path = string_arg(
                input,
                &["file_path", "path", "Path", "TargetFile", "target_file"],
            );
            let subject = match item.kind {
                Kind::Read | Kind::Edit | Kind::List => file_path
                    .map(file_basename)
                    .map(str::to_owned)
                    .or_else(|| item.subject.as_deref().map(file_basename).map(str::to_owned)),
                _ => item.subject.clone(),
            };
            let label = item.live_headline(subject.as_deref(), loc);
            return WorkHeadline {
                label,
                active: true,
                step_count,
            };
        }
        return WorkHeadline {
            label: loc.pick("正在思考", "Thinking").to_owned(),
            active: true,
            step_count,
        };
    }

    let elapsed_ms = turn
        .finished_ms
        .filter(|&end| !running && turn.started_ms > 0 && end >= turn.started_ms)
        .map(|end| end - turn.started_ms);
    let label = match (elapsed_ms, tool_count) {
        (Some(ms), 0) => {
            let dur = compact_duration(ms, loc);
            match loc {
                UiLocale::Zh => format!("已思考 {dur}"),
                UiLocale::En => format!("Thought for {dur}"),
            }
        }
        (Some(ms), t) => {
            let dur = compact_duration(ms, loc);
            match loc {
                UiLocale::Zh => format!("已思考 {dur} · {t} 步"),
                UiLocale::En if t == 1 => format!("Thought for {dur} · 1 step"),
                UiLocale::En => format!("Thought for {dur} · {t} steps"),
            }
        }
        (None, 0) => loc.pick("已思考", "Thought").to_owned(),
        (None, t) => match loc {
            UiLocale::Zh => format!("已思考 · {t} 步"),
            UiLocale::En if t == 1 => "Thought · 1 step".to_owned(),
            UiLocale::En => format!("Thought · {t} steps"),
        },
    };

    WorkHeadline {
        label,
        active: false,
        step_count,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Search,
    Read,
    List,
    JavaScript,
    Command,
    Edit,
    Web,
    Fetch,
    Agent,
    Wait,
    Image,
    Other,
}

impl Kind {
    fn phrase(self, running: bool, loc: UiLocale) -> &'static str {
        let (present, past) = match self {
            Self::Search => (("正在搜索", "Searching"), ("已搜索", "Searched")),
            Self::Read => (
                ("正在读取文件", "Reading file"),
                ("已读取文件", "Read file"),
            ),
            Self::List => (
                ("正在查看目录", "Listing directory"),
                ("已查看目录", "Listed directory"),
            ),
            Self::Command => (
                ("正在运行命令", "Running command"),
                ("运行了命令", "Ran command"),
            ),
            Self::JavaScript => (
                ("正在运行 JavaScript", "Running JavaScript"),
                ("已运行 JavaScript", "Ran JavaScript"),
            ),
            Self::Edit => (
                ("正在编辑文件", "Editing file"),
                ("已编辑文件", "Edited file"),
            ),
            Self::Web => (
                ("正在搜索网页", "Searching the web"),
                ("已搜索网页", "Searched the web"),
            ),
            Self::Fetch => (
                ("正在获取网页", "Fetching page"),
                ("已获取网页", "Fetched page"),
            ),
            Self::Agent => (
                ("正在运行子任务", "Running subagent"),
                ("已运行子任务", "Ran subagent"),
            ),
            Self::Wait => (("正在等待", "Waiting"), ("等待已结束", "Finished waiting")),
            Self::Image => (
                ("正在查看图像", "Viewing image"),
                ("已查看图像", "Viewed image"),
            ),
            Self::Other => (
                ("正在调用工具", "Calling tool"),
                ("已调用工具", "Called tool"),
            ),
        };
        let (zh, en) = if running { present } else { past };
        loc.pick(zh, en)
    }
}
fn short(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    let mut chars = line.chars();
    let mut brief: String = chars.by_ref().take(44).collect();
    if chars.next().is_some() {
        brief.push('…');
    }
    brief
}

fn args(tool: &Tool) -> Option<Cow<'_, Value>> {
    let input = tool.input.as_ref()?;
    if !tool.input_partial
        && let Some(text) = input.as_str()
        && text.trim_start().starts_with('{')
        && let Ok(value @ Value::Object(_)) = serde_json::from_str(text)
    {
        return Some(Cow::Owned(value));
    }
    Some(Cow::Borrowed(input))
}

fn string_arg<'a>(input: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| input?.get(key)?.as_str().filter(|s| !s.trim().is_empty()))
}

fn command(tool: &Tool, input: Option<&Value>) -> Option<String> {
    let value = input?;
    let name = tool
        .native_type
        .as_deref()
        .or(tool.name.as_deref())
        .unwrap_or("");
    let raw = string_arg(input, &["command", "cmd", "CommandLine"])
        .map(str::to_owned)
        .or_else(|| {
            let words = value
                .get("command")
                .or_else(|| value.get("cmd"))?
                .as_array()?;
            Some(shell_words::join(
                words
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<Vec<_>>>()?,
            ))
        })
        .or_else(|| {
            matches!(
                name,
                "commandExecution" | "Bash" | "bash" | "shell" | "exec_command"
            )
            .then(|| value.as_str().map(str::to_owned))
            .flatten()
        })?;
    Some(unwrap_shell_command(&raw))
}

struct Summary {
    kind: Kind,
    subject: Option<String>,
}

impl Summary {
    fn label(&self, state: Phase, loc: UiLocale) -> String {
        let label = self.kind.phrase(state == Phase::Running, loc);
        // A failure or cancellation must never read as a successfully performed action.
        let subject = self.subject.as_deref().filter(|s| !s.is_empty());
        if matches!(state, Phase::Failed | Phase::Cancelled | Phase::Unfinished) {
            return subject.map_or_else(
                || state.label(loc).to_owned(),
                |name| format!("{} · {name}", state.label(loc)),
            );
        }
        match subject {
            Some(subject) if self.kind == Kind::Other => subject.to_owned(),
            Some(subject) => format!("{label} · {subject}"),
            None => label.to_owned(),
        }
    }

    /// Crisp Antigravity-style single-line headline while actively running a tool
    /// (e.g. `Reading Cargo.toml`, `正在读取 Cargo.toml`, `Running cargo test`).
    fn live_headline(&self, subject: Option<&str>, loc: UiLocale) -> String {
        let verb = match self.kind {
            Kind::Read => loc.pick("正在读取", "Reading"),
            Kind::Edit => loc.pick("正在编辑", "Editing"),
            Kind::Command => loc.pick("正在运行", "Running"),
            Kind::Search => loc.pick("正在搜索", "Searching"),
            Kind::List => loc.pick("正在查看", "Listing"),
            Kind::JavaScript => loc.pick("正在运行 JS", "Running JS"),
            Kind::Web => loc.pick("正在检索网页", "Searching web"),
            Kind::Fetch => loc.pick("正在获取网页", "Fetching"),
            Kind::Agent => loc.pick("正在执行子任务", "Running subagent"),
            Kind::Wait => loc.pick("正在等待", "Waiting"),
            Kind::Image => loc.pick("正在查看图像", "Viewing"),
            Kind::Other => loc.pick("正在调用", "Running"),
        };
        match subject.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => format!("{verb} {s}"),
            None => verb.to_owned(),
        }
    }

    /// Short past/present verb for each row inside the expanded Antigravity activity list.
    fn compact_verb(&self, state: Phase, loc: UiLocale) -> &'static str {
        if matches!(state, Phase::Failed | Phase::Cancelled | Phase::Unfinished) {
            return state.label(loc);
        }
        let running = state == Phase::Running;
        match self.kind {
            Kind::Read => if running { loc.pick("正在读取", "Reading") } else { loc.pick("已读取", "Analyzed") },
            Kind::Edit => if running { loc.pick("正在编辑", "Editing") } else { loc.pick("已编辑", "Edited") },
            Kind::Command => if running { loc.pick("正在运行", "Running") } else { loc.pick("运行了", "Ran") },
            Kind::Search => if running { loc.pick("正在搜索", "Searching") } else { loc.pick("搜索了", "Searched") },
            Kind::List => if running { loc.pick("正在查看", "Listing") } else { loc.pick("查看了", "Listed") },
            Kind::JavaScript => if running { loc.pick("正在运行", "Running") } else { loc.pick("运行了", "Ran") },
            Kind::Web => if running { loc.pick("正在检索", "Searching") } else { loc.pick("检索了", "Searched") },
            Kind::Fetch => if running { loc.pick("正在获取", "Fetching") } else { loc.pick("获取了", "Fetched") },
            Kind::Agent => if running { loc.pick("子任务", "Running") } else { loc.pick("子任务", "Subagent") },
            Kind::Wait => if running { loc.pick("等待中", "Waiting") } else { loc.pick("已等待", "Waited") },
            Kind::Image => if running { loc.pick("查看图像", "Viewing") } else { loc.pick("查看了", "Viewed") },
            Kind::Other => if running { loc.pick("调用中", "Calling") } else { loc.pick("调用了", "Called") },
        }
    }
}

fn summary(tool: &Tool, runtime: &str, loc: UiLocale) -> Summary {
    let data = args(tool);
    let input = data.as_deref();
    let name = tool
        .tool_name
        .as_deref()
        .or(tool.name.as_deref())
        .unwrap_or("");
    let bare = name
        .rsplit(['/', '.'])
        .next()
        .unwrap_or(name)
        .rsplit("__")
        .next()
        .unwrap_or(name);
    let hint = string_arg(input, &["title", "description", "summary", "toolSummary"]);
    let returned_image = tool
        .result
        .as_ref()
        .and_then(|r| r.content.as_ref())
        .is_some_and(|parts| parts.iter().any(|p| matches!(p, OutputPart::Image { .. })));
    let agent_wait = matches!(tool.native_type.as_deref(), Some("collabAgentToolCall" | "collabToolCall"))
        && matches!(bare, "wait" | "wait_agent" | "waitAgent");
    let (kind, subject) = if agent_wait {
        (Kind::Wait, Some(loc.pick("子任务", "Subagent").to_owned()))
    } else if returned_image && matches!(bare, "read" | "Read" | "read_file") {
        (
            Kind::Image,
            string_arg(input, &["file_path", "path"]).map(short),
        )
    } else if matches!(bare, "js" | "node_repl" | "javascript") {
        (Kind::JavaScript, hint.map(short))
    } else if matches!(
        bare,
        "view_image" | "imageView" | "viewImage" | "open_image"
    ) {
        (
            Kind::Image,
            hint.map(short)
                .or_else(|| string_arg(input, &["path", "file_path"]).map(short)),
        )
    } else if let Some(cmd) = command(tool, input) {
        let words = shell_words::split(&cmd).unwrap_or_default();
        let executable = words
            .first()
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or("");
        let args = words.get(1..).unwrap_or_default();
        let operand = args.iter().find(|s| !s.starts_with('-'));
        let compound = args
            .iter()
            .any(|a| matches!(a.as_str(), "|" | "||" | "&&" | ";" | ">" | ">>"));
        let (kind, subject) = match executable {
            "rg" | "grep" if !compound => (Kind::Search, operand.map(|s| short(s))),
            "ls" | "dir" if !compound => (Kind::List, operand.map(|s| short(s))),
            "cat" | "head" | "tail" if !compound => (
                Kind::Read,
                args.last()
                    .filter(|p| !p.starts_with('-'))
                    .map(|p| short(p)),
            ),
            "sed"
                if !compound
                    && args.first().is_some_and(|a| a == "-n")
                    && args.get(1).is_some_and(|a| {
                        a.ends_with('p')
                            && a.chars().all(|c| c.is_ascii_digit() || ",;$p".contains(c))
                    }) =>
            {
                (Kind::Read, args.get(2).map(|p| short(p)))
            }
            "git" | "cargo" | "npm" if !compound => (
                Kind::Command,
                Some(short(
                    &words.iter().take(2).cloned().collect::<Vec<_>>().join(" "),
                )),
            ),
            _ => (
                Kind::Command,
                (!executable.is_empty()).then(|| short(executable)),
            ),
        };
        (kind, hint.map(short).or(subject))
    } else {
        let native = tool.action(runtime);
        let kind = match native.kind {
            ToolActionKind::RunCommand => Kind::Command,
            ToolActionKind::ReadFile => Kind::Read,
            ToolActionKind::EditFile => Kind::Edit,
            ToolActionKind::Search => Kind::Search,
            ToolActionKind::Web => Kind::Web,
            ToolActionKind::Fetch => Kind::Fetch,
            ToolActionKind::Subagent => Kind::Agent,
            ToolActionKind::Wait => Kind::Wait,
            _ => Kind::Other,
        };
        let subject = hint
            .map(short)
            .or_else(|| native.paths.first().map(|s| short(s)))
            .or_else(|| {
                string_arg(
                    input,
                    &["agent_name", "task_name", "query", "pattern", "path", "url"],
                )
                .map(short)
            })
            .or_else(|| {
                (kind == Kind::Web)
                    .then(|| input?.as_str().map(short))
                    .flatten()
            });
        if kind == Kind::Other {
            let office = (loc == UiLocale::Zh)
                .then(|| office_mcp_summary(bare, input))
                .flatten();
            let name = (!bare.is_empty()).then(|| short(bare));
            (kind, office.or(subject).or(name))
        } else {
            (kind, subject)
        }
    };
    Summary { kind, subject }
}

/// Split a public reasoning summary into its short disclosure and the remaining body.
pub(super) fn reasoning_summary(text: &str) -> Option<(&str, &str)> {
    let (line, body) = text.trim().split_once('\n')?;
    let line = line.trim();
    let heading = if let Some(bold) = line.strip_prefix("**") {
        bold.strip_suffix("**")?
    } else {
        line.trim_start_matches('#')
    };
    let heading = heading.trim();
    let body = body.trim_start();
    (!heading.is_empty() && !body.is_empty() && heading.chars().take(81).count() <= 80)
        .then_some((heading, body))
}

pub(super) fn shimmer(
    id: SharedString,
    text: SharedString,
    size: f32,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextShimmer> {
    let size = f32::from(StudioPalette::get(cx).font_size(size));
    let key = SharedString::from(format!("{id}-{}", size.to_bits()));
    let view = window
        .use_keyed_state(key, cx, |_, cx| {
            cx.new(|cx| {
                TextShimmer::new(text.clone(), cx)
                    .with_font_size(size)
                    .with_highlight_strength(0.88)
                    .with_duration(std::time::Duration::from_millis(1650))
            })
        })
        .read(cx)
        .clone();
    view.update(cx, |view, cx| view.set_text(text, cx));
    view
}

pub(super) fn chevron(
    id: SharedString,
    open: bool,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let position = pro_spring_f32(id, f32::from(open), 0.18, window, cx).clamp(0., 1.);
    let angle = (position - 1.) * std::f32::consts::FRAC_PI_2;
    kui::primitives::glyph::transformed(Glyph::Down, ICON_SM, color, angle, 1., (0., 0.), 1.)
        .into_any_element()
}

/// Semantic icon, one line of status, and a disclosure affordance flush with the reply.
pub(super) fn activity_line(
    id: SharedString,
    icon: ProIcon,
    label: String,
    state: Phase,
    open: bool,
    s: &StudioPalette,
    window: &mut Window,
    cx: &mut App,
) -> Tactile {
    let active = state == Phase::Running;
    let tone = if state == Phase::Failed {
        s.pro.red_ink
    } else {
        s.muted
    };
    let text: AnyElement = if active {
        let text: SharedString = label.clone().into();
        let shimmer = shimmer(format!("{id}-shimmer").into(), text, FS_UI, window, cx);
        div()
            .min_w_0()
            .overflow_hidden()
            .child(shimmer)
            .into_any_element()
    } else {
        div()
            .min_w_0()
            .truncate()
            .child(label.clone())
            .into_any_element()
    };
    let body = div()
        .group(id.clone())
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_none().child(pro_icon(icon, ICON_SM, tone)))
        .child(text)
        .child(
            div()
                .flex_none()
                .when(
                    !open && !window.last_input_was_keyboard() && !window.last_input_was_touch(),
                    |d| d.opacity(0.).group_hover(id.clone(), |h| h.opacity(1.)),
                )
                .child(chevron(format!("{id}-chevron").into(), open, s.faint, window, cx)),
        );
    Tactile::inline(id, s)
        .aria(label)
        .expanded(open)
        .ml(px(-6.))
        .px(px(6.))
        .max_w_full()
        .h(px(CTRL_SM_H))
        .text_size(s.font_size(FS_UI))
        .line_height(s.line_height(LH_UI))
        .ink(tone, s.ink)
        .child(body)
}

pub(super) fn branch_header(
    turn: Uuid,
    ix: usize,
    path: &[&str],
    loc: UiLocale,
    s: &StudioPalette,
    window: &mut Window,
    cx: &mut Context<KarWorkbench>,
) -> (AnyElement, Fold) {
    let key = SharedString::from(format!("branch-{turn}-{ix}"));
    let state = window.use_keyed_state(key.clone(), cx, |_, _| true);
    let open = *state.read(cx);
    let fold = Fold::get(SharedString::from(format!("{key}-body")), open, 50., 0.18, window, cx);
    let name = path.last().filter(|id| Uuid::parse_str(id).is_err()).map(|id| short(id));
    let label = loc.pick("子任务", "Subagent");
    let caption = name.map_or_else(|| label.to_owned(), |name| format!("{label} · {name}"));
    let full = format!("{label} · {}", path.join(" › "));
    let show_path = !path.is_empty() && full != caption;
    let header = Tactile::inline(key.clone(), s)
        .aria(full.clone())
        .when(show_path, |button| button.tip(full))
        .expanded(open)
        .h(px(CTRL_SM_H))
        .max_w_full()
        .ml(px(-5.))
        .px(px(5.))
        .gap(px(6.))
        .ink(s.muted, s.ink)
        .child(pro_icon(ProIcon::GitBranch, ICON_SM, s.muted))
        .child(div().min_w_0().truncate().text_size(s.font_size(FS_UI)).child(if show_path {
            caption.into_any_element()
        } else {
            crate::ui_motion::overflow_label("subagent-name", caption).into_any_element()
        }))
        .child(chevron(format!("{key}-chevron").into(), open, s.faint, window, cx))
        .on_press(cx, move |_, _, cx| {
            state.update(cx, |open, cx| {
                *open = !*open;
                cx.notify();
            })
        });
    (header.into_any_element(), fold)
}

fn file_ext_badge(filename: &str, s: &StudioPalette) -> AnyElement {
    let ext = filename
        .rsplit('.')
        .next()
        .filter(|e| *e != filename)
        .unwrap_or("")
        .to_ascii_lowercase();
    let badge: Option<(&'static str, Hsla)> = match ext.as_str() {
        "rs" => Some(("R", s.pro.orange)),
        "ts" | "tsx" => Some(("TS", s.pro.blue)),
        "js" | "jsx" | "mjs" => Some(("JS", s.pro.amber)),
        "py" => Some(("PY", s.pro.teal)),
        "go" => Some(("GO", s.pro.cyan)),
        "toml" | "yaml" | "yml" | "json" => Some(("{}", s.muted)),
        "md" | "mdx" | "txt" => Some(("M", s.muted)),
        "sh" | "zsh" | "bash" => Some(("$", s.pro.green)),
        "html" | "css" | "scss" => Some(("<>", s.pro.purple)),
        _ => None,
    };
    if let Some((glyph, tone)) = badge {
        div()
            .flex_none()
            .min_w(px(16.))
            .h(px(16.))
            .px(px(3.))
            .rounded(px(4.))
            .bg(tone.opacity(if s.dark { 0.16 } else { 0.12 }))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tone)
            .child(glyph)
            .into_any_element()
    } else {
        div()
            .flex_none()
            .size(px(15.))
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::PageDoc, 12.5, s.muted))
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn compact_tool_row(
    id: SharedString,
    tool: &Tool,
    item: &Summary,
    state: Phase,
    open: bool,
    loc: UiLocale,
    s: &StudioPalette,
    window: &mut Window,
    cx: &mut App,
) -> Tactile {
    let active = state == Phase::Running;
    let verb = item.compact_verb(state, loc);
    let verb_color = if state == Phase::Failed {
        s.pro.red_ink
    } else {
        s.muted
    };
    let data = args(tool);
    let input = data.as_deref();
    let is_file_step = matches!(item.kind, Kind::Read | Kind::Edit);
    let raw_file = is_file_step.then(|| {
        string_arg(
            input,
            &["file_path", "path", "Path", "TargetFile", "target_file"],
        )
        .map(str::to_owned)
        .or_else(|| item.subject.clone())
    }).flatten();
    let line_range = is_file_step.then(|| file_line_range(input)).flatten();

    let aria_label = item.label(state, loc);
    let mut row = div()
        .group(id.clone())
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.));

    if active {
        let shimmer_text = if let Some(ref f) = raw_file {
            let base = file_basename(f);
            match line_range.as_deref() {
                Some(r) => format!("{verb} {base} {r}"),
                None => format!("{verb} {base}"),
            }
        } else {
            item.live_headline(item.subject.as_deref(), loc)
        };
        row = row.child(
            div()
                .min_w_0()
                .overflow_hidden()
                .child(shimmer(
                    format!("{id}-shimmer").into(),
                    shimmer_text.into(),
                    FS_CONTROL,
                    window,
                    cx,
                )),
        );
    } else if let Some(ref f) = raw_file {
        let base = file_basename(f).to_owned();
        row = row
            .child(div().flex_none().text_color(verb_color).child(verb))
            .child(file_ext_badge(&base, s))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(s.text)
                    .child(base),
            )
            .when_some(line_range, |r, range| {
                r.child(
                    div()
                        .flex_none()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .text_color(s.faint)
                        .child(range),
                )
            });
    } else {
        let subject = item
            .subject
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        row = row
            .child(div().flex_none().text_color(verb_color).child(verb))
            .when_some(subject, |r, subj| {
                r.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(s.text)
                        .child(subj.to_owned()),
                )
            });
    }

    row = row.child(
        div()
            .flex_none()
            .opacity(if open { 0.85 } else { 0.45 })
            .group_hover(id.clone(), |h| h.opacity(0.95))
            .child(chevron(
                format!("{id}-chevron").into(),
                open,
                s.faint,
                window,
                cx,
            )),
    );

    Tactile::inline(id, s)
        .aria(aria_label)
        .expanded(open)
        .ml(px(-5.))
        .px(px(5.))
        .max_w_full()
        .h(px(26.))
        .text_size(s.font_size(FS_CONTROL))
        .line_height(s.line_height(LH_CONTROL))
        .ink(verb_color, s.ink)
        .child(row)
}

impl KarWorkbench {
    pub(super) fn render_tool_run(
        &self,
        turn_id: Uuid,
        calls: &[(usize, &Tool)],
        running: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let runtime = self.projected.info.as_ref().map_or("", |i| &i.runtime);
        let mut list = div().w_full().min_w_0().flex().flex_col().gap(px(2.));
        for (ix, tool) in calls {
            let item = summary(tool, runtime, loc);
            let state = phase(tool, running);
            let address = (turn_id, *ix);
            let open = self.tool_detail == Some(address);
            let id = SharedString::from(format!("activity-{turn_id}-{ix}"));
            let row = compact_tool_row(id, tool, &item, state, open, loc, s, window, cx)
                .on_press(cx, move |wb, _, cx| {
                    wb.tool_detail = (!open).then_some(address);
                    cx.notify();
                });
            list = list.child(if running {
                arrive(
                    div().child(row),
                    SharedString::from(format!("tool-arrival-{turn_id}-{ix}")),
                    0,
                    4.,
                    cx,
                )
            } else {
                row.into_any_element()
            });
            let detail = Fold::get(
                SharedString::from(format!("activity-detail-{turn_id}-{ix}")),
                open,
                64.,
                0.18,
                window,
                cx,
            );
            if detail.mounted() {
                list = list.child(detail.wrap(
                    0.,
                    self.render_activity_detail(address, tool, item.kind, state, s, window, cx),
                ));
            }
        }
        list
    }

    fn render_activity_detail(
        &self,
        key: (Uuid, usize),
        tool: &Tool,
        kind: Kind,
        state: Phase,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let result = tool.result.as_ref();
        // Decode only images the tool actually returned, and only while its details are open.
        let mut previews = Vec::new();
        if let Some(content) = result.and_then(|r| r.content.as_ref()) {
            for (index, part) in content.iter().enumerate() {
                if let OutputPart::Image { media_type, data } = part
                    && let Some(preview) =
                        recorded_image(key, index, media_type, data, s, window, cx)
                {
                    previews.push(preview);
                }
            }
        }
        let mut gallery = div().w_full().min_w_0().flex().flex_col().gap(px(4.));
        if !previews.is_empty() {
            let key: SharedString = format!("image-metadata-{}-{}", key.0, key.1).into();
            let details = window.use_keyed_state(key.clone(), cx, |_, _| kind != Kind::Image);
            let open = *details.read(cx);
            let label = loc.pick("调用详情", "Call details");
            gallery = gallery.child(
                div()
                    .w_full()
                    .min_w_0()
                    .ml(px(6.))
                    .pl(px(14.))
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .children(previews),
                    )
                    .child(
                        Tactile::ghost(key, s)
                            .aria(label)
                            .expanded(open)
                            .ml(px(-4.))
                            .px(px(4.))
                            .h(px(24.))
                            .text_size(s.font_size(FS_META))
                            .ink(s.muted, s.ink)
                            .gap(px(4.))
                            .child(label)
                            .child(pro_icon(
                                if open {
                                    ProIcon::ChevronDown
                                } else {
                                    ProIcon::ChevronRight
                                },
                                ICON_XS,
                                s.faint,
                            ))
                            .on_press(cx, move |_, _, cx| {
                                details.update(cx, |open, _| *open = !*open);
                                cx.notify();
                            }),
                    ),
            );
            if !open {
                return gallery;
            }
        }
        let data = args(tool);
        let input = data.as_deref();
        let raw_command = command(tool, input);
        let code = (kind == Kind::JavaScript)
            .then(|| string_arg(input, &["code", "script", "js"]).or_else(|| input?.as_str()))
            .flatten();
        let mut parts = Vec::new();
        if let Some(cmd) = raw_command.as_ref() {
            parts.push(("command", loc.pick("命令", "Command"), cmd.to_owned()));
        } else if let Some(code) = code {
            parts.push(("code", "JavaScript", code.to_owned()));
        }
        if let Some(mut value) = data.as_deref().cloned() {
            if raw_command.is_some() || code.is_some() {
                if let Some(map) = value.as_object_mut() {
                    for key in [
                        "cmd",
                        "command",
                        "CommandLine",
                        "code",
                        "js",
                        "script",
                        "title",
                        "description",
                        "summary",
                        "toolSummary",
                    ] {
                        map.remove(key);
                    }
                } else {
                    value = Value::Null;
                }
            }
            if !value.is_null() && !value.as_object().is_some_and(|v| v.is_empty()) {
                let args = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| serde_json::to_string_pretty(&value).unwrap_or_default());
                parts.push(("input", loc.pick("参数", "Input"), args));
            }
        }
        let output = result.and_then(|r| r.content.as_ref()).map(|parts| {
            parts
                .iter()
                .map(|part| match part {
                    OutputPart::Text { text } => text.clone(),
                    OutputPart::Image { media_type, .. } => {
                        format!("[{} · {media_type}]", loc.pick("图片", "Image"))
                    }
                    OutputPart::Other { value } => {
                        serde_json::to_string_pretty(value).unwrap_or_default()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        });
        if let Some(out) = output.filter(|s| !s.is_empty()) {
            parts.push(("output", loc.pick("输出", "Output"), out));
        } else if !tool.preview.is_empty() {
            parts.push((
                "progress",
                loc.pick("过程输出", "Progress output"),
                tool.preview.clone(),
            ));
        }
        let mut box_el = div()
            .w_full()
            .min_w_0()
            .pl(px(22.))
            .pt(px(2.))
            .pb(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.));
        let status = state.label(loc);
        let meta = result
            .and_then(|r| r.exit_code)
            .map(|code| format!("{status} · {} {code}", loc.pick("退出码", "Exit code")))
            .unwrap_or_else(|| status.to_owned());
        let identity = tool.tool_name.as_deref().or(tool.name.as_deref());
        let identity = match (tool.server.as_deref(), identity) {
            (Some(server), Some(name)) => Some(format!("{server} / {name}")),
            (_, name) => name.map(str::to_owned),
        };
        box_el = box_el.child(
            div()
                .w_full().min_w_0().flex().items_center().gap(px(8.))
                .text_size(s.font_size(FS_META))
                .text_color(if state == Phase::Failed {
                    s.pro.red_ink
                } else {
                    s.muted
                })
                .child(div().flex_none().child(meta))
                .when_some(identity, |row, name| row.child(
                    div().min_w_0().truncate().text_color(s.muted).child(name)
                )),
        );
        let is_output = |part: &str| matches!(part, "output" | "progress");
        let has_input = parts.iter().any(|(part, _, _)| !is_output(part));
        let has_output = parts.iter().any(|(part, _, _)| is_output(part));
        let mut tabs = None;
        if has_input && has_output {
            let id = SharedString::from(format!("tool-payload-{}-{}", key.0, key.1));
            let side = window.use_keyed_state(id.clone(), cx, |_, _| true);
            let show_output = *side.read(cx);
            let strip = SelectionStrip::options(
                id, loc.pick("调用详情", "Call details"), Group::Inline,
                [(false, loc.pick("输入", "Input")), (true, loc.pick("输出", "Output"))],
                show_output, s, cx, move |_, selected, _, cx| {
                    side.update(cx, |side, cx| { *side = selected; cx.notify(); });
                },
            );
            parts.retain(|(part, _, _)| is_output(part) == show_output);
            // A single payload needs only one heading. Share its row with Copy.
            if parts.len() == 1 {
                tabs = Some(strip);
            } else {
                box_el = box_el.child(div().flex().child(strip));
            }
        }
        let code_size = crate::ui_primitives::effective_code_font_size(cx);
        for (part, label, text) in parts {
            let id = format!("activity-{}-{}-{part}", key.0, key.1);
            let is_final_json =
                !tool.input_partial && tool.finished && matches!(part, "input" | "output");
            if is_final_json
                && text.trim_start().starts_with(['{', '['])
                && let Ok(value @ (Value::Object(_) | Value::Array(_))) =
                    serde_json::from_str(&text)
            {
                if let Some(strip) = tabs.take() {
                    box_el = box_el.child(div().flex().child(strip));
                }
                let viewer = self.tool_json_viewers.borrow_mut().entry(id.clone()).or_insert_with(|| {
                    cx.new(|cx| JsonViewer::new(label, value, window, cx).with_max_height(180.))
                }).clone();
                box_el = box_el.child(
                    div()
                        .id(SharedString::from(format!("{id}-json-wrap")))
                        .w_full()
                        .min_w_0()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(viewer),
                );
                continue;
            }
            let copy = copy_text_button(
                format!("{id}-copy"),
                format!("{} {label}", loc.pick("复制", "Copy")),
                text.clone().into(),
                window,
                cx,
            );
            let view = div()
                .id(SharedString::from(id))
                .w_full()
                .min_w_0()
                .max_h(px(160.))
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .tab_stop(true)
                .font_family(mono_font(cx))
                .text_size(px(code_size))
                .line_height(px(code_size * 1.5))
                .text_color(if part == "output" && state == Phase::Failed {
                    s.pro.red_ink
                } else {
                    s.ink
                })
                .child(text);
            let heading = match tabs.take() {
                Some(strip) => strip.into_any_element(),
                None => div().text_size(s.font_size(FS_META)).text_color(s.muted)
                    .child(label).into_any_element(),
            };
            box_el = box_el
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(heading)
                        .child(copy),
                )
                .child(view);
        }
        gallery.child(box_el)
    }
}

fn recorded_image(
    key: (Uuid, usize),
    index: usize,
    mime: &str,
    data: &str,
    s: &StudioPalette,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::sync::Arc;

    let format = ImageFormat::from_mime_type(mime)?;
    let id: SharedString = format!("tool-image-{}-{}-{index}", key.0, key.1).into();
    let cached = window.use_keyed_state(id, cx, |_, _| {
        None::<(String, ImageFormat, Option<Arc<Image>>)>
    });
    let image = cached.update(cx, |cache, _| {
        if cache
            .as_ref()
            .is_none_or(|(old, fmt, _)| old != data || *fmt != format)
        {
            let image = STANDARD
                .decode(data)
                .ok()
                .filter(|b| !b.is_empty())
                .map(|bytes| Arc::new(Image::from_bytes(format, bytes)));
            *cache = Some((data.to_owned(), format, image));
        }
        cache.as_ref()?.2.clone()
    })?;
    Some(
        div()
            .w(px(132.))
            .max_w_full()
            .h(px(82.))
            .rounded(px(R_CTRL))
            .border_1()
            .border_color(s.line_soft)
            .overflow_hidden()
            .child(img(image).size_full().object_fit(ObjectFit::Contain))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Phase, Tool, UiLocale, Value, args, command, phase, reasoning_summary, summary,
        unwrap_shell_command,
    };
    use serde_json::json;

    #[test]
    fn reasoning_disclosure_separates_complete_headings_from_their_details() {
        assert_eq!(reasoning_summary("**Inspecting changes"), None);
        assert_eq!(reasoning_summary("Scoping the"), None);
        assert_eq!(reasoning_summary("**Checking files**\n\n"), None);
        assert_eq!(reasoning_summary("**Inspecting changes**\n\nThree files."), Some(("Inspecting changes", "Three files.")));
        assert_eq!(reasoning_summary("## 检查项目\n内容"), Some(("检查项目", "内容")));
        assert_eq!(reasoning_summary("Checking the manifest\nNext step"), Some(("Checking the manifest", "Next step")));
        assert_eq!(reasoning_summary(&format!("{}\nbody", "字".repeat(81))), None);
    }

    #[test]
    fn command_display_preserves_flags_quotes_and_legacy_argument_vectors() {
        let command_text = "python -c 'print(\"a b\")'";
        assert_eq!(unwrap_shell_command(command_text), command_text);
        let words = json!({"command": ["/bin/zsh", "-lc", command_text]});
        let tool = Tool {
            input: Some(Value::String(words.to_string())),
            name: Some("Bash".into()),
            ..Default::default()
        };
        assert_eq!(
            command(&tool, args(&tool).as_deref()).as_deref(),
            Some(command_text)
        );
    }

    #[test]
    fn semantic_actions_follow_the_provider_and_completed_commands_keep_their_subject() {
        use super::Kind;
        let read = Tool {
            name: Some("Read".into()),
            input: Some(json!({"file_path": "notes.txt"})),
            ..Default::default()
        };
        let action = summary(&read, "claude", UiLocale::Zh);
        assert_eq!(action.kind, Kind::Read);
        assert_eq!(
            action.label(Phase::Running, UiLocale::Zh),
            "正在读取文件 · notes.txt"
        );
        assert_eq!(
            action.label(Phase::Succeeded, UiLocale::Zh),
            "已读取文件 · notes.txt"
        );
        let agent = Tool {
            native_type: Some("collabAgentToolCall".into()),
            ..Default::default()
        };
        assert_eq!(summary(&agent, "codex", UiLocale::En).kind, Kind::Agent);
        let wait = Tool { tool_name: Some("wait".into()), ..agent };
        for runtime in ["codex", ""] {
            let action = summary(&wait, runtime, UiLocale::En);
            assert_eq!(action.kind, Kind::Wait);
            assert_eq!(action.label(Phase::Succeeded, UiLocale::En), "Finished waiting · Subagent");
        }
    }

    #[test]
    fn missing_end_or_exit_status_does_not_imply_success() {
        let mut tool = Tool::default();
        assert_eq!(phase(&tool, true), Phase::Running);
        assert_eq!(phase(&tool, false), Phase::Unfinished);
        tool.finished = true;
        assert_eq!(phase(&tool, false), Phase::Ended);
        tool.result = Some(kar::ToolResult {
            exit_code: Some(2),
            ..Default::default()
        });
        assert_eq!(phase(&tool, false), Phase::Failed);
    }

    #[test]
    fn unrelated_output_and_javascript_source_are_never_row_titles() {
        let tool = Tool {
            name: Some("inspect".into()),
            preview: "An arbitrary long program output".into(),
            ..Default::default()
        };
        assert_eq!(
            summary(&tool, "codex", UiLocale::Zh).label(Phase::Succeeded, UiLocale::Zh),
            "inspect"
        );
        let js = Tool {
            tool_name: Some("js".into()),
            input: Some(json!({"code":"console.log(1)","title":"Inspect document"})),
            ..Default::default()
        };
        assert_eq!(
            summary(&js, "codex", UiLocale::En).label(Phase::Running, UiLocale::En),
            "Running JavaScript · Inspect document"
        );
    }

    #[test]
    fn antigravity_single_line_headline_tracks_thinking_tools_streaming_and_settlement() {
        use super::{
            compact_duration, file_basename, file_line_range, is_activity_fold_item,
            turn_work_headline,
        };
        use kar::{
            chat::{ChatTurn, Item, Role, TimelineItem},
            observe::Agent,
        };

        let root = Agent {
            session_id: Some("root".into()),
            path: vec![],
        };
        let mut turn: ChatTurn = serde_json::from_value(json!({
            "id": uuid::Uuid::new_v4(),
            "started_ms": 1_000_000,
            "status": "running",
            "items": []
        }))
        .unwrap();

        // 1. Fresh turn with only user prompt -> shimmering "Thinking" / "正在思考"
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Message {
                role: Role::User,
                text: "Fix terminal IME".into(),
                provider_id: None,
                complete: true,
            },
        });
        let steps = crate::ui_chat::turn_steps::TurnSteps::new(&turn, Some("root"));
        let hl_zh = turn_work_headline(&turn, &steps, "claude", true, UiLocale::Zh);
        let hl_en = turn_work_headline(&turn, &steps, "claude", true, UiLocale::En);
        assert!(hl_zh.active);
        assert_eq!(hl_zh.label, "正在思考");
        assert_eq!(hl_en.label, "Thinking");

        // 2. Active Reasoning + active Read tool -> "正在读取 Cargo.toml" / "Reading Cargo.toml"
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Message {
                role: Role::Reasoning,
                text: "Checking workspace Cargo manifest".into(),
                provider_id: None,
                complete: true,
            },
        });
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Tool {
                id: "t1".into(),
                activity: Tool {
                    name: Some("Read".into()),
                    input: Some(json!({
                        "file_path": "/Users/leon/Documents/KWrok/kar-frontend/Cargo.toml",
                        "StartLine": 1,
                        "EndLine": 120
                    })),
                    finished: false,
                    ..Default::default()
                },
            },
        });
        let steps = crate::ui_chat::turn_steps::TurnSteps::new(&turn, Some("root"));
        assert!(is_activity_fold_item(&turn, &steps, 1));
        assert!(is_activity_fold_item(&turn, &steps, 2));
        let hl_zh = turn_work_headline(&turn, &steps, "claude", true, UiLocale::Zh);
        let hl_en = turn_work_headline(&turn, &steps, "claude", true, UiLocale::En);
        assert!(hl_zh.active);
        assert_eq!(hl_zh.label, "正在读取 Cargo.toml");
        assert_eq!(hl_en.label, "Reading Cargo.toml");

        // 3. Tool finishes, intermediate preamble arrives, then a second tool runs:
        //    second tool MUST still fold into work_rows (not dump into reply_rows!)
        if let Item::Tool { activity, .. } = &mut turn.items[2].item {
            activity.finished = true;
        }
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Message {
                role: Role::Assistant,
                text: "Let me run cargo test next.".into(),
                provider_id: None,
                complete: true,
            },
        });
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Tool {
                id: "t2".into(),
                activity: Tool {
                    name: Some("Bash".into()),
                    input: Some(json!({"command": "cargo test --locked"})),
                    finished: false,
                    ..Default::default()
                },
            },
        });
        let steps = crate::ui_chat::turn_steps::TurnSteps::new(&turn, Some("root"));
        assert!(is_activity_fold_item(&turn, &steps, 4));
        let hl_en = turn_work_headline(&turn, &steps, "claude", true, UiLocale::En);
        assert!(hl_en.active);
        assert_eq!(hl_en.label, "Running cargo test");

        // 4. Second tool finishes and final answer begins streaming -> shimmer stops, answer stays outside fold!
        if let Item::Tool { activity, .. } = &mut turn.items[4].item {
            activity.finished = true;
        }
        turn.items.push(TimelineItem {
            source: root.clone(),
            item: Item::Message {
                role: Role::Assistant,
                text: "All terminal IME issues are now fixed.".into(),
                provider_id: None,
                complete: false,
            },
        });
        let steps = crate::ui_chat::turn_steps::TurnSteps::new(&turn, Some("root"));
        assert!(!is_activity_fold_item(&turn, &steps, 5)); // final answer streams outside fold!
        assert!(is_activity_fold_item(&turn, &steps, 3)); // superseded preamble folds cleanly!
        let hl_stream = turn_work_headline(&turn, &steps, "claude", true, UiLocale::Zh);
        assert!(!hl_stream.active);
        assert_eq!(hl_stream.label, "已思考 · 2 步");

        // 5. Turn completes after 39s -> settled duration + step count
        turn.finished_ms = Some(1_039_000);
        turn.status = kar::chat::TurnStatus::Completed;
        let hl_done_zh = turn_work_headline(&turn, &steps, "claude", false, UiLocale::Zh);
        let hl_done_en = turn_work_headline(&turn, &steps, "claude", false, UiLocale::En);
        assert!(!hl_done_zh.active);
        assert_eq!(hl_done_zh.label, "已思考 39 秒 · 2 步");
        assert_eq!(hl_done_en.label, "Thought for 39s · 2 steps");

        // 6. Line range & basename & compact duration helpers
        assert_eq!(file_basename("/a/b/pty_terminal.rs"), "pty_terminal.rs");
        assert_eq!(
            file_line_range(Some(&json!({"StartLine": 1, "EndLine": 544}))).as_deref(),
            Some("#L1-544")
        );
        assert_eq!(
            file_line_range(Some(&json!({"offset": 10, "limit": 50}))).as_deref(),
            Some("#L10-59")
        );
        assert_eq!(compact_duration(500, UiLocale::En), "<1s");
        assert_eq!(compact_duration(95_000, UiLocale::Zh), "1 分 35 秒");
    }
}
