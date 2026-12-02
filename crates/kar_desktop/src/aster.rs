//! Aster's native ACP executable. New chats use Kar's owner-managed local launch profile.
//! Kar records the immutable profile revision in each chat for future resumes.
use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use axum::http::Method;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::{
    engine::Engine,
    types::{
        ModelCatalogState, ProviderAuthState, ProviderAvailability, ProviderModelOption,
        ProviderStatusInfo,
    },
};

pub(crate) const ID: &str = "aster";
const PREFIX: &str = "acp-profile:kwork-aster:";
const VERSION: &str = "9.3.7";

pub(crate) fn is_aster(id: &str) -> bool {
    id == ID || id.starts_with(PREFIX)
}

/// Returns `true` when `raw_text` is a read-only `/goal status` inquiry that still succeeds
/// even after an Aster ACP durable goal reaches terminal state.
pub(crate) fn is_goal_status_query(raw_text: &str) -> bool {
    raw_text.trim().eq_ignore_ascii_case("/goal status")
}

/// Slice of turns owned by the chat's *current* native session (strictly after any completed
/// cross-session handoff or portable-context fork boundary).
fn current_native_session_turns(history: &kar::chat::ChatHistory) -> &[kar::chat::ChatTurn] {
    let mut start = history
        .handoffs
        .iter()
        .filter(|h| h.status == kar::chat::HandoffStatus::Ready)
        .map(|h| h.through_turn)
        .max()
        .unwrap_or(0)
        .min(history.turns.len());
    if let Some(origin) = &history.chat.forked_from
        && origin.mode == kar::chat::ForkMode::PortableContext
        && let Some(pos) = history.turns.iter().position(|t| t.id == origin.turn)
    {
        start = start.max((pos + 1).min(history.turns.len()));
    }
    &history.turns[start..]
}

fn turn_user_text(turn: &kar::chat::ChatTurn) -> Option<&str> {
    turn.items.iter().find_map(|row| {
        if let kar::chat::Item::Message {
            role: kar::chat::Role::User,
            text,
            ..
        } = &row.item
        {
            Some(text.as_str())
        } else {
            None
        }
    })
}

fn turn_is_goal_execution(turn: &kar::chat::ChatTurn) -> bool {
    let Some(prompt) = turn_user_text(turn).map(str::trim) else {
        return false;
    };
    if !(prompt.starts_with("/goal")
        && prompt
            .as_bytes()
            .get(5)
            .is_some_and(|b| b.is_ascii_whitespace()))
    {
        return false;
    }
    let arg = prompt[5..].trim();
    !arg.is_empty()
        && !arg.eq_ignore_ascii_case("status")
        && !arg.eq_ignore_ascii_case("pause")
        && !arg.eq_ignore_ascii_case("clear")
        && !arg.eq_ignore_ascii_case("help")
}

fn turn_emitted_terminal_goal_marker(turn: &kar::chat::ChatTurn) -> bool {
    turn.items.iter().any(|row| {
        if let kar::chat::Item::Message {
            role: kar::chat::Role::Assistant,
            text,
            ..
        } = &row.item
        {
            let trimmed = text.trim();
            trimmed.starts_with("目标已完成")
                || trimmed.ends_with("目标已完成")
                || trimmed.contains("\n目标已完成")
                || trimmed.starts_with("目标已取消")
                || trimmed.ends_with("目标已取消")
                || trimmed.contains("\n目标已取消")
                || trimmed.contains("可新建会话开始其他任务")
                || trimmed.starts_with("Goal completed")
                || trimmed.ends_with("Goal completed")
                || trimmed.ends_with("Goal complete.")
                || trimmed.contains("\nGoal completed")
                || trimmed.starts_with("Goal cancelled")
                || trimmed.ends_with("Goal cancelled")
                || trimmed.ends_with("Goal cancelled.")
                || trimmed.contains("\nGoal cancelled")
        } else {
            false
        }
    })
}

/// Summary of an active or recently completed native `/goal` turn in an Aster ACP session,
/// enabling the composer mascot (`小bot`) status row to display goal progress beside the bot
/// identically to Codex/DSH goal sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AsterGoalSummary {
    pub(crate) objective: String,
    pub(crate) status: &'static str,
    pub(crate) started_ms: u64,
    pub(crate) finished_ms: Option<u64>,
    pub(crate) running: bool,
}

/// Extract the objective text from a live composer `/goal` draft (e.g. `"/goal"` -> `Some("")`,
/// `"/goal 优化体验"` -> `Some("优化体验")`, `"/goal set fix"` -> `Some("fix")`).
pub(crate) fn extract_draft_goal_objective(draft: &str) -> Option<&str> {
    let trimmed = draft.trim_start();
    let token_len = trimmed
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(trimmed.len(), |(i, _)| i);
    if !trimmed[..token_len].eq_ignore_ascii_case("/goal") {
        return None;
    }
    let rest = trimmed[token_len..].trim();
    if rest.is_empty() {
        return Some("");
    }
    let lower_first = rest
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match lower_first.as_str() {
        "status" | "inspect" | "pause" | "resume" | "complete" | "clear" | "help" => Some(rest),
        "set" => Some(rest[3..].trim()),
        "--budget" => {
            let after_flag = rest["--budget".len()..].trim_start();
            let after_num = after_flag
                .split_once(char::is_whitespace)
                .map_or("", |(_, tail)| tail.trim());
            Some(after_num)
        }
        _ => Some(rest),
    }
}

/// Derive the active/latest native `/goal` state from an Aster conversation's projected turns
/// so Kwork shows the amber `/goal` badge and objective beside the composer mascot (`小bot`).
pub(crate) fn extract_active_goal_from_turns(
    turns: &[kar::chat::ChatTurn],
) -> Option<AsterGoalSummary> {
    let mut latest: Option<AsterGoalSummary> = None;
    for turn in turns {
        if turn_is_goal_execution(turn) {
            let prompt = turn_user_text(turn).unwrap_or_default();
            let objective = extract_draft_goal_objective(prompt)
                .unwrap_or("")
                .trim()
                .to_owned();
            let running = turn.status == kar::chat::TurnStatus::Running;
            let status = if running {
                "active"
            } else if turn.status == kar::chat::TurnStatus::Completed
                && turn_emitted_terminal_goal_marker(turn)
            {
                let cancelled = turn.items.iter().any(|row| {
                    matches!(
                        &row.item,
                        kar::chat::Item::Message {
                            role: kar::chat::Role::Assistant,
                            text,
                            ..
                        } if text.contains("目标已取消") || text.contains("Goal cancelled")
                    )
                });
                if cancelled { "paused" } else { "complete" }
            } else if turn.status == kar::chat::TurnStatus::Failed {
                "blocked"
            } else {
                "active"
            };
            latest = Some(AsterGoalSummary {
                objective,
                status,
                started_ms: turn.started_ms,
                finished_ms: turn.finished_ms,
                running,
            });
        } else if let Some(ref mut goal) = latest {
            // Once a `/goal` is complete, starting any subsequent non-goal task clears the
            // completed banner (unless the user starts/modifies a new `/goal`).
            let prompt_trimmed = turn_user_text(turn).map(str::trim).unwrap_or_default();
            if goal.status == "complete" && !is_goal_status_query(prompt_trimmed) {
                latest = None;
                continue;
            }
            // Subsequent turns in the same session may complete or cancel the active `/goal`.
            if turn.status == kar::chat::TurnStatus::Running {
                goal.running = true;
                goal.status = "active";
            } else if turn_emitted_terminal_goal_marker(turn) {
                goal.running = false;
                goal.status = "complete";
                goal.finished_ms = turn.finished_ms.or(goal.finished_ms);
            } else if prompt_trimmed.eq_ignore_ascii_case("/goal clear") {
                latest = None;
            } else if prompt_trimmed.eq_ignore_ascii_case("/goal pause") {
                goal.running = false;
                goal.status = "paused";
            }
        }
    }
    latest
}

