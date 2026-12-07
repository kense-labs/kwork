//! One language server process per enabled language and workspace.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use lsp_types::PublishDiagnosticsParams;
use serde_json::{Value, json};
use tokio::{
    io::BufReader,
    process::Command,
    sync::{mpsc, oneshot},
    time::{self, Instant},
};
use url::Url;

use crate::{
    ide_protocol::{read_message, write_message},
    kar_bridge::{KarBridgeEvent, augmented_path_os},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    Rust,
    Cpp,
    Csharp,
    K,
    TypeScript,
    Python,
    Go,
}

impl Language {
    pub(crate) fn for_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            "rs" => Some(Self::Rust),
            "cs" | "CS" => Some(Self::Csharp),
            "k" | "K" => Some(Self::K),
            "c" | "h" | "cc" | "cpp" | "cxx" | "C" | "hh" | "hpp" | "hxx" | "H" | "inl" | "ixx"
            | "cppm" => Some(Self::Cpp),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            "go" => Some(Self::Go),
            _ => None,
        }
    }

    pub(crate) fn extension_id(self) -> &'static str {
        match self {
            Self::Rust => "lang.rust",
            Self::Cpp => "lang.cpp",
            Self::Csharp => "lang.dotnet",
            Self::K => "lang.klang",
            Self::TypeScript => "lang.typescript",
            Self::Python => "lang.python",
            Self::Go => "lang.go",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Cpp => "C/C++",
            Self::Csharp => "C#",
            Self::K => "K",
            Self::TypeScript => "TypeScript/JS",
            Self::Python => "Python",
            Self::Go => "Go",
        }
    }

    fn language_id(self, uri: &Url) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Cpp if uri.path().ends_with(".c") => "c",
            Self::Cpp => "cpp",
            Self::Csharp => "csharp",
            Self::K => "klang",
            Self::TypeScript => {
                let p = uri.path();
                if p.ends_with(".tsx") {
                    "typescriptreact"
                } else if p.ends_with(".jsx") {
                    "javascriptreact"
                } else if p.ends_with(".js") || p.ends_with(".mjs") || p.ends_with(".cjs") {
                    "javascript"
                } else {
                    "typescript"
                }
            }
            Self::Python => "python",
            Self::Go => "go",
        }
    }

    pub(crate) fn executable(self) -> &'static str {
        match self {
            Self::Rust => "rust-analyzer",
            Self::Cpp => "clangd",
            Self::Csharp => "roslyn-language-server",
            Self::K => "k",
            Self::TypeScript => "typescript-language-server",
            Self::Python => "basedpyright-langserver",
            Self::Go => "gopls",
        }
    }

    /// Fast PATH probe so auto-start only spawns servers that actually exist on the machine.
    pub(crate) fn is_available_on_path(self) -> bool {
        let exe = self.executable();
        let path_os = augmented_path_os();
        std::env::split_paths(&path_os).any(|dir| {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return true;
            }
            #[cfg(windows)]
            {
                if dir.join(format!("{exe}.exe")).is_file()
                    || dir.join(format!("{exe}.cmd")).is_file()
                {
                    return true;
                }
            }
            false
        })
    }

    fn install_hint(self) -> &'static str {
        match self {
            Self::Rust => "Install it with rustup component add rust-analyzer rust-src",
            Self::Cpp => "Install clangd through LLVM or the macOS Command Line Tools",
            Self::Csharp => {
                "Install the .NET 10 runtime and the official roslyn-language-server .NET tool"
            }
            Self::K => "Install the Kense Labs K toolchain and make k available on PATH",
            Self::TypeScript => {
                "Install it with npm i -g typescript-language-server typescript"
            }
            Self::Python => "Install it with pip install basedpyright (or pyright)",
            Self::Go => "Install it with go install golang.org/x/tools/gopls@latest",
        }
    }

    fn command(self, workspace: &Path) -> Command {
        let mut command = Command::new(self.executable());
        if self == Self::Cpp {
            command.args(["--background-index", "--clang-tidy"]);
            let build = crate::cmake_project::build_directory(workspace);
            if workspace.join("CMakeLists.txt").is_file()
                && !workspace.join("compile_commands.json").is_file()
                && !workspace.join("build/compile_commands.json").is_file()
                && std::fs::create_dir_all(&build).is_ok()
            {
                let mut flag = std::ffi::OsString::from("--compile-commands-dir=");
                flag.push(build);
                command.arg(flag);
            }
        }
        if self == Self::Csharp {
            command.args([
                "--stdio",
                "--autoLoadProjects",
                "--telemetryLevel",
                "off",
                "--logLevel",
                "Error",
            ]);
            crate::dotnet_project::configure_app_host(&mut command);
        }
        if self == Self::K {
            command.arg("lsp");
        }
        if self == Self::TypeScript || self == Self::Python {
            command.arg("--stdio");
        }
        command
    }
}

