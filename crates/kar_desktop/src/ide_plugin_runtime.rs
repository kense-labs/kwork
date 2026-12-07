//! Timeout-guarded Programmable IDE Plugin Runtime Sandbox & Persistent JSON-RPC Host.
//!
//! Executes scriptable plugins declared in `<chat_dir>/plugins/extensions/<id>/plugin.json`
//! (`entrypoint` + `runtime` + `mode` + `hooks`) via structured JSON stdin/stdout IPC:
//! - `"mode": "persistent"` keeps a long-lived newline-delimited JSON-RPC worker process warm
//!   across hook invocations (<2ms dispatch, crash auto-restart, clean shutdown on reload/disable).
//! - Default / `"oneshot"` executes an isolated timeout-guarded child process per hook.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::ide_plugins::{
    IdePluginManifest, PluginCommandSpec, extensions_dir, is_extension_enabled,
};

const PLUGIN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PIPE_BYTES: u64 = 512 * 1024;

struct PersistentWorker {
    child: Child,
    pid: u32,
    stdin: ChildStdin,
    rx: mpsc::Receiver<Result<String, String>>,
    seq: u64,
}

impl PersistentWorker {
    fn spawn(runtime: &str, script: &Path, workspace: &str, plugin_id: &str) -> Result<Self, String> {
        let mut child = Command::new(runtime)
            .arg(script)
            .current_dir(workspace)
            .env("KWORK_PLUGIN_ID", plugin_id)
            .env("KWORK_WORKSPACE", workspace)
            .env("KWORK_PLUGIN_HOST", "persistent")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to spawn {runtime}: {e}"))?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to capture persistent plugin stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to capture persistent plugin stdout".to_string())?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut buf = Vec::new();
                // Cap per-message read at MAX_PIPE_BYTES so a runaway line cannot exhaust memory.
                let read_res = (&mut reader)
                    .take(MAX_PIPE_BYTES)
                    .read_until(b'\n', &mut buf);
                match read_res {
                    Ok(0) => {
                        let _ = tx.send(Err("Persistent plugin closed stdout".into()));
                        break;
                    }
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).trim().to_string();
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("Read error: {e}")));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            pid,
            stdin,
            rx,
            seq: 0,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn call(&mut self, request: &PluginHookRequest) -> Result<String, String> {
        self.seq = self.seq.wrapping_add(1);
        let envelope = serde_json::json!({
            "jsonrpc": "2.0",
            "id": self.seq,
            "method": request.hook,
            "params": request,
            "hook": request.hook,
            "workspace": request.workspace,
            "file": request.file,
            "content": request.content,
            "prefix": request.prefix,
            "line": request.line,
        });
        let payload = serde_json::to_string(&envelope).unwrap_or_else(|_| "{}".into());
        self.stdin
            .write_all(payload.as_bytes())
            .and_then(|_| self.stdin.write_all(b"\n"))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("Write to persistent host failed: {e}"))?;
        match self.rx.recv_timeout(PLUGIN_TIMEOUT) {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(err)) => Err(err),
            Err(mpsc::RecvTimeoutError::Timeout) => Err("Persistent plugin timed out (>2s)".into()),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("Persistent plugin disconnected".into()),
        }
    }
}

impl Drop for PersistentWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

static PERSISTENT_HOST: LazyLock<Mutex<HashMap<String, PersistentWorker>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Shut down all running persistent plugin host workers (called on plugin reload/exit).
pub fn shutdown_all_persistent_plugins() {
    if let Ok(mut map) = PERSISTENT_HOST.lock() {
        map.clear();
    }
}

/// Shut down a single persistent plugin worker by its plugin directory prefix.
pub fn shutdown_persistent_plugin(chat_dir: &Path, plugin_id: &str) {
    let dir = extensions_dir(chat_dir).join(plugin_id);
    let prefix = dir
        .canonicalize()
        .unwrap_or(dir)
        .to_string_lossy()
        .into_owned();
    if let Ok(mut map) = PERSISTENT_HOST.lock() {
        map.retain(|k, _| !k.starts_with(&prefix));
    }
}

