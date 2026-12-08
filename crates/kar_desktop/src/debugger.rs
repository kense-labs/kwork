//! LLDB's stdio Debug Adapter Protocol connection for local launch sessions.

use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::BufReader,
    process::{Child, ChildStdin, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time,
};
use uuid::Uuid;

use crate::{
    ide_protocol::{read_message, write_message},
    kar_bridge::{KarBridgeEvent, augmented_path_os},
    launch_profiles::ResolvedLaunch,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointSpec {
    pub line: u32,
    #[serde(default = "default_bp_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub hit_condition: Option<String>,
    #[serde(default)]
    pub log_message: Option<String>,
}

fn default_bp_enabled() -> bool {
    true
}

impl BreakpointSpec {
    pub fn simple(line: u32) -> Self {
        Self {
            line,
            enabled: true,
            condition: None,
            hit_condition: None,
            log_message: None,
        }
    }

    pub fn is_logpoint(&self) -> bool {
        self.log_message
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn is_conditional(&self) -> bool {
        self.condition
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self
                .hit_condition
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }
}

pub type Breakpoints = BTreeMap<PathBuf, Vec<BreakpointSpec>>;

#[derive(Clone, Debug, Default)]
pub struct DebugCapabilities {
    pub supports_disassemble: bool,
    pub supports_read_memory: bool,
    pub supports_set_variable: bool,
    pub supports_goto_targets: bool,
    pub exception_filters: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub cpu_pct: f32,
    pub rss_mb: f32,
    pub name: String,
    pub args: String,
}

#[derive(Clone, Debug)]
pub struct ThreadStackSnapshot {
    pub(crate) thread: DebugThread,
    pub(crate) frames: Vec<DebugFrame>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParallelStackColumn {
    pub(crate) thread_ids: Vec<i64>,
    pub(crate) thread_names: Vec<String>,
    pub(crate) top_frame_label: String,
    pub(crate) frames: Vec<DebugFrame>,
}

/// Group threads sharing the same top call-stack signature into Visual Studio Parallel Stack columns.
pub(crate) fn group_parallel_stacks(stacks: &[ThreadStackSnapshot]) -> Vec<ParallelStackColumn> {
    let mut groups: Vec<(Vec<String>, ParallelStackColumn)> = Vec::new();
    for snap in stacks {
        let sig: Vec<String> = snap
            .frames
            .iter()
            .take(8)
            .map(|f| format!("{}:{}", f.name, f.line))
            .collect();
        if let Some((_, col)) = groups.iter_mut().find(|(s, _)| *s == sig) {
            col.thread_ids.push(snap.thread.id);
            col.thread_names.push(snap.thread.name.clone());
        } else {
            let top = snap
                .frames
                .first()
                .map(|f| format!("{}:{}", f.name, f.line))
                .unwrap_or_else(|| "<running / no frames>".into());
            groups.push((
                sig,
                ParallelStackColumn {
                    thread_ids: vec![snap.thread.id],
                    thread_names: vec![snap.thread.name.clone()],
                    top_frame_label: top,
                    frames: snap.frames.clone(),
                },
            ));
        }
    }
    groups.sort_by(|a, b| b.1.thread_ids.len().cmp(&a.1.thread_ids.len()));
    groups.into_iter().map(|(_, c)| c).collect()
}

/// Enumerate live OS processes suitable for Attach to Process debugging.
pub fn list_local_processes() -> Vec<ProcessEntry> {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-eo", "pid=,ppid=,%cpu=,rss=,comm=,args="])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let self_pid = std::process::id();
    let mut rows: Vec<ProcessEntry> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mut parts = trimmed.split_whitespace();
            let pid: u32 = parts.next()?.parse().ok()?;
            if pid == self_pid || pid <= 1 {
                return None;
            }
            let ppid: u32 = parts.next()?.parse().ok().unwrap_or(0);
            let cpu_pct: f32 = parts.next()?.parse().ok().unwrap_or(0.0);
            let rss_kb: f32 = parts.next()?.parse().ok().unwrap_or(0.0);
            let comm = parts.next()?.to_string();
            let args = parts.collect::<Vec<_>>().join(" ");
            let name = Path::new(&comm)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(comm);
            Some(ProcessEntry {
                pid,
                ppid,
                cpu_pct,
                rss_mb: rss_kb / 1024.0,
                name,
                args,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.cpu_pct
            .partial_cmp(&a.cpu_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.rss_mb
                    .partial_cmp(&a.rss_mb)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    rows
}

#[derive(Clone, Debug)]
pub struct InlineEvalResult {
    pub result: String,
    pub type_name: Option<String>,
    pub memory_reference: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DebugDisassemblyLine {
    pub address: String,
    pub instruction: String,
    pub symbol: Option<String>,
    pub line: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct DebugMemorySlice {
    pub address: String,
    pub bytes: Vec<u8>,
    pub unreadable_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct DebugControl(async_channel::Sender<DebugAction>);

impl DebugControl {
    pub(crate) fn send(&self, action: DebugAction) -> bool {
        self.0.try_send(action).is_ok()
    }

    /// Evaluate an expression synchronously for Editor Hover DataTips without mutating Watch/REPL state.
    pub(crate) async fn evaluate_inline(
        &self,
        frame: i64,
        expression: String,
        context: &'static str,
    ) -> Result<Option<InlineEvalResult>> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(DebugAction::EvaluateInline {
                frame,
                expression,
                context,
                reply: tx,
            })
            .await
            .map_err(|_| anyhow!("Debugger session closed"))?;
        Ok(rx.await.ok().flatten())
    }
}

#[derive(Debug)]
pub enum DebugAction {
    Continue,
    Pause,
    Next,
    StepIn,
    StepOut,
    Thread(i64),
    Frame(i64),
    Expand {
        reference: i64,
        start: u64,
        count: u64,
    },
    Evaluate {
        request: Uuid,
        frame: i64,
        expression: String,
        context: &'static str,
    },
    EvaluateInline {
        frame: i64,
        expression: String,
        context: &'static str,
        reply: oneshot::Sender<Option<InlineEvalResult>>,
    },
    SetVariable {
        request: Uuid,
        container_ref: i64,
        name: String,
        value: String,
    },
    /// Visual Studio Edit & Continue: patch live paused process state via expression without restart.
    PatchState {
        frame: i64,
        expression: String,
    },
    Breakpoints {
        path: PathBuf,
        specs: Vec<BreakpointSpec>,
    },
    SetExceptionBreakpoints(Vec<String>),
    Disassemble {
        memory_reference: String,
        instruction_offset: i64,
        instruction_count: u32,
    },
    ReadMemory {
        memory_reference: String,
        offset: i64,
        count: u32,
    },
    /// Visual Studio "Set Next Statement": move instruction pointer to `path:line`.
    GotoLine {
        path: PathBuf,
        line: u32,
    },
    /// Fetch stack frames for all threads to render Parallel Stacks view.
    FetchAllThreadStacks,
    Stop,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DebugThread {
    pub(crate) id: i64,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DebugFrame {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) line: u32,
    pub(crate) column: u32,
    source: Option<DebugSource>,
    #[serde(default)]
    pub(crate) instruction_pointer_reference: Option<String>,
}

impl DebugFrame {
    pub(crate) fn path(&self) -> Option<&Path> {
        self.source.as_ref()?.path.as_deref()
    }
}

#[derive(Clone, Debug, Deserialize)]
struct DebugSource {
    path: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugVariable {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) variables_reference: i64,
    #[serde(default, rename = "type")]
    pub(crate) type_name: Option<String>,
    #[serde(default)]
    pub(crate) evaluate_name: Option<String>,
    #[serde(default)]
    pub(crate) memory_reference: Option<String>,
    #[serde(default)]
    pub(crate) named_variables: Option<u64>,
    #[serde(default)]
    pub(crate) indexed_variables: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct DebugPause {
    pub(crate) reason: String,
    pub(crate) threads: Vec<DebugThread>,
    pub(crate) thread: Option<i64>,
    pub(crate) frames: Vec<DebugFrame>,
    pub(crate) frame: Option<i64>,
    pub(crate) scopes: Vec<(String, Vec<DebugVariable>)>,
    /// Eager scope `variablesReference` handles (e.g. Locals) used by `setVariable`.
    pub(crate) scope_refs: Vec<(String, i64)>,
    /// Expensive scopes (e.g. Registers / Globals) kept collapsed and lazy-loaded on click.
    pub(crate) lazy_scopes: Vec<(String, i64)>,
}

#[derive(Clone, Debug)]
pub enum DebugUpdate {
    Capabilities(DebugCapabilities),
    ProcessId(u32),
    Running,
    Paused(DebugPause),
    Children {
        reference: i64,
        start: u64,
        variables: Vec<DebugVariable>,
    },
    Evaluated {
        request: Uuid,
        result: Result<DebugVariable, String>,
    },
    VariableUpdated {
        request: Uuid,
        result: Result<DebugVariable, String>,
        paused: Option<DebugPause>,
    },
    Disassembly(Vec<DebugDisassemblyLine>),
    Memory(DebugMemorySlice),
    AllThreadStacks(Vec<ThreadStackSnapshot>),
    Breakpoints(PathBuf, Vec<(u32, bool)>),
    BreakpointChanged(PathBuf, u32, bool),
    Output(String),
    Warning(String),
    Finished(Result<Option<i64>, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugAdapter {
    Lldb,
    Klang,
    NetCoreDbg,
}

#[derive(Clone, Debug)]
pub struct DebugTarget {
    pub(crate) program: PathBuf,
    pub(crate) adapter: DebugAdapter,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) attach_pid: Option<u32>,
    pub(crate) core_file: Option<PathBuf>,
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

impl DebugTarget {
    pub(crate) fn new(program: PathBuf, adapter: DebugAdapter) -> Self {
        Self {
            program,
            adapter,
            cwd: None,
            attach_pid: None,
            core_file: None,
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    pub(crate) fn attach(pid: u32, adapter: DebugAdapter) -> Self {
        Self {
            program: PathBuf::new(),
            adapter,
            cwd: None,
            attach_pid: Some(pid),
            core_file: None,
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    pub(crate) fn core_dump(program: PathBuf, core_file: PathBuf) -> Self {
        Self {
            program,
            adapter: DebugAdapter::Lldb,
            cwd: None,
            attach_pid: None,
            core_file: Some(core_file),
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    pub(crate) fn with_launch(mut self, launch: ResolvedLaunch) -> Self {
        self.cwd = Some(launch.cwd);
        self.args = launch.args;
        self.env = launch.env;
        self
    }
    fn adapter_arguments(&self) -> Result<Vec<String>> {
        if self.adapter != DebugAdapter::NetCoreDbg || !cfg!(unix) {
            return Ok(self.args.clone());
        }
        // NetCoreDbg builds a command line for the Unix CLR's dbgshim. It skips
        // empty strings, surrounds most arguments with double quotes, and
        // does not escape embedded quotes.
        self.args.iter().enumerate().map(|(index, value)| {
            ensure!(
                !value.ends_with('\\') || !value.chars().any(|ch| ch.is_ascii_whitespace()),
                "NetCoreDbg cannot launch argument {} because it contains whitespace and ends with a backslash. Change the argument to debug this profile.",
                index + 1
            );
            Ok(if value.is_empty() { "\"\"".into() } else { value.replace('"', "\\\"") })
        }).collect()
    }
}

pub(crate) fn start(
    id: Uuid,
    workspace: PathBuf,
    target: DebugTarget,
    breakpoints: Breakpoints,
    events: async_channel::Sender<KarBridgeEvent>,
) -> DebugControl {
    let (sender, actions) = async_channel::bounded(64);
    tokio::spawn(async move {
        let result = run(id, &workspace, &target, breakpoints, actions, &events)
            .await
            .map(|exit| {
                // NetCoreDbg can report a false zero on macOS arm64 (Samsung/netcoredbg#256).
                if cfg!(all(target_os = "macos", target_arch = "aarch64"))
                    && target.adapter == DebugAdapter::NetCoreDbg
                    && exit == Some(0)
                {
                    None
                } else {
                    exit
                }
            })
            .map_err(|error| format!("{error:#}"));
        emit(&events, id, DebugUpdate::Finished(result)).await;
    });
    DebugControl(sender)
}

async fn emit(events: &async_channel::Sender<KarBridgeEvent>, id: Uuid, update: DebugUpdate) {
    let _ = events.send(KarBridgeEvent::Debugger { id, update }).await;
}

async fn adapter() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let result = Command::new("/usr/bin/xcrun")
            .args(["-f", "lldb-dap"])
            .output()
            .await;
        if let Ok(output) = result
            && output.status.success()
        {
            let path = String::from_utf8(output.stdout)?;
            if !path.trim().is_empty() {
                return Ok(PathBuf::from(path.trim()));
            }
        }
    }
    Ok(PathBuf::from("lldb-dap"))
}

struct Connection {
    child: Child,
    writer: ChildStdin,
    reader: JoinHandle<()>,
    incoming: mpsc::Receiver<std::io::Result<Value>>,
    sequence: u64,
    queued: VecDeque<Value>,
    responses: BTreeMap<u64, Value>,
    breakpoint_ids: BTreeMap<i64, (PathBuf, u32)>,
    capabilities: DebugCapabilities,
}

impl Connection {
    async fn open(workspace: &Path, kind: DebugAdapter) -> Result<Self> {
        let (mut command, hint) = match kind {
            DebugAdapter::Lldb => (
                Command::new(adapter().await?),
                "Install LLDB with lldb-dap.",
            ),
            DebugAdapter::Klang => {
                let mut command = Command::new("k");
                command.args(["dap", "--lldb-dap"]).arg(adapter().await?);
                (command, "Install the Kense Labs K toolchain and LLDB.")
            }
            DebugAdapter::NetCoreDbg => {
                let mut command = Command::new("netcoredbg");
                command.arg("--interpreter=vscode");
                crate::dotnet_project::configure_app_host(&mut command);
                (command, "Install Samsung NetCoreDbg and the .NET SDK.")
            }
        };
        let mut child = command
            .current_dir(workspace)
            .env("PATH", augmented_path_os())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Could not start the debug adapter. {hint}"))?;
        let writer = child.stdin.take().context("Missing LLDB input")?;
        let mut stdout = BufReader::new(child.stdout.take().context("Missing LLDB output")?);
        let (sender, incoming) = mpsc::channel(32);
        // Reading partial headers must survive selecting a UI command in the actor.
        let reader = tokio::spawn(async move {
            loop {
                match read_message(&mut stdout).await {
                    Ok(Some(message)) => {
                        if sender.send(Ok(message)).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = sender.send(Err(error)).await;
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            writer,
            reader,
            incoming,
            sequence: 0,
            queued: VecDeque::new(),
            responses: BTreeMap::new(),
            breakpoint_ids: BTreeMap::new(),
            capabilities: DebugCapabilities::default(),
        })
    }

    fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    async fn send(&mut self, command: &str, arguments: Value) -> Result<u64> {
        let seq = self.next_sequence();
        write_message(
            &mut self.writer,
            &json!({
                "seq": seq, "type": "request", "command": command, "arguments": arguments,
            }),
        )
        .await?;
        Ok(seq)
    }

    async fn receive(&mut self, message: Value) -> Result<()> {
        match message["type"].as_str() {
            Some("event") => {
                ensure!(
                    self.queued.len() < 4096,
                    "LLDB produced too many unhandled events"
                );
                self.queued.push_back(message);
            }
            Some("response") => {
                if let Some(id) = message["request_seq"].as_u64() {
                    self.responses.insert(id, message);
                }
            }
            Some("request") => {
                let seq = self.next_sequence();
                write_message(
                    &mut self.writer,
                    &json!({
                        "seq": seq, "type": "response", "success": false,
                        "request_seq": message["seq"], "command": message["command"],
                        "message": "The local debug console does not support this adapter request.",
                    }),
                )
                .await?;
            }
            _ => bail!("Unrecognized message from LLDB"),
        }
        Ok(())
    }

    fn response(&mut self, id: u64) -> Option<Result<Value>> {
        self.responses.remove(&id).map(|message| {
            if message["success"] == true {
                Ok(message["body"].clone())
            } else {
                Err(anyhow!(
                    "{}: {}",
                    message["command"].as_str().unwrap_or("LLDB"),
                    message["message"].as_str().unwrap_or("request failed")
                ))
            }
        })
    }

    async fn receive_one(&mut self) -> Result<()> {
        let message = self.incoming.recv().await.context("LLDB exited")??;
        self.receive(message).await
    }

    async fn wait_reply(&mut self, id: u64) -> Result<Value> {
        time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(reply) = self.response(id) {
                    return reply;
                }
                self.receive_one().await?;
            }
        })
        .await
        .context("LLDB did not answer the request")?
    }

    async fn request(&mut self, name: &str, arguments: Value) -> Result<Value> {
        let id = self.send(name, arguments).await?;
        self.wait_reply(id).await
    }

    async fn launch(
        &mut self,
        target: &DebugTarget,
        workspace: &Path,
        breakpoints: Breakpoints,
    ) -> Result<Vec<(PathBuf, Vec<(u32, bool)>)>> {
        let kind = target.adapter;
        let adapter_id = match kind {
            DebugAdapter::Lldb => "lldb",
            DebugAdapter::Klang => "klang",
            DebugAdapter::NetCoreDbg => "coreclr",
        };
        let cwd = target.cwd.as_deref().unwrap_or(workspace);
        let args = target.adapter_arguments()?;
        let init_reply = self
            .request(
                "initialize",
                json!({
                    "adapterID": adapter_id,
                    "clientID":"kwrok", "pathFormat":"path",
                    "linesStartAt1":true, "columnsStartAt1":true,
                    "supportsVariableType": true,
                    "supportsMemoryReferences": true,
                    "supportsRunInTerminalRequest":false,
                }),
            )
            .await?;
        self.capabilities = DebugCapabilities {
            supports_disassemble: init_reply["supportsDisassembleRequest"] == true,
            supports_read_memory: init_reply["supportsReadMemoryRequest"] == true,
            supports_set_variable: init_reply["supportsSetVariable"] == true,
            supports_goto_targets: init_reply["supportsGotoTargetsRequest"] == true,
            exception_filters: init_reply["exceptionBreakpointFilters"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|f| {
                            Some((
                                f["filter"].as_str()?.to_string(),
                                f["label"].as_str().unwrap_or("").to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        // LLDB can wait for configurationDone before replying to launch/attach.
        let launch = if let Some(pid) = target.attach_pid {
            let attach_args = match kind {
                DebugAdapter::NetCoreDbg => json!({
                    "processId": pid,
                }),
                _ => json!({
                    "pid": pid,
                    "cwd": cwd,
                }),
            };
            self.send("attach", attach_args).await?
        } else if let Some(ref core) = target.core_file {
            self.send(
                "attach",
                json!({
                    "program": target.program,
                    "coreFile": core,
                    "cwd": cwd,
                }),
            )
            .await?
        } else {
            self.send(
                "launch",
                json!({
                    "program": target.program, "cwd": cwd, "stopOnEntry": false,
                    "args": args, "env": target.env,
                    "disableASLR": false, "console": "internalConsole",
                }),
            )
            .await?
        };
        let mut replied = false;
        let startup_limit = if kind == DebugAdapter::Klang { 120 } else { 20 };
        time::timeout(Duration::from_secs(startup_limit), async {
            loop {
                if let Some(result) = self.response(launch) {
                    result?;
                    replied = true;
                }
                if let Some(index) = self
                    .queued
                    .iter()
                    .position(|message| message["event"] == "initialized")
                {
                    self.queued.remove(index);
                    return Ok::<(), anyhow::Error>(());
                }
                self.receive_one().await?;
            }
        })
        .await
        .context("The debugger did not initialize the program")??;

        let mut verified = Vec::new();
        for (path, specs) in breakpoints {
            let states = self.breakpoints(&path, specs).await?;
            verified.push((path, states));
        }
        self.request("configurationDone", json!({})).await?;
        if !replied {
            self.wait_reply(launch).await?;
        }
        Ok(verified)
    }

    async fn breakpoints(
        &mut self,
        path: &Path,
        specs: Vec<BreakpointSpec>,
    ) -> Result<Vec<(u32, bool)>> {
        let active: Vec<BreakpointSpec> = specs.into_iter().filter(|s| s.enabled).collect();
        let requested: Vec<Value> = active
            .iter()
            .map(|spec| {
                let mut obj = serde_json::Map::new();
                obj.insert("line".into(), json!(spec.line));
                if let Some(cond) = spec.condition.as_deref().filter(|s| !s.trim().is_empty()) {
                    obj.insert("condition".into(), json!(cond));
                }
                if let Some(hit) = spec
                    .hit_condition
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    obj.insert("hitCondition".into(), json!(hit));
                }
                if let Some(log) = spec.log_message.as_deref().filter(|s| !s.trim().is_empty()) {
                    obj.insert("logMessage".into(), json!(log));
                }
                Value::Object(obj)
            })
            .collect();
        let reply = self
            .request(
                "setBreakpoints",
                json!({
                    "source":{"name":path.file_name().and_then(|name| name.to_str()), "path":path},
                    "breakpoints":requested,
                }),
            )
            .await?;
        let states = reply["breakpoints"]
            .as_array()
            .context("LLDB omitted breakpoint statuses")?;
        self.breakpoint_ids.retain(|_, (file, _)| file != path);
        Ok(active
            .into_iter()
            .zip(states)
            .map(|(spec, state)| {
                if let Some(id) = state["id"].as_i64() {
                    self.breakpoint_ids.insert(id, (path.to_owned(), spec.line));
                }
                (spec.line, state["verified"] == true)
            })
            .collect())
    }

    async fn variables(&mut self, reference: i64, start: u64, count: u64) -> Result<Vec<DebugVariable>> {
        let limit = count.clamp(1, 200) as usize;
        let reply = self
            .request(
                "variables",
                json!({"variablesReference":reference, "start":start, "count":limit}),
            )
            .await?;
        list(reply, "variables", limit)
    }

    async fn frame(&mut self, paused: &mut DebugPause, id: i64) -> Result<()> {
        let reply = self.request("scopes", json!({"frameId":id})).await?;
        let mut scopes = Vec::new();
        let mut scope_refs = Vec::new();
        let mut lazy_scopes = Vec::new();
        if let Some(list) = reply["scopes"].as_array() {
            for scope in list.iter().take(8) {
                let (Some(name), Some(reference)) =
                    (scope["name"].as_str(), scope["variablesReference"].as_i64())
                else {
                    continue;
                };
                if scope["expensive"] == true || scopes.len() >= 4 {
                    if reference > 0 {
                        lazy_scopes.push((name.to_owned(), reference));
                    }
                } else {
                    if reference > 0 {
                        scope_refs.push((name.to_owned(), reference));
                    }
                    scopes.push((name.to_owned(), self.variables(reference, 0, 100).await?));
                }
            }
        }
        paused.frame = Some(id);
        paused.scopes = scopes;
        paused.scope_refs = scope_refs;
        paused.lazy_scopes = lazy_scopes;
        Ok(())
    }

    async fn evaluate(
        &mut self,
        expression: String,
        frame: i64,
        context: &str,
    ) -> Result<DebugVariable> {
        let reply = self
            .request(
                "evaluate",
                json!({"expression":expression, "frameId":frame, "context":context}),
            )
            .await?;
        let value = reply["result"]
            .as_str()
            .context("The debugger returned no value")?;
        Ok(DebugVariable {
            name: expression,
            value: value.to_owned(),
            variables_reference: reply["variablesReference"].as_i64().unwrap_or(0),
            type_name: reply["type"].as_str().map(str::to_owned),
            evaluate_name: None,
            memory_reference: reply["memoryReference"].as_str().map(str::to_owned),
            named_variables: reply["namedVariables"].as_u64(),
            indexed_variables: reply["indexedVariables"].as_u64(),
        })
    }

    async fn disassemble(
        &mut self,
        memory_reference: String,
        instruction_offset: i64,
        instruction_count: u32,
        frame: Option<i64>,
    ) -> Result<Vec<DebugDisassemblyLine>> {
        if self.capabilities.supports_disassemble {
            let reply = self
                .request(
                    "disassemble",
                    json!({
                        "memoryReference": memory_reference,
                        "instructionOffset": instruction_offset,
                        "instructionCount": instruction_count.clamp(1, 128),
                        "resolveSymbols": true,
                    }),
                )
                .await?;
            if let Some(arr) = reply["instructions"].as_array() {
                return Ok(arr
                    .iter()
                    .map(|item| DebugDisassemblyLine {
                        address: item["address"].as_str().unwrap_or("").to_owned(),
                        instruction: item["instruction"].as_str().unwrap_or("").to_owned(),
                        symbol: item["symbol"].as_str().map(str::to_owned),
                        line: item["line"].as_u64().map(|l| l as u32),
                    })
                    .collect());
            }
        }
        // Fallback via LLDB REPL command if DAP disassemble capability isn't advertised.
        if let Some(frame_id) = frame {
            let eval = self
                .evaluate(
                    format!("disassemble --pc --count {}", instruction_count.clamp(4, 48)),
                    frame_id,
                    "repl",
                )
                .await?;
            let lines = eval
                .value
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let trimmed = l.trim();
                    let (addr, instr) = trimmed
                        .split_once(':')
                        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
                        .unwrap_or_else(|| (String::new(), trimmed.to_string()));
                    DebugDisassemblyLine {
                        address: addr,
                        instruction: instr,
                        symbol: None,
                        line: None,
                    }
                })
                .collect();
            return Ok(lines);
        }
        bail!("Disassembly is not supported by this debug adapter")
    }

    async fn read_memory(
        &mut self,
        memory_reference: String,
        offset: i64,
        count: u32,
    ) -> Result<DebugMemorySlice> {
        let reply = self
            .request(
                "readMemory",
                json!({
                    "memoryReference": memory_reference,
                    "offset": offset,
                    "count": count.clamp(16, 4096),
                }),
            )
            .await?;
        let address = reply["address"]
            .as_str()
            .unwrap_or(memory_reference.as_str())
            .to_owned();
        let data_b64 = reply["data"].as_str().unwrap_or("");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64)
            .unwrap_or_default();
        let unreadable_bytes = reply["unreadableBytes"].as_u64().unwrap_or(0) as usize;
        Ok(DebugMemorySlice {
            address,
            bytes,
            unreadable_bytes,
        })
    }

    async fn thread(&mut self, paused: &mut DebugPause, id: i64) -> Result<()> {
        let reply = self
            .request(
                "stackTrace",
                json!({"threadId":id, "startFrame":0, "levels":40}),
            )
            .await?;
        paused.thread = Some(id);
        paused.frames = list(reply, "stackFrames", 40)?;
        paused.frame = None;
        paused.scopes.clear();
        if let Some(frame) = paused.frames.first() {
            self.frame(paused, frame.id).await?;
        }
        Ok(())
    }

    async fn close(mut self) {
        self.reader.abort();
        let _ = self.child.kill().await;
    }
}

fn list<T: serde::de::DeserializeOwned>(reply: Value, name: &str, limit: usize) -> Result<Vec<T>> {
    reply[name]
        .as_array()
        .context("LLDB omitted a response list")?
        .iter()
        .take(limit)
        .map(|item| serde_json::from_value(item.clone()).map_err(Into::into))
        .collect()
}

async fn run(
    id: Uuid,
    workspace: &Path,
    target: &DebugTarget,
    breakpoints: Breakpoints,
    actions: async_channel::Receiver<DebugAction>,
    events: &async_channel::Sender<KarBridgeEvent>,
) -> Result<Option<i64>> {
    if target.attach_pid.is_none() {
        ensure!(
            target.program.is_file(),
            "The executable or assembly does not exist: {}",
            target.program.display()
        );
    }
    if let Some(ref core) = target.core_file {
        ensure!(
            core.is_file(),
            "The core dump file does not exist: {}",
            core.display()
        );
    }
    let mut connection = Connection::open(workspace, target.adapter).await?;
    let result = session(
        &mut connection,
        id,
        workspace,
        target,
        breakpoints,
        actions,
        events,
    )
    .await;
    if result.is_err() {
        for message in connection.queued.drain(..) {
            if message["event"] == "output"
                && let Some(output) = message["body"]["output"].as_str()
            {
                emit(events, id, DebugUpdate::Output(output.to_owned())).await;
            }
        }
        let _ = time::timeout(
            Duration::from_secs(2),
            connection.request("disconnect", json!({"terminateDebuggee":true})),
        )
        .await;
    }
    connection.close().await;
    result
}

async fn session(
    connection: &mut Connection,
    id: Uuid,
    workspace: &Path,
    target: &DebugTarget,
    breakpoints: Breakpoints,
    actions: async_channel::Receiver<DebugAction>,
    events: &async_channel::Sender<KarBridgeEvent>,
) -> Result<Option<i64>> {
    for (path, states) in connection.launch(target, workspace, breakpoints).await? {
        emit(events, id, DebugUpdate::Breakpoints(path, states)).await;
    }
    emit(
        events,
        id,
        DebugUpdate::Capabilities(connection.capabilities.clone()),
    )
    .await;
    emit(events, id, DebugUpdate::Running).await;
    let mut paused = None;
    let mut exit = None;
    loop {
        if let Some(event) = connection.queued.pop_front() {
            match event["event"].as_str() {
                Some("process") => {
                    if let Some(pid) = event["body"]["systemProcessId"].as_u64() {
                        emit(events, id, DebugUpdate::ProcessId(pid as u32)).await;
                    }
                }
                Some("output") => {
                    if let Some(output) = event["body"]["output"].as_str() {
                        emit(events, id, DebugUpdate::Output(output.to_owned())).await;
                    }
                }
                Some("stopped") => {
                    let threads = list(
                        connection.request("threads", json!({})).await?,
                        "threads",
                        100,
                    )?;
                    let mut state = DebugPause {
                        reason: event["body"]["reason"]
                            .as_str()
                            .unwrap_or("paused")
                            .to_owned(),
                        threads,
                        ..DebugPause::default()
                    };
                    if let Some(thread) = event["body"]["threadId"]
                        .as_i64()
                        .or_else(|| state.threads.first().map(|t| t.id))
                        && let Err(error) = connection.thread(&mut state, thread).await
                    {
                        emit(events, id, DebugUpdate::Warning(error.to_string())).await;
                    }
                    emit(events, id, DebugUpdate::Paused(state.clone())).await;
                    paused = Some(state);
                }
                Some("breakpoint") if event["body"]["reason"] == "changed" => {
                    let breakpoint = &event["body"]["breakpoint"];
                    if let Some((file, line)) = breakpoint["id"]
                        .as_i64()
                        .and_then(|id| connection.breakpoint_ids.get(&id))
                        && let Some(verified) = breakpoint["verified"].as_bool()
                    {
                        emit(
                            events,
                            id,
                            DebugUpdate::BreakpointChanged(file.clone(), *line, verified),
                        )
                        .await;
                    }
                }
                Some("exited") => exit = event["body"]["exitCode"].as_i64(),
                Some("terminated") => return Ok(exit),
                _ => {}
            }
            continue;
        }
        tokio::select! {
            action = actions.recv() => {
                match action {
                    Err(_) | Ok(DebugAction::Stop) => {
                        connection.request("disconnect", json!({"terminateDebuggee":true})).await?;
                        return Ok(exit);
                    }
                    Ok(action) => match control(connection, action, &mut paused).await {
                        Ok(Some(update)) => emit(events, id, update).await,
                        Ok(None) => {},
                        Err(error) => emit(events, id, DebugUpdate::Warning(format!("{error:#}"))).await,
                    }
                }
            }
            message = connection.incoming.recv() => {
                match message {
                    Some(message) => connection.receive(message?).await?,
                    None if exit.is_some() => return Ok(exit),
                    None => bail!("LLDB exited unexpectedly"),
                }
            }
        }
    }
}

async fn control(
    connection: &mut Connection,
    action: DebugAction,
    paused: &mut Option<DebugPause>,
) -> Result<Option<DebugUpdate>> {
    let update = match action {
        DebugAction::Continue | DebugAction::Next | DebugAction::StepIn | DebugAction::StepOut => {
            let Some(thread) = paused.as_ref().and_then(|state| state.thread) else {
                return Ok(None);
            };
            let name = match action {
                DebugAction::Continue => "continue",
                DebugAction::Next => "next",
                DebugAction::StepIn => "stepIn",
                _ => "stepOut",
            };
            connection
                .request(name, json!({"threadId": thread}))
                .await?;
            *paused = None;
            DebugUpdate::Running
        }
        DebugAction::Pause => {
            let response = connection.request("threads", json!({})).await?;
            let thread = response["threads"][0]["id"]
                .as_i64()
                .context("No running thread is available")?;
            connection
                .request("pause", json!({"threadId":thread}))
                .await?;
            return Ok(None);
        }
        DebugAction::Thread(thread) => {
            let Some(state) = paused.as_mut() else {
                return Ok(None);
            };
            connection.thread(state, thread).await?;
            DebugUpdate::Paused(state.clone())
        }
        DebugAction::Frame(frame) => {
            let Some(state) = paused.as_mut() else {
                return Ok(None);
            };
            connection.frame(state, frame).await?;
            DebugUpdate::Paused(state.clone())
        }
        DebugAction::Expand {
            reference,
            start,
            count,
        } if paused.is_some() => DebugUpdate::Children {
            reference,
            start,
            variables: connection.variables(reference, start, count).await?,
        },
        DebugAction::Evaluate {
            request,
            frame,
            expression,
            context,
        } => {
            let result = if paused
                .as_ref()
                .is_some_and(|state| state.frame == Some(frame))
            {
                connection
                    .evaluate(expression, frame, context)
                    .await
                    .map_err(|error| error.to_string())
            } else {
                Err("The selected frame is no longer paused".into())
            };
            DebugUpdate::Evaluated { request, result }
        }
        DebugAction::EvaluateInline {
            frame,
            expression,
            context,
            reply,
        } => {
            let value = if paused
                .as_ref()
                .is_some_and(|state| state.frame == Some(frame))
            {
                connection
                    .evaluate(expression, frame, context)
                    .await
                    .ok()
                    .map(|v| InlineEvalResult {
                        result: v.value,
                        type_name: v.type_name,
                        memory_reference: v.memory_reference,
                    })
            } else {
                None
            };
            let _ = reply.send(value);
            return Ok(None);
        }
        DebugAction::SetVariable {
            request,
            container_ref,
            name,
            value,
        } if paused.is_some() => {
            match connection
                .request(
                    "setVariable",
                    json!({
                        "variablesReference": container_ref,
                        "name": name,
                        "value": value,
                    }),
                )
                .await
            {
                Ok(reply) => {
                    let var = DebugVariable {
                        name,
                        value: reply["value"].as_str().unwrap_or(&value).to_owned(),
                        variables_reference: reply["variablesReference"].as_i64().unwrap_or(0),
                        type_name: reply["type"].as_str().map(str::to_owned),
                        evaluate_name: None,
                        memory_reference: None,
                        named_variables: reply["namedVariables"].as_u64(),
                        indexed_variables: reply["indexedVariables"].as_u64(),
                    };
                    if let Some(state) = paused.as_mut()
                        && let Some(fid) = state.frame
                    {
                        let _ = connection.frame(state, fid).await;
                    }
                    DebugUpdate::VariableUpdated {
                        request,
                        result: Ok(var),
                        paused: paused.clone(),
                    }
                }
                Err(error) => DebugUpdate::VariableUpdated {
                    request,
                    result: Err(format!("{error:#}")),
                    paused: None,
                },
            }
        }
        DebugAction::PatchState { frame, expression } if paused.is_some() => {
            let expr_trimmed = expression.trim();
            if !expr_trimmed.is_empty() {
                let _ = connection
                    .evaluate(expr_trimmed.to_string(), frame, "repl")
                    .await?;
                if let Some(state) = paused.as_mut() {
                    let _ = connection.frame(state, frame).await;
                    return Ok(Some(DebugUpdate::Paused(state.clone())));
                }
            }
            return Ok(None);
        }
        DebugAction::Breakpoints { path, specs } => {
            let states = connection.breakpoints(&path, specs).await?;
            DebugUpdate::Breakpoints(path, states)
        }
        DebugAction::SetExceptionBreakpoints(filters) => {
            connection
                .request("setExceptionBreakpoints", json!({"filters": filters}))
                .await?;
            return Ok(None);
        }
        DebugAction::Disassemble {
            memory_reference,
            instruction_offset,
            instruction_count,
        } if paused.is_some() => {
            let frame_id = paused.as_ref().and_then(|p| p.frame);
            let lines = connection
                .disassemble(memory_reference, instruction_offset, instruction_count, frame_id)
                .await?;
            DebugUpdate::Disassembly(lines)
        }
        DebugAction::ReadMemory {
            memory_reference,
            offset,
            count,
        } if paused.is_some() => {
            let slice = connection
                .read_memory(memory_reference, offset, count)
                .await?;
            DebugUpdate::Memory(slice)
        }
        DebugAction::GotoLine { path, line } if paused.is_some() => {
            let thread_id = paused
                .as_ref()
                .and_then(|p| p.thread)
                .unwrap_or(1);
            let frame_id = paused.as_ref().and_then(|p| p.frame);
            if connection.capabilities.supports_goto_targets {
                let targets = connection
                    .request(
                        "gotoTargets",
                        json!({
                            "source": {"path": path},
                            "line": line,
                        }),
                    )
                    .await?;
                if let Some(target_id) = targets["targets"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|t| t["id"].as_i64())
                {
                    connection
                        .request(
                            "goto",
                            json!({"threadId": thread_id, "targetId": target_id}),
                        )
                        .await?;
                } else {
                    bail!("No executable statement target found at line {line}");
                }
            } else if let Some(fid) = frame_id {
                // LLDB fallback: `thread jump --file <path> --line <line>`
                let cmd = format!("thread jump --file \"{}\" --line {line}", path.display());
                let _ = connection.evaluate(cmd, fid, "repl").await?;
                let mut refreshed = paused.clone().unwrap_or_default();
                connection.thread(&mut refreshed, thread_id).await?;
                *paused = Some(refreshed.clone());
                return Ok(Some(DebugUpdate::Paused(refreshed)));
            } else {
                bail!("Set Next Statement is not supported by this adapter");
            }
            return Ok(None);
        }
        DebugAction::FetchAllThreadStacks if paused.is_some() => {
            let threads = paused
                .as_ref()
                .map(|p| p.threads.clone())
                .unwrap_or_default();
            let mut snapshots = Vec::with_capacity(threads.len().min(32));
            for th in threads.into_iter().take(32) {
                let frames = match connection
                    .request(
                        "stackTrace",
                        json!({"threadId": th.id, "startFrame": 0, "levels": 20}),
                    )
                    .await
                {
                    Ok(reply) => list(reply, "stackFrames", 20).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                snapshots.push(ThreadStackSnapshot { thread: th, frames });
            }
            DebugUpdate::AllThreadStacks(snapshots)
        }
        _ => return Ok(None),
    };
    Ok(Some(update))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn next_debug_update(
        receiver: &async_channel::Receiver<KarBridgeEvent>,
    ) -> Result<DebugUpdate> {
        loop {
            if let KarBridgeEvent::Debugger { update, .. } = receiver.recv().await? {
                if let DebugUpdate::Finished(Err(error)) = &update {
                    bail!("{error}");
                }
                return Ok(update);
            }
        }
    }

    async fn evaluate_during_test(
        debug: &DebugControl,
        receiver: &async_channel::Receiver<KarBridgeEvent>,
        frame: i64,
        expression: &str,
    ) -> Result<DebugVariable> {
        let request = Uuid::new_v4();
        ensure!(debug.send(DebugAction::Evaluate {
            request,
            frame,
            expression: expression.to_owned(),
            context: "watch",
        }));
        loop {
            match next_debug_update(receiver).await? {
                DebugUpdate::Evaluated {
                    request: id,
                    result,
                } if id == request => {
                    return result.map_err(anyhow::Error::msg);
                }
                DebugUpdate::Finished(result) => {
                    bail!("Program exited during evaluation: {result:?}")
                }
                _ => {}
            }
        }
    }

    #[tokio::test]
    #[ignore = "requires local Cargo and an LLDB installation with launch permission"]
    async fn live_cargo_debug_hits_breakpoint_steps_and_reads_locals() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path().canonicalize()?;
        std::fs::create_dir(root.join("src"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"debug_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let source = root.join("src/main.rs");
        std::fs::write(
            &source,
            concat!(
                "fn main() {\n",
                "    assert_eq!(std::env::args().skip(1).collect::<Vec<_>>(), [\"file name.txt\", \"\"]);\n",
                "    assert_eq!(std::env::var(\"KWORK_LAUNCH_TEST\").unwrap(), \"debug=local\");\n",
                "    assert_eq!(std::fs::read_to_string(\"marker.txt\").unwrap(), \"ok\");\n",
                "    let probe_value = std::hint::black_box(7i32);\n",
                "    let probe_result = probe_value.wrapping_add(1);\n",
                "    std::hint::black_box(probe_result);\n",
                "    println!(\"{probe_result}\");\n",
                "}\n",
            ),
        )?;
        let targets = crate::cargo_project::targets(&root).await?;
        ensure!(targets.len() == 1 && targets[0].source == source);
        let output = Command::new("cargo")
            .args(["build", "--offline", "--target-dir", "artifact"])
            .args(targets[0].arguments())
            .env("PATH", augmented_path_os())
            .current_dir(&root)
            .output()
            .await?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let program = root
            .join("artifact/debug")
            .join(format!("debug_probe{}", std::env::consts::EXE_SUFFIX));
        assert_debug_sequence(root, program, source, DebugAdapter::Lldb, 6).await
    }

    #[tokio::test]
    #[ignore = "requires the Kense Labs K toolchain and LLDB launch permission"]
    async fn live_klang_debug_uses_source_lines_and_k_locals() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path().canonicalize()?;
        let source = root.join("main.k");
        std::fs::write(
            &source,
            concat!(
                "import std;\n",
                "import os;\n",
                "fn main() {\n",
                "    var token: u8[>..] = [];\n",
                "    assert(env(\"KWORK_LAUNCH_TEST\", token) && token.len == 11);\n",
                "    let input = args();\n",
                "    assert(input.len == 3 && input[1].len == 13 && input[2].len == 0);\n",
                "    var marker: u8[>..] = [];\n",
                "    assert(read_file(\"marker.txt\", marker) && marker.len == 2);\n",
                "    let probe_value = 7;\n",
                "    let result = probe_value + 1;\n",
                "    print(result);\n",
                "}\n",
            ),
        )?;
        assert_debug_sequence(root, source.clone(), source, DebugAdapter::Klang, 11).await
    }

    #[tokio::test]
    #[ignore = "requires .NET 10 and NetCoreDbg"]
    async fn live_dotnet_assembly_debugger_reads_managed_locals() -> Result<()> {
        use crate::dotnet_project::{self, Configuration};

        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let project = root.join("Managed Probe.csproj");
        let source = root.join("Program.cs");
        std::fs::write(
            &project,
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework><OutputType>Exe</OutputType></PropertyGroup></Project>"#,
        )?;
        std::fs::write(
            &source,
            concat!(
                "using System;\n",
                "class Probe {\n",
                "    public static void Main(string[] args) {\n",
                "        if (args.Length != 2 || args[0] != \"file name.txt\" || args[1] != \"\") throw new Exception(\"arguments\");\n",
                "        if (Environment.GetEnvironmentVariable(\"KWORK_LAUNCH_TEST\") != \"debug=local\") throw new Exception(\"environment\");\n",
                "        if (System.IO.File.ReadAllText(\"marker.txt\") != \"ok\") throw new Exception(\"working directory\");\n",
                "        int probe_value = 7;\n",
                "        int result = probe_value + 1;\n",
                "        Console.WriteLine(result);\n",
                "    }\n",
                "}\n",
            ),
        )?;
        let model =
            dotnet_project::discover(&root, None, Some(&source), Configuration::Debug).await?;
        ensure!(model.warnings.is_empty(), "{:?}", model.warnings);
        let target = model
            .targets
            .first()
            .context("Missing evaluated C# startup project")?;
        let args = dotnet_project::build_arguments(
            &target.project,
            target.configuration,
            Some(&target.framework),
        );
        dotnet_project::dotnet_output(&root, &args).await?;
        assert_debug_sequence(
            root,
            target.assembly.clone(),
            source,
            DebugAdapter::NetCoreDbg,
            8,
        )
        .await
    }

    async fn assert_debug_sequence(
        root: PathBuf,
        program: PathBuf,
        source: PathBuf,
        adapter: DebugAdapter,
        line: u32,
    ) -> Result<()> {
        let cwd = root.join("launch data");
        std::fs::create_dir(&cwd)?;
        std::fs::write(cwd.join("marker.txt"), "ok")?;
        let options = crate::launch_profiles::LaunchOptions::from_fields(
            r#""file name.txt" """#,
            "launch data",
            "KWORK_LAUNCH_TEST=debug=local",
        )?
        .resolve(&root, &root)?;
        let (events, receiver) = async_channel::unbounded();
        let debug = start(
            Uuid::new_v4(),
            root,
            DebugTarget::new(program, adapter).with_launch(options),
            BTreeMap::from([(source.clone(), vec![BreakpointSpec::simple(line)])]),
            events,
        );
        time::timeout(Duration::from_secs(45), async {
            let mut verified = false;
            loop {
                match next_debug_update(&receiver).await? {
                    DebugUpdate::Breakpoints(path, states) => {
                        verified |= path == source && states == vec![(line, true)];
                    }
                    DebugUpdate::BreakpointChanged(path, resolved_line, resolved) => {
                        verified |= path == source && resolved_line == line && resolved;
                    }
                    DebugUpdate::Paused(paused) => {
                        ensure!(verified);
                        ensure!(
                            paused.frames.first().is_some_and(|frame| frame.path()
                                == Some(&source)
                                && frame.line == line),
                            "Expected breakpoint at line {line}, stopped by {} at {:?}",
                            paused.reason,
                            paused.frames.first()
                        );
                        ensure!(
                            paused
                                .scopes
                                .iter()
                                .flat_map(|(_, variables)| variables)
                                .any(|variable| variable.name == "probe_value"
                                    && variable.value == "7"),
                            "Expected initialized local variable, received {:?}",
                            paused.scopes
                        );
                        if adapter == DebugAdapter::Klang {
                            let frame = paused.frame.context("No selected K frame")?;
                            let result =
                                evaluate_during_test(&debug, &receiver, frame, "probe_value")
                                    .await?;
                            ensure!(
                                result.name == "probe_value" && result.value == "7",
                                "{result:?}"
                            );
                            let result =
                                evaluate_during_test(&debug, &receiver, frame, "token.len").await?;
                            ensure!(result.value == "11", "{result:?}");
                        }
                        break;
                    }
                    DebugUpdate::Finished(exit) => {
                        bail!("Program exited before the breakpoint: {exit:?}")
                    }
                    _ => {}
                }
            }
            ensure!(debug.send(DebugAction::Next));
            loop {
                match next_debug_update(&receiver).await? {
                    DebugUpdate::Paused(paused) => {
                        ensure!(
                            paused.frames.first().is_some_and(|frame| frame.path()
                                == Some(&source)
                                && frame.line == line + 1),
                            "Unexpected frame after stepping: {:?}",
                            paused.frames.first()
                        );
                        break;
                    }
                    DebugUpdate::Finished(exit) => {
                        bail!("Program exited before stepping: {exit:?}")
                    }
                    _ => {}
                }
            }
            ensure!(debug.send(DebugAction::Continue));
            loop {
                if let DebugUpdate::Finished(result) = next_debug_update(&receiver).await? {
                    let expected = if cfg!(all(target_os = "macos", target_arch = "aarch64"))
                        && adapter == DebugAdapter::NetCoreDbg
                    {
                        None
                    } else {
                        Some(0)
                    };
                    ensure!(result == Ok(expected));
                    return Ok::<(), anyhow::Error>(());
                }
            }
        })
        .await??;
        Ok(())
    }

    #[test]
    fn parallel_stacks_grouping_and_local_process_listing() {
        let make_frame = |id: i64, name: &str, line: u32| DebugFrame {
            id,
            name: name.into(),
            source: Some(DebugSource {
                path: Some(PathBuf::from("src/worker.rs")),
            }),
            line,
            column: 1,
            instruction_pointer_reference: None,
        };
        let mut snaps = Vec::new();
        for i in 1..=40 {
            snaps.push(ThreadStackSnapshot {
                thread: DebugThread {
                    id: i,
                    name: format!("tokio-worker-{i}"),
                },
                frames: vec![
                    make_frame(i * 10, "parking_lot::park", 88),
                    make_frame(i * 10 + 1, "worker_loop", 42),
                ],
            });
        }
        for i in 41..=55 {
            snaps.push(ThreadStackSnapshot {
                thread: DebugThread {
                    id: i,
                    name: format!("io-pool-{i}"),
                },
                frames: vec![
                    make_frame(i * 10, "epoll_wait", 12),
                    make_frame(i * 10 + 1, "reactor_poll", 104),
                ],
            });
        }
        for i in 56..=60 {
            snaps.push(ThreadStackSnapshot {
                thread: DebugThread {
                    id: i,
                    name: format!("main-render-{i}"),
                },
                frames: vec![make_frame(i * 10, "draw_frame", 310)],
            });
        }
        let cols = group_parallel_stacks(&snaps);
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0].thread_ids.len(), 40);
        assert_eq!(cols[0].top_frame_label, "parking_lot::park:88");
        assert_eq!(cols[1].thread_ids.len(), 15);
        assert_eq!(cols[2].thread_ids.len(), 5);

        #[cfg(unix)]
        {
            let procs = list_local_processes();
            assert!(!procs.is_empty(), "list_local_processes must return active OS processes");
        }
    }
}
