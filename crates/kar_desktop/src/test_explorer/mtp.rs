//! Microsoft.Testing.Platform's IDE protocol over a loopback JSON-RPC stream.

use super::*;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time,
};

pub(super) async fn collect(
    root: &Path,
    assembly: &Path,
    settings: Option<&Path>,
    selection: Option<&[&Value]>,
    discover: bool,
) -> Result<BTreeMap<String, Value>> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port().to_string();
    let temp = tempfile::tempdir()?;
    let mut command = tool_command(root, "dotnet");
    command
        .arg(assembly)
        .args([
            "--server",
            "jsonrpc",
            "--client-host",
            "127.0.0.1",
            "--client-port",
            &port,
            "--no-banner",
            "--results-directory",
        ])
        .arg(temp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(settings) = settings {
        command.arg("--settings").arg(settings);
    }
    let mut child = command
        .spawn()
        .context("Could not start the Microsoft.Testing.Platform test host")?;
    let mut group = ProcessGroup(child.id());
    let pid = group.0.context("Missing .NET test host process ID")?;
    let connection = time::timeout(Duration::from_secs(15), async {
        tokio::select! {
            result = listener.accept() => Ok(result?.0),
            result = child.wait() => anyhow::bail!("The test host exited before connecting ({})", result?),
        }
    }).await.context("Microsoft.Testing.Platform did not connect")??;
    let mut socket = BufReader::new(connection);
    send(
        &mut socket,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "clientInfo": { "name": "Kwork", "version": "1.0" },
                "capabilities": { "testing": { "debuggerProvider": false } }
            }
        }),
    )
    .await?;
    let handshake = time::timeout(
        Duration::from_secs(15),
        reply(&mut socket, 1, None, &mut BTreeMap::new()),
    )
    .await
    .context("Microsoft.Testing.Platform handshake timed out")??;
    ensure!(
        handshake["processId"].as_u64() == Some(u64::from(pid)),
        "Unexpected Microsoft.Testing.Platform peer"
    );
    if discover {
        ensure!(
            handshake["capabilities"]["testing"]["supportsDiscovery"] == true,
            "This .NET test host cannot discover tests"
        );
    }

    let id = Uuid::new_v4().to_string();
    let method = if discover {
        "testing/discoverTests"
    } else {
        "testing/runTests"
    };
    let mut params = json!({ "runId": id });
    if let Some(tests) = selection {
        params["tests"] = serde_json::to_value(tests)?;
    }
    send(
        &mut socket,
        json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}),
    )
    .await?;
    let mut nodes = BTreeMap::new();
    time::timeout(
        Duration::from_secs(600),
        reply(&mut socket, 2, Some(&id), &mut nodes),
    )
    .await
    .context("Microsoft.Testing.Platform operation timed out")??;
    send(
        &mut socket,
        json!({"jsonrpc":"2.0","method":"exit","params":{}}),
    )
    .await?;
    if let Ok(Ok(_)) = time::timeout(Duration::from_secs(2), child.wait()).await {
        group.0 = None;
    }
    Ok(nodes)
}

async fn send(socket: &mut BufReader<TcpStream>, message: Value) -> Result<()> {
    let data = serde_json::to_vec(&message)?;
    socket
        .write_all(format!("Content-Length: {}\r\n\r\n", data.len()).as_bytes())
        .await?;
    socket.write_all(&data).await?;
    Ok(())
}

async fn message(socket: &mut BufReader<TcpStream>) -> Result<Value> {
    let mut header = Vec::new();
    let mut size = None;
    loop {
        header.clear();
        ensure!(
            (&mut *socket)
                .take(4097)
                .read_until(b'\n', &mut header)
                .await?
                != 0,
            "The .NET test host closed its connection"
        );
        ensure!(
            header.len() <= 4096 && header.ends_with(b"\r\n"),
            "Invalid test host response header"
        );
        if header == b"\r\n" {
            break;
        }
        let line = std::str::from_utf8(&header)?.trim_end();
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            size = Some(value.trim().parse::<usize>()?);
        }
    }
    let size = size
        .filter(|size| (1..=16 * 1024 * 1024).contains(size))
        .context("Invalid test host message size")?;
    let mut body = vec![0; size];
    socket.read_exact(&mut body).await?;
    serde_json::from_slice(&body).context("Invalid Microsoft.Testing.Platform test message")
}

async fn reply(
    socket: &mut BufReader<TcpStream>,
    id: u64,
    run: Option<&str>,
    nodes: &mut BTreeMap<String, Value>,
) -> Result<Value> {
    let mut finished = run.is_none();
    let mut response = None;
    loop {
        let data = message(socket).await?;
        if data["id"] == id && data["method"].is_null() {
            ensure!(
                data["error"].is_null(),
                "Microsoft.Testing.Platform: {}",
                data["error"]["message"]
                    .as_str()
                    .unwrap_or("request failed")
            );
            response = Some(data["result"].clone());
        } else if data["method"] == "testing/testUpdates/tests"
            && run.is_some()
            && data["params"]["runId"].as_str() == run
        {
            match data["params"]["changes"].as_array() {
                Some(changes) => {
                    for change in changes {
                        let node = &change["node"];
                        if let Some(uid) = node["uid"].as_str()
                            && node["node-type"] == "action"
                            && node["retry.is-superseded"] != true
                        {
                            nodes.insert(uid.to_owned(), node.clone());
                        }
                    }
                }
                None => finished = true,
            }
        } else if data["method"].is_string() && !data["id"].is_null() {
            send(socket, json!({"jsonrpc":"2.0","id":data["id"],"error":{"code":-32601,"message":"Method not supported"}})).await?;
        }
        if finished && let Some(response) = response {
            return Ok(response);
        }
    }
}

pub(super) fn source(root: &Path, node: &Value) -> Option<Location> {
    location(
        root,
        root,
        node["location.file"].as_str()?,
        usize::try_from(node["location.line-start"].as_u64()?).ok()?,
        1,
    )
}

pub(super) fn results(root: &Path, nodes: BTreeMap<String, Value>) -> Vec<(String, TestResult)> {
    nodes
        .into_iter()
        .filter_map(|(uid, node)| {
            let outcome = match node["execution-state"].as_str()? {
                "passed" => Outcome::Passed,
                "skipped" => Outcome::Skipped,
                "failed" | "timed-out" => Outcome::Failed,
                "error" => Outcome::Error,
                "canceled" => Outcome::Cancelled,
                _ => return None,
            };
            let details = [
                "error.message",
                "error.stacktrace",
                "standardOutput",
                "standardError",
            ]
            .into_iter()
            .filter_map(|name| node[name].as_str())
            .collect::<Vec<_>>()
            .join("\n");
            let mut result = TestResult::from_output(outcome, details);
            result.location =
                dotnet::stack_location(root, &result.details).or_else(|| source(root, &node));
            result.duration = node["time.duration-ms"]
                .as_f64()
                .and_then(|ms| Duration::try_from_secs_f64(ms / 1000.0).ok());
            Some((uid, result))
        })
        .collect()
}
