//! Rust language features in source tabs.

use std::{path::Path, rc::Rc, sync::Arc, time::Duration};

use anyhow::Result;
use gpui::*;
use gpui_kit::{
    base::input::Diagnostic as EditorDiagnostic,
    component::input::{
        CompletionProvider, DefinitionProvider, EditorState, HoverProvider, Rope, RopeExt,
    },
};
use lsp_types::{
    CompletionContext, CompletionResponse, GotoDefinitionResponse, Hover, Location, LocationLink,
};
use serde_json::{Value, json};
use url::Url;

use super::{KarWorkbench, SourceLocation, source::SourceKey};
use crate::{
    kar_bridge::KarCommand,
    rust_language::{RustLanguageClient, RustLanguageEvent},
};

pub(super) enum RustLanguageState {
    Starting,
    Ready(RustLanguageClient),
    Stopping,
}

struct RustDocumentFeatures {
    client: RustLanguageClient,
    uri: Url,
}

impl RustDocumentFeatures {
    fn position_params(&self, text: &Rope, offset: usize) -> Value {
        json!({
            "textDocument": {"uri": self.uri.as_str()},
            "position": text.offset_to_position(offset),
        })
    }

    fn request<T: Send + 'static>(
        &self,
        text: &Rope,
        method: &'static str,
        params: Value,
        parse: impl FnOnce(Value) -> Result<T> + Send + 'static,
        cx: &App,
    ) -> Task<Result<T>> {
        let client = self.client.clone();
        let source = Arc::<str>::from(text.to_string());
        let uri = self.uri.clone();
        cx.background_spawn(
            async move { parse(client.request(uri, source, method, params).await?) },
        )
    }
}

impl CompletionProvider for RustDocumentFeatures {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let mut params = self.position_params(text, offset);
        params["context"] = json!(trigger);
        self.request(
            text,
            "textDocument/completion",
            params,
            |value| {
                if value.is_null() {
                    Ok(CompletionResponse::Array(Vec::new()))
                } else {
                    Ok(serde_json::from_value(value)?)
                }
            },
            cx,
        )
    }

    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':'))
    }
}

impl HoverProvider for RustDocumentFeatures {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        self.request(
            text,
            "textDocument/hover",
            self.position_params(text, offset),
            |value| Ok(serde_json::from_value(value)?),
            cx,
        )
    }
}

fn location_link(location: Location) -> LocationLink {
    LocationLink {
        origin_selection_range: None,
        target_uri: location.uri,
        target_range: location.range,
        target_selection_range: location.range,
    }
}

impl DefinitionProvider for RustDocumentFeatures {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        self.request(
            text,
            "textDocument/definition",
            self.position_params(text, offset),
            |value| {
                Ok(
                    match serde_json::from_value::<Option<GotoDefinitionResponse>>(value)? {
                        None => Vec::new(),
                        Some(GotoDefinitionResponse::Scalar(location)) => {
                            vec![location_link(location)]
                        }
                        Some(GotoDefinitionResponse::Array(locations)) => {
                            locations.into_iter().map(location_link).collect()
                        }
                        Some(GotoDefinitionResponse::Link(links)) => links,
                    },
                )
            },
            cx,
        )
    }
}

fn rust_document_uri(key: &SourceKey) -> Option<Url> {
    (key.1.extension().and_then(|ext| ext.to_str()) == Some("rs"))
        .then(|| Url::from_file_path(key.0.join(&key.1)).ok())
        .flatten()
}

impl KarWorkbench {
    fn rust_client(&self, workspace: &Path) -> Option<RustLanguageClient> {
        match self.rust_language_servers.get(workspace) {
            Some(RustLanguageState::Ready(client)) => Some(client.clone()),
            _ => None,
        }
    }