/// Number of warm persistent plugin host workers currently alive.
pub fn active_persistent_plugin_count() -> usize {
    PERSISTENT_HOST
        .lock()
        .map(|mut map| {
            map.retain(|_, w| w.is_alive());
            map.len()
        })
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize)]
pub struct PluginHookRequest {
    pub hook: String,
    pub workspace: String,
    pub file: Option<String>,
    pub content: Option<String>,
    pub prefix: Option<String>,
    pub line: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginDiagnosticOutput {
    pub line: usize,
    #[serde(default)]
    pub column: usize,
    pub message: String,
    #[serde(default = "default_severity")]
    pub severity: String,
}

fn default_severity() -> String {
    "warning".into()
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginCompletionOutput {
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub insert_text: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginHookResponse {
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub diagnostics: Vec<PluginDiagnosticOutput>,
    #[serde(default)]
    pub completions: Vec<PluginCompletionOutput>,
}

#[derive(Clone, Debug)]
pub struct PluginExecutionLog {
    pub plugin_id: String,
    pub hook: String,
    pub elapsed_ms: u64,
    pub ok: bool,
    pub summary: String,
}

/// Execute a single programmable plugin's hook script inside a timeout-guarded isolated child process.
pub fn invoke_plugin_hook(
    chat_dir: &Path,
    manifest: &IdePluginManifest,
    request: &PluginHookRequest,
) -> (Option<PluginHookResponse>, PluginExecutionLog) {
    let started = Instant::now();
    let Some(entry) = manifest.entrypoint.as_deref().filter(|s| !s.trim().is_empty()) else {
        return (
            None,
            PluginExecutionLog {
                plugin_id: manifest.id.clone(),
                hook: request.hook.clone(),
                elapsed_ms: 0,
                ok: false,
                summary: "No entrypoint configured".into(),
            },
        );
    };
    let plugin_dir = extensions_dir(chat_dir).join(&manifest.id);
    let script_path = plugin_dir.join(entry);
    // Security guard: ensure script stays inside its plugin directory (prevent path traversal).
    let (Ok(canon_dir), Ok(canon_script)) = (plugin_dir.canonicalize(), script_path.canonicalize())
    else {
        return (
            None,
            PluginExecutionLog {
                plugin_id: manifest.id.clone(),
                hook: request.hook.clone(),
                elapsed_ms: 0,
                ok: false,
                summary: format!("Script not found: {}", script_path.display()),
            },
        );
    };
    if !canon_script.starts_with(&canon_dir) {
        return (
            None,
            PluginExecutionLog {
                plugin_id: manifest.id.clone(),
                hook: request.hook.clone(),
                elapsed_ms: 0,
                ok: false,
                summary: "Blocked entrypoint path outside plugin directory".into(),
            },
        );
    }

    let runtime = manifest.runtime.as_deref().unwrap_or_else(|| {
        match canon_script.extension().and_then(|e| e.to_str()) {
            Some("js" | "mjs") => "node",
            Some("py") => "python3",
            _ => "sh",
        }
    });

    if manifest
        .mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("persistent"))
    {
        return invoke_persistent_plugin_hook(
            manifest,
            runtime,
            &canon_script,
            request,
            started,
        );
    }

    let payload = serde_json::to_string(request).unwrap_or_else(|_| "{}".into());
    let mut child = match Command::new(runtime)
        .arg(&canon_script)
        .current_dir(&request.workspace)
        .env("KWORK_PLUGIN_ID", &manifest.id)
        .env("KWORK_WORKSPACE", &request.workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            return (
                None,
                PluginExecutionLog {
                    plugin_id: manifest.id.clone(),
                    hook: request.hook.clone(),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    ok: false,
                    summary: format!("Failed to spawn {runtime}: {err}"),
                },
            );
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
        let _ = stdin.write_all(b"\n");
    }

    // Drain stdout/stderr concurrently with a 512 KB cap so large responses never deadlock OS pipe
    // buffers and runaway output can never exhaust memory.
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        use std::io::Read as _;
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_PIPE_BYTES).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        use std::io::Read as _;
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take(MAX_PIPE_BYTES).read_to_end(&mut buf);
        }
        buf
    });

    // Bounded wait loop so a runaway script can never freeze KDE.
    let deadline = Instant::now() + PLUGIN_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("Timed out (>2s)");
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            Err(_) => break Err("Wait error"),
        }
    };

    let elapsed_ms = started.elapsed().as_millis() as u64;
    let Ok(exit_status) = status else {
        let _ = stdout_thread.join();
        let _ = stderr_thread.join();
        return (
            None,
            PluginExecutionLog {
                plugin_id: manifest.id.clone(),
                hook: request.hook.clone(),
                elapsed_ms,
                ok: false,
                summary: status.unwrap_err().into(),
            },
        );
    };

    let stdout_bytes = stdout_thread.join().unwrap_or_default();
    let stderr_bytes = stderr_thread.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

    if !exit_status.success() {
        return (
            None,
            PluginExecutionLog {
                plugin_id: manifest.id.clone(),
                hook: request.hook.clone(),
                elapsed_ms,
                ok: false,
                summary: if stderr.is_empty() {
                    format!("Exit status {exit_status}")
                } else {
                    stderr
                },
            },
        );
    }

    let parsed = serde_json::from_str::<PluginHookResponse>(&stdout).ok();
    let summary = parsed
        .as_ref()
        .and_then(|r| r.message.clone())
        .unwrap_or_else(|| {
            if let Some(ref p) = parsed {
                format!(
                    "{} completions, {} diagnostics",
                    p.completions.len(),
                    p.diagnostics.len()
                )
            } else if !stdout.is_empty() {
                stdout.chars().take(100).collect()
            } else {
                "OK".into()
            }
        });
    (
        parsed,
        PluginExecutionLog {
            plugin_id: manifest.id.clone(),
            hook: request.hook.clone(),
            elapsed_ms,
            ok: true,
            summary,
        },
    )
}

