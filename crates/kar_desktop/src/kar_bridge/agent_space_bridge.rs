//! Bridge worker handlers for T3 Code remote infrastructure (SSH / Tailscale / Cloudflared Relay /
//! Peer Environments) and Kwork Agent Space background issue execution & IM notifications.

use std::{path::PathBuf, time::Instant};

use anyhow::{Context, Result};
use axum::http::Method;
use kar::chat::{ChatTurn, Item, Role, TurnStatus};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    agent_space::{
        ChannelConnector, DispatchPlan, MachineTarget, PeerEnvironmentEntry,
        RemoteInfraSnapshot, SshActiveSession, SshHostConfigEntry, TailscaleInfo,
        compound_skill_to_workspace, send_channel_notification, truncate_chars,
    },
    engine::Engine,
    kar_bridge::KarBridgeEvent,
    remote_link::now_epoch_ms,
};

#[derive(Clone, Debug)]
pub enum RemoteInfraAction {
    RefreshAll,
    ProbeSsh {
        destination: String,
        port: Option<u16>,
    },
    ConnectSsh {
        destination: String,
        port: Option<u16>,
        remote_root: String,
        label: Option<String>,
    },
    DisconnectSsh {
        session_id: Uuid,
    },
    ConfigureTailscaleServe {
        local_port: u16,
        https_port: Option<u16>,
    },
    InstallRelayClient,
    ConfigureConnectRelay {
        relay_url: String,
        connector_token: Option<String>,
    },
    UnlinkConnectRelay,
    MintPeerPairingToken {
        label: String,
    },
    CreatePeerLink {
        url: String,
        credential: String,
    },
    RemovePeerLink {
        environment_id: Uuid,
    },
}