#[derive(Clone, Debug)]
pub struct LanguageClient {
    sender: async_channel::Sender<CommandToServer>,
    pub(crate) document_symbols: bool,
    pub(crate) references: bool,
    pub(crate) rename: bool,
    pub(crate) prepare_rename: bool,
    pub(crate) formatting: bool,
    pub(crate) code_actions: bool,
    pub(crate) code_action_resolve: bool,
    pub(crate) signature_help: bool,
    pub(crate) inlay_hints: bool,
    pub(crate) workspace_symbol: bool,
    pub(crate) call_hierarchy: bool,
    pub(crate) type_hierarchy: bool,
    pub(crate) type_definition: bool,
    pub(crate) implementation: bool,
    pub(crate) folding_range: bool,
    pub(crate) document_color: bool,
    pub(crate) semantic_tokens_legend: Option<lsp_types::SemanticTokensLegend>,
}

#[derive(Clone, Debug)]
pub enum LanguageEvent {
    Ready {
        workspace: PathBuf,
        language: Language,
        client: LanguageClient,
    },
    Diagnostics {
        workspace: PathBuf,
        path: PathBuf,
        text: Arc<str>,
        items: Vec<lsp_types::Diagnostic>,
    },
    Stopped {
        workspace: PathBuf,
        language: Language,
        error: Option<String>,
    },
}

#[derive(Debug)]
enum CommandToServer {
    Sync {
        uri: Url,
        text: Arc<str>,
    },
    Saved {
        uri: Url,
    },
    Close {
        uri: Url,
    },
    ConfigureKEntry {
        path: PathBuf,
    },
    Request {
        documents: Vec<(Url, Arc<str>)>,
        temporary: Vec<(Url, Arc<str>)>,
        method: &'static str,
        params: Value,
        reply: oneshot::Sender<Result<Value>>,
    },
}

struct Document {
    text: Arc<str>,
    version: i32,
    diagnostics_dirty: bool,
}

struct DiagnosticRequest {
    uri: Url,
    version: i32,
    text: Arc<str>,
    deadline: Instant,
}

impl LanguageClient {
    pub(crate) fn stop(&self) {
        self.sender.close();
    }

    pub(crate) fn sync(&self, uri: Url, text: impl Into<Arc<str>>) {
        let _ = self.sender.try_send(CommandToServer::Sync {
            uri,
            text: text.into(),
        });
    }

    pub(crate) fn saved(&self, uri: Url) {
        let _ = self.sender.try_send(CommandToServer::Saved { uri });
    }

    pub(crate) fn close(&self, uri: Url) {
        let _ = self.sender.try_send(CommandToServer::Close { uri });
    }

    pub(crate) fn configure_k_entry(&self, path: PathBuf) {
        let _ = self
            .sender
            .try_send(CommandToServer::ConfigureKEntry { path });
    }

    pub(crate) async fn request_workspace(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<Value> {
        self.request_with_temporary_documents(Vec::new(), Vec::new(), method, params)
            .await
    }

    pub(crate) async fn request(
        &self,
        uri: Url,
        text: Arc<str>,
        method: &'static str,
        params: Value,
    ) -> Result<Value> {
        self.request_with_documents(vec![(uri, text)], method, params)
            .await
    }

    pub(crate) async fn request_with_documents(
        &self,
        documents: Vec<(Url, Arc<str>)>,
        method: &'static str,
        params: Value,
    ) -> Result<Value> {
        self.request_with_temporary_documents(documents, Vec::new(), method, params)
            .await
    }

    pub(crate) async fn request_with_temporary_documents(
        &self,
        documents: Vec<(Url, Arc<str>)>,
        temporary: Vec<(Url, Arc<str>)>,
        method: &'static str,
        params: Value,
    ) -> Result<Value> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(CommandToServer::Request {
                documents,
                temporary,
                method,
                params,
                reply,
            })
            .await
            .map_err(|_| anyhow!("Language server has stopped"))?;
        response.await.context("Language server did not answer")?
    }
}