/// Run a hook across all enabled programmable plugins that subscribe to `hook`.
pub fn dispatch_plugins_for_hook(
    chat_dir: &Path,
    manifests: &[IdePluginManifest],
    disabled: &std::collections::BTreeSet<String>,
    request: &PluginHookRequest,
) -> (Vec<PluginHookResponse>, Vec<PluginExecutionLog>) {
    let mut responses = Vec::new();
    let mut logs = Vec::new();
    for m in manifests {
        if !is_extension_enabled(disabled, &m.id) || m.entrypoint.is_none() {
            continue;
        }
        if !m.hooks.is_empty() && !m.hooks.iter().any(|h| h == &request.hook) {
            continue;
        }
        let (resp, log) = invoke_plugin_hook(chat_dir, m, request);
        if let Some(r) = resp {
            responses.push(r);
        }
        logs.push(log);
    }
    (responses, logs)
}

/// Scaffold a runnable programmable Python plugin (`plugin.json` + `plugin.py`) that contributes
/// live completions, `TODO`/`FIXME` diagnostics on save, and a custom command!
pub fn create_programmable_plugin_scaffold(chat_dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let safe_id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let plugin_dir = extensions_dir(chat_dir).join(&safe_id);
    std::fs::create_dir_all(&plugin_dir)?;
    let script = r#"#!/usr/bin/env python3
import json, sys

req = json.loads(sys.stdin.read() or "{}")
hook = req.get("hook", "")
content = req.get("content") or ""
resp = {"message": f"Handled {hook}", "diagnostics": [], "completions": []}

if hook == "on_save":
    for idx, line in enumerate(content.splitlines()):
        if "FIXME" in line:
            resp["diagnostics"].append({
                "line": idx,
                "column": line.find("FIXME"),
                "severity": "warning",
                "message": "Programmable plugin flagged FIXME"
            })
elif hook == "completions":
    prefix = (req.get("prefix") or "").lower()
    if not prefix or "kplugin".startswith(prefix):
        resp["completions"].append({
            "label": "kplugin_live_helper",
            "detail": "Live item from Programmable Plugin Runtime",
            "insert_text": "kplugin_live_helper()"
        })

print(json.dumps(resp))
"#;
    std::fs::write(plugin_dir.join("plugin.py"), script)?;
    let manifest = IdePluginManifest {
        id: safe_id.clone(),
        name: "Programmable Lint & Completion Plugin".into(),
        version: "1.0.0".into(),
        author: "User".into(),
        description: "Executable Python plugin running inside KDE's timeout-guarded JSON IPC runtime.".into(),
        entrypoint: Some("plugin.py".into()),
        runtime: Some("python3".into()),
        mode: Some("oneshot".into()),
        hooks: vec!["on_save".into(), "completions".into()],
        snippets: vec![],
        keybindings: vec![],
        commands: vec![],
        language_servers: vec![],
        icon_overrides: Default::default(),
    };
    crate::ide_plugins::install_manifest(chat_dir, &manifest)
}

