//! LLDB's stdio Debug Adapter Protocol connection for local launch sessions.

use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::BufReader,
    process::{Child, ChildStdin, Command},
    sync::mpsc,
    task::JoinHandle,
    time,
};
use uuid::Uuid;

use crate::{
    ide_protocol::{read_message, write_message},
    kar_bridge::{KarBridgeEvent, augmented_path_os},
    launch_profiles::ResolvedLaunch,
};

type Breakpoints = BTreeMap<PathBuf, Vec<u32>>;

#[derive(Clone, Debug)]
pub struct DebugControl(async_channel::Sender<DebugAction>);

impl DebugControl {
    pub(crate) fn send(&self, action: DebugAction) -> bool {
        self.0.try_send(action).is_ok()
    }
}

#[derive(Clone, Debug)]
pub enum DebugAction {
    Continue,
    Pause,
    Next,
    StepIn,
    StepOut,
    Thread(i64),
    Frame(i64),
    Expand(i64),
    Evaluate {
        request: Uuid,
        frame: i64,
        expression: String,
    },
    Breakpoints {
        path: PathBuf,
        lines: Vec<u32>,
    },
    Stop,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DebugThread {
    pub(crate) id: i64,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DebugFrame {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) line: u32,
    pub(crate) column: u32,
    source: Option<DebugSource>,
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
}

#[derive(Clone, Debug, Default)]
pub struct DebugPause {
    pub(crate) reason: String,
    pub(crate) threads: Vec<DebugThread>,
    pub(crate) thread: Option<i64>,
    pub(crate) frames: Vec<DebugFrame>,
    pub(crate) frame: Option<i64>,
    pub(crate) scopes: Vec<(String, Vec<DebugVariable>)>,
}

#[derive(Clone, Debug)]
pub enum DebugUpdate {
    Running,
    Paused(DebugPause),
    Children(i64, Vec<DebugVariable>),
    Evaluated {
        request: Uuid,
        result: Result<DebugVariable, String>,
    },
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
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

impl DebugTarget {
    pub(crate) fn new(program: PathBuf, adapter: DebugAdapter) -> Self {
        Self {
            program,
            adapter,
            cwd: None,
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
        self.request(
            "initialize",
            json!({
                "adapterID": adapter_id,
                "clientID":"kwrok", "pathFormat":"path",
                "linesStartAt1":true, "columnsStartAt1":true, "supportsRunInTerminalRequest":false,
            }),
        )
        .await?;
        // LLDB can wait for configurationDone before replying to launch.
        let launch = self
            .send(
                "launch",
                json!({
                    "program": target.program, "cwd": cwd, "stopOnEntry": false,
                    "args": args, "env": target.env,
                    "disableASLR": false, "console": "internalConsole",
                }),
            )
            .await?;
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
        for (path, lines) in breakpoints {
            let states = self.breakpoints(&path, lines).await?;
            verified.push((path, states));
        }
        self.request("configurationDone", json!({})).await?;
        if !replied {
            self.wait_reply(launch).await?;
        }
        Ok(verified)
    }

    async fn breakpoints(&mut self, path: &Path, lines: Vec<u32>) -> Result<Vec<(u32, bool)>> {
        let requested: Vec<_> = lines.iter().map(|line| json!({"line": line})).collect();
        let reply = self
            .request(
                "setBreakpoints",
                json!({
                    "source":{"name":path.file_name().and_then(|name| name.to_str()), "path":path}, "breakpoints":requested,
                }),
            )
            .await?;
        let states = reply["breakpoints"]
            .as_array()
            .context("LLDB omitted breakpoint statuses")?;
        self.breakpoint_ids.retain(|_, (file, _)| file != path);
        Ok(lines
            .into_iter()
            .zip(states)
            .map(|(line, state)| {
                if let Some(id) = state["id"].as_i64() {
                    self.breakpoint_ids.insert(id, (path.to_owned(), line));
                }
                (line, state["verified"] == true)
            })
            .collect())
    }

    async fn variables(&mut self, reference: i64) -> Result<Vec<DebugVariable>> {
        let reply = self
            .request(
                "variables",
                json!({"variablesReference":reference, "start":0, "count":100}),
            )
            .await?;
        list(reply, "variables", 100)
    }

    async fn frame(&mut self, paused: &mut DebugPause, id: i64) -> Result<()> {
        let reply = self.request("scopes", json!({"frameId":id})).await?;
        let mut scopes = Vec::new();
        if let Some(list) = reply["scopes"].as_array() {
            for scope in list
                .iter()
                .filter(|scope| scope["expensive"] != true)
                .take(4)
            {
                if let (Some(name), Some(reference)) =
                    (scope["name"].as_str(), scope["variablesReference"].as_i64())
                {
                    scopes.push((name.to_owned(), self.variables(reference).await?));
                }
            }
        }
        paused.frame = Some(id);
        paused.scopes = scopes;
        Ok(())
    }

    async fn evaluate(&mut self, expression: String, frame: i64) -> Result<DebugVariable> {
        let reply = self
            .request(
                "evaluate",
                json!({"expression":expression, "frameId":frame, "context":"watch"}),
            )
            .await?;
        let value = reply["result"]
            .as_str()
            .context("The debugger returned no value")?;
        Ok(DebugVariable {
            name: expression,
            value: value.to_owned(),
            variables_reference: reply["variablesReference"].as_i64().unwrap_or(0),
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
    ensure!(
        target.program.is_file(),
        "The executable or assembly does not exist: {}",
        target.program.display()
    );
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
    emit(events, id, DebugUpdate::Running).await;
    let mut paused = None;
    let mut exit = None;
    loop {
        if let Some(event) = connection.queued.pop_front() {
            match event["event"].as_str() {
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
        DebugAction::Expand(reference) if paused.is_some() => {
            DebugUpdate::Children(reference, connection.variables(reference).await?)
        }
        DebugAction::Evaluate {
            request,
            frame,
            expression,
        } => {
            let result = if paused
                .as_ref()
                .is_some_and(|state| state.frame == Some(frame))
            {
                connection
                    .evaluate(expression, frame)
                    .await
                    .map_err(|error| error.to_string())
            } else {
                Err("The selected frame is no longer paused".into())
            };
            DebugUpdate::Evaluated { request, result }
        }
        DebugAction::Breakpoints { path, lines } => {
            let states = connection.breakpoints(&path, lines).await?;
            DebugUpdate::Breakpoints(path, states)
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
            BTreeMap::from([(source.clone(), vec![line])]),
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
}