pub(crate) fn start(
    workspace: PathBuf,
    language: Language,
    events: async_channel::Sender<KarBridgeEvent>,
) {
    tokio::spawn(async move {
        let error = run(&workspace, language, &events)
            .await
            .err()
            .map(|error| format!("{error:#}"));
        let _ = events
            .send(KarBridgeEvent::Language(LanguageEvent::Stopped {
                workspace,
                language,
                error,
            }))
            .await;
    });
}

async fn run(
    workspace: &Path,
    language: Language,
    events: &async_channel::Sender<KarBridgeEvent>,
) -> Result<()> {
    let uri = Url::from_directory_path(workspace)
        .map_err(|()| anyhow!("Invalid language server workspace path"))?;
    let name = workspace
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace");
    let folder = json!({"uri": uri.as_str(), "name": name});
    let initialization_options = (language == Language::K)
        .then(|| crate::ide_project::default_k_entry(workspace))
        .flatten()
        .map_or(Value::Null, |entry| json!({"entryFiles": [entry]}));
    let executable = language.executable();
    let mut child = language
        .command(workspace)
        .current_dir(workspace)
        .env("PATH", augmented_path_os())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Failed to start {executable}. {}", language.install_hint()))?;
    let mut writer = child
        .stdin
        .take()
        .context("Missing language server stdin")?;
    let mut reader = BufReader::new(
        child
            .stdout
            .take()
            .context("Missing language server stdout")?,
    );
    let (send_message, mut messages) = mpsc::channel(32);
    let read_task = tokio::spawn(async move {
        loop {
            match read_message(&mut reader).await {
                Ok(Some(value)) => {
                    if send_message.send(Ok(value)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = send_message.send(Err(error)).await;
                    break;
                }
            }
        }
    });

    let session = async {
        write_message(&mut writer, &request(0, "initialize", json!({
            "processId": std::process::id(),
            "rootUri": uri.as_str(),
            "workspaceFolders": [folder],
            "clientInfo": {"name": "Kwrok"},
            "initializationOptions": initialization_options,
            "capabilities": {
                "general": {"positionEncodings": ["utf-16"]},
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true,
                    "symbol": {"dynamicRegistration": false},
                    "diagnostics": {"refreshSupport": true},
                    "workspaceEdit": {"documentChanges": true},
                    "executeCommand": {"dynamicRegistration": false}
                },
                "textDocument": {
                    "completion": {
                        "completionItem": {
                            "snippetSupport": false,
                            "documentationFormat": ["markdown", "plaintext"],
                            "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]}
                        }
                    },
                    "definition": {"linkSupport": true},
                    "typeDefinition": {"linkSupport": true},
                    "implementation": {"linkSupport": true},
                    "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                    "references": {"dynamicRegistration": false},
                    "rename": {"dynamicRegistration": false, "prepareSupport": true},
                    "formatting": {"dynamicRegistration": false},
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "signatureHelp": {
                        "signatureInformation": {
                            "documentationFormat": ["markdown", "plaintext"],
                            "parameterInformation": {"labelOffsetSupport": true},
                            "activeParameterSupport": true
                        }
                    },
                    "codeAction": {
                        "dynamicRegistration": false,
                        "isPreferredSupport": true,
                        "resolveSupport": {"properties": ["edit", "command"]},
                        "codeActionLiteralSupport": {
                            "codeActionKind": {
                                "valueSet": [
                                    "", "quickfix", "refactor", "refactor.extract",
                                    "refactor.inline", "refactor.rewrite", "source",
                                    "source.organizeImports", "source.fixAll"
                                ]
                            }
                        }
                    },
                    "inlayHint": {"dynamicRegistration": false},
                    "callHierarchy": {"dynamicRegistration": false},
                    "typeHierarchy": {"dynamicRegistration": false},
                    "foldingRange": {"dynamicRegistration": false, "lineFoldingOnly": true},
                    "colorProvider": {"dynamicRegistration": false},
                    "semanticTokens": {
                        "requests": {"range": true, "full": false},
                        "tokenTypes": [
                            "namespace", "type", "class", "enum", "interface", "struct",
                            "typeParameter", "parameter", "variable", "property", "enumMember",
                            "event", "function", "method", "macro", "keyword", "modifier",
                            "comment", "string", "number", "regexp", "operator", "decorator"
                        ],
                        "tokenModifiers": [
                            "declaration", "definition", "readonly", "static", "deprecated",
                            "abstract", "async", "modification", "documentation", "defaultLibrary"
                        ],
                        "formats": ["relative"]
                    },
                    "publishDiagnostics": {"versionSupport": true},
                    "diagnostic": {"dynamicRegistration": false}
                }
            }
        }))).await?;
        let initialized = time::timeout(Duration::from_secs(20), async {
            loop {
                let message = messages.recv().await.context("Language server exited during startup")??;
                if message["id"] == 0 && message.get("method").is_none() {
                    return into_response(message);
                }
                if let Some(reply) = server_request(&message, &folder) {
                    write_message(&mut writer, &reply).await?;
                }
            }
        }).await.context("Timed out starting language server")??;
        let capabilities = &initialized["capabilities"];
        let supports = |name: &str| capabilities[name] == true || capabilities[name].is_object();
        let prepare_rename = capabilities["renameProvider"]
            .as_object()
            .and_then(|o| o.get("prepareProvider"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let code_action_resolve = capabilities["codeActionProvider"]
            .as_object()
            .and_then(|o| o.get("resolveProvider"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let semantic_tokens_legend = capabilities["semanticTokensProvider"]
            .as_object()
            .filter(|o| o.get("range").is_some_and(|r| r == &Value::Bool(true) || r.is_object()))
            .and_then(|o| o.get("legend"))
            .and_then(|l| serde_json::from_value::<lsp_types::SemanticTokensLegend>(l.clone()).ok());
        let diagnostics = capabilities["diagnosticProvider"].as_object();
        let diagnostic_identifier = diagnostics.and_then(|provider| provider.get("identifier")).and_then(Value::as_str);
        write_message(&mut writer, &notification("initialized", json!({}))).await?;

        let (sender, commands) = async_channel::bounded(32);
        events.send(KarBridgeEvent::Language(LanguageEvent::Ready {
            workspace: workspace.to_owned(), language, client: LanguageClient {
                sender,
                document_symbols: supports("documentSymbolProvider"),
                references: supports("referencesProvider"),
                rename: supports("renameProvider"),
                prepare_rename,
                formatting: supports("documentFormattingProvider"),
                code_actions: supports("codeActionProvider"),
                code_action_resolve,
                signature_help: supports("signatureHelpProvider"),
                inlay_hints: supports("inlayHintProvider"),
                workspace_symbol: supports("workspaceSymbolProvider"),
                call_hierarchy: supports("callHierarchyProvider"),
                type_hierarchy: supports("typeHierarchyProvider"),
                type_definition: supports("typeDefinitionProvider"),
                implementation: supports("implementationProvider"),
                folding_range: supports("foldingRangeProvider"),
                document_color: supports("colorProvider"),
                semantic_tokens_legend,
            },
        })).await.map_err(|_| anyhow!("The editor is closed"))?;

        let mut documents = HashMap::<Url, Document>::new();
        let mut temporary_documents = HashMap::<Url, usize>::new();
        let mut pending = HashMap::new();
        let mut diagnostic_requests = HashMap::<u64, DiagnosticRequest>::new();
        let mut next_id = 1;
        let mut timer = time::interval(if diagnostics.is_some() { Duration::from_millis(300) } else { Duration::from_secs(1) });
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = commands.recv() => {
                    match command {
                        Ok(CommandToServer::Sync { uri, text }) => {
                            temporary_documents.remove(&uri);
                            sync_document(&mut writer, &mut documents, language, uri, text).await?;
                        }
                        Ok(CommandToServer::Saved { uri }) => {
                            if documents.contains_key(&uri) {
                                write_message(&mut writer, &notification("textDocument/didSave", json!({"textDocument": {"uri": uri.as_str()}}))).await?;
                            }
                        }
                        Ok(CommandToServer::Close { uri }) => {
                            temporary_documents.remove(&uri);
                            if documents.remove(&uri).is_some() {
                                write_message(&mut writer, &notification("textDocument/didClose", json!({"textDocument": {"uri": uri.as_str()}}))).await?;
                            }
                        }
                        Ok(CommandToServer::ConfigureKEntry { path }) => {
                            write_message(&mut writer, &notification("workspace/didChangeConfiguration", json!({
                                "settings": {"klang": {"entryFiles": [path]}},
                            }))).await?;
                        }
                        Ok(CommandToServer::Request { documents: updates, temporary, method, params, reply }) => {
                            if reply.is_closed() { continue; }
                            for (uri, text) in updates {
                                temporary_documents.remove(&uri);
                                sync_document(&mut writer, &mut documents, language, uri, text).await?;
                            }
                            let mut borrowed = Vec::with_capacity(temporary.len());
                            let mut conflict = false;
                            for (uri, text) in temporary {
                                if !documents.contains_key(&uri) || temporary_documents.contains_key(&uri) {
                                    *temporary_documents.entry(uri.clone()).or_default() += 1;
                                    borrowed.push(uri.clone());
                                    sync_document(&mut writer, &mut documents, language, uri, text).await?;
                                } else if documents.get(&uri).is_some_and(|doc| doc.text != text) {
                                    conflict = true;
                                    break;
                                }
                            }
                            if conflict || reply.is_closed() {
                                release_temporary(&mut writer, &mut documents, &mut temporary_documents, borrowed).await?;
                                if conflict {
                                    let _ = reply.send(Err(anyhow!("A rename target was opened and edited. Preview again.")));
                                }
                                continue;
                            }
                            let id = next_id;
                            next_id += 1;
                            write_message(&mut writer, &request(id, method, params)).await?;
                            pending.insert(id, (reply, Instant::now() + Duration::from_secs(8), borrowed));
                        }
                        Err(_) => return Ok(()),
                    }
                }
                message = messages.recv() => {
                    let message = message.context("Language server exited")??;
                    if let Some(reply) = server_request(&message, &folder) {
                        write_message(&mut writer, &reply).await?;
                        if message["method"] == "workspace/diagnostic/refresh" {
                            for doc in documents.values_mut() {
                                doc.diagnostics_dirty = true;
                            }
                        }
                    } else if let Some(response_id) = message["id"].as_u64()
                        && let Some(request) = diagnostic_requests.remove(&response_id)
                    {
                        if let Some(doc) = documents.get(&request.uri)
                            && doc.version == request.version
                            && Arc::ptr_eq(&doc.text, &request.text)
                            && message["result"]["kind"] == "full"
                            && let Ok(items) = serde_json::from_value(message["result"]["items"].clone())
                            && let Ok(absolute) = request.uri.to_file_path()
                            && let Ok(path) = absolute.strip_prefix(workspace)
                        {
                            let _ = events.send(KarBridgeEvent::Language(LanguageEvent::Diagnostics {
                                workspace: workspace.to_owned(), path: path.to_owned(),
                                text: request.text, items,
                            })).await;
                        }
                    } else if let Some(response_id) = message["id"].as_u64()
                        && let Some((reply, _, borrowed)) = pending.remove(&response_id)
                    {
                        let result = match message["error"]["code"].as_i64() {
                            // Rust-analyzer cancels queries while its project snapshot changes.
                            Some(-32801 | -32800) => Ok(Value::Null),
                            _ => into_response(message),
                        };
                        release_temporary(&mut writer, &mut documents, &mut temporary_documents, borrowed).await?;
                        let _ = reply.send(result);
                    } else if message["method"] == "textDocument/publishDiagnostics"
                        && let Ok(params) = serde_json::from_value::<PublishDiagnosticsParams>(message["params"].clone())
                        && let Ok(resource) = Url::parse(params.uri.as_str())
                        && let Some(doc) = documents.get(&resource)
                        && params.version.is_none_or(|version| version == doc.version)
                        && let Ok(absolute) = resource.to_file_path()
                        && let Ok(path) = absolute.strip_prefix(workspace)
                    {
                        let _ = events.send(KarBridgeEvent::Language(LanguageEvent::Diagnostics {
                            workspace: workspace.to_owned(), path: path.to_owned(),
                            text: doc.text.clone(), items: params.diagnostics,
                        })).await;
                    }
                }
                _ = timer.tick() => {
                    let now = Instant::now();
                    let expired: Vec<_> = pending.iter().filter(|(_, (reply, deadline, _))| {
                        reply.is_closed() || *deadline <= now
                    }).map(|(id, _)| *id).collect();
                    for id in expired {
                        if let Some((_, _, borrowed)) = pending.remove(&id) {
                            release_temporary(&mut writer, &mut documents, &mut temporary_documents, borrowed).await?;
                        }
                    }
                    diagnostic_requests.retain(|_, request| request.deadline > now);
                    if diagnostics.is_some() {
                        for (uri, doc) in &mut documents {
                            if !doc.diagnostics_dirty || temporary_documents.contains_key(uri)
                                || diagnostic_requests.values().any(|pending| &pending.uri == uri) {
                                continue;
                            }
                            let id = next_id;
                            next_id += 1;
                            let mut params = json!({"textDocument": {"uri": uri.as_str()}});
                            if let Some(identifier) = diagnostic_identifier {
                                params["identifier"] = json!(identifier);
                            }
                            write_message(&mut writer, &request(id, "textDocument/diagnostic", params)).await?;
                            doc.diagnostics_dirty = false;
                            diagnostic_requests.insert(id, DiagnosticRequest {
                                uri: uri.clone(), version: doc.version, text: doc.text.clone(),
                                deadline: now + Duration::from_secs(10),
                            });
                        }
                    }
                }
            }
        }
    }.await;
    read_task.abort();
    let _ = child.kill().await;
    session
}

async fn release_temporary(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    documents: &mut HashMap<Url, Document>,
    temporary: &mut HashMap<Url, usize>,
    borrowed: Vec<Url>,
) -> Result<()> {
    for uri in borrowed {
        if let Some(count) = temporary.get_mut(&uri) {
            *count -= 1;
            if *count == 0 {
                temporary.remove(&uri);
                documents.remove(&uri);
                write_message(
                    writer,
                    &notification(
                        "textDocument/didClose",
                        json!({
                            "textDocument": {"uri": uri.as_str()},
                        }),
                    ),
                )
                .await?;
            }
        }
    }
    Ok(())
}

async fn sync_document(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    documents: &mut HashMap<Url, Document>,
    language: Language,
    uri: Url,
    text: Arc<str>,
) -> Result<()> {
    if let Some(doc) = documents.get_mut(&uri) {
        if doc.text != text {
            doc.version += 1;
            write_message(
                writer,
                &notification(
                    "textDocument/didChange",
                    json!({
                        "textDocument": {"uri": uri.as_str(), "version": doc.version},
                        "contentChanges": [{"text": &*text}],
                    }),
                ),
            )
            .await?;
            doc.text = text;
            doc.diagnostics_dirty = true;
        }
    } else {
        write_message(writer, &notification("textDocument/didOpen", json!({
            "textDocument": {"uri": uri.as_str(), "languageId": language.language_id(&uri), "version": 1, "text": &*text}
        }))).await?;
        documents.insert(
            uri,
            Document {
                text,
                version: 1,
                diagnostics_dirty: true,
            },
        );
    }
    Ok(())
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id": id, "method": method, "params": params})
}

fn notification(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "method":method, "params":params})
}