    pub(crate) fn rust_language_button(&self, path: &Path) -> Option<(&'static str, bool)> {
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            return None;
        }
        let loc = self.ui_locale;
        Some(
            match self.rust_language_servers.get(&self.panel_workspace) {
                None => (
                    loc.pick(
                        "为此工作区启用 Rust 语言服务",
                        "Enable Rust language features for this workspace",
                    ),
                    false,
                ),
                Some(RustLanguageState::Starting) => (
                    loc.pick("正在启动 Rust 语言服务…", "Starting Rust language server…"),
                    true,
                ),
                Some(RustLanguageState::Ready(_)) => (
                    loc.pick("停止 Rust 语言服务", "Stop Rust language server"),
                    false,
                ),
                Some(RustLanguageState::Stopping) => (
                    loc.pick("正在停止 Rust 语言服务…", "Stopping Rust language server…"),
                    true,
                ),
            },
        )
    }

    pub(crate) fn toggle_rust_language(&mut self, cx: &mut Context<Self>) {
        let workspace = self.panel_workspace.clone();
        let loc = self.ui_locale;
        match self.rust_language_servers.get(&workspace) {
            None if workspace.join("Cargo.toml").is_file() => {
                self.rust_language_servers
                    .insert(workspace.clone(), RustLanguageState::Starting);
                self.bridge
                    .send(KarCommand::StartRustLanguageServer { workspace });
                cx.notify();
            }
            None => self.notify_warning(
                loc.pick(
                    "当前工作区没有 Cargo.toml。",
                    "This workspace has no Cargo.toml.",
                ),
                cx,
            ),
            Some(RustLanguageState::Ready(client)) => {
                client.stop();
                self.rust_language_servers
                    .insert(workspace, RustLanguageState::Stopping);
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn connect_rust_document(
        &mut self,
        key: &SourceKey,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(uri)) = (self.rust_client(&key.0), rust_document_uri(key)) else {
            return;
        };
        let features = Rc::new(RustDocumentFeatures { client, uri });
        let weak = cx.weak_entity();
        let root = key.0.clone();
        editor.update(cx, |state, _| {
            let lsp = state.lsp_mut();
            lsp.completion_provider = Some(features.clone());
            lsp.hover_provider = Some(features.clone());
            lsp.definition_provider = Some(features.clone());
            lsp.show_document = Some(Rc::new(move |request, window, cx| {
                let destination = Url::parse(request.uri.as_str())
                    .ok()
                    .and_then(|url| url.to_file_path().ok())
                    .and_then(|absolute| absolute.strip_prefix(&root).ok().map(Path::to_owned));
                let weak = weak.clone();
                let root = root.clone();
                let position = request.selection.unwrap_or_default().start;
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.panel_workspace != root {
                            return;
                        }
                        if let Some(path) = destination {
                            this.open_source_at(
                                SourceLocation {
                                    path,
                                    line: position.line as usize,
                                    column: position.character as usize,
                                    utf16_column: true,
                                },
                                window,
                                cx,
                            );
                        } else {
                            this.notify_toast(
                                this.ui_locale.pick(
                                    "定义位于当前工作区之外。",
                                    "The definition is outside this workspace.",
                                ),
                                cx,
                            );
                        }
                    });
                });
                true
            }));
        });
        features
            .client
            .sync(features.uri.clone(), editor.read(cx).value().to_string());
    }

    pub(super) fn sync_rust_document(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let (Some(client), Some(uri)) = (self.rust_client(&key.0), rust_document_uri(key)) else {
            return;
        };
        let Some(document) = self.source_documents.get_mut(key) else {
            return;
        };
        let editor = document.editor.downgrade();
        document.language_sync = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(125))
                .await;
            let _ = editor.update(cx, |state, _| client.sync(uri, state.value().to_string()));
        }));
    }

    pub(super) fn rust_source_did_save(&self, key: &SourceKey) {
        if let (Some(client), Some(uri)) = (self.rust_client(&key.0), rust_document_uri(key)) {
            client.saved(uri);
        }
    }

    pub(super) fn rust_source_did_close(&self, key: &SourceKey) {
        if let (Some(client), Some(uri)) = (self.rust_client(&key.0), rust_document_uri(key)) {
            client.close(uri);
        }
    }

    pub(super) fn on_rust_language(&mut self, event: RustLanguageEvent, cx: &mut Context<Self>) {
        match event {
            RustLanguageEvent::Ready { workspace, client } => {
                self.rust_language_servers
                    .insert(workspace.clone(), RustLanguageState::Ready(client));
                let open: Vec<_> = self
                    .source_documents
                    .iter()
                    .filter(|((root, _), _)| root == &workspace)
                    .map(|(key, doc)| (key.clone(), doc.editor.clone()))
                    .collect();
                for (key, editor) in open {
                    self.connect_rust_document(&key, &editor, cx);
                }
                cx.notify();
            }
            RustLanguageEvent::Diagnostics {
                workspace,
                path,
                text,
                items,
            } => {
                if let Some(document) = self.source_documents.get(&(workspace, path)) {
                    document.editor.update(cx, |editor, cx| {
                        let rope = editor.text();
                        if !rope.bytes().eq(text.bytes()) {
                            return;
                        }
                        let rope = rope.clone();
                        if let Some(diagnostics) = editor.diagnostics_mut() {
                            diagnostics.reset(&rope);
                            for item in items {
                                let mut diagnostic = EditorDiagnostic::new(
                                    item.range.start..item.range.end,
                                    item.message,
                                );
                                if let Some(severity) = item.severity {
                                    diagnostic = diagnostic.with_severity(severity);
                                }
                                diagnostics.push(diagnostic);
                            }
                        }
                        cx.notify();
                    });
                }
            }
            RustLanguageEvent::Stopped { workspace, error } => {
                self.rust_language_servers.remove(&workspace);
                for (key, document) in &mut self.source_documents {
                    if key.0 == workspace && rust_document_uri(key).is_some() {
                        document.language_sync.take();
                        document.editor.update(cx, |editor, cx| {
                            let lsp = editor.lsp_mut();
                            lsp.completion_provider = None;
                            lsp.hover_provider = None;
                            lsp.definition_provider = None;
                            lsp.show_document = None;
                            if let Some(diagnostics) = editor.diagnostics_mut() {
                                diagnostics.clear();
                            }
                            cx.notify();
                        });
                    }
                }
                if let Some(error) = error {
                    self.notify_warning(error, cx);
                }
                cx.notify();
            }
        }
    }
}