pub(super) async fn collect_remote_infra(engine: &Engine) -> RemoteInfraSnapshot {
    let mut snap = RemoteInfraSnapshot {
        refreshed_ms: now_epoch_ms(),
        ..Default::default()
    };

    if let Ok(v) = engine.request(Method::GET, "/environments/ssh/hosts", None).await
        && let Some(arr) = v["hosts"].as_array()
    {
        snap.ssh_hosts = arr
            .iter()
            .filter_map(|h| {
                let alias = h["alias"].as_str()?.to_owned();
                Some(SshHostConfigEntry {
                    alias,
                    hostname: h["hostname"].as_str().map(str::to_owned),
                    user: h["user"].as_str().map(str::to_owned),
                    port: h["port"].as_u64().and_then(|p| u16::try_from(p).ok()),
                    proxy_jump: h["proxy_jump"].as_str().map(str::to_owned),
                })
            })
            .collect();
    }

    if let Ok(v) = engine.request(Method::GET, "/environments/ssh", None).await
        && let Some(arr) = v["sessions"].as_array()
    {
        snap.ssh_sessions = arr
            .iter()
            .filter_map(|s| {
                Some(SshActiveSession {
                    id: s["id"].as_str()?.parse().ok()?,
                    destination: s["destination"].as_str()?.to_owned(),
                    port: s["port"].as_u64().and_then(|p| u16::try_from(p).ok()),
                    remote_root: s["remote_root"].as_str().unwrap_or("~").to_owned(),
                    label: s["label"].as_str().map(str::to_owned),
                    local_url: s["local_url"].as_str().unwrap_or("").to_owned(),
                    local_port: s["local_port"].as_u64().unwrap_or(0) as u16,
                    remote_port: s["remote_port"].as_u64().unwrap_or(0) as u16,
                    status: s["status"].as_str().unwrap_or("connected").to_owned(),
                })
            })
            .collect();
    }

    if let Ok(v) = engine.request(Method::GET, "/environments/tailscale", None).await {
        let ts = &v["tailscale"];
        snap.tailscale = TailscaleInfo {
            installed: ts["installed"].as_bool().unwrap_or(false),
            online: ts["online"].as_bool().unwrap_or(false),
            backend_state: ts["backend_state"].as_str().map(str::to_owned),
            tailnet_name: ts["tailnet_name"].as_str().map(str::to_owned),
            magic_dns_name: ts["magic_dns_name"].as_str().map(str::to_owned),
            tailscale_ips: ts["tailscale_ips"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            https_endpoints: ts["https_endpoints"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            cloud_vm_detected: v["cloud_vm_detected"].as_bool().unwrap_or(false),
        };
    }

    if let Ok(v) = engine.request(Method::GET, "/access/relay-client", None).await {
        snap.relay.installed = v["installed"].as_bool().unwrap_or(false);
        snap.relay.executable_path = v["executable_path"].as_str().map(str::to_owned);
        snap.relay.version = v["version"].as_str().map(str::to_owned);
        snap.relay.tunnel_state = v
            .pointer("/tunnel/state")
            .and_then(Value::as_str)
            .unwrap_or("disabled")
            .to_owned();
        snap.relay.tunnel_connected = v
            .pointer("/tunnel/connected")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    }

    if let Ok(v) = engine.request(Method::GET, "/api/connect/link-state", None).await {
        snap.relay.relay_linked = v["linked"].as_bool().unwrap_or(false);
        snap.relay.relay_url = v["relayUrl"]
            .as_str()
            .or_else(|| v["url"].as_str())
            .map(str::to_owned);
        snap.relay.relay_user = v["cloudUserId"]
            .as_str()
            .or_else(|| v["user"].as_str())
            .map(str::to_owned);
    }

    if let Ok(v) = engine.request(Method::GET, "/environment/links", None).await
        && let Some(arr) = v["links"].as_array().or_else(|| v.as_array())
    {
        snap.peer_links = arr
            .iter()
            .filter_map(|p| {
                let id = p["environment_id"].as_str()?.parse().ok()?;
                Some(PeerEnvironmentEntry {
                    environment_id: id,
                    label: p["label"].as_str().unwrap_or("Peer Kar").to_owned(),
                    origin: p["origin"]
                        .as_str()
                        .or_else(|| p["url"].as_str())
                        .unwrap_or("")
                        .to_owned(),
                    reachable: p["reachable"].as_bool().unwrap_or(true),
                    detail: p["error"]
                        .as_str()
                        .or_else(|| p["status"].as_str())
                        .map(str::to_owned),
                })
            })
            .collect();
    }

    snap
}

pub(super) fn spawn_remote_infra_action(
    engine: Option<Engine>,
    action: RemoteInfraAction,
    evt_tx: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::spawn(async move {
        let Some(engine) = engine else {
            let _ = evt_tx
                .send(KarBridgeEvent::ToastMessage {
                    text: "Kar 工作台引擎尚未就绪，请稍后重试".into(),
                    warning: true,
                })
                .await;
            return;
        };

        let mut last_ssh_probe = None;
        let mut minted_peer_token = None;
        let mut toast: Option<(String, bool)> = None;

        match action {
            RemoteInfraAction::RefreshAll => {}
            RemoteInfraAction::ProbeSsh { destination, port } => {
                match engine
                    .request(
                        Method::POST,
                        "/environments/ssh/probe",
                        Some(json!({ "destination": destination, "port": port })),
                    )
                    .await
                {
                    Ok(v) => {
                        let reachable = v["reachable"].as_bool().unwrap_or(true);
                        let kar_ver = v["kar_version"]
                            .as_str()
                            .or_else(|| v["kar_path"].as_str())
                            .unwrap_or("已连通 SSH");
                        let msg = if reachable {
                            format!("{destination} 探测成功：{kar_ver}")
                        } else {
                            format!("{destination} 未就绪：{v}")
                        };
                        last_ssh_probe = Some(msg.clone());
                        toast = Some((msg, !reachable));
                    }
                    Err(err) => {
                        let msg = format!("SSH 探测失败：{err}");
                        last_ssh_probe = Some(msg.clone());
                        toast = Some((msg, true));
                    }
                }
            }
            RemoteInfraAction::ConnectSsh {
                destination,
                port,
                remote_root,
                label,
            } => {
                match engine
                    .request(
                        Method::POST,
                        "/environments/ssh",
                        Some(json!({
                            "destination": destination,
                            "port": port,
                            "remote_root": remote_root,
                            "label": label,
                        })),
                    )
                    .await
                {
                    Ok(v) => {
                        let local_url = v["local_url"].as_str().unwrap_or("已建立端口转发");
                        toast = Some((format!("SSH 远端工作区已连接（{local_url}）"), false));
                    }
                    Err(err) => {
                        toast = Some((format!("连接 SSH 工作区失败：{err}"), true));
                    }
                }
            }
            RemoteInfraAction::DisconnectSsh { session_id } => {
                match engine
                    .request(
                        Method::DELETE,
                        &format!("/environments/ssh/{session_id}"),
                        None,
                    )
                    .await
                {
                    Ok(_) => toast = Some(("已断开 SSH 远端工作区".into(), false)),
                    Err(err) => toast = Some((format!("断开 SSH 失败：{err}"), true)),
                }
            }
            RemoteInfraAction::ConfigureTailscaleServe {
                local_port,
                https_port,
            } => {
                match engine
                    .request(
                        Method::POST,
                        "/environments/tailscale/serve",
                        Some(json!({ "local_port": local_port, "https_port": https_port })),
                    )
                    .await
                {
                    Ok(_) => {
                        toast = Some((
                            format!("已通过 Tailscale Serve 暴露本机端口 {local_port} 为 HTTPS"),
                            false,
                        ));
                    }
                    Err(err) => toast = Some((format!("Tailscale Serve 配置失败：{err}"), true)),
                }
            }
            RemoteInfraAction::InstallRelayClient => {
                match engine
                    .request(Method::POST, "/access/relay-client", None)
                    .await
                {
                    Ok(_) => toast = Some(("Cloudflared 隧道客户端安装/检查已触发".into(), false)),
                    Err(err) => toast = Some((format!("安装 Cloudflared 失败：{err}"), true)),
                }
            }
            RemoteInfraAction::ConfigureConnectRelay {
                relay_url,
                connector_token,
            } => {
                let mut body = json!({ "relayUrl": relay_url });
                if let Some(tok) = connector_token.filter(|s| !s.trim().is_empty()) {
                    body["managedTunnel"] = json!({
                        "providerKind": "cloudflared",
                        "connectorToken": tok,
                    });
                }
                match engine
                    .request(Method::POST, "/api/connect/relay-config", Some(body))
                    .await
                {
                    Ok(_) => toast = Some(("公网中继配置已保存".into(), false)),
                    Err(err) => toast = Some((format!("保存中继配置失败：{err}"), true)),
                }
            }
            RemoteInfraAction::UnlinkConnectRelay => {
                match engine
                    .request(Method::POST, "/api/connect/unlink", Some(json!({})))
                    .await
                {
                    Ok(_) => toast = Some(("已解除中继绑定".into(), false)),
                    Err(err) => toast = Some((format!("解除中继绑定失败：{err}"), true)),
                }
            }
            RemoteInfraAction::MintPeerPairingToken { label } => {
                match engine
                    .request(
                        Method::POST,
                        "/api/auth/pairing-token",
                        Some(json!({
                            "label": label,
                            "purpose": "peer-link",
                            "access": "full-access",
                        })),
                    )
                    .await
                {
                    Ok(v) => {
                        let cred = v["credential"]
                            .as_str()
                            .or_else(|| v["token"].as_str())
                            .map(str::to_owned);
                        if let Some(token) = cred {
                            minted_peer_token = Some(token);
                            toast = Some(("已签发 5 分钟跨机 Peer 互连凭证".into(), false));
                        } else {
                            toast = Some(("未能读取互连凭证".into(), true));
                        }
                    }
                    Err(err) => toast = Some((format!("签发 Peer 凭证失败：{err}"), true)),
                }
            }
            RemoteInfraAction::CreatePeerLink { url, credential } => {
                match engine
                    .request(
                        Method::POST,
                        "/environment/links",
                        Some(json!({ "url": url.trim(), "credential": credential.trim() })),
                    )
                    .await
                {
                    Ok(v) => {
                        let lbl = v["label"].as_str().unwrap_or("Peer 主机");
                        toast = Some((format!("已成功配对远端 Kar 主机：{lbl}"), false));
                    }
                    Err(err) => toast = Some((format!("配对远端 Kar 主机失败：{err}"), true)),
                }
            }
            RemoteInfraAction::RemovePeerLink { environment_id } => {
                match engine
                    .request(
                        Method::DELETE,
                        &format!("/environment/links/{environment_id}"),
                        None,
                    )
                    .await
                {
                    Ok(_) => toast = Some(("已移除远端 Peer 主机连接".into(), false)),
                    Err(err) => toast = Some((format!("移除 Peer 连接失败：{err}"), true)),
                }
            }
        }

        let mut snap = collect_remote_infra(&engine).await;
        snap.last_ssh_probe = last_ssh_probe;
        snap.minted_peer_token = minted_peer_token;
        let _ = evt_tx
            .send(KarBridgeEvent::RemoteInfraUpdated(Box::new(snap)))
            .await;
        if let Some((text, warning)) = toast {
            let _ = evt_tx
                .send(KarBridgeEvent::ToastMessage { text, warning })
                .await;
        }
    });
}

/// Dispatch an Agent Space issue in the background against Local Kar Workbench, an SSH-tunneled
/// remote Kar Workbench, or a paired Peer Kar environment without blocking the active chat UI.
pub(super) fn spawn_space_issue_dispatch(
    engine: Option<Engine>,
    store_dir: PathBuf,
    plan: DispatchPlan,
    evt_tx: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::spawn(async move {
        let started = Instant::now();
        let outcome: Result<(Uuid, bool, String, u64)> = match &plan.machine {
            MachineTarget::Local => {
                dispatch_local(engine.as_ref(), &store_dir, &plan, &evt_tx).await
            }
            MachineTarget::Ssh {
                local_url,
                remote_root,
                ..
            } => dispatch_remote_http(local_url, remote_root, &plan, &evt_tx).await,
            MachineTarget::PeerEnv {
                label,
                origin,
                ..
            } => dispatch_remote_http(origin, &plan.workspace.to_string_lossy(), &plan, &evt_tx)
                .await
                .map_err(|e| anyhow::anyhow!("远端 Peer 主机「{label}」派发未完成：{e}")),
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        match outcome {
            Ok((chat_id, succeeded, summary, tokens)) => {
                let _ = evt_tx
                    .send(KarBridgeEvent::SpaceRunFinished {
                        issue_id: plan.issue_id,
                        agent_id: plan.agent_id,
                        chat_id: Some(chat_id),
                        succeeded,
                        summary,
                        tokens,
                        elapsed_ms,
                    })
                    .await;
            }
            Err(err) => {
                let _ = evt_tx
                    .send(KarBridgeEvent::SpaceRunFinished {
                        issue_id: plan.issue_id,
                        agent_id: plan.agent_id,
                        chat_id: plan.existing_chat_id,
                        succeeded: false,
                        summary: err.to_string(),
                        tokens: 0,
                        elapsed_ms,
                    })
                    .await;
            }
        }
    });
}

/// Live-steer or enqueue follow-up guidance into an actively running Agent Space session.
pub(super) fn spawn_steer_space_issue(
    engine: Option<Engine>,
    chat_id: Uuid,
    text: String,
    evt_tx: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::spawn(async move {
        let Some(engine) = engine else {
            let _ = evt_tx
                .send(KarBridgeEvent::ToastMessage {
                    text: "Kar 工作台引擎尚未就绪，无法发送插话指令".into(),
                    warning: true,
                })
                .await;
            return;
        };
        let project_id = match crate::kar_bridge::sidebar::project(&engine, chat_id).await {
            Ok(p) => p,
            Err(_) => engine.project_id(),
        };
        let res = engine
            .request(
                Method::POST,
                &format!("/projects/{project_id}/chats/{chat_id}/queue"),
                Some(json!({
                    "id": Uuid::new_v4(),
                    "text": text,
                })),
            )
            .await;
        match res {
            Ok(_) => {
                let _ = evt_tx
                    .send(KarBridgeEvent::ToastMessage {
                        text: "实时纠偏指引已注入运行中的智能体会话".into(),
                        warning: false,
                    })
                    .await;
            }
            Err(err) => {
                let _ = evt_tx
                    .send(KarBridgeEvent::ToastMessage {
                        text: format!("向运行中会话注入指引失败：{err}"),
                        warning: true,
                    })
                    .await;
            }
        }
    });
}

async fn dispatch_local(
    engine: Option<&Engine>,
    store_dir: &std::path::Path,
    plan: &DispatchPlan,
    evt_tx: &async_channel::Sender<KarBridgeEvent>,
) -> Result<(Uuid, bool, String, u64)> {
    let engine = engine.context("Kar 本地工作台引擎尚未初始化")?;
    let runtime = if crate::aster::is_aster(&plan.runtime_id) {
        let bin = crate::aster::find_binary().context("未找到内置 Aster 运行时")?;
        crate::aster::register(engine, &bin).await?
    } else {
        plan.runtime_id.clone()
    };

    let mut effective_workspace = plan.workspace.clone();
    let mut project_id = engine.project_id();

    if plan.use_worktree && plan.existing_chat_id.is_none() {
        let ws_for_wt = plan.workspace.clone();
        let store_for_wt = store_dir.to_path_buf();
        let seed_id = plan.issue_id;
        let wt_res = tokio::task::spawn_blocking(move || {
            let prefs = crate::prefs::DesktopPreferences::load(&store_for_wt);
            crate::studio_hub::create_isolated_worktree_for_chat_with_options(
                &ws_for_wt,
                &store_for_wt,
                seed_id,
                &prefs.worktree_branch_prefix,
                prefs.new_worktrees_from_origin,
            )
        })
        .await;
        if let Ok(Ok(meta)) = wt_res {
            effective_workspace = meta.worktree_path.clone();
            if let Ok(reg) = engine
                .request(
                    Method::POST,
                    "/projects",
                    Some(json!({
                        "root": effective_workspace.to_string_lossy(),
                        "name": format!("{} (Worktree)", plan.issue_key),
                    })),
                )
                .await
                && let Some(pid) = reg["id"].as_str().and_then(|s| s.parse::<Uuid>().ok())
            {
                project_id = pid;
            }
        }
    } else if effective_workspace != engine.root() && effective_workspace.is_dir() {
        let proj_name = effective_workspace
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace");
        if let Ok(reg) = engine
            .request(
                Method::POST,
                "/projects",
                Some(json!({
                    "root": effective_workspace.to_string_lossy(),
                    "name": proj_name,
                })),
            )
            .await
            && let Some(pid) = reg["id"].as_str().and_then(|s| s.parse::<Uuid>().ok())
        {
            project_id = pid;
        }
    }

    // Reuse existing chat ONLY when it still uses the same runtime (e.g. revision loop);
    // Squad handoffs to a different agent spawn a dedicated chat on the target runtime.
    let reusable_chat = if let Some(existing) = plan.existing_chat_id {
        let resolved_project = crate::kar_bridge::sidebar::project(engine, existing)
            .await
            .unwrap_or(project_id);
        let matches_runtime = engine
            .request(
                Method::GET,
                &format!("/projects/{resolved_project}/chats/{existing}/snapshot"),
                None,
            )
            .await
            .ok()
            .and_then(|snap| {
                snap.pointer("/history/chat/runtime")
                    .and_then(Value::as_str)
                    .map(|rt| rt == runtime || (crate::aster::is_aster(rt) && crate::aster::is_aster(&plan.runtime_id)))
            })
            .unwrap_or(true);
        if matches_runtime {
            project_id = resolved_project;
            Some(existing)
        } else {
            None
        }
    } else {
        None
    };

    let chat_id = if let Some(existing) = reusable_chat {
        existing
    } else {
        let created = engine
            .request(
                Method::POST,
                &format!("/projects/{project_id}/chats"),
                Some(json!({
                    "runtime": runtime,
                    "model": plan.model,
                    "approvals": "allow",
                })),
            )
            .await
            .context("创建智能体任务会话失败")?;
        created["id"]
            .as_str()
            .or_else(|| created.pointer("/info/id").and_then(Value::as_str))
            .context("新建任务会话缺少 chat_id")?
            .parse::<Uuid>()?
    };

    let _ = evt_tx
        .send(KarBridgeEvent::SpaceRunStarted {
            issue_id: plan.issue_id,
            chat_id,
            workspace: effective_workspace,
        })
        .await;

    let turn_val = engine
        .request(
            Method::POST,
            &format!("/projects/{project_id}/chats/{chat_id}/messages"),
            Some(json!({
                "id": Uuid::new_v4(),
                "text": plan.prompt,
            })),
        )
        .await
        .context("向智能体发送任务指令失败")?;

    let (succeeded, summary, mut tokens) = extract_turn_outcome(&turn_val);
    if tokens == 0
        && let Ok(snap_val) = engine
            .request(
                Method::GET,
                &format!("/projects/{project_id}/chats/{chat_id}/snapshot"),
                None,
            )
            .await
    {
        tokens = extract_snapshot_tokens(&snap_val);
    }
    Ok((chat_id, succeeded, summary, tokens))
}

async fn dispatch_remote_http(
    base_url: &str,
    remote_root: &str,
    plan: &DispatchPlan,
    evt_tx: &async_channel::Sender<KarBridgeEvent>,
) -> Result<(Uuid, bool, String, u64)> {
    let base = base_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()?;
    let proj_resp = client
        .post(format!("{base}/projects"))
        .json(&json!({ "root": remote_root, "name": plan.issue_key }))
        .send()
        .await
        .context("连接远端 Kar 工作台失败")?;
    if !proj_resp.status().is_success() {
        anyhow::bail!("远端工作台拒绝项目注册（HTTP {}）", proj_resp.status());
    }
    let proj: Value = proj_resp.json().await?;
    let project_id = proj["id"].as_str().context("远端响应缺少项目 ID")?;

    let chat_id = if let Some(existing) = plan.existing_chat_id {
        existing
    } else {
        let chat_resp = client
            .post(format!("{base}/projects/{project_id}/chats"))
            .json(&json!({
                "runtime": plan.runtime_id,
                "model": plan.model,
                "approvals": "allow",
            }))
            .send()
            .await?;
        if !chat_resp.status().is_success() {
            anyhow::bail!("远端创建会话失败（HTTP {}）", chat_resp.status());
        }
        let created: Value = chat_resp.json().await?;
        created["id"]
            .as_str()
            .or_else(|| created.pointer("/info/id").and_then(Value::as_str))
            .context("远端会话缺少 ID")?
            .parse::<Uuid>()?
    };

    let _ = evt_tx
        .send(KarBridgeEvent::SpaceRunStarted {
            issue_id: plan.issue_id,
            chat_id,
            workspace: PathBuf::from(remote_root),
        })
        .await;

    let msg_resp = client
        .post(format!("{base}/projects/{project_id}/chats/{chat_id}/messages"))
        .json(&json!({
            "id": Uuid::new_v4(),
            "text": plan.prompt,
        }))
        .send()
        .await?;
    if !msg_resp.status().is_success() {
        anyhow::bail!("远端执行指令失败（HTTP {}）", msg_resp.status());
    }
    let turn_val: Value = msg_resp.json().await?;
    let (succeeded, summary, mut tokens) = extract_turn_outcome(&turn_val);
    if tokens == 0
        && let Ok(resp) = client
            .get(format!("{base}/projects/{project_id}/chats/{chat_id}/snapshot"))
            .send()
            .await
        && let Ok(snap_val) = resp.json::<Value>().await
    {
        tokens = extract_snapshot_tokens(&snap_val);
    }
    Ok((chat_id, succeeded, summary, tokens))
}

fn extract_snapshot_tokens(snap_val: &Value) -> u64 {
    snap_val
        .pointer("/history/usage")
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .map(|u| {
            let input = u["input_tokens"].as_u64().unwrap_or(0);
            let output = u["output_tokens"].as_u64().unwrap_or(0);
            input.saturating_add(output)
        })
        .unwrap_or(0)
}

fn extract_turn_outcome(turn_val: &Value) -> (bool, String, u64) {
    if let Ok(turn) = serde_json::from_value::<ChatTurn>(turn_val.clone()) {
        let succeeded = matches!(turn.status, TurnStatus::Completed);
        let assistant_text = turn.items.iter().rev().find_map(|row| match &row.item {
            Item::Message {
                role: Role::Assistant,
                text,
                ..
            } if !text.trim().is_empty() => Some(truncate_chars(text.trim(), 600)),
            _ => None,
        });
        let req_err = turn.items.iter().rev().find_map(|row| match &row.item {
            Item::RequestError { error } => Some(truncate_chars(&format!("{error:?}"), 300)),
            _ => None,
        });
        let summary = if succeeded {
            assistant_text.unwrap_or_else(|| "执行完成，可打开关联对话查看详细结果。".into())
        } else {
            req_err
                .or(assistant_text)
                .unwrap_or_else(|| format!("执行未完成（{:?}）", turn.status))
        };
        return (succeeded, summary, 0);
    }
    let ok = turn_val["status"].as_str() == Some("completed");
    let text = turn_val["error"]
        .as_str()
        .or_else(|| turn_val["text"].as_str())
        .map(|s| truncate_chars(s, 600))
        .unwrap_or_else(|| "执行已结束".into());
    (ok, text, 0)
}

pub(super) fn spawn_compound_skill(
    issue_id: Option<Uuid>,
    workspace: PathBuf,
    name: String,
    description: String,
    playbook_body: String,
    evt_tx: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::task::spawn_blocking(move || {
        match compound_skill_to_workspace(&workspace, &name, &description, &playbook_body) {
            Ok((slug, path)) => {
                let _ = evt_tx.send_blocking(KarBridgeEvent::SkillCompounded {
                    issue_id,
                    slug: slug.clone(),
                    path: path.clone(),
                });
                let _ = evt_tx.send_blocking(KarBridgeEvent::ToastMessage {
                    text: format!("已保存团队经验「{name}」至共享经验库"),
                    warning: false,
                });
            }
            Err(err) => {
                let _ = evt_tx.send_blocking(KarBridgeEvent::ToastMessage {
                    text: format!("沉淀技能失败：{err}"),
                    warning: true,
                });
            }
        }
    });
}

pub(super) fn spawn_channel_notify(
    connector: ChannelConnector,
    message: String,
    is_test_ping: bool,
    evt_tx: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::task::spawn_blocking(move || match send_channel_notification(&connector, &message) {
        Ok(()) => {
            let _ = evt_tx.send_blocking(KarBridgeEvent::ChannelNotificationSent {
                channel_id: connector.id,
                ok: true,
            });
            if is_test_ping {
                let _ = evt_tx.send_blocking(KarBridgeEvent::ToastMessage {
                    text: format!("已向 {} 发送测试消息", connector.name),
                    warning: false,
                });
            }
        }
        Err(err) => {
            let _ = evt_tx.send_blocking(KarBridgeEvent::ChannelNotificationSent {
                channel_id: connector.id,
                ok: false,
            });
            if is_test_ping {
                let _ = evt_tx.send_blocking(KarBridgeEvent::ToastMessage {
                    text: err.to_string(),
                    warning: true,
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_space::{ChannelKind, build_outbound_channel_body};

    #[tokio::test]
    async fn live_engine_remote_infra_endpoints_and_peer_token_mint_succeed() {
        let root = std::env::temp_dir().join(format!("kwork-remote-infra-{}", Uuid::new_v4()));
        let store_dir = root.join("store");
        let ws_dir = root.join("workspace");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&ws_dir).unwrap();

        let store = kar::chat::ChatStore::open(&store_dir).unwrap();
        let engine = Engine::open(store, &ws_dir).unwrap();

        // Hit real in-process Kar workbench routes for SSH, Tailscale, Relay, Connect, Peer Links
        let ssh_hosts = engine
            .request(Method::GET, "/environments/ssh/hosts", None)
            .await
            .expect("GET /environments/ssh/hosts");
        assert!(ssh_hosts["hosts"].is_array());

        let ssh_sessions = engine
            .request(Method::GET, "/environments/ssh", None)
            .await
            .expect("GET /environments/ssh");
        assert!(ssh_sessions["sessions"].is_array());

        let tailscale = engine
            .request(Method::GET, "/environments/tailscale", None)
            .await
            .expect("GET /environments/tailscale");
        assert!(tailscale["tailscale"].is_object());

        let relay = engine
            .request(Method::GET, "/access/relay-client", None)
            .await
            .expect("GET /access/relay-client");
        assert!(relay.is_object());

        let link_state = engine
            .request(Method::GET, "/api/connect/link-state", None)
            .await
            .expect("GET /api/connect/link-state");
        assert!(link_state.is_object());

        let peer_links = engine
            .request(Method::GET, "/environment/links", None)
            .await
            .expect("GET /environment/links");
        assert!(peer_links.is_object() || peer_links.is_array());

        // Mint real peer-link credential via Kar browser management route
        let minted = engine
            .request(
                Method::POST,
                "/api/auth/pairing-token",
                Some(json!({
                    "label": "Kwork Test Peer",
                    "purpose": "peer-link",
                    "access": "full-access",
                })),
            )
            .await
            .expect("POST /api/auth/pairing-token");
        let cred = minted["credential"]
            .as_str()
            .or_else(|| minted["token"].as_str())
            .unwrap_or("");
        assert!(!cred.is_empty(), "expected non-empty peer pairing credential");

        // Full snapshot collector succeeds cleanly
        let snap = collect_remote_infra(&engine).await;
        assert!(snap.refreshed_ms > 0);

        drop(engine);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn outbound_channel_payloads_match_all_six_im_platforms() {
        for kind in ChannelKind::ALL {
            let body = build_outbound_channel_body(kind, "Review Gate ready");
            let rendered = body.to_string();
            assert!(
                rendered.contains("Review Gate ready"),
                "channel {kind:?} missing message body"
            );
        }
    }

    #[tokio::test]
    async fn live_engine_workspace_registration_approval_allow_and_queue_steer_e2e() {
        let root = std::env::temp_dir().join(format!("kwork-space-engine-e2e-{}", Uuid::new_v4()));
        let store_dir = root.join("store");
        let default_ws = root.join("default-ws");
        let sub_ws = default_ws.join("sub-project");
        let outside_ws = root.join("outside-ws");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&sub_ws).unwrap();
        std::fs::create_dir_all(&outside_ws).unwrap();

        let store = kar::chat::ChatStore::open(&store_dir).unwrap();
        let engine = Engine::open(store, &default_ws).unwrap();

        // 0. Adversarial check: path outside authorized workspace root is properly rejected (403)
        let denied = engine
            .request(
                Method::POST,
                "/projects",
                Some(json!({
                    "root": outside_ws.to_string_lossy(),
                    "name": "Unauthorized",
                })),
            )
            .await;
        assert!(denied.is_err(), "Kar must reject registering paths outside authorized workspace");

        // 1. Authorized sub-workspace inside engine.root() registers cleanly via POST /projects
        let proj = engine
            .request(
                Method::POST,
                "/projects",
                Some(json!({
                    "root": sub_ws.to_string_lossy(),
                    "name": "KW-99",
                })),
            )
            .await
            .expect("POST /projects for authorized sub-workspace");
        let project_id = proj["id"].as_str().expect("project id");
        assert!(!project_id.is_empty());

        // 2. Register a self-contained local ACP stub profile so CI runners without `codex`
        //    installed can exercise the real `POST /projects/{p}/chats` + `approvals=allow` +
        //    `/snapshot` + `/queue` Engine routes deterministically.
        let stub_script = root.join("stub_acp.py");
        std::fs::write(
            &stub_script,
            r#"import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    req_id = msg.get("id")
    method = msg.get("method", "")
    if req_id is None:
        continue
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {}, "agentInfo": {"name": "stub", "version": "1.0.0"}}
    elif method == "session/new":
        result = {"sessionId": "stub-session-1"}
    else:
        result = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();
        let reg = engine
            .request(
                Method::PUT,
                "/acp-registry/profiles/test-space-runtime",
                Some(json!({
                    "source": "local",
                    "name": "test-space-runtime",
                    "command_path": "/usr/bin/python3",
                    "command_args": [stub_script.to_string_lossy()],
                })),
            )
            .await
            .expect("PUT /acp-registry/profiles/test-space-runtime");
        let stub_runtime = reg["runtime"]
            .as_str()
            .expect("registered stub runtime id")
            .to_owned();

        // Create a chat with approvals: "allow" (matching our critical approval fix)
        let created = engine
            .request(
                Method::POST,
                &format!("/projects/{project_id}/chats"),
                Some(json!({
                    "runtime": stub_runtime,
                    "approvals": "allow",
                })),
            )
            .await
            .expect("POST /projects/{p}/chats with approvals=allow");
        let chat_id = created["id"]
            .as_str()
            .or_else(|| created.pointer("/info/id").and_then(Value::as_str))
            .expect("chat id")
            .parse::<Uuid>()
            .expect("valid uuid");

        // 3. Snapshot returns chat metadata and runtime so Squad handoff can verify runtime match
        let snap = engine
            .request(
                Method::GET,
                &format!("/projects/{project_id}/chats/{chat_id}/snapshot"),
                None,
            )
            .await
            .expect("GET chat snapshot");
        assert_eq!(
            snap.pointer("/history/chat/runtime").and_then(Value::as_str),
            Some(stub_runtime.as_str())
        );

        // 4. Queue steering route accepts live human comment steering cleanly (matching steer_space_issue)
        let queued = engine
            .request(
                Method::POST,
                &format!("/projects/{project_id}/chats/{chat_id}/queue"),
                Some(json!({
                    "id": Uuid::new_v4(),
                    "text": "[来自协作人员的实时补充] 开头请结论先行",
                })),
            )
            .await
            .expect("POST /projects/{p}/chats/{c}/queue");
        assert!(queued.is_object());

        drop(engine);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn full_axum_remote_link_pairing_space_actions_rbac_and_webhooks_e2e() {
        use std::sync::{Arc, Mutex};
        use crate::{
            agent_space::{
                AgentSpaceState, ChannelConnector, IssueAssignee, RemoteSpaceAction, SpaceMode,
            },
            remote_link::{RemoteLinkCore, now_epoch_ms, remote_link_router},
        };

        let (space_tx, space_rx) = async_channel::unbounded();
        let mut core = RemoteLinkCore::new("TestHost", None);
        core.set_space_action_tx(space_tx);

        // Configure SharedTeam mode + an inbound Feishu channel with secret
        let mut space = AgentSpaceState::default();
        space.mode = SpaceMode::SharedTeam;
        let channel_id = Uuid::new_v4();
        space.channels.push(ChannelConnector {
            id: channel_id,
            kind: ChannelKind::Feishu,
            name: "研发群".into(),
            enabled: true,
            outbound_webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/secret-url".into(),
            inbound_secret: "top-secret-token".into(),
            default_assignee: IssueAssignee::Unassigned,
            auto_dispatch_inbound: true,
            notify_on_review: true,
            notify_on_blocked: true,
            notify_on_done: true,
            deliveries_in: 0,
            deliveries_out: 0,
            last_event_ms: None,
        });
        core.update_space_snapshot(space);

        let viewer_ticket = core.issue_pairing_ticket(now_epoch_ms());
        let shared = Arc::new(Mutex::new(core));
        let app = remote_link_router(shared.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Companion HTML page serves 200 OK with clean, de-AI-ified Kwork copy
        let html = client
            .get(format!("{base}/remote"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(html.contains("待确认"));
        assert!(html.contains("分配任务"));
        assert!(!html.contains('✨'), "remote companion must not contain sparkle emoji");
        assert!(!html.contains("拍板"), "remote companion must use calm editorial copy");

        // 2. Unauthenticated GET /v1/space rejected with 401
        let unauth = client.get(format!("{base}/v1/space")).send().await.unwrap();
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 3. Invalid pairing code rejected
        let bad_pair = client
            .post(format!("{base}/v1/pair"))
            .json(&json!({
                "code": "999999",
                "device_name": "Attacker",
                "requested_role": "controller",
            }))
            .send()
            .await
            .unwrap();
        assert!(!bad_pair.status().is_success());

        // 4. Valid pairing as viewer -> GET /v1/space redacts channel secrets!
        let viewer_pair: Value = client
            .post(format!("{base}/v1/pair"))
            .json(&json!({
                "code": viewer_ticket.code,
                "device_name": "ObserverPhone",
                "requested_role": "viewer",
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let viewer_token = viewer_pair["token"].as_str().unwrap().to_owned();

        let viewer_space: Value = client
            .get(format!("{base}/v1/space"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            viewer_space["space"]["channels"][0]["inbound_secret"].as_str(),
            Some(""),
            "viewer must never see channel inbound_secret"
        );
        assert_eq!(
            viewer_space["space"]["channels"][0]["outbound_webhook_url"].as_str(),
            Some(""),
            "viewer must never see channel outbound_webhook_url"
        );

        // 5. Viewer attempting to create an issue is forbidden (403)
        let viewer_act = client
            .post(format!("{base}/v1/space/action"))
            .bearer_auth(&viewer_token)
            .json(&json!({
                "action": "create_issue",
                "title": "越权创建测试",
                "description": "",
                "priority": "medium",
                "assignee": { "kind": "unassigned" },
                "worktree_isolation": false,
                "auto_dispatch": true,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_act.status(), reqwest::StatusCode::FORBIDDEN);

        // 6. Pair a controller -> create issue with smart routing succeeds & reaches host queue
        let ctrl_ticket = shared.lock().unwrap().issue_pairing_ticket(now_epoch_ms());
        let ctrl_pair: Value = client
            .post(format!("{base}/v1/pair"))
            .json(&json!({
                "code": ctrl_ticket.code,
                "device_name": "TeammateMac",
                "requested_role": "controller",
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let ctrl_token = ctrl_pair["token"].as_str().unwrap().to_owned();

        // Whitespace title rejected with 409 Conflict
        let empty_act = client
            .post(format!("{base}/v1/space/action"))
            .bearer_auth(&ctrl_token)
            .json(&json!({
                "action": "create_issue",
                "title": "   ",
                "description": "",
                "priority": "medium",
                "assignee": { "kind": "unassigned" },
                "worktree_isolation": false,
                "auto_dispatch": false,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty_act.status(), reqwest::StatusCode::CONFLICT);

        // Valid issue creation routes automatically and forwards to host channel
        let ok_act = client
            .post(format!("{base}/v1/space/action"))
            .bearer_auth(&ctrl_token)
            .json(&json!({
                "action": "create_issue",
                "title": "整理本周项目周报并生成 PPT 大纲",
                "description": "面向周一管理会",
                "priority": "high",
                "assignee": { "kind": "unassigned" },
                "worktree_isolation": false,
                "auto_dispatch": true,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_act.status(), reqwest::StatusCode::OK);
        let cmd1 = space_rx.try_recv().expect("host receives remote space action");
        assert!(matches!(cmd1.action, RemoteSpaceAction::CreateIssue { .. }));
        assert_eq!(shared.lock().unwrap().space_snapshot.issues.len(), 1);

        // 7. Webhook E2E: wrong secret -> 401; Feishu challenge -> 200; valid message -> creates task
        let bad_hook = client
            .post(format!("{base}/v1/channels/{channel_id}/webhook"))
            .header("x-kwork-secret", "wrong-secret")
            .json(&json!({"type": "url_verification", "challenge": "xyz"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_hook.status(), reqwest::StatusCode::UNAUTHORIZED);

        let challenge_resp: Value = client
            .post(format!("{base}/v1/channels/{channel_id}/webhook"))
            .json(&json!({
                "token": "top-secret-token",
                "type": "url_verification",
                "challenge": "feishu-ok-42",
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(challenge_resp["challenge"].as_str(), Some("feishu-ok-42"));

        let hook_task = client
            .post(format!("{base}/v1/channels/{channel_id}/webhook"))
            .header("x-kwork-secret", "top-secret-token")
            .json(&json!({
                "event": {
                    "sender": { "sender_id": { "open_id": "ou_pm" } },
                    "message": { "content": "{\"text\":\"紧急：排查支付接口超时问题\"}" }
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(hook_task.status(), reqwest::StatusCode::OK);
        let cmd2 = space_rx.try_recv().expect("host receives webhook task command");
        assert_eq!(cmd2.channel_id, Some(channel_id));
        {
            let guard = shared.lock().unwrap();
            assert_eq!(guard.space_snapshot.issues.len(), 2);
            assert_eq!(guard.space_snapshot.channels[0].deliveries_in, 1);
        }

        server.abort();
    }
}
