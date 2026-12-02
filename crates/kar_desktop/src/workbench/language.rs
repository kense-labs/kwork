//! Language server features in source tabs.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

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
    ide_language::{Language, LanguageClient, LanguageEvent},
    kar_bridge::KarCommand,
};

pub(super) fn register_csharp_grammar() {
    use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};

    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| {
        LanguageRegistry::singleton().register(
            "csharp",
            &GrammarConfig::new(
                "csharp",
                tree_sitter_c_sharp::LANGUAGE.into(),
                Vec::new(),
                tree_sitter_c_sharp::HIGHLIGHTS_QUERY,
                "",
                "",
            ),
        );
    });
}

pub(super) enum LanguageState {
    Starting,
    Ready(LanguageClient),
    Stopping,
}

struct DocumentFeatures {
    client: LanguageClient,
    uri: Url,
}

impl DocumentFeatures {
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

impl CompletionProvider for DocumentFeatures {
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

impl HoverProvider for DocumentFeatures {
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

impl DefinitionProvider for DocumentFeatures {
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

impl KarWorkbench {
    pub(super) fn language_document(&self, key: &SourceKey) -> Option<(LanguageClient, Url)> {
        let language = Language::for_path(&key.1)?;
        let uri = Url::from_file_path(key.0.join(&key.1)).ok()?;
        match self.language_servers.get(&(key.0.clone(), language)) {
            Some(LanguageState::Ready(client)) => Some((client.clone(), uri)),
            _ => None,
        }
    }

    pub(crate) fn language_button(&self, path: &Path) -> Option<(&'static str, bool, Language)> {
        let language = Language::for_path(path)?;
        let loc = self.ui_locale;
        let state = self
            .language_servers
            .get(&(self.panel_workspace.clone(), language));
        let (label, busy) = match state {
            Some(LanguageState::Starting) => (
                loc.pick("正在启动语言服务…", "Starting language server…"),
                true,
            ),
            Some(LanguageState::Stopping) => (
                loc.pick("正在停止语言服务…", "Stopping language server…"),
                true,
            ),
            Some(LanguageState::Ready(_)) => (
                match language {
                    Language::Rust => loc.pick("停止 Rust 语言服务", "Stop Rust language server"),
                    Language::Cpp => loc.pick("停止 C/C++ 语言服务", "Stop C/C++ language server"),
                    Language::Csharp => loc.pick("停止 C# 语言服务", "Stop the C# language server"),
                    Language::K => loc.pick("停止 K 语言服务", "Stop K language server"),
                },
                false,
            ),
            None => (
                match language {
                    Language::Rust => loc.pick(
                        "为此工作区启用 Rust 语言服务",
                        "Enable Rust language features for this workspace",
                    ),
                    Language::Cpp => loc.pick(
                        "为此工作区启用 C/C++ 语言服务",
                        "Enable C/C++ language features for this workspace",
                    ),
                    Language::Csharp => loc.pick(
                        "为此工作区启用 C# 语言服务",
                        "Enable C# language features for this workspace",
                    ),
                    Language::K => loc.pick(
                        "为此工作区启用 K 语言服务",
                        "Enable K language features for this workspace",
                    ),
                },
                false,
            ),
        };
        Some((label, busy, language))
    }

    pub(crate) fn toggle_language(&mut self, language: Language, cx: &mut Context<Self>) {
        let workspace = self.panel_workspace.clone();
        let key = (workspace.clone(), language);
        let loc = self.ui_locale;
        match self.language_servers.get(&key) {
            None if language == Language::Rust && !workspace.join("Cargo.toml").is_file() => {
                self.notify_warning(
                    loc.pick(
                        "当前工作区没有 Cargo.toml。",
                        "This workspace has no Cargo.toml.",
                    ),
                    cx,
                );
            }
            None => {
                self.language_servers.insert(key, LanguageState::Starting);
                self.bridge.send(KarCommand::StartLanguageServer {
                    workspace,
                    language,
                });
                cx.notify();
            }
            Some(LanguageState::Ready(client)) => {
                client.stop();
                self.language_servers.insert(key, LanguageState::Stopping);
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn connect_language_document(
        &mut self,
        key: &SourceKey,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let Some((client, uri)) = self.language_document(key) else {
            return;
        };
        let features = Rc::new(DocumentFeatures { client, uri });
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

    pub(super) fn sync_language_document(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let Some((client, uri)) = self.language_document(key) else {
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

    pub(super) fn language_source_did_save(&self, key: &SourceKey) {
        if let Some((client, uri)) = self.language_document(key) {
            client.saved(uri);
        }
    }

    pub(super) fn language_source_did_close(&self, key: &SourceKey) {
        if let Some((client, uri)) = self.language_document(key) {
            client.close(uri);
        }
    }

    pub(super) fn configure_k_language_entry(&self, root: &Path, path: PathBuf) {
        if let Some(LanguageState::Ready(client)) =
            self.language_servers.get(&(root.to_owned(), Language::K))
        {
            client.configure_k_entry(path);
        }
    }

    pub(super) fn on_language(&mut self, event: LanguageEvent, cx: &mut Context<Self>) {
        match event {
            LanguageEvent::Ready {
                workspace,
                language,
                client,
            } => {
                if language == Language::K
                    && let Some(entry) = self.configured_k_entry(&workspace)
                {
                    client.configure_k_entry(entry);
                }
                self.language_servers
                    .insert((workspace.clone(), language), LanguageState::Ready(client));
                let open: Vec<_> = self
                    .source_documents
                    .iter()
                    .filter(|((root, path), _)| {
                        root == &workspace && Language::for_path(path) == Some(language)
                    })
                    .map(|(key, doc)| (key.clone(), doc.editor.clone()))
                    .collect();
                for (key, editor) in open {
                    self.connect_language_document(&key, &editor, cx);
                }
                self.code_navigation_server_changed(&workspace, language, cx);
                cx.notify();
            }
            LanguageEvent::Diagnostics {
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
            LanguageEvent::Stopped {
                workspace,
                language,
                error,
            } => {
                self.language_servers.remove(&(workspace.clone(), language));
                for (key, document) in &mut self.source_documents {
                    if key.0 == workspace && Language::for_path(&key.1) == Some(language) {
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
                self.code_navigation_server_changed(&workspace, language, cx);
                cx.notify();
            }
        }
    }
}