fn into_response(message: Value) -> Result<Value> {
    if let Some(error) = message.get("error") {
        Err(anyhow!(
            "{}",
            error["message"]
                .as_str()
                .unwrap_or("Language server request failed")
        ))
    } else {
        Ok(message["result"].clone())
    }
}

fn server_request(message: &Value, folder: &Value) -> Option<Value> {
    let method = message.get("method")?.as_str()?;
    let id = message.get("id")?;
    let result = match method {
        "workspace/configuration" => json!(
            message["params"]["items"]
                .as_array()?
                .iter()
                .map(|_| Value::Null)
                .collect::<Vec<_>>()
        ),
        "workspace/workspaceFolders" => json!([folder]),
        "window/workDoneProgress/create"
        | "workspace/diagnostic/refresh"
        | "client/registerCapability"
        | "client/unregisterCapability" => Value::Null,
        "workspace/applyEdit" => json!({"applied": false}),
        _ => {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not supported"}}),
            );
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires rust-analyzer and the Rust standard-library sources"]
    async fn live_rust_language_resolves_a_symbol_in_another_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let workspace = temp.path().canonicalize()?;
        std::fs::create_dir(workspace.join("src"))?;
        std::fs::write(
            workspace.join("Cargo.toml"),
            "[package]\nname = \"ide_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let source = "mod support;\nfn main() { support::answer(); }\n";
        let main = workspace.join("src/main.rs");
        let support = workspace.join("src/support.rs");
        std::fs::write(&main, source)?;
        std::fs::write(
            &support,
            "/// Cross-file answer.\npub fn answer() -> u32 { 42 }\n",
        )?;
        let uri = Url::from_file_path(&main).expect("temporary source URI");
        let destination = Url::from_file_path(&support).expect("temporary definition URI");
        let (events, incoming) = async_channel::unbounded();
        start(workspace, Language::Rust, events);
        let client = match time::timeout(Duration::from_secs(25), incoming.recv()).await?? {
            KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) => client,
            other => return Err(anyhow!("Unexpected startup event: {other:?}")),
        };
        let found = time::timeout(Duration::from_secs(25), async {
            loop {
                let reply = client.request(uri.clone(), Arc::from(source), "textDocument/definition", json!({
                    "textDocument": {"uri": uri.as_str()}, "position": {"line": 1, "character": 22},
                })).await?;
                if reply.to_string().contains(destination.as_str()) {
                    return Ok::<_, anyhow::Error>(());
                }
                time::sleep(Duration::from_millis(250)).await;
            }
        }).await;
        client.stop();
        found??;
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires the Kense Labs K toolchain"]
    async fn live_klang_lsp_resolves_imported_symbol_and_reports_errors() -> Result<()> {
        use crate::ide_navigation::{NavigationMode, navigate};

        let temp = tempfile::tempdir()?;
        let workspace = temp.path().canonicalize()?;
        let main = workspace.join("main.k");
        let helper = workspace.join("helper.k");
        let source =
            "import helper;\nfn main() { let n = helper::answer(); let p = helper::answer(); }\n";
        std::fs::write(&main, source)?;
        std::fs::write(&helper, "namespace helper;\nfn answer() -> i32 { 42 }\n")?;
        let uri = Url::from_file_path(main).expect("temporary source URI");
        let destination = Url::from_file_path(helper).expect("temporary definition URI");
        let (events, incoming) = async_channel::unbounded();
        start(workspace.clone(), Language::K, events);
        let client = match time::timeout(Duration::from_secs(10), incoming.recv()).await?? {
            KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) => client,
            other => return Err(anyhow!("Unexpected startup event: {other:?}")),
        };
        let reply = client
            .request(
                uri.clone(),
                Arc::from(source),
                "textDocument/definition",
                json!({
                    "textDocument": {"uri": uri.as_str()},
                    "position": {"line": 1, "character": 30},
                }),
            )
            .await?;
        anyhow::ensure!(
            reply.to_string().contains(destination.as_str()),
            "Unexpected K definition: {reply}"
        );
        let position = lsp_types::Position::new(1, 30);
        for mode in [NavigationMode::Outline, NavigationMode::References] {
            anyhow::ensure!(mode.supported(&client), "K did not advertise {mode:?}");
            let navigation = navigate(
                mode,
                client.clone(),
                workspace.clone(),
                "main.k".into(),
                uri.clone(),
                position,
                vec![
                    (uri.clone(), Arc::from(source)),
                    (
                        destination.clone(),
                        Arc::from(
                            "namespace helper;\n// unsaved note\nfn answer() -> i32 { 42 }\n",
                        ),
                    ),
                ],
            )
            .await?;
            match mode {
                NavigationMode::Outline => {
                    anyhow::ensure!(
                        navigation.items.iter().any(|item| {
                            item.label == "main"
                                && item.location.path == Path::new("main.k")
                                && item.location.line == 1
                                && item.location.column == 3
                        }),
                        "Unexpected outline: {navigation:?}"
                    );
                }
                NavigationMode::References => {
                    anyhow::ensure!(
                        navigation
                            .items
                            .iter()
                            .filter(|item| { item.location.path == Path::new("main.k") })
                            .count()
                            == 2,
                        "Unexpected references: {navigation:?}"
                    );
                    anyhow::ensure!(
                        navigation.items.iter().any(|item| {
                            item.location.path == Path::new("helper.k")
                                && item.location.line == 2
                                && item.label.contains("fn answer")
                        }),
                        "Expected a declaration in the unsaved helper: {navigation:?}"
                    );
                }
                _ => {}
            }
        }
        let changed = source.replace("answer()", "unknown_probe()");
        client.sync(uri, changed.clone());
        time::timeout(Duration::from_secs(8), async {
            loop {
                if let KarBridgeEvent::Language(LanguageEvent::Diagnostics { text, items, .. }) =
                    incoming.recv().await?
                    && &*text == changed
                    && items
                        .iter()
                        .any(|item| item.message.contains("unknown_probe"))
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .await??;
        client.stop();
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires .NET 10 and the official Roslyn language server"]
    async fn live_dotnet_roslyn_resolves_project_reference_and_pulls_diagnostics() -> Result<()> {
        use crate::dotnet_project;

        let temp = tempfile::tempdir()?;
        let workspace = temp.path().canonicalize()?;
        let app = workspace.join("App");
        let library = workspace.join("Shared");
        std::fs::create_dir(&app)?;
        std::fs::create_dir(&library)?;
        let program = app.join("Program.cs");
        let helper = library.join("Helper.cs");
        let source = "using Shared;\nclass Program {\n    static void Main() { int result = Helper.Answer(); }\n}\n";
        std::fs::write(&program, source)?;
        std::fs::write(
            &helper,
            "namespace Shared; public static class Helper { public static int Answer() => 42; }\n",
        )?;
        std::fs::write(
            app.join("App.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework><OutputType>Exe</OutputType></PropertyGroup><ItemGroup><ProjectReference Include="../Shared/Shared.csproj" /></ItemGroup></Project>"#,
        )?;
        std::fs::write(
            library.join("Shared.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
        )?;
        std::fs::write(
            workspace.join("Fixture.slnx"),
            r#"<Solution><Project Path="App/App.csproj" /><Project Path="Shared/Shared.csproj" /></Solution>"#,
        )?;
        dotnet_project::dotnet_output(&workspace, &["restore".into(), "Fixture.slnx".into()])
            .await?;
        let uri = Url::from_file_path(program).expect("source URI");
        let destination = Url::from_file_path(helper).expect("definition URI");
        let (events, incoming) = async_channel::unbounded();
        start(workspace, Language::Csharp, events);
        let client = match time::timeout(Duration::from_secs(20), incoming.recv()).await?? {
            KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) => client,
            other => return Err(anyhow!("Unexpected startup event: {other:?}")),
        };
        let position = source.lines().nth(2).unwrap().find("Answer").unwrap();
        time::timeout(Duration::from_secs(45), async {
            loop {
                let reply = client
                    .request(
                        uri.clone(),
                        Arc::from(source),
                        "textDocument/definition",
                        json!({
                            "textDocument": {"uri": uri.as_str()},
                            "position": {"line": 2, "character": position},
                        }),
                    )
                    .await?;
                if reply.to_string().contains(destination.as_str()) {
                    return Ok::<_, anyhow::Error>(());
                }
                time::sleep(Duration::from_millis(300)).await;
            }
        })
        .await
        .context("Roslyn did not resolve the project reference")??;
        let changed = source.replace("Helper.Answer()", "MissingProbe");
        client.sync(uri, changed.clone());
        time::timeout(Duration::from_secs(15), async {
            loop {
                if let KarBridgeEvent::Language(LanguageEvent::Diagnostics { text, items, .. }) =
                    incoming.recv().await?
                    && &*text == changed
                    && items
                        .iter()
                        .any(|item| item.message.contains("MissingProbe"))
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .await
        .context("Roslyn did not publish pulled diagnostics for the changed document")??;
        client.stop();
        Ok(())
    }
}