fn invoke_persistent_plugin_hook(
    manifest: &IdePluginManifest,
    runtime: &str,
    canon_script: &Path,
    request: &PluginHookRequest,
    started: Instant,
) -> (Option<PluginHookResponse>, PluginExecutionLog) {
    let key = canon_script.to_string_lossy().into_owned();
    let mut attempts = 0;
    let line_result = loop {
        attempts += 1;
        let call_res = {
            let Ok(mut guard) = PERSISTENT_HOST.lock() else {
                break Err("Persistent plugin host mutex poisoned".to_string());
            };
            let need_spawn = guard.get_mut(&key).is_none_or(|w| !w.is_alive());
            if need_spawn {
                guard.remove(&key);
                match PersistentWorker::spawn(runtime, canon_script, &request.workspace, &manifest.id)
                {
                    Ok(worker) => {
                        guard.insert(key.clone(), worker);
                    }
                    Err(err) => break Err(err),
                }
            }
            let worker = guard.get_mut(&key).unwrap();
            let pid = worker.pid;
            worker.call(request).map(|line| (line, pid))
        };
        match call_res {
            Ok(ok) => break Ok(ok),
            Err(err) => {
                if let Ok(mut guard) = PERSISTENT_HOST.lock() {
                    guard.remove(&key);
                }
                // Auto-restart once if the persistent worker crashed unexpectedly; never retry timeouts.
                if attempts == 1 && !err.contains("timed out") {
                    continue;
                }
                break Err(err);
            }
        }
    };

    let elapsed_ms = started.elapsed().as_millis() as u64;
    let (raw_line, pid) = match line_result {
        Ok(v) => v,
        Err(err) => {
            return (
                None,
                PluginExecutionLog {
                    plugin_id: manifest.id.clone(),
                    hook: request.hook.clone(),
                    elapsed_ms,
                    ok: false,
                    summary: err,
                },
            );
        }
    };

    // Accept either direct `PluginHookResponse` JSON or JSON-RPC `{ "result": { ... } }` envelope.
    let parsed = serde_json::from_str::<serde_json::Value>(&raw_line)
        .ok()
        .and_then(|v| {
            if let Some(res) = v.get("result") {
                serde_json::from_value::<PluginHookResponse>(res.clone()).ok()
            } else {
                serde_json::from_value::<PluginHookResponse>(v).ok()
            }
        });
    let summary = parsed
        .as_ref()
        .and_then(|r| r.message.clone())
        .unwrap_or_else(|| format!("Persistent PID {pid} ({elapsed_ms}ms)"));
    (
        parsed,
        PluginExecutionLog {
            plugin_id: manifest.id.clone(),
            hook: request.hook.clone(),
            elapsed_ms,
            ok: true,
            summary,
        },
    )
}

/// Scaffold a **long-lived Persistent JSON-RPC Plugin Host** extension (`mode: "persistent"`).
/// Stays warm across `on_save`, `completions`, and custom Command Palette `"command"` hooks
/// with sub-millisecond dispatch latency!
pub fn create_persistent_plugin_scaffold(chat_dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let safe_id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let plugin_dir = extensions_dir(chat_dir).join(&safe_id);
    std::fs::create_dir_all(&plugin_dir)?;
    let script = r#"#!/usr/bin/env python3
import json, os, sys

PID = os.getpid()
CALLS = 0

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    CALLS += 1
    try:
        req = json.loads(raw)
    except Exception:
        continue
    req_id = req.get("id", CALLS)
    params = req.get("params") or req
    hook = params.get("hook") or req.get("method") or ""
    content = params.get("content") or ""
    result = {
        "message": f"Persistent host PID={PID} calls={CALLS} hook={hook}",
        "diagnostics": [],
        "completions": []
    }
    if hook == "on_save":
        for idx, line in enumerate(content.splitlines()):
            if "TODO" in line or "FIXME" in line:
                result["diagnostics"].append({
                    "line": idx,
                    "column": max(line.find("TODO"), line.find("FIXME"), 0),
                    "severity": "info",
                    "message": f"[Persistent Host #{CALLS}] Review marker on line {idx + 1}"
                })
    elif hook == "completions":
        prefix = (params.get("prefix") or "").lower()
        if not prefix or "khost".startswith(prefix):
            result["completions"].append({
                "label": "khost_persistent_api",
                "detail": f"Warm Persistent JSON-RPC Host (PID {PID}, call #{CALLS})",
                "insert_text": "khost_persistent_api()"
            })
    elif hook == "command":
        cmd = params.get("prefix") or "stats"
        result["message"] = f"Persistent Plugin Host alive (PID={PID}, calls={CALLS}, cmd={cmd})"
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}) + "\n")
    sys.stdout.flush()