/// Returns `true` when an error message represents the JSON-RPC `-32602 Invalid params` /
/// `goal.conflict: goal is terminal` refusal emitted by `aster-acp` 9.3.4 once a session's
/// durable `/goal` finishes.
pub(crate) fn is_terminal_goal_error(message: &str) -> bool {
    let trimmed = message.trim();
    trimmed.eq_ignore_ascii_case("Invalid params")
        || trimmed.contains("Invalid params")
        || trimmed.contains("goal is terminal")
        || trimmed.contains("goal.conflict")
}

/// Returns `true` when `turn` failed with the JSON-RPC `-32602 Invalid params` / `goal is terminal`
/// refusal emitted by `aster-acp` 9.3.4 once a session's durable goal finishes.
pub(crate) fn turn_has_invalid_params_failure(turn: &kar::chat::ChatTurn) -> bool {
    turn.status == kar::chat::TurnStatus::Failed
        && turn
            .failure
            .as_ref()
            .is_some_and(|f| is_terminal_goal_error(&f.reason))
}

/// Returns `true` when an Aster ACP chat's current native session is locked by a completed /
/// terminal durable `/goal` (`goal.conflict: goal is terminal`), so follow-up prompts should
/// transparently continue on a fresh unlocked Aster native session with portable context.
pub(crate) fn chat_has_terminal_goal(history: &kar::chat::ChatHistory) -> bool {
    if !is_aster(&history.chat.runtime) {
        return false;
    }
    let current = current_native_session_turns(history);
    let mut saw_goal_turn = false;
    for turn in current {
        if turn_is_goal_execution(turn) {
            saw_goal_turn = true;
            if turn.status == kar::chat::TurnStatus::Completed
                && turn_emitted_terminal_goal_marker(turn)
            {
                return true;
            }
        } else if saw_goal_turn
            && ((turn.status == kar::chat::TurnStatus::Completed
                && turn_emitted_terminal_goal_marker(turn))
                || turn_has_invalid_params_failure(turn))
        {
            return true;
        }
    }
    false
}

/// Returns `(keep_turn_id, head_turn_id)` when an Aster ACP chat locked by a terminal `/goal`
/// has at least one completed turn followed by at least one trailing turn (such as a failed
/// `Invalid params` attempt). Calling `ChatStore::rewind(..., restore_files: false)` to
/// `keep_turn_id` drops the failed suffix, opens a brand-new unlocked Aster native session,
/// stages Kar's official `PortableContext` summary, and preserves the exact same chat ID with
/// zero workspace file modifications.
pub(crate) fn terminal_goal_rewind_target(
    history: &kar::chat::ChatHistory,
) -> Option<(uuid::Uuid, uuid::Uuid)> {
    if !chat_has_terminal_goal(history) {
        return None;
    }
    let last_completed_idx = history
        .turns
        .iter()
        .rposition(|t| t.status == kar::chat::TurnStatus::Completed)?;
    if last_completed_idx + 1 >= history.turns.len() {
        return None;
    }
    let keep_turn_id = history.turns[last_completed_idx].id;
    let head_turn_id = history.turns.last()?.id;
    Some((keep_turn_id, head_turn_id))
}

pub(crate) fn runtime_artifact(path: &Path) -> bool {
    [
        ".aster/index",
        ".aster/sessions",
        ".aster/memory/durable_memory",
    ]
    .iter()
    .any(|dir| path.starts_with(dir))
}

fn filename() -> &'static str {
    if cfg!(windows) {
        "aster-acp.exe"
    } else {
        "aster-acp"
    }
}

fn managed_dir() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".local/share/kwork/runtimes/aster").join(VERSION))
}

pub(crate) fn config_path() -> Option<PathBuf> {
    std::env::var_os("ASTER_CONFIG")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".aster/config.acl")))
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

pub(crate) fn find_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ASTER_ACP_AGENT_BIN").map(PathBuf::from) {
        return path.is_absolute().then_some(path).filter(|p| executable(p));
    }
    let contents = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent()?.parent().map(Path::to_path_buf));
    let bundle = contents
        .iter()
        .flat_map(|dir| [dir.join("Helpers"), dir.join("Resources")])
        .map(|dir| dir.join(filename()));
    let path = crate::kar_bridge::augmented_path_os();
    bundle
        .chain(
            std::env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(filename())),
        )
        .chain(managed_dir().map(|d| d.join(filename())))
        .find(|p| executable(p))
}

pub(crate) fn seed() -> ProviderStatusInfo {
    let availability = find_binary().map_or(ProviderAvailability::Missing, |command| {
        ProviderAvailability::Available {
            version: String::new(),
            command: Some(command),
        }
    });
    ProviderStatusInfo {
        workspace_commands: None,
        id: ID.into(),
        protocol: "acp".into(),
        availability,
        auth: ProviderAuthState::NotChecked,
        mcp_office_supported: crate::mcp_office::resolve_stdio_bridge_exe().is_some(),
        steering_supported: false,
        goals_supported: false,
        can_install: release().is_some(),
        install_lines: vec![],
        models: vec![],
        model_catalog: ModelCatalogState::Loading,
        catalog_workspace: None,
        quota_summary: None,
        quota_state: crate::types::ProviderQuotaState::Unsupported,
    }
}

pub(crate) async fn register(engine: &Engine, binary: &Path) -> Result<String> {
    let profile = engine
        .request(
            Method::PUT,
            "/acp-registry/profiles/kwork-aster",
            Some(json!({
                "source": "local", "name": crate::APP_NAME, "command_path": binary, "command_args": []
            })),
        )
        .await?;
    Ok(profile["runtime"]
        .as_str()
        .filter(|id| id.starts_with(PREFIX))
        .context("Kar 未返回内置运行环境启动配置")?
        .into())
}

// The built-in ACP helper publishes the active model and catalogue during ACP initialize. This
// probe never opens a chat, executes a prompt or imports another application's credentials.
async fn metadata(binary: &Path, workspace: &Path) -> Result<Value> {
    let mut child = tokio::process::Command::new(binary)
        .current_dir(workspace)
        .env_remove("KAR_WORKBENCH_TOKEN")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let reply = async {
        let stdin = child.stdin.as_mut().context("ACP stdin")?;
        stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1,\"clientCapabilities\":{}}}\n").await?;
        stdin.flush().await?;
        let stdout = child.stdout.take().context("ACP stdout")?;
        let mut lines = BufReader::new(stdout.take(2 * 1024 * 1024)).lines();
        while let Some(line) = lines.next_line().await? {
            let reply: Value = serde_json::from_str(&line)?;
            if reply["id"] != 1 {
                continue;
            }
            let meta = &reply["result"]["_meta"];
            ensure!(meta["asterCode"] == true, "启动程序未返回所需的 ACP 能力");
            return Ok(meta.clone());
        }
        bail!("内置运行环境在初始化完成前退出")
    };
    let result = tokio::time::timeout(Duration::from_secs(8), reply).await;
    let _ = child.kill().await;
    result.context("内置运行环境初始化超时")?
}