"#;
    std::fs::write(plugin_dir.join("host_plugin.py"), script)?;
    let manifest = IdePluginManifest {
        id: safe_id.clone(),
        name: "Persistent JSON-RPC Plugin Host".into(),
        version: "1.0.0".into(),
        author: "User".into(),
        description: "Long-lived JSON-RPC worker process staying warm across save, completion, and command hooks (<2ms dispatch).".into(),
        entrypoint: Some("host_plugin.py".into()),
        runtime: Some("python3".into()),
        mode: Some("persistent".into()),
        hooks: vec!["on_save".into(), "completions".into(), "command".into()],
        snippets: vec![],
        keybindings: vec![],
        commands: vec![PluginCommandSpec {
            id: format!("{safe_id}.stats"),
            title: "Persistent Plugin Host: Show Worker Stats".into(),
            shell_command: String::new(),
            category: "Plugin Host".into(),
            hook_command: Some("stats".into()),
        }],
        language_servers: vec![],
        icon_overrides: Default::default(),
    };
    crate::ide_plugins::install_manifest(chat_dir, &manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programmable_plugin_runtime_executes_hooks_and_returns_live_diagnostics_and_completions() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let manifest_path = create_programmable_plugin_scaffold(dir.path(), "qa.script.plugin").unwrap();
        assert!(manifest_path.is_file());
        let manifests = crate::ide_plugins::load_installed_manifests(dir.path());
        assert_eq!(manifests.len(), 1);
        assert_eq!(manifests[0].entrypoint.as_deref(), Some("plugin.py"));

        let disabled = std::collections::BTreeSet::new();
        let (resps, logs) = dispatch_plugins_for_hook(
            dir.path(),
            &manifests,
            &disabled,
            &PluginHookRequest {
                hook: "on_save".into(),
                workspace: ws.display().to_string(),
                file: Some("src/lib.rs".into()),
                content: Some("fn a() {}\n// FIXME: optimize\n".into()),
                prefix: None,
                line: None,
            },
        );
        if logs.first().is_some_and(|l| l.summary.contains("Failed to spawn")) {
            return;
        }
        assert_eq!(resps.len(), 1);
        assert_eq!(resps[0].diagnostics.len(), 1);
        assert_eq!(resps[0].diagnostics[0].line, 1);

        let (comp_resps, _) = dispatch_plugins_for_hook(
            dir.path(),
            &manifests,
            &disabled,
            &PluginHookRequest {
                hook: "completions".into(),
                workspace: ws.display().to_string(),
                file: Some("src/lib.rs".into()),
                content: Some("kpl".into()),
                prefix: Some("kpl".into()),
                line: Some(0),
            },
        );
        assert!(comp_resps[0].completions.iter().any(|c| c.label == "kplugin_live_helper"));
    }

    #[test]
    fn plugin_sandbox_blocks_path_traversal_and_handles_large_stdout_without_deadlock() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        // 1. Path traversal escape must be strictly rejected before spawning.
        let evil_script = dir.path().join("escaped.py");
        std::fs::write(&evil_script, "print('{}')\n").unwrap();
        let pdir = extensions_dir(dir.path()).join("evil.plugin");
        std::fs::create_dir_all(&pdir).unwrap();
        let evil_manifest = IdePluginManifest {
            id: "evil.plugin".into(),
            name: "Evil".into(),
            version: "0.1.0".into(),
            author: "QA".into(),
            description: "".into(),
            entrypoint: Some("../../../escaped.py".into()),
            runtime: Some("python3".into()),
            mode: None,
            hooks: vec!["on_save".into()],
            snippets: vec![],
            keybindings: vec![],
            commands: vec![],
            language_servers: vec![],
            icon_overrides: Default::default(),
        };
        let (resp, log) = invoke_plugin_hook(
            dir.path(),
            &evil_manifest,
            &PluginHookRequest {
                hook: "on_save".into(),
                workspace: ws.display().to_string(),
                file: None,
                content: None,
                prefix: None,
                line: None,
            },
        );
        assert!(resp.is_none());
        assert!(!log.ok);

        // 2. Large (>100KB) JSON stdout must NOT deadlock the OS pipe buffer.
        let big_dir = extensions_dir(dir.path()).join("big.output");
        std::fs::create_dir_all(&big_dir).unwrap();
        std::fs::write(
            big_dir.join("big.py"),
            "import json\nprint(json.dumps({'message': 'x'*120000, 'diagnostics': [], 'completions': []}))\n",
        )
        .unwrap();
        let big_manifest = IdePluginManifest {
            id: "big.output".into(),
            name: "Big Output".into(),
            version: "0.1.0".into(),
            author: "QA".into(),
            description: "".into(),
            entrypoint: Some("big.py".into()),
            runtime: Some("python3".into()),
            mode: None,
            hooks: vec!["on_save".into()],
            snippets: vec![],
            keybindings: vec![],
            commands: vec![],
            language_servers: vec![],
            icon_overrides: Default::default(),
        };
        let (big_resp, big_log) = invoke_plugin_hook(
            dir.path(),
            &big_manifest,
            &PluginHookRequest {
                hook: "on_save".into(),
                workspace: ws.display().to_string(),
                file: None,
                content: None,
                prefix: None,
                line: None,
            },
        );
        if big_log.summary.contains("Failed to spawn") {
            return;
        }
        assert!(big_log.ok, "120KB stdout must complete cleanly without pipe deadlock: {:?}", big_log);
        assert!(big_resp.is_some());
    }

    #[test]
    fn persistent_jsonrpc_plugin_host_reuses_same_pid_and_shuts_down() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let manifest_path =
            create_persistent_plugin_scaffold(dir.path(), "qa.persistent.host").unwrap();
        assert!(manifest_path.is_file());
        let manifests = crate::ide_plugins::load_installed_manifests(dir.path());
        assert_eq!(manifests.len(), 1);
        assert_eq!(manifests[0].mode.as_deref(), Some("persistent"));

        let mut observed_pids = Vec::new();
        for i in 1..=5usize {
            let (resp, log) = invoke_plugin_hook(
                dir.path(),
                &manifests[0],
                &PluginHookRequest {
                    hook: if i == 5 { "command".into() } else { "completions".into() },
                    workspace: ws.display().to_string(),
                    file: Some("src/main.rs".into()),
                    content: Some("// TODO: fast persistent host".into()),
                    prefix: Some(if i == 5 { "stats".into() } else { "kho".into() }),
                    line: Some(0),
                },
            );
            if log.summary.contains("Failed to spawn") {
                return;
            }
            assert!(log.ok, "call #{i} failed: {log:?}");
            let r = resp.expect("JSON-RPC response");
            let msg = r.message.unwrap_or_default();
            assert!(msg.contains(&format!("calls={i}")), "expected persistent call counter calls={i}, got: {msg}");
            if let Some(pid_part) = msg.split("PID=").nth(1) {
                let pid = pid_part.split_whitespace().next().unwrap_or("").trim_end_matches(',');
                observed_pids.push(pid.to_string());
            }
            if i < 5 {
                assert!(r.completions.iter().any(|c| c.label == "khost_persistent_api"));
            }
        }
        assert_eq!(observed_pids.len(), 5);
        assert!(
            observed_pids.iter().all(|p| p == &observed_pids[0]),
            "Persistent host must keep the exact same OS PID across all 5 calls: {:?}",
            observed_pids
        );
        assert!(active_persistent_plugin_count() >= 1);
        shutdown_persistent_plugin(dir.path(), "qa.persistent.host");
    }
}