fn acl_provider_slug_for_model(model_id: &str, description: Option<&str>) -> Option<String> {
    if let Some(desc) = description
        && let Some(rest) = desc.trim().strip_prefix("From Aster ACL provider ")
    {
        let slug = rest.trim().to_ascii_lowercase();
        if !slug.is_empty() {
            return Some(slug);
        }
    }
    model_id
        .split_once('/')
        .map(|(slug, _)| slug.trim().to_ascii_lowercase())
        .filter(|slug| !slug.is_empty())
}

fn catalog_models(catalog: &Value, workspace: &Path) -> Vec<ProviderModelOption> {
    let unconfigured = crate::node_runtime::unconfigured_builtin_provider_slugs(Some(workspace));
    catalog_models_filtering(catalog, &unconfigured)
}

fn catalog_models_filtering(
    catalog: &Value,
    unconfigured_providers: &std::collections::HashSet<String>,
) -> Vec<ProviderModelOption> {
    catalog["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["modelId"].as_str()?;
            if let Some(slug) = acl_provider_slug_for_model(id, row["description"].as_str())
                && unconfigured_providers.contains(&slug)
            {
                return None;
            }
            Some(ProviderModelOption {
                id: id.into(),
                label: row["name"].as_str().unwrap_or(id).into(),
                is_default: catalog["currentModelId"] == id,
                // Effort-setting wire contract differs from Kar's generic ACP adapters.
                effort_levels: vec![],
            })
        })
        .collect()
}

pub(crate) async fn read_models(workspace: &Path) -> Result<Vec<ProviderModelOption>> {
    let binary = find_binary().context("Built-in runtime is unavailable")?;
    let meta = metadata(&binary, workspace).await?;
    Ok(catalog_models(&meta["modelState"], workspace))
}

pub(crate) async fn probe(engine: Option<&Engine>, workspace: &Path) -> ProviderStatusInfo {
    let mut provider = seed();
    let Some(binary) = find_binary() else {
        return provider;
    };
    let result = async {
        let engine = engine.context("Kar 工作台服务不可用")?;
        let id = register(engine, &binary).await?;
        let meta = metadata(&binary, workspace).await?;
        Result::<_>::Ok((id, meta))
    }
    .await;
    match result {
        Ok((id, meta)) => {
            provider.id = id;
            provider.workspace_commands = crate::kar_bridge::session_commands::advertised_commands(
                &meta["availableCommands"],
                crate::APP_NAME,
            )
            .map(|commands| (workspace.to_owned(), commands));
            let catalog = &meta["modelState"];
            provider.availability = ProviderAvailability::Available {
                version: meta["agentVersion"].as_str().unwrap_or_default().into(),
                command: Some(binary),
            };
            provider.auth = ProviderAuthState::Unknown {
                note: "模型认证由本地配置管理".into(),
            };
            provider.models = catalog_models(catalog, workspace);
            provider.model_catalog = ModelCatalogState::Available;
        }
        Err(err) => {
            provider.availability = ProviderAvailability::Failed {
                reason: err.to_string(),
            }
        }
    }
    provider
}

// Digests published in the official aster-acp-v9.3.7 release SHA256SUMS.
fn release() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some((
            "macos.tar.gz",
            "f2dfde4d081dfc17d0fd9b8f6f26dfc204c9b1668e9974a98960b6a1a8ce9473",
        )),
        ("linux", "aarch64") => Some((
            "linux-musl-arm64.tar.gz",
            "f3b6960d02e8276a348b86a1117b7d03a84c474757c96011750da88ffe30cad2",
        )),
        ("linux", "x86_64") => Some((
            "linux-musl.tar.gz",
            "542d029d34a649ce78b1e60bd74805670d9935fabbb9865e85c4d71b303178e7",
        )),
        ("windows", "x86_64") => Some((
            "windows.zip",
            "04d49d6df3673d46868a22a2e46d63d068f7fbc214fb17ed5fd14cf2e3a76768",
        )),
        _ => None,
    }
}

/// Fetch only the pinned release on explicit installation. Publish the executable atomically;
/// running and previously saved sessions can continue using their resolved binary.
pub(crate) fn install() -> Result<()> {
    let (platform, expected) = release().context("当前平台暂未提供内置运行环境安装包")?;
    let dir = managed_dir().context("未找到用户目录")?;
    std::fs::create_dir_all(&dir)?;
    let url = format!(
        "https://github.com/aster-ai-lab/aster/releases/download/aster-acp-v{VERSION}/aster-acp-v{VERSION}-{platform}"
    );
    let mut body = ureq::get(&url)
        .call()?
        .into_body()
        .into_reader()
        .take(96 << 20);
    let mut archive = tempfile::tempfile()?;
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        archive.write_all(&buf[..n])?;
    }
    let actual: String = digest
        .finish()
        .as_ref()
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect();
    ensure!(actual == expected, "内置运行环境安装包校验失败");
    use std::io::{Seek, copy};
    archive.rewind()?;
    let mut output = tempfile::NamedTempFile::new_in(&dir)?;
    if cfg!(windows) {
        let mut zip = zip::ZipArchive::new(archive)?;
        copy(&mut zip.by_name(filename())?, &mut output)?;
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        let mut found = false;
        for entry in tar.entries()? {
            let mut file = entry?;
            if file.header().entry_type().is_file()
                && file.path()?.file_name() == Some(OsStr::new(filename()))
            {
                ensure!(!found, "内置运行环境安装包包含重复程序");
                copy(&mut file, &mut output)?;
                found = true;
            }
        }
        ensure!(found, "内置运行环境安装包缺少启动程序");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        output
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    output.as_file().sync_all()?;
    output.persist(dir.join(filename()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kar::{
        ApprovalMode, SessionOptions,
        chat::{ChatStore, Item, Role, TurnStatus},
    };
    use uuid::Uuid;

    /// Explicitly run against an installed, unmodified official executable. Only the external
    /// model endpoint is a deterministic loopback fixture; Kar and ACP use their real stores.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires installed Aster ACP"]
    async fn real_aster_create_plan_prompt_resume_goal() -> Result<()> {
        let binary = find_binary().context("install official aster-acp to run this test")?;
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        std::fs::create_dir(&workspace)?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?;
        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        #[derive(Default)]
        struct ModelProbe {
            paused: std::sync::atomic::AtomicBool,
            called: std::sync::atomic::AtomicBool,
            tool_reply: std::sync::Mutex<Option<String>>,
        }
        const TOOL: &str = "mcp__kar_workbench__orchestrator_capabilities";
        let probe = std::sync::Arc::new(ModelProbe::default());
        let model_probe = probe.clone();
        let pause = entered.clone();
        let resume = release.clone();
        let model = move |axum::Json(body): axum::Json<Value>| {
            let probe = model_probe.clone();
            let pause = pause.clone();
            let resume = resume.clone();
            async move {
                use std::sync::atomic::Ordering::Relaxed;
                let tools = body["tools"].as_array().into_iter().flatten();
                let can_call = tools.into_iter().any(|t| t["function"]["name"] == TOOL);
                let messages = body["messages"].to_string();
                if let Some(msg) = body["messages"].as_array().and_then(|msgs| {
                    msgs.iter().find(|msg| {
                        msg["role"] == "tool"
                            && msg["content"].to_string().contains("provider_session")
                    })
                }) {
                    *probe.tool_reply.lock().unwrap() = Some(msg["content"].to_string());
                }
                if messages.contains("DEFERRED_TEST_GATE") && !probe.paused.swap(true, Relaxed) {
                    pause.notify_one();
                    resume.notified().await;
                }
                let (delta, finish) = if can_call
                    && messages.contains("Confirm receiving the conversation.")
                    && !probe.called.swap(true, Relaxed)
                {
                    (
                        json!({"tool_calls":[{"index":0,"id":"inspect_kar_scope","type":"function","function":{"name":TOOL,"arguments":"{}"}}]}),
                        "tool_calls",
                    )
                } else {
                    (json!({"content":"KWORK_NATIVE_ASTER_REPLY"}), "stop")
                };
                let event = json!({"choices":[{"delta":delta}]});
                let end = json!({"choices":[{"delta":{},"finish_reason":finish}]});
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    format!("data: {event}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
                )
            }
        };
        let app = axum::Router::new().route("/v1/chat/completions", axum::routing::post(model));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let config = dir.path().join("test.acl");
        std::fs::write(
            &config,
            format!(
                "default_model = \"mock/test\"\nproviders \"mock\" {{\n base_url = \"http://{port}/v1\"\n api_key = \"loopback\"\n models \"test\" {{\n }}\n}}\n"
            ),
        )?;
        let store = ChatStore::open(dir.path().join("chats"))?;
        let engine = Engine::open(store.clone(), &workspace)?;
        let registered = register(&engine, &binary).await?;
        ensure!(is_aster(&registered));
        // Persist the isolated provider HOME and ACL in the test profile itself. Reopening
        // through a fresh desktop worker must launch the same provider environment.
        #[cfg(unix)]
        let fixture_profile = |name: &'static str| {
            let engine = engine.clone();
            let args = json!([
                format!("ASTER_CONFIG={}", config.display()),
                format!("HOME={}", dir.path().display()),
                binary
            ]);
            async move {
                let result=engine.request(Method::PUT,&format!("/acp-registry/profiles/{name}"),Some(json!({
                    "source":"local","name":name,"command_path":"/usr/bin/env","command_args":args
                }))).await?;
                Ok::<String, anyhow::Error>(
                    result["runtime"]
                        .as_str()
                        .context("missing isolated profile")?
                        .to_owned(),
                )
            }
        };
        #[cfg(unix)]
        let pinned = fixture_profile("aster-source-fixture").await?;
        #[cfg(not(unix))]
        let pinned = registered;
        let configure = |opts: &mut SessionOptions| {
            opts.env.insert("HOME".into(), dir.path().into());
            opts.env
                .insert("ASTER_CONFIG".into(), config.clone().into());
        };
        let mut opts = SessionOptions::new(&workspace);
        configure(&mut opts);
        opts.approvals = ApprovalMode::Host;
        opts.model = Some("mock/test".into());
        opts.settings.acp_mode = Some("plan".into());
        let session = store.create(&pinned, None, opts).await?;
        let id = session.info().id;
        let native = session.info().native_id.clone();
        let sent = session
            .send(Uuid::new_v4(), "Reply with the agreed marker.")
            .await?;
        ensure!(
            sent.status == TurnStatus::Completed,
            "provider turn failed: {:?}",
            sent.failure
        );
        ensure!(sent.items.iter().any(|row| matches!(&row.item, Item::Message {role: Role::Assistant, text, ..} if text.contains("KWORK_NATIVE_ASTER_REPLY"))), "missing native model reply");
        session.close().await?;
        let resumed = store
            .resume_with(id, |opts| {
                configure(opts);
                opts.settings.acp_mode = Some("default".into());
            })
            .await?;
        ensure!(
            resumed.info().native_id == native,
            "native session changed across reopen"
        );
        let status = resumed.send(Uuid::new_v4(), "/goal status").await?;
        ensure!(
            status.status == TurnStatus::Completed,
            "Aster goal status failed: {:?}",
            status.failure
        );
        let output = status
            .items
            .iter()
            .filter_map(|row| match &row.item {
                Item::Message {
                    role: Role::Assistant,
                    text,
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        ensure!(
            !output.is_empty() && !output.contains("KWORK_NATIVE_ASTER_REPLY"),
            "goal command was sent to model: {output}"
        );
        resumed.close().await?;
        ensure!(
            store.history(id)?.turns.len() == 2,
            "conversation history was lost"
        );
        println!(
            "Aster official ACP: PLAN → streamed fixture-model reply → close → same native session DEFAULT → native /goal status: {output}"
        );
        use crate::kar_bridge::{
            KarBridgeEvent, KarBridgeHandle, KarCommand, SidebarAction, SidebarMetadata,
        };
        async fn observe(
            w: &KarBridgeHandle,
            id: Uuid,
            check: impl Fn(&SidebarMetadata) -> bool,
        ) -> Result<()> {
            tokio::time::timeout(Duration::from_secs(6), async {
                loop {
                    if let KarBridgeEvent::SidebarMetadata { rows, .. } = w.rx.recv().await? {
                        if rows.get(&id).is_some_and(&check) {
                            return Ok::<_, anyhow::Error>(());
                        }
                    }
                }
            })
            .await
            .context("timeout waiting for metadata from other window")??;
            Ok(())
        }
        let chats = store.directory().to_owned();
        std::fs::write(
            chats.join("kar_desktop_chat_titles.json"),
            serde_json::to_vec(&json!({"by_chat":{id.to_string():"Legacy title"}}))?,
        )?;
        let left = KarBridgeHandle::spawn(chats.clone(), workspace.clone());
        let right = KarBridgeHandle::spawn(chats.clone(), workspace.clone());
        observe(&left, id, |m| m.title.as_deref() == Some("Legacy title")).await?;
        observe(&right, id, |m| m.title.as_deref() == Some("Legacy title")).await?;
        left.send(KarCommand::RenameChat {
            chat_id: id,
            title: "Renamed on left".into(),
        });
        observe(&right, id, |m| {
            m.title.as_deref() == Some("Renamed on left")
        })
        .await?;
        left.send(KarCommand::UpdateSidebar {
            chat_id: id,
            action: SidebarAction::Pin(true),
        });
        observe(&right, id, |m| m.pinned).await?;
        left.send(KarCommand::UpdateSidebar {
            chat_id: id,
            action: SidebarAction::Settle(true),
        });
        observe(&right, id, |m| m.settled).await?;
        left.send(KarCommand::UpdateSidebar {
            chat_id: id,
            action: SidebarAction::Archive(true),
        });
        observe(&right, id, |m| m.archived).await?;
        right.send(KarCommand::SelectLocalChat {
            chat_id: id,
            prefer_read_only: false,
        });
        tokio::time::timeout(Duration::from_secs(6),async {
            loop {
                if matches!(right.rx.recv().await?,KarBridgeEvent::AccessModeChanged(crate::types::ChatAccessMode::ArchivedReadOnly{chat_id,..}) if chat_id == id) {return Ok::<_,anyhow::Error>(());}
            }
        }).await.context("archived chat did not open read-only")??;
        left.send(KarCommand::UpdateSidebar {
            chat_id: id,
            action: SidebarAction::Archive(false),
        });
        observe(&right, id, |m| {
            !m.archived && m.title.as_deref() == Some("Renamed on left")
        })
        .await?;
        #[cfg(unix)]
        {
            let target_runtime = fixture_profile("aster-target-fixture").await?;
            left.send(KarCommand::SelectLocalChat {
                chat_id: id,
                prefer_read_only: false,
            });
            tokio::time::timeout(Duration::from_secs(9),async {
                loop {
                    if let KarBridgeEvent::AccessModeChanged(mode) = left.rx.recv().await? {
                        ensure!(matches!(mode,crate::types::ChatAccessMode::WriteController{chat_id} if chat_id==id),"initial sender not writable: {mode:?}");
                        return Ok::<_,anyhow::Error>(());
                    }
                }
            }).await??;
            let side_request = Uuid::new_v4();
            left.send(KarCommand::AskSideQuestion {
                request_id: side_request,
                chat_id: id,
                question: "Unsupported provider test".into(),
            });
            tokio::time::timeout(Duration::from_secs(4), async {
                loop {
                    if let KarBridgeEvent::SideQuestionAnswered {
                        request_id, result, ..
                    } = left.rx.recv().await?
                    {
                        if request_id == side_request {
                            ensure!(
                                result.is_err(),
                                "unsupported provider produced a pretend answer"
                            );
                            return Ok::<_, anyhow::Error>(());
                        }
                    }
                }
            })
            .await??;
            ensure!(store.history(id)?.turns.len() == 2);
            left.send(KarCommand::HandoffChat {
                source_chat: Some(id),
                target_runtime: target_runtime.clone(),
                target_model: Some("mock/test".into()),
                user_note: String::new(),
                budget_bytes: 16384,
            });
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    match left.rx.recv().await? {
                        KarBridgeEvent::HandoffCompleted {
                            chat_id: Some(chat),
                            target_runtime: runtime,
                            ..
                        } if chat == id && runtime == target_runtime => {
                            return Ok::<_, anyhow::Error>(());
                        }
                        KarBridgeEvent::ToastMessage {
                            text,
                            warning: true,
                        } if text.contains("交接") => bail!("{text}"),
                        _ => (),
                    }
                }
            })
            .await
            .context("timed out waiting for handoff receipt")??;
            let hand = store
                .history(id)?
                .handoffs
                .pop()
                .context("missing durable handoff")?;
            ensure!(
                hand.status == kar::chat::HandoffStatus::Ready
                    && hand.from.runtime == pinned
                    && hand.target.is_some_and(|t| t.runtime == target_runtime)
            );
            left.send(KarCommand::CloseChat);
            left.send(KarCommand::SelectLocalChat {
                chat_id: id,
                prefer_read_only: false,
            });
            tokio::time::timeout(Duration::from_secs(9),async {
                loop {
                    if matches!(left.rx.recv().await?,KarBridgeEvent::HostedSession(chat) if chat==id) {return Ok::<_,anyhow::Error>(());}
                }
            }).await.context("target writer unavailable on reopen")??;
            right.send(KarCommand::SelectLocalChat {
                chat_id: id,
                prefer_read_only: false,
            });
            tokio::time::timeout(Duration::from_secs(9),async {
                loop {
                    if matches!(right.rx.recv().await?,KarBridgeEvent::AccessModeChanged(crate::types::ChatAccessMode::LocalReadOnlySubscriber{chat_id,..}) if chat_id==id) {return Ok::<_,anyhow::Error>(());}
                }
            }).await.context("second window incorrectly acquired writer")??;
            for prompt in ["Confirm receiving the conversation.", "/goal status"] {
                let req = Uuid::new_v4();
                left.send(KarCommand::SendPrompt {
                    request_id: req,
                    raw_user_text: prompt.into(),
                    payload: prompt.into(),
                    target: None,
                    attachments: vec![],
                });
                tokio::time::timeout(Duration::from_secs(14), async {
                    loop {
                        match left.rx.recv().await? {
                            KarBridgeEvent::PromptLifecycle { attempt }
                                if attempt.request_id == req && !attempt.in_flight =>
                            {
                                ensure!(
                                    attempt.last_error.is_none(),
                                    "hosted send failed: {:?}",
                                    attempt.last_error
                                );
                                return Ok::<_, anyhow::Error>(());
                            }
                            KarBridgeEvent::ChatStateUpdated(snapshot) => {
                                for request in snapshot.pending_requests {
                                    if request
                                        .body
                                        .to_string()
                                        .contains("orchestrator_capabilities")
                                    {
                                        left.send(KarCommand::DecidePermission {
                                            request,
                                            decision: kar::PermissionDecision::AllowOnce,
                                        });
                                    }
                                }
                            }
                            _ => (),
                        }
                    }
                })
                .await
                .context("hosted prompt did not complete")??;
            }
            let history = store.history(id)?;
            ensure!(
                history.turns.len() == 4
                    && history
                        .turns
                        .iter()
                        .all(|t| t.status == TurnStatus::Completed),
                "turns after handoff: {:?}",
                history
                    .turns
                    .iter()
                    .map(|t| (&t.status, &t.failure))
                    .collect::<Vec<_>>()
            );
            ensure!(history.handoffs[0].input.is_some() && history.chat.runtime == target_runtime);
            ensure!(history.turns[3].items.iter().any(|row| matches!(&row.item,Item::Message{role:Role::Assistant,text,..} if text.contains("goal") && !text.contains("KWORK_NATIVE_ASTER_REPLY"))),"native target command did not run");
            {
                let result = probe.tool_reply.lock().unwrap();
                let result = result
                    .as_deref()
                    .context("native MCP tool did not return its provider session grant")?;
                ensure!(
                    result.contains(&id.to_string()) && result.contains(&target_runtime),
                    "native MCP grant belongs to another chat/provider"
                );
                println!(
                    "Aster executed Kar orchestrator_capabilities. The returned provider grant was scoped to the same chat UUID and the receiving runtime."
                );
            }
            let gated = "DEFERRED_TEST_GATE";
            left.send(KarCommand::SendPrompt {
                request_id: Uuid::new_v4(),
                raw_user_text: gated.into(),
                payload: gated.into(),
                target: None,
                attachments: vec![],
            });
            tokio::time::timeout(Duration::from_secs(7), entered.notified())
                .await
                .context("provider did not enter gated turn")?;
            left.send(KarCommand::HandoffChat {
                source_chat: Some(id),
                target_runtime: pinned.clone(),
                target_model: Some("mock/test".into()),
                user_note: String::new(),
                budget_bytes: 16384,
            });
            tokio::time::timeout(Duration::from_secs(7), async {
                loop {
                    match left.rx.recv().await? {
                        KarBridgeEvent::ToastMessage {
                            text,
                            warning: false,
                        } if text.contains("已排队") => return Ok::<_, anyhow::Error>(()),
                        KarBridgeEvent::ToastMessage {
                            text,
                            warning: true,
                        } if text.contains("交接") => bail!("{text}"),
                        _ => (),
                    }
                }
            })
            .await
            .context("no prepared handoff while running")??;
            ensure!(
                store.history(id)?.chat.runtime == target_runtime,
                "handoff displaced active sender"
            );
            release.notify_one();
            tokio::time::timeout(Duration::from_secs(12), async {
                loop {
                    if let KarBridgeEvent::HandoffReceipt {
                        chat_id,
                        latest: Some(row),
                    } = left.rx.recv().await?
                    {
                        if chat_id == id && row.request.runtime == pinned {
                            ensure!(
                                row.status != kar::chat::HandoffStatus::Failed,
                                "{:?}",
                                row.error
                            );
                            if row.status == kar::chat::HandoffStatus::Ready {
                                return Ok::<_, anyhow::Error>(());
                            }
                        }
                    }
                }
            })
            .await
            .with_context(||{
                let history=store.history(id).unwrap();
                format!("deferred handoff did not settle: turns {:?}, receipts {:?}, waiting {:?}, tasks {}, notifications {}",history.turns.iter().map(|t|&t.status).collect::<Vec<_>>(),history.handoffs.iter().map(|h|(&h.status,&h.error)).collect::<Vec<_>>(),history.pending_requests.len(),history.tasks.len(),history.notifications.len())
            })??;
            ensure!(
                store.history(id)?.chat.runtime == pinned,
                "deferred target binding lost"
            );
            println!(
                "Deferred handoff remained queued while the original native provider was generating, then rebound the same chat after turn completion."
            );
            println!(
                "Same-chat Handoff Ready: source retained, target writer reopened, second window read-only, receipt claimed by first follow-up, subsequent native /goal status delivered."
            );
        }
        left.send(KarCommand::Shutdown);
        right.send(KarCommand::Shutdown);
        println!(
            "Two desktop windows: legacy title migration, rename, pin, settle, archive, read-only reopen, unarchive verified through the shared Kar store."
        );
        server.abort();
        Ok(())
    }

    #[test]
    fn detects_aster_terminal_goal_and_clears_after_portable_fork() {
        let mk_msg = |role: Role, text: &str| kar::chat::TimelineItem {
            source: kar::observe::Agent {
                session_id: Some("s1".into()),
                path: Vec::new(),
            },
            item: Item::Message {
                role,
                text: text.into(),
                provider_id: None,
                complete: true,
            },
        };
        let mk_turn = |id: Uuid, status: TurnStatus, user: &str, assistant: Option<&str>, failure: Option<&str>| {
            let mut items = vec![mk_msg(Role::User, user)];
            if let Some(reply) = assistant {
                items.push(mk_msg(Role::Assistant, reply));
            }
            let fail = failure.map(|r| kar::TurnFailure {
                class: kar::FailureClass::Unknown,
                reason: r.into(),
                status: None,
                credential: None,
                resets_at_ms: None,
                rate_limit_type: None,
            });
            serde_json::to_value(kar::chat::ChatTurn {
                app_context: None,
                merged_context: None,
                requested_output_schema: None,
                background_note: None,
                native_child_origin: None,
                attachments: Vec::new(),
                steered_attachments: std::collections::BTreeMap::new(),
                id,
                started_ms: 1,
                finished_ms: Some(2),
                status,
                native_input_receipt: None,
                process_cleanups: Vec::new(),
                native_result_id: None,
                native_result_inputs: Vec::new(),
                failure: fail,
                structured_output: None,
                native_continuation: false,
                steered_from: None,
                child_sessions: std::collections::BTreeMap::new(),
                items,
                steered_inputs: std::collections::BTreeMap::new(),
                fork_anchor: None,
                native_turn_id: None,
                pi_input_timestamp_ms: None,
                pi_image_content_sha256: None,
                input_sent: true,
                checkpoint: None,
            })
            .unwrap()
        };
        let mk_history = |runtime: &str, turns: Vec<Value>, forked_from: Option<Value>| -> kar::chat::ChatHistory {
            serde_json::from_value(json!({
                "chat": {
                    "id": Uuid::new_v4(),
                    "workspace": "/tmp",
                    "runtime": runtime,
                    "protocol": "acp",
                    "native_id": "native-1",
                    "created_ms": 1,
                    "program": "/bin/aster-acp",
                    "approvals": "allow",
                    "forked_from": forked_from
                },
                "turns": turns,
                "pending_requests": [],
                "handoffs": []
            }))
            .unwrap()
        };

        let goal_turn_id = Uuid::new_v4();
        let completed_goal = mk_turn(
            goal_turn_id,
            TurnStatus::Completed,
            "/goal 写一个计划",
            Some("计划已完成\n\n目标已完成"),
            None,
        );
        // Normal Aster chat without /goal is NOT locked.
        let normal = mk_history(
            "acp-profile:kwork-aster:rev1",
            vec![mk_turn(Uuid::new_v4(), TurnStatus::Completed, "你好", Some("你好！"), None)],
            None,
        );
        assert!(!chat_has_terminal_goal(&normal));
        assert_eq!(terminal_goal_rewind_target(&normal), None);

        // Aster chat with completed /goal as the very last turn IS locked, with no trailing
        // turn yet (so the next send fast-fails in ~20ms and triggers in-place rewind).
        let locked = mk_history("acp-profile:kwork-aster:rev1", vec![completed_goal.clone()], None);
        assert!(chat_has_terminal_goal(&locked));
        assert_eq!(terminal_goal_rewind_target(&locked), None);

        // Aster chat with /goal followed by Invalid params failure IS locked and ready for
        // immediate in-place rewind keeping `goal_turn_id` and dropping `failed_turn_id`.
        let failed_turn_id = Uuid::new_v4();
        let failed_after_goal = mk_history(
            "acp-profile:kwork-aster:rev1",
            vec![
                mk_turn(goal_turn_id, TurnStatus::Completed, "/goal 写一个计划", Some("done"), None),
                mk_turn(failed_turn_id, TurnStatus::Failed, "润色一下", None, Some("Invalid params")),
            ],
            None,
        );
        assert!(chat_has_terminal_goal(&failed_after_goal));
        assert_eq!(
            terminal_goal_rewind_target(&failed_after_goal),
            Some((goal_turn_id, failed_turn_id))
        );

        // Non-Aster runtime (e.g. Codex) is NOT treated as Aster-locked.
        let codex = mk_history("codex", vec![completed_goal.clone()], None);
        assert!(!chat_has_terminal_goal(&codex));

        // After a portable-context fork through `goal_turn_id`, the new Aster session is UNLOCKED.
        let forked = mk_history(
            "acp-profile:kwork-aster:rev1",
            vec![completed_goal.clone()],
            Some(json!({
                "context_only": true,
                "mode": "portable_context",
                "chat": Uuid::new_v4(),
                "turn": goal_turn_id,
                "checkpoint_store": Uuid::new_v4(),
                "native_source": "old-native",
                "anchor": ""
            })),
        );
        assert!(!chat_has_terminal_goal(&forked));

        // If a NEW /goal completes after the fork boundary, it is detected again.
        let second_goal = mk_turn(
            Uuid::new_v4(),
            TurnStatus::Completed,
            "/goal 第二轮计划",
            Some("目标已完成"),
            None,
        );
        let forked_then_locked = mk_history(
            "acp-profile:kwork-aster:rev1",
            vec![completed_goal, second_goal],
            Some(json!({
                "context_only": true,
                "mode": "portable_context",
                "chat": Uuid::new_v4(),
                "turn": goal_turn_id,
                "checkpoint_store": Uuid::new_v4(),
                "native_source": "old-native",
                "anchor": ""
            })),
        );
        assert!(chat_has_terminal_goal(&forked_then_locked));
        assert!(is_goal_status_query("  /goal status  "));
        assert!(!is_goal_status_query("/goal 写计划"));
    }

    /// End-to-end live verification against the real official `aster-acp` binary using a
    /// deterministic loopback model server and isolated `HOME` / store:
    /// 1. Completes a durable `/goal` (which causes `aster-acp` 9.3.4 to permanently lock the
    ///    native session with JSON-RPC `-32602 Invalid params` / `goal.conflict: goal is terminal`).
    /// 2. Sends an ordinary follow-up prompt through `KarBridge`.
    /// 3. Verifies automatic in-place rewind onto a fresh unlocked Aster native session on the
    ///    EXACT SAME `chat_id`, with portable context delivered to the model, zero leftover failed
    ///    turns, and subsequent turns continuing normally without re-rewinding.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires installed Aster ACP"]
    async fn real_aster_terminal_goal_auto_continues_in_place() -> Result<()> {
        let binary = find_binary().context("install official aster-acp to run this test")?;
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        std::fs::create_dir(&workspace)?;
        let seen_messages = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_clone = seen_messages.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?;
        let model = move |axum::Json(body): axum::Json<Value>| {
            let seen = seen_clone.clone();
            async move {
                use axum::response::IntoResponse;
                let messages = body["messages"].to_string();
                let is_stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                seen.lock().unwrap().push(messages.clone());
                let reply = if messages.contains("再精简一点") {
                    "KWORK_SECOND_FOLLOWUP_REPLY".to_owned()
                } else if messages.contains("请润色第一段") {
                    "KWORK_AFTER_GOAL_REPLY".to_owned()
                } else if messages.contains("durable, reusable memory") {
                    json!({"items": []}).to_string()
                } else if messages.contains("requires_planning") {
                    json!({
                        "intent": "plan",
                        "requires_planning": true,
                        "goal": {
                            "description": "写一个极简测试计划",
                            "success_criteria": ["输出计划要点"]
                        },
                        "execution_plan": {
                            "complexity": "Simple",
                            "stages": [{
                                "id": "s1",
                                "description": "给出极简测试计划",
                                "success_criteria": "输出计划要点",
                                "dependencies": []
                            }]
                        },
                        "optimized_input": "写一个极简测试计划"
                    })
                    .to_string()
                } else {
                    let has_tool_result = body["messages"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|m| m["role"] == "tool"));
                    let tool_names: Vec<String> = body["tools"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                        .collect();
                    if !has_tool_result && let Some(tool) = tool_names.iter().find(|n| {
                        n.eq_ignore_ascii_case("bash")
                            || n.eq_ignore_ascii_case("shell")
                            || n.eq_ignore_ascii_case("run_shell_command")
                            || n.eq_ignore_ascii_case("execute_command")
                    }) {
                        let args = "{\"command\":\"cargo --version\"}";
                        let delta = json!({"tool_calls":[{"index":0,"id":"verify_step_1","type":"function","function":{"name":tool,"arguments":args}}]});
                        let event = json!({"choices":[{"delta":delta}]});
                        let end = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
                        return (
                            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                            format!("data: {event}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
                        )
                            .into_response();
                    }
                    "GOAL_PLAN_DONE_MARKER".to_owned()
                };
                if !is_stream {
                    return axum::Json(json!({
                        "id": "chatcmpl-mock",
                        "object": "chat.completion",
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": reply },
                            "finish_reason": "stop"
                        }],
                        "usage": {
                            "prompt_tokens": 10,
                            "completion_tokens": 10,
                            "total_tokens": 20
                        }
                    }))
                    .into_response();
                }
                let event = json!({"choices":[{"delta":{"content":reply}}]});
                let end = json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    format!("data: {event}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
                )
                    .into_response()
            }
        };
        let app = axum::Router::new().route("/v1/chat/completions", axum::routing::post(model));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let config = dir.path().join("test.acl");
        std::fs::write(
            &config,
            format!(
                "default_model = \"mock/test\"\nproviders \"mock\" {{\n base_url = \"http://{port}/v1\"\n api_key = \"loopback\"\n models \"test\" {{\n }}\n}}\n"
            ),
        )?;
        let chats_dir = dir.path().join("chats");
        let store = ChatStore::open(&chats_dir)?;
        let engine = Engine::open(store.clone(), &workspace)?;
        #[cfg(unix)]
        let pinned = {
            let args = json!([
                format!("ASTER_CONFIG={}", config.display()),
                format!("HOME={}", dir.path().display()),
                binary
            ]);
            let result = engine
                .request(
                    Method::PUT,
                    "/acp-registry/profiles/kwork-aster",
                    Some(json!({
                        "source": "local",
                        "name": "kwork-aster",
                        "command_path": "/usr/bin/env",
                        "command_args": args
                    })),
                )
                .await?;
            result["runtime"]
                .as_str()
                .context("missing isolated kwork-aster profile")?
                .to_owned()
        };
        #[cfg(not(unix))]
        let pinned = register(&engine, &binary).await?;
        ensure!(is_aster(&pinned), "profile runtime must match is_aster: {pinned}");

        let mut opts = SessionOptions::new(&workspace);
        opts.approvals = ApprovalMode::Allow;
        opts.model = Some("mock/test".into());
        let session = store.create(&pinned, None, opts).await?;
        let chat_id = session.info().id;
        let old_native_id = session.info().native_id.clone();

        // Step 1: Complete a /goal turn (which locks `old_native_id` in aster-acp 9.3.4).
        let goal_turn = session
            .send(Uuid::new_v4(), "/goal 写一个极简测试计划")
            .await?;
        ensure!(
            goal_turn.status == TurnStatus::Completed,
            "goal turn failed: {:?}",
            goal_turn.failure
        );
        // Transition the durable goal into terminal state via `/goal clear` so `aster-acp` 9.3.4
        // locks `old_native_id` with `goal.conflict: goal is terminal` (`-32602 Invalid params`).
        let clear_turn = session.send(Uuid::new_v4(), "/goal clear").await?;
        ensure!(
            clear_turn.status == TurnStatus::Completed,
            "goal clear failed: {:?}",
            clear_turn.failure
        );
        session.close().await?;

        // Step 2: Open the locked chat in the real desktop KarBridge worker and send a normal
        // follow-up prompt.
        let bridge =
            crate::kar_bridge::KarBridgeHandle::spawn(chats_dir.clone(), workspace.clone());
        bridge.send(crate::kar_bridge::KarCommand::SelectLocalChat {
            chat_id,
            prefer_read_only: false,
        });
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                if let crate::kar_bridge::KarBridgeEvent::AccessModeChanged(
                    crate::types::ChatAccessMode::WriteController { chat_id: got },
                ) = bridge.rx.recv().await?
                    && got == chat_id
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .await??;

        bridge.send(crate::kar_bridge::KarCommand::SendPrompt {
            request_id: Uuid::new_v4(),
            raw_user_text: "请润色第一段".into(),
            payload: "请润色第一段".into(),
            target: None,
            attachments: Vec::new(),
        });

        tokio::time::timeout(std::time::Duration::from_secs(45), async {
            loop {
                match bridge.rx.recv().await? {
                    crate::kar_bridge::KarBridgeEvent::ChatStateUpdated(snap)
                        if snap.chat_id == Some(chat_id) =>
                    {
                        if snap.turns.iter().any(|t| {
                            t.status == TurnStatus::Completed
                                && t.items.iter().any(|row| {
                                    matches!(
                                        &row.item,
                                        Item::Message {
                                            role: Role::Assistant,
                                            text,
                                            ..
                                        } if text.contains("KWORK_AFTER_GOAL_REPLY")
                                    )
                                })
                        }) {
                            return Ok::<_, anyhow::Error>(());
                        }
                    }
                    _ => {}
                }
            }
        })
        .await??;

        let after_first = store.history(chat_id)?;
        ensure!(
            after_first.chat.native_id != old_native_id,
            "expected fresh unlocked Aster native_id after terminal /goal rollover"
        );
        ensure!(
            !after_first.turns.iter().any(|t| t.status == TurnStatus::Failed),
            "expected zero leftover failed turns, got: {:?}",
            after_first
                .turns
                .iter()
                .map(|t| (&t.status, &t.failure))
                .collect::<Vec<_>>()
        );
        ensure!(
            !chat_has_terminal_goal(&after_first),
            "reopened session must no longer be flagged as terminal-goal locked"
        );
        let new_native_id = after_first.chat.native_id.clone();

        // Verify portable context summary from the /goal turn reached the fresh Aster session.
        let captured = seen_messages.lock().unwrap().clone();
        ensure!(
            captured
                .iter()
                .any(|m| m.contains("请润色第一段") && m.contains("写一个极简测试计划")),
            "expected portable context from prior /goal turn in follow-up request, saw: {captured:?}"
        );

        // Step 3: Verify a second normal follow-up succeeds on `new_native_id` without re-rewinding.
        bridge.send(crate::kar_bridge::KarCommand::SendPrompt {
            request_id: Uuid::new_v4(),
            raw_user_text: "再精简一点".into(),
            payload: "再精简一点".into(),
            target: None,
            attachments: Vec::new(),
        });
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                if let crate::kar_bridge::KarBridgeEvent::ChatStateUpdated(snap) =
                    bridge.rx.recv().await?
                    && snap.chat_id == Some(chat_id)
                    && snap.turns.iter().any(|t| {
                        t.status == TurnStatus::Completed
                            && t.items.iter().any(|row| {
                                matches!(
                                    &row.item,
                                    Item::Message {
                                        role: Role::Assistant,
                                        text,
                                        ..
                                    } if text.contains("KWORK_SECOND_FOLLOWUP_REPLY")
                                )
                            })
                    })
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .await??;

        let after_second = store.history(chat_id)?;
        ensure!(
            after_second.chat.native_id == new_native_id,
            "second follow-up should stay on the same unlocked Aster session"
        );
        bridge.send(crate::kar_bridge::KarCommand::Shutdown);
        server.abort();
        Ok(())
    }

    #[test]
    fn aster_goal_extractor_reads_draft_and_turn_lifecycle() {
        use super::{extract_active_goal_from_turns, extract_draft_goal_objective};
        use kar::{
            chat::{ChatTurn, Item, Role, TimelineItem, TurnStatus},
            observe::Agent,
        };

        assert_eq!(extract_draft_goal_objective("/goal"), Some(""));
        assert_eq!(extract_draft_goal_objective("/goal 优化体验"), Some("优化体验"));
        assert_eq!(extract_draft_goal_objective("/goal set 重构路由"), Some("重构路由"));
        assert_eq!(
            extract_draft_goal_objective("/goal --budget 50000 完善测试"),
            Some("完善测试")
        );
        assert_eq!(extract_draft_goal_objective("/goals nope"), None);
        assert_eq!(extract_draft_goal_objective("普通对话"), None);

        let root_agent = Agent {
            session_id: None,
            path: Vec::new(),
        };
        let user_item = TimelineItem {
            source: root_agent.clone(),
            item: Item::Message {
                role: Role::User,
                text: "/goal 持续优化交互体验".into(),
                provider_id: None,
                complete: true,
            },
        };
        let mut turn: ChatTurn = serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "started_ms": 1000,
            "status": "running",
            "items": [user_item]
        }))
        .expect("deserialize running goal turn");
        let running = extract_active_goal_from_turns(&[turn.clone()]).expect("running goal");
        assert_eq!(running.objective, "持续优化交互体验");
        assert_eq!(running.status, "active");
        assert!(running.running);

        turn.status = TurnStatus::Completed;
        turn.finished_ms = Some(9000);
        turn.items.push(TimelineItem {
            source: root_agent.clone(),
            item: Item::Message {
                role: Role::Assistant,
                text: "已全部完成。\n目标已完成".into(),
                provider_id: None,
                complete: true,
            },
        });
        let done = extract_active_goal_from_turns(&[turn.clone()]).expect("completed goal");
        assert_eq!(done.status, "complete");
        assert!(!done.running);
        assert_eq!(done.finished_ms, Some(9000));

        // Once the user starts a subsequent non-goal task, the completed goal disappears.
        let next_task: ChatTurn = serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "status": "completed",
            "started_ms": 12000,
            "finished_ms": 14000,
            "items": [TimelineItem {
                source: root_agent.clone(),
                item: Item::Message {
                    role: Role::User,
                    text: "帮我检查一下 README".into(),
                    provider_id: None,
                    complete: true,
                },
            }]
        }))
        .expect("deserialize next non-goal turn");
        assert!(extract_active_goal_from_turns(&[turn.clone(), next_task.clone()]).is_none());

        // Unless the user explicitly modifies/restarts the goal with `/goal`.
        let modified_goal: ChatTurn = serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "status": "running",
            "started_ms": 16000,
            "finished_ms": null,
            "items": [TimelineItem {
                source: root_agent,
                item: Item::Message {
                    role: Role::User,
                    text: "/goal 优化文档并补齐测试".into(),
                    provider_id: None,
                    complete: true,
                },
            }]
        }))
        .expect("deserialize modified goal turn");
        let resumed = extract_active_goal_from_turns(&[turn, next_task, modified_goal])
            .expect("modified goal reappears");
        assert_eq!(resumed.objective, "优化文档并补齐测试");
        assert_eq!(resumed.status, "active");
        assert!(resumed.running);
    }

    #[test]
    fn catalog_models_hides_unconfigured_acl_providers() {
        let catalog = json!({
            "currentModelId": "deepseek/deepseek-flash",
            "availableModels": [
                {
                    "modelId": "zhipu/glm-5.3",
                    "name": "zhipu/GLM-5.3",
                    "description": "From Aster ACL provider zhipu"
                },
                {
                    "modelId": "deepseek/deepseek-flash",
                    "name": "deepseek/DeepSeek Flash",
                    "description": "From Aster ACL provider deepseek"
                }
            ]
        });

        let both_unconfigured: std::collections::HashSet<String> =
            ["zhipu".to_owned(), "deepseek".to_owned()].into();
        assert!(catalog_models_filtering(&catalog, &both_unconfigured).is_empty());

        let only_zhipu_unconfigured: std::collections::HashSet<String> =
            ["zhipu".to_owned()].into();
        let visible = catalog_models_filtering(&catalog, &only_zhipu_unconfigured);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "deepseek/deepseek-flash");
        assert!(visible[0].is_default);
    }
}
