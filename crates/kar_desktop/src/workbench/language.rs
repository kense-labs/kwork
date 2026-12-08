//! Language server & hybrid local-index IntelliSense features in source tabs:
//! - Hybrid LSP + WorkspaceIndex + Plugin Snippets completion (`CompletionProvider` + `resolve`)
//! - Debug DataTips + LSP + Local Index hover (`HoverProvider` + keyboard trigger)
//! - Hybrid LSP + Local Index go-to-definition (`DefinitionProvider` + `typeDefinition` + `implementation`)
//! - LSP + built-in KDE refactoring Code Actions / Quick Fix (`CodeActionProvider`)
//! - Caret-anchored Signature Help (`textDocument/signatureHelp` + local fallback)
//! - Viewport Inlay Hints (`textDocument/inlayHint` + local heuristic fallback)
//! - LSP Folding Ranges (`textDocument/foldingRange`), Document Colors, Semantic Tokens
//! - Auto-start installed LSP servers respecting IDE Extension toggles

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use gpui::*;
use gpui_kit::component::input::{
    CodeActionProvider, CompletionMenuOptions, CompletionProvider, DefinitionProvider,
    DocumentColorProvider, DocumentRangeSemanticTokensProvider, EditorState, FoldRange,
    HoverProvider, Rope, RopeExt, highlight_characters,
};
use lsp_types::{
    CodeAction, CodeActionContext, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    ColorInformation, Command as LspCommand, CompletionContext, CompletionResponse,
    Diagnostic as LspDiagnostic, DiagnosticSeverity as LspDiagnosticSeverity,
    FoldingRange, GotoDefinitionResponse, Hover, HoverContents, InlayHint, InlayHintLabel,
    Location, LocationLink, MarkupContent, MarkupKind, Position, Range as LspRange,
    SemanticTokens, SemanticTokensLegend, SignatureHelp, SignatureInformation,
    TextDocumentIdentifier, WorkspaceEdit,
};
use serde_json::{Value, json};
use url::Url;

use super::{KarWorkbench, SourceLocation, source::SourceKey};
use crate::{
    ide_index::{self, PluginSnippetEntry, WorkspaceIndex},
    ide_language::{Language, LanguageClient, LanguageEvent},
    ide_plugins,
    kar_bridge::KarCommand,
};

pub(super) enum LanguageState {
    Starting,
    Ready(LanguageClient),
    Stopping,
}

#[derive(Clone, Debug)]
pub(crate) struct SignatureHelpPopup {
    pub key: SourceKey,
    pub signatures: Vec<SignatureInformation>,
    pub active_signature: usize,
    pub active_parameter: Option<usize>,
}

impl SignatureHelpPopup {
    pub fn current(&self) -> Option<&SignatureInformation> {
        self.signatures
            .get(self.active_signature)
            .or_else(|| self.signatures.first())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlayHintBadge {
    /// 0-based line number.
    pub line: usize,
    pub label: String,
    pub is_type: bool,
}

struct DocumentFeatures {
    client: Option<LanguageClient>,
    uri: Url,
    workspace: PathBuf,
    rel_path: PathBuf,
    language_id: String,
    workbench: WeakEntity<KarWorkbench>,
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
        client: LanguageClient,
        text: &Rope,
        method: &'static str,
        params: Value,
        parse: impl FnOnce(Value) -> Result<T> + Send + 'static,
        cx: &App,
    ) -> Task<Result<T>> {
        let source = Arc::<str>::from(text.to_string());
        let uri = self.uri.clone();
        cx.background_spawn(
            async move { parse(client.request(uri, source, method, params).await?) },
        )
    }

    fn snapshot_index_and_snippets(&self, cx: &App) -> (Arc<WorkspaceIndex>, Vec<PluginSnippetEntry>) {
        self.workbench
            .read_with(cx, |wb, _| {
                let snippets = ide_plugins::collect_active_snippets(
                    &wb.ide_plugin_manifests,
                    &wb.prefs.ide_disabled_plugins,
                );
                (wb.workspace_index.clone(), snippets)
            })
            .unwrap_or_else(|_| (Arc::new(WorkspaceIndex::default()), ide_index::builtin_snippets()))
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
        let source_str = text.to_string();
        let (_, prefix) = ide_index::identifier_prefix_at(&source_str, offset);
        let (index, snippets) = self.snapshot_index_and_snippets(cx);
        let lang_id = self.language_id.clone();
        let plugin_comp_snapshot = self
            .workbench
            .read_with(cx, |wb, _| {
                let has_comp_hook = wb.ide_plugin_manifests.iter().any(|p| {
                    !wb.prefs.ide_disabled_plugins.contains(&p.id)
                        && p.entrypoint.is_some()
                        && p.hooks.iter().any(|h| h == "completions")
                });
                has_comp_hook.then(|| {
                    (
                        wb.config.chat_dir.clone(),
                        wb.ide_plugin_manifests.clone(),
                        wb.prefs.ide_disabled_plugins.clone(),
                        wb.effective_workspace_dir(),
                    )
                })
            })
            .ok()
            .flatten();
        let rel_path_str = self.rel_path.to_string_lossy().into_owned();
        let cursor_pos = text.offset_to_position(offset);
        let prefix_for_plugin = prefix.clone();
        let source_for_plugin = source_str.clone();

        let merge_plugin_completions = move |items: &mut Vec<lsp_types::CompletionItem>,
                                             seen: &mut std::collections::HashSet<String>| {
            if let Some((chat_dir, manifests, disabled, ws)) = plugin_comp_snapshot {
                let req = crate::ide_plugin_runtime::PluginHookRequest {
                    hook: "completions".into(),
                    workspace: ws.display().to_string(),
                    file: Some(rel_path_str),
                    content: Some(source_for_plugin),
                    prefix: Some(prefix_for_plugin),
                    line: Some(cursor_pos.line as usize),
                };
                let (responses, _logs) = crate::ide_plugin_runtime::dispatch_plugins_for_hook(
                    &chat_dir,
                    &manifests,
                    &disabled,
                    &req,
                );
                for r in responses {
                    for comp in r.completions {
                        if seen.insert(comp.label.clone()) {
                            items.push(lsp_types::CompletionItem {
                                label: comp.label.clone(),
                                detail: (!comp.detail.is_empty()).then_some(comp.detail),
                                insert_text: comp.insert_text.or(Some(comp.label)),
                                kind: Some(lsp_types::CompletionItemKind::SNIPPET),
                                ..Default::default()
                            });
                        }
                    }
                }
            }
        };

        if let Some(client) = self.client.clone() {
            let mut params = self.position_params(text, offset);
            params["context"] = json!(trigger);
            let uri = self.uri.clone();
            let source_arc = Arc::<str>::from(source_str.clone());
            cx.background_spawn(async move {
                let lsp_items = match client
                    .request(uri, source_arc, "textDocument/completion", params)
                    .await
                {
                    Ok(value) if !value.is_null() => {
                        match serde_json::from_value::<CompletionResponse>(value) {
                            Ok(CompletionResponse::Array(items)) => items,
                            Ok(CompletionResponse::List(list)) => list.items,
                            Err(_) => Vec::new(),
                        }
                    }
                    _ => Vec::new(),
                };
                let mut merged = Vec::with_capacity(lsp_items.len() + 16);
                let mut seen = std::collections::HashSet::new();
                for mut item in lsp_items {
                    if item.insert_text_format == Some(lsp_types::InsertTextFormat::SNIPPET) {
                        if let Some(insert) = item.insert_text.as_deref()
                            && insert.contains('$')
                        {
                            item.insert_text = Some(ide_index::strip_snippet_placeholders(insert));
                        }
                        if let Some(text_edit) = item.text_edit.as_mut() {
                            match text_edit {
                                lsp_types::CompletionTextEdit::Edit(te) if te.new_text.contains('$') => {
                                    te.new_text = ide_index::strip_snippet_placeholders(&te.new_text);
                                }
                                lsp_types::CompletionTextEdit::InsertAndReplace(ir)
                                    if ir.new_text.contains('$') =>
                                {
                                    ir.new_text = ide_index::strip_snippet_placeholders(&ir.new_text);
                                }
                                _ => {}
                            }
                        }
                        item.insert_text_format = Some(lsp_types::InsertTextFormat::PLAIN_TEXT);
                    }
                    seen.insert(item.label.clone());
                    merged.push(item);
                }
                // Merge matching plugin/built-in snippets (or full local fallback if LSP returned empty).
                let local_limit = if merged.is_empty() { 48 } else { 12 };
                for item in index.local_completions(&source_str, &prefix, &lang_id, &snippets, local_limit) {
                    let is_snippet = item.kind == Some(lsp_types::CompletionItemKind::SNIPPET);
                    if (merged.is_empty() || is_snippet) && seen.insert(item.label.clone()) {
                        merged.push(item);
                    }
                }
                merge_plugin_completions(&mut merged, &mut seen);
                Ok(CompletionResponse::Array(merged))
            })
        } else {
            cx.background_spawn(async move {
                let mut items =
                    index.local_completions(&source_str, &prefix, &lang_id, &snippets, 48);
                let mut seen: std::collections::HashSet<String> =
                    items.iter().map(|i| i.label.clone()).collect();
                merge_plugin_completions(&mut items, &mut seen);
                Ok(CompletionResponse::Array(items))
            })
        }
    }

    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        inserted
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':' | '>' | '/' | '@'))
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
        // Never spawn editor hover popovers while any modal, dialog, or menu is open.
        let overlay_open = self
            .workbench
            .read_with(cx, |wb, cx| {
                wb.any_ide_modal_open() || wb.open_menu.is_some() || wb.any_dialog_open(cx)
            })
            .unwrap_or(false);
        if overlay_open {
            return Task::ready(Ok(None));
        }
        let source_str = text.to_string();
        // 1. Visual Studio DataTips: when debugging and paused, evaluate the hovered expression!
        let debug_probe = self
            .workbench
            .read_with(cx, |wb, _| wb.debug_hover_target())
            .ok()
            .flatten();
        if let Some((control, frame_id)) = debug_probe
            && let Some((expr_range, expr)) = debug_expression_at(&source_str, offset)
        {
            let lsp_range = LspRange::new(
                text.offset_to_position(expr_range.start),
                text.offset_to_position(expr_range.end),
            );
            return cx.background_spawn(async move {
                if let Ok(Some(eval)) = control.evaluate_inline(frame_id, expr.clone(), "hover").await {
                    let type_suffix = eval
                        .type_name
                        .as_deref()
                        .filter(|t| !t.is_empty())
                        .map(|t| format!(": `{t}`"))
                        .unwrap_or_default();
                    let mem_line = eval
                        .memory_reference
                        .as_deref()
                        .map(|m| format!("\n\nMemory: `{m}`"))
                        .unwrap_or_default();
                    let md = format!(
                        "**Debug DataTip** · `{expr}`{type_suffix}\n\n```\n{}\n```{mem_line}",
                        eval.result
                    );
                    return Ok(Some(Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: md,
                        }),
                        range: Some(lsp_range),
                    }));
                }
                Ok(None)
            });
        }

        // 2. LSP textDocument/hover with local WorkspaceIndex fallback.
        let (index, _) = self.snapshot_index_and_snippets(cx);
        let lang_id = self.language_id.clone();
        let word_info = ide_index::identifier_at(&source_str, offset);
        let word_range = word_info.as_ref().map(|(r, _)| {
            LspRange::new(
                text.offset_to_position(r.start),
                text.offset_to_position(r.end),
            )
        });
        let word_name = word_info.map(|(_, w)| w);

        if let Some(client) = self.client.clone() {
            let params = self.position_params(text, offset);
            let uri = self.uri.clone();
            let source_arc = Arc::<str>::from(source_str);
            cx.background_spawn(async move {
                if let Ok(val) = client
                    .request(uri, source_arc, "textDocument/hover", params)
                    .await
                    && let Ok(Some(hover)) = serde_json::from_value::<Option<Hover>>(val)
                {
                    return Ok(Some(hover));
                }
                if let Some(word) = word_name
                    && let Some(md) = index.local_hover_markdown(&word, &lang_id)
                {
                    return Ok(Some(Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: md,
                        }),
                        range: word_range,
                    }));
                }
                Ok(None)
            })
        } else {
            cx.background_spawn(async move {
                if let Some(word) = word_name
                    && let Some(md) = index.local_hover_markdown(&word, &lang_id)
                {
                    return Ok(Some(Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: md,
                        }),
                        range: word_range,
                    }));
                }
                Ok(None)
            })
        }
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
        let source_str = text.to_string();
        let (index, _) = self.snapshot_index_and_snippets(cx);
        let word = ide_index::identifier_at(&source_str, offset).map(|(_, w)| w);
        let root = self.workspace.clone();

        if let Some(client) = self.client.clone() {
            let params = self.position_params(text, offset);
            let uri = self.uri.clone();
            let source_arc = Arc::<str>::from(source_str);
            cx.background_spawn(async move {
                if let Ok(value) = client
                    .request(uri, source_arc, "textDocument/definition", params)
                    .await
                    && let Ok(Some(resp)) =
                        serde_json::from_value::<Option<GotoDefinitionResponse>>(value)
                {
                    let links = match resp {
                        GotoDefinitionResponse::Scalar(loc) => vec![location_link(loc)],
                        GotoDefinitionResponse::Array(locs) => {
                            locs.into_iter().map(location_link).collect()
                        }
                        GotoDefinitionResponse::Link(links) => links,
                    };
                    if !links.is_empty() {
                        return Ok(links);
                    }
                }
                Ok(local_definition_links(&index, &root, word.as_deref()))
            })
        } else {
            cx.background_spawn(async move {
                Ok(local_definition_links(&index, &root, word.as_deref()))
            })
        }
    }
}

fn local_definition_links(
    index: &WorkspaceIndex,
    root: &Path,
    word: Option<&str>,
) -> Vec<LocationLink> {
    let Some(word) = word else {
        return Vec::new();
    };
    index
        .definitions_by_name(word)
        .into_iter()
        .take(8)
        .filter_map(|sym| {
            let url = Url::from_file_path(root.join(&sym.rel_path)).ok()?;
            let uri: lsp_types::Uri = url.as_str().parse().ok()?;
            let pos = Position::new(sym.line as u32, sym.column as u32);
            let range = LspRange::new(pos, pos);
            Some(LocationLink {
                origin_selection_range: None,
                target_uri: uri,
                target_range: range,
                target_selection_range: range,
            })
        })
        .collect()
}

impl CodeActionProvider for DocumentFeatures {
    fn id(&self) -> SharedString {
        "kde.code_actions".into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let (text_rope, lsp_range, overlapping_diags) = state.read_with(cx, |editor, _| {
            let rope = editor.text().clone();
            let start = rope.offset_to_position(range.start);
            let end = rope.offset_to_position(range.end);
            let lsp_range = LspRange::new(start, end);
            let mut diags = Vec::new();
            if let Some(set) = editor.diagnostics() {
                for entry in set.iter() {
                    if entry.range.start <= range.end && entry.range.end >= range.start {
                        let severity = match entry.severity {
                            gpui_kit::base::input::DiagnosticSeverity::Error => {
                                Some(LspDiagnosticSeverity::ERROR)
                            }
                            gpui_kit::base::input::DiagnosticSeverity::Warning => {
                                Some(LspDiagnosticSeverity::WARNING)
                            }
                            gpui_kit::base::input::DiagnosticSeverity::Info => {
                                Some(LspDiagnosticSeverity::INFORMATION)
                            }
                            gpui_kit::base::input::DiagnosticSeverity::Hint => {
                                Some(LspDiagnosticSeverity::HINT)
                            }
                        };
                        diags.push(LspDiagnostic {
                            range: LspRange::new(
                                rope.offset_to_position(entry.range.start),
                                rope.offset_to_position(entry.range.end),
                            ),
                            severity,
                            message: entry.message.to_string(),
                            ..Default::default()
                        });
                    }
                }
            }
            (rope, lsp_range, diags)
        });

        let source_str = text_rope.to_string();
        let has_selection = range.start < range.end;
        let has_imports = crate::ide_refactor::can_organize_imports(&source_str, &self.rel_path);
        let has_inline =
            crate::ide_refactor::inline_variable_text(&source_str, range.start, &self.rel_path)
                .is_some();
        let has_move_type =
            crate::ide_refactor::plan_move_type_to_file(&source_str, range.start, &self.rel_path)
                .is_some();
        let client = self.client.clone().filter(|c| c.code_actions);
        let uri = self.uri.clone();
        let uri_typed: Option<lsp_types::Uri> = uri.as_str().parse().ok();

        cx.background_spawn(async move {
            let mut actions = Vec::new();
            if let (Some(client), Some(doc_uri)) = (client, uri_typed) {
                let params = CodeActionParams {
                    text_document: TextDocumentIdentifier { uri: doc_uri },
                    range: lsp_range,
                    context: CodeActionContext {
                        diagnostics: overlapping_diags,
                        only: None,
                        trigger_kind: None,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                };
                if let Ok(param_val) = serde_json::to_value(params)
                    && let Ok(val) = client
                        .request(uri, Arc::<str>::from(source_str), "textDocument/codeAction", param_val)
                        .await
                    && let Ok(Some(list)) =
                        serde_json::from_value::<Option<Vec<CodeActionOrCommand>>>(val)
                {
                    for item in list {
                        match item {
                            CodeActionOrCommand::CodeAction(ca) => actions.push(ca),
                            CodeActionOrCommand::Command(cmd) => actions.push(CodeAction {
                                title: cmd.title.clone(),
                                command: Some(cmd),
                                ..Default::default()
                            }),
                        }
                    }
                }
            }

            // Always offer KDE built-in semantic refactorings right in the Quick Fix menu.
            if has_selection {
                actions.push(CodeAction {
                    title: "Extract Variable (KDE)".into(),
                    kind: Some(CodeActionKind::REFACTOR_EXTRACT),
                    command: Some(LspCommand {
                        title: "Extract Variable".into(),
                        command: "kde.extract_variable".into(),
                        arguments: None,
                    }),
                    ..Default::default()
                });
                actions.push(CodeAction {
                    title: "Extract Function (KDE)".into(),
                    kind: Some(CodeActionKind::REFACTOR_EXTRACT),
                    command: Some(LspCommand {
                        title: "Extract Function".into(),
                        command: "kde.extract_function".into(),
                        arguments: None,
                    }),
                    ..Default::default()
                });
            }
            if has_inline {
                actions.push(CodeAction {
                    title: "Inline Variable (KDE)".into(),
                    kind: Some(CodeActionKind::REFACTOR_INLINE),
                    command: Some(LspCommand {
                        title: "Inline Variable".into(),
                        command: "kde.inline_variable".into(),
                        arguments: None,
                    }),
                    ..Default::default()
                });
            }
            if has_move_type {
                actions.push(CodeAction {
                    title: "Move Type to Own File (KDE)".into(),
                    kind: Some(CodeActionKind::REFACTOR_REWRITE),
                    command: Some(LspCommand {
                        title: "Move Type to Own File".into(),
                        command: "kde.move_type_to_file".into(),
                        arguments: None,
                    }),
                    ..Default::default()
                });
            }
            if has_imports {
                actions.push(CodeAction {
                    title: "Organize Imports (KDE)".into(),
                    kind: Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
                    command: Some(LspCommand {
                        title: "Organize Imports".into(),
                        command: "kde.organize_imports".into(),
                        arguments: None,
                    }),
                    ..Default::default()
                });
            }

            Ok(actions)
        })
    }

    fn perform_code_action(
        &self,
        state: Entity<EditorState>,
        action: CodeAction,
        _push_to_history: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        // 1. Handle built-in KDE refactoring commands.
        if let Some(cmd) = action.command.as_ref() {
            match cmd.command.as_str() {
                "kde.extract_variable" => {
                    let weak = self.workbench.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| wb.ide_extract_variable(window, cx));
                    });
                    return Task::ready(Ok(()));
                }
                "kde.extract_function" => {
                    let weak = self.workbench.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| wb.ide_extract_function(window, cx));
                    });
                    return Task::ready(Ok(()));
                }
                "kde.inline_variable" => {
                    let weak = self.workbench.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| wb.ide_inline_variable(window, cx));
                    });
                    return Task::ready(Ok(()));
                }
                "kde.move_type_to_file" => {
                    let weak = self.workbench.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| wb.ide_move_type_to_file(window, cx));
                    });
                    return Task::ready(Ok(()));
                }
                "kde.organize_imports" => {
                    let weak = self.workbench.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| wb.ide_organize_imports(window, cx));
                    });
                    return Task::ready(Ok(()));
                }
                _ => {}
            }
        }

        // 2. Resolve LSP action if edit is missing and server supports codeAction/resolve.
        let client = self.client.clone();
        let active_uri = self.uri.clone();
        let weak = self.workbench.clone();
        let root = self.workspace.clone();
        let state_entity = state.clone();

        window.spawn(cx, async move |cx| {
            let resolved = if action.edit.is_none()
                && client.as_ref().is_some_and(|c| c.code_action_resolve)
            {
                let client = client.clone().unwrap();
                let raw = serde_json::to_value(&action)?;
                let val = cx
                    .background_spawn(async move {
                        client.request_workspace("codeAction/resolve", raw).await
                    })
                    .await;
                val.ok()
                    .and_then(|v| serde_json::from_value::<CodeAction>(v).ok())
                    .unwrap_or(action)
            } else {
                action
            };

            if let Some(edit) = resolved.edit {
                cx.update(|window, cx| {
                    apply_code_action_workspace_edit(
                        &edit,
                        &active_uri,
                        &root,
                        &state_entity,
                        &weak,
                        window,
                        cx,
                    );
                })?;
            } else if let Some(cmd) = resolved.command
                && let Some(client) = client
            {
                let params = json!({
                    "command": cmd.command,
                    "arguments": cmd.arguments.unwrap_or_default(),
                });
                let _ = cx
                    .background_spawn(async move {
                        client
                            .request_workspace("workspace/executeCommand", params)
                            .await
                    })
                    .await;
            }
            Ok(())
        })
    }
}

fn apply_code_action_workspace_edit(
    edit: &WorkspaceEdit,
    active_uri: &Url,
    workspace_root: &Path,
    active_editor: &Entity<EditorState>,
    workbench: &WeakEntity<KarWorkbench>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut per_uri: Vec<(Url, Vec<lsp_types::TextEdit>)> = Vec::new();
    if let Some(changes) = &edit.changes {
        for (uri, edits) in changes {
            if let Ok(parsed) = Url::parse(uri.as_str()) {
                per_uri.push((parsed, edits.clone()));
            }
        }
    }
    let collect_doc_edit = |doc: &lsp_types::TextDocumentEdit,
                            out: &mut Vec<(Url, Vec<lsp_types::TextEdit>)>| {
        if let Ok(parsed) = Url::parse(doc.text_document.uri.as_str()) {
            let edits: Vec<lsp_types::TextEdit> = doc
                .edits
                .iter()
                .map(|e| match e {
                    lsp_types::OneOf::Left(te) => te.clone(),
                    lsp_types::OneOf::Right(ate) => ate.text_edit.clone(),
                })
                .collect();
            out.push((parsed, edits));
        }
    };
    match &edit.document_changes {
        Some(lsp_types::DocumentChanges::Edits(doc_edits)) => {
            for doc in doc_edits {
                collect_doc_edit(doc, &mut per_uri);
            }
        }
        Some(lsp_types::DocumentChanges::Operations(ops)) => {
            for op in ops {
                if let lsp_types::DocumentChangeOperation::Edit(doc) = op {
                    collect_doc_edit(doc, &mut per_uri);
                }
            }
        }
        None => {}
    }

    for (uri, mut edits) in per_uri {
        // Apply edits in reverse document order so earlier offsets stay valid.
        edits.sort_by(|a, b| b.range.start.cmp(&a.range.start));
        if &uri == active_uri {
            active_editor.update(cx, |editor, cx| {
                editor.apply_lsp_edits(&edits, window, cx);
            });
        } else if let Ok(abs) = uri.to_file_path()
            && let Ok(rel) = abs.strip_prefix(workspace_root)
        {
            let rel_path = rel.to_path_buf();
            let mut applied_open = false;
            let _ = workbench.update(cx, |wb, cx| {
                if let Some(ed) = wb.source_editor(&rel_path) {
                    ed.update(cx, |editor, cx| editor.apply_lsp_edits(&edits, window, cx));
                    applied_open = true;
                }
            });
            if !applied_open
                && let Ok(content) = std::fs::read_to_string(&abs)
                && let Some(updated) = apply_lsp_text_edits_to_string(&content, &edits)
            {
                let _ = std::fs::write(&abs, updated);
            }
        }
    }
}

/// Apply LSP `TextEdit`s (UTF-16 line/character coordinates) to a plain UTF-8 string.
pub(crate) fn apply_lsp_text_edits_to_string(
    content: &str,
    edits: &[lsp_types::TextEdit],
) -> Option<String> {
    if edits.is_empty() {
        return Some(content.to_owned());
    }
    let mut line_starts = vec![0usize];
    for (idx, b) in content.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }
    let pos_to_byte = |pos: lsp_types::Position| -> usize {
        let line_idx = (pos.line as usize).min(line_starts.len().saturating_sub(1));
        let start = line_starts[line_idx];
        let end = line_starts
            .get(line_idx + 1)
            .copied()
            .unwrap_or(content.len());
        let line_slice = content[start..end].trim_end_matches(['\r', '\n']);
        let mut utf16_col = 0u32;
        for (byte_rel, ch) in line_slice.char_indices() {
            if utf16_col >= pos.character {
                return start + byte_rel;
            }
            utf16_col += ch.len_utf16() as u32;
        }
        start + line_slice.len()
    };

    let mut sorted: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| {
            let s = pos_to_byte(e.range.start);
            let t = pos_to_byte(e.range.end).max(s);
            (s, t, e.new_text.as_str())
        })
        .collect();
    sorted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut out = content.to_owned();
    let mut last_start = out.len();
    for (s, t, replacement) in sorted {
        if t > last_start || !out.is_char_boundary(s) || !out.is_char_boundary(t) {
            return None;
        }
        out.replace_range(s..t, replacement);
        last_start = s;
    }
    Some(out)
}

impl DocumentColorProvider for DocumentFeatures {
    fn document_colors(
        &self,
        text: &Rope,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<ColorInformation>>> {
        let Some(client) = self.client.clone().filter(|c| c.document_color) else {
            return Task::ready(Ok(Vec::new()));
        };
        let params = json!({"textDocument": {"uri": self.uri.as_str()}});
        self.request(
            client,
            text,
            "textDocument/documentColor",
            params,
            |val| {
                if val.is_null() {
                    Ok(Vec::new())
                } else {
                    Ok(serde_json::from_value(val).unwrap_or_default())
                }
            },
            cx,
        )
    }
}

struct SemanticTokensBridge {
    client: LanguageClient,
    uri: Url,
    legend: SemanticTokensLegend,
}

impl DocumentRangeSemanticTokensProvider for SemanticTokensBridge {
    fn legend(&self) -> SemanticTokensLegend {
        self.legend.clone()
    }

    fn semantic_tokens(
        &self,
        text: &Rope,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<SemanticTokens>> {
        let client = self.client.clone();
        let uri = self.uri.clone();
        let source = Arc::<str>::from(text.to_string());
        let lsp_range = LspRange::new(
            text.offset_to_position(range.start),
            text.offset_to_position(range.end),
        );
        let params = json!({
            "textDocument": {"uri": uri.as_str()},
            "range": lsp_range,
        });
        cx.background_spawn(async move {
            let val = client
                .request(uri, source, "textDocument/semanticTokens/range", params)
                .await?;
            if val.is_null() {
                Ok(SemanticTokens::default())
            } else {
                Ok(serde_json::from_value(val).unwrap_or_default())
            }
        })
    }
}

/// Extract an identifier or dotted/arrow member chain (e.g., `self.state.count`, `ptr->val`)
/// around `offset` for Debug DataTips evaluation.
pub(crate) fn debug_expression_at(
    text: &str,
    offset: usize,
) -> Option<(std::ops::Range<usize>, String)> {
    let (word_range, word) = ide_index::identifier_at(text, offset)?;
    let bytes = text.as_bytes();
    let mut start = word_range.start;
    while start > 0 {
        if bytes[start - 1] == b'.' {
            let mut prev_start = start - 1;
            while prev_start > 0
                && (bytes[prev_start - 1].is_ascii_alphanumeric() || bytes[prev_start - 1] == b'_')
            {
                prev_start -= 1;
            }
            if prev_start < start - 1 {
                start = prev_start;
                continue;
            }
        } else if start >= 2 && &bytes[start - 2..start] == b"->" {
            let mut prev_start = start - 2;
            while prev_start > 0
                && (bytes[prev_start - 1].is_ascii_alphanumeric() || bytes[prev_start - 1] == b'_')
            {
                prev_start -= 1;
            }
            if prev_start < start - 2 {
                start = prev_start;
                continue;
            }
        }
        break;
    }
    let expr = text[start..word_range.end].trim();
    if expr.is_empty() {
        Some((word_range, word))
    } else {
        Some((start..word_range.end, expr.to_string()))
    }
}

impl KarWorkbench {
    pub(crate) fn refresh_workspace_index(&mut self, cx: &mut Context<Self>) {
        let root = self.panel_workspace.clone();
        if !root.is_dir() {
            return;
        }
        let next_rev = self.workspace_index.revision.wrapping_add(1);
        self.workspace_index_task = Some(cx.spawn(async move |this, cx| {
            let root_bg = root.clone();
            let built = cx
                .background_spawn(async move { WorkspaceIndex::build(&root_bg, next_rev) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.panel_workspace == root {
                    wb.workspace_index = Arc::new(built);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn update_workspace_index_file(&mut self, key: &SourceKey, text: &str) {
        if key.0 != self.panel_workspace {
            return;
        }
        let mut updated = (*self.workspace_index).clone();
        updated.update_file(&key.1, text);
        self.workspace_index = Arc::new(updated);
    }

    pub(crate) fn language_document(&self, key: &SourceKey) -> Option<(LanguageClient, Url)> {
        let language = Language::for_path(&key.1)?;
        let uri = Url::from_file_path(key.0.join(&key.1)).ok()?;
        match self.language_servers.get(&(key.0.clone(), language)) {
            Some(LanguageState::Ready(client)) => Some((client.clone(), uri)),
            _ => None,
        }
    }

    pub(crate) fn any_ready_language_client(&self) -> Option<LanguageClient> {
        self.language_servers.iter().find_map(|((root, _), st)| {
            if root == &self.panel_workspace
                && let LanguageState::Ready(c) = st
            {
                Some(c.clone())
            } else {
                None
            }
        })
    }

    /// Automatically start the installed LSP server for `key` when in IDE mode and the language
    /// extension is enabled, silently skipping missing binaries.
    pub(super) fn maybe_auto_start_language(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        if !self.ide_active() || !self.prefs.ide_auto_start_lsp {
            return;
        }
        let Some(language) = Language::for_path(&key.1) else {
            return;
        };
        if !ide_plugins::is_extension_enabled(
            &self.prefs.ide_disabled_plugins,
            language.extension_id(),
        ) {
            return;
        }
        let server_key = (key.0.clone(), language);
        if self.language_servers.contains_key(&server_key)
            || self.language_auto_attempted.contains(&server_key)
        {
            return;
        }
        if language == Language::Rust && !key.0.join("Cargo.toml").is_file() {
            return;
        }
        self.language_auto_attempted.insert(server_key.clone());
        let workspace = key.0.clone();
        cx.spawn(async move |this, cx| {
            let available = cx
                .background_spawn(async move { language.is_available_on_path() })
                .await;
            if !available {
                return;
            }
            let _ = this.update(cx, |wb, cx| {
                let k = (workspace.clone(), language);
                if !wb.language_servers.contains_key(&k)
                    && ide_plugins::is_extension_enabled(
                        &wb.prefs.ide_disabled_plugins,
                        language.extension_id(),
                    )
                {
                    wb.language_servers.insert(k, LanguageState::Starting);
                    wb.bridge.send(KarCommand::StartLanguageServer {
                        workspace,
                        language,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn language_button(&self, path: &Path) -> Option<(String, bool, Language)> {
        let language = Language::for_path(path)?;
        let loc = self.ui_locale;
        let state = self
            .language_servers
            .get(&(self.panel_workspace.clone(), language));
        let name = language.display_name();
        let (label, busy) = match state {
            Some(LanguageState::Starting) => (
                loc.pick("正在启动语言服务…", "Starting language server…").to_string(),
                true,
            ),
            Some(LanguageState::Stopping) => (
                loc.pick("正在停止语言服务…", "Stopping language server…").to_string(),
                true,
            ),
            Some(LanguageState::Ready(_)) => (
                match loc {
                    crate::ui_primitives::UiLocale::Zh => format!("停止 {name} 语言服务（运行中）"),
                    crate::ui_primitives::UiLocale::En => format!("Stop {name} language server (active)"),
                },
                false,
            ),
            None => (
                match loc {
                    crate::ui_primitives::UiLocale::Zh => format!("启用 {name} 语言服务（LSP）"),
                    crate::ui_primitives::UiLocale::En => format!("Enable {name} language server (LSP)"),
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
        if !ide_plugins::is_extension_enabled(
            &self.prefs.ide_disabled_plugins,
            language.extension_id(),
        ) {
            self.notify_warning(
                loc.pick(
                    "该语言扩展已在扩展面板中被禁用，请先重新启用。",
                    "This language extension is disabled in Extensions. Re-enable it first.",
                ),
                cx,
            );
            return;
        }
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
                self.language_auto_attempted.insert(key.clone());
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

    pub(super) fn stop_disabled_language_servers(&mut self, cx: &mut Context<Self>) {
        let to_stop: Vec<(PathBuf, Language, LanguageClient)> = self
            .language_servers
            .iter()
            .filter_map(|((ws, lang), st)| {
                if !ide_plugins::is_extension_enabled(
                    &self.prefs.ide_disabled_plugins,
                    lang.extension_id(),
                ) && let LanguageState::Ready(client) = st
                {
                    Some((ws.clone(), *lang, client.clone()))
                } else {
                    None
                }
            })
            .collect();
        for (ws, lang, client) in to_stop {
            client.stop();
            self.language_servers.insert((ws, lang), LanguageState::Stopping);
        }
        cx.notify();
    }

    /// Always attach hybrid LSP + Local WorkspaceIndex + Plugin Snippets + Code Actions + DataTips
    /// onto `editor`, upgrading seamlessly when an LSP server starts or stops!
    pub(super) fn connect_language_document(
        &mut self,
        key: &SourceKey,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let Ok(uri) = Url::from_file_path(key.0.join(&key.1)) else {
            return;
        };
        let client_opt = self.language_document(key).map(|(c, _)| c);
        let language_id = crate::studio_hub::detect_language(&key.1).to_ascii_lowercase();
        let features = Rc::new(DocumentFeatures {
            client: client_opt.clone(),
            uri: uri.clone(),
            workspace: key.0.clone(),
            rel_path: key.1.clone(),
            language_id,
            workbench: cx.weak_entity(),
        });
        let weak = cx.weak_entity();
        let root = key.0.clone();

        editor.update(cx, |state, _| {
            let lsp = state.lsp_mut();
            lsp.completion_menu = CompletionMenuOptions { max_width: px(440.) };
            lsp.set_completion_highlighter(Rc::new(highlight_characters));
            lsp.completion_provider = Some(features.clone());
            lsp.hover_provider = Some(features.clone());
            lsp.definition_provider = Some(features.clone());
            lsp.code_action_providers = vec![features.clone()];
            lsp.document_color_provider = client_opt
                .as_ref()
                .filter(|c| c.document_color)
                .map(|_| features.clone() as Rc<dyn DocumentColorProvider>);
            lsp.semantic_tokens_provider = client_opt.as_ref().and_then(|c| {
                c.semantic_tokens_legend.clone().map(|legend| {
                    Rc::new(SemanticTokensBridge {
                        client: c.clone(),
                        uri: uri.clone(),
                        legend,
                    }) as Rc<dyn DocumentRangeSemanticTokensProvider>
                })
            });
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

        if let Some(client) = client_opt {
            client.sync(uri, editor.read(cx).value().to_string());
            self.refresh_folding_ranges(key, cx);
        }
        self.refresh_inlay_hints(key, cx);
    }

    pub(super) fn sync_language_document(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let client_opt = self.language_document(key);
        let Some(document) = self.source_documents.get_mut(key) else {
            return;
        };
        let editor = document.editor.downgrade();
        let key_owned = key.clone();
        document.language_sync = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let text_opt = editor
                .read_with(cx, |state, _| state.value().to_string())
                .ok();
            if let Some(text) = text_opt {
                if let Some((client, uri)) = client_opt {
                    client.sync(uri, text.clone());
                }
                let _ = this.update(cx, |wb, cx| {
                    wb.update_workspace_index_file(&key_owned, &text);
                    wb.refresh_inlay_hints(&key_owned, cx);
                    wb.refresh_signature_help(&key_owned, false, cx);
                });
            }
        }));
    }

    pub(crate) fn dismiss_signature_help(&mut self, cx: &mut Context<Self>) {
        if self.signature_help.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn cycle_signature_help(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(popup) = self.signature_help.as_mut()
            && !popup.signatures.is_empty()
        {
            let len = popup.signatures.len() as isize;
            popup.active_signature = ((popup.active_signature as isize + delta).rem_euclid(len)) as usize;
            cx.notify();
        }
    }

    pub(crate) fn refresh_signature_help_active(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.active_source_path() {
            let key = (self.effective_workspace_dir(), path);
            self.refresh_signature_help(&key, explicit, cx);
        }
    }

    pub(crate) fn refresh_inlay_hints_active(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_source_path() {
            let key = (self.effective_workspace_dir(), path);
            self.refresh_inlay_hints(&key, cx);
        }
    }

    /// Fetch Signature Help at the current caret via LSP `textDocument/signatureHelp`
    /// with instant local `WorkspaceIndex` signature fallback.
    pub(crate) fn refresh_signature_help(
        &mut self,
        key: &SourceKey,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .active_focused_source_editor()
            .or_else(|| self.source_documents.get(key).map(|d| d.editor.clone()))
        else {
            return;
        };
        let (text_str, offset, pos) = editor.read_with(cx, |ed, _| {
            let offset = ed.cursor();
            let pos = ed.text().offset_to_position(offset);
            (ed.value().to_string(), offset, pos)
        });

        let local_ctx = ide_index::call_context_at(&text_str, offset);
        if !explicit && local_ctx.is_none() {
            if self.signature_help.as_ref().is_some_and(|s| &s.key == key) {
                self.signature_help = None;
                cx.notify();
            }
            return;
        }

        let client_pair = self.language_document(key).filter(|(c, _)| c.signature_help);
        let index = self.workspace_index.clone();
        let key_owned = key.clone();
        self.signature_help_task = Some(cx.spawn(async move |this, cx| {
            let help: Option<SignatureHelp> = cx
                .background_spawn(async move {
                    if let Some((client, uri)) = client_pair {
                        let params = json!({
                            "textDocument": {"uri": uri.as_str()},
                            "position": pos,
                        });
                        if let Ok(val) = client
                            .request(uri, Arc::<str>::from(text_str.clone()), "textDocument/signatureHelp", params)
                            .await
                            && let Ok(Some(sh)) = serde_json::from_value::<Option<SignatureHelp>>(val)
                            && !sh.signatures.is_empty()
                        {
                            return Some(sh);
                        }
                    }
                    // Local index fallback when LSP isn't attached or returned empty.
                    let (callee, active_param) = local_ctx?;
                    let defs = index.definitions_by_name(&callee);
                    let sigs: Vec<SignatureInformation> = defs
                        .into_iter()
                        .filter(|d| {
                            matches!(
                                d.kind,
                                ide_index::IndexedSymbolKind::Function
                                    | ide_index::IndexedSymbolKind::Method
                            )
                        })
                        .take(5)
                        .map(|d| {
                            let params = extract_signature_params(&d.signature);
                            SignatureInformation {
                                label: d.signature.clone(),
                                documentation: Some(lsp_types::Documentation::String(format!(
                                    "{}:{}",
                                    d.rel_path.display(),
                                    d.line + 1
                                ))),
                                parameters: Some(
                                    params
                                        .into_iter()
                                        .map(|p| lsp_types::ParameterInformation {
                                            label: lsp_types::ParameterLabel::Simple(p),
                                            documentation: None,
                                        })
                                        .collect(),
                                ),
                                active_parameter: Some(active_param as u32),
                            }
                        })
                        .collect();
                    if sigs.is_empty() {
                        None
                    } else {
                        Some(SignatureHelp {
                            signatures: sigs,
                            active_signature: Some(0),
                            active_parameter: Some(active_param as u32),
                        })
                    }
                })
                .await;

            let _ = this.update(cx, |wb, cx| {
                if let Some(sh) = help {
                    wb.signature_help = Some(SignatureHelpPopup {
                        key: key_owned,
                        active_signature: sh.active_signature.unwrap_or(0) as usize,
                        active_parameter: sh.active_parameter.map(|p| p as usize),
                        signatures: sh.signatures,
                    });
                } else if wb.signature_help.as_ref().is_some_and(|s| s.key == key_owned) {
                    wb.signature_help = None;
                }
                cx.notify();
            });
        }));
    }

    /// Fetch viewport Inlay Hints via LSP `textDocument/inlayHint` (with light heuristic fallback
    /// for inferred `let`/`const`/`auto` bindings when LSP isn't attached).
    pub(crate) fn refresh_inlay_hints(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        if !self.prefs.ide_inlay_hints {
            if self.inlay_hints.remove(key).is_some() {
                cx.notify();
            }
            return;
        }
        let Some(doc) = self.source_documents.get(key) else {
            return;
        };
        let (text_str, total_lines, vis_range) = doc.editor.read_with(cx, |ed, _| {
            let txt = ed.value().to_string();
            let lines = txt.lines().count().max(1);
            let vis = ed.visible_row_range().unwrap_or(0..lines.min(120));
            (txt, lines, vis)
        });
        let start_line = vis_range.start.saturating_sub(20);
        let end_line = (vis_range.end + 40).min(total_lines);
        let client_pair = self.language_document(key).filter(|(c, _)| c.inlay_hints);
        let key_owned = key.clone();

        self.inlay_hints_task = Some(cx.spawn(async move |this, cx| {
            let hints: Vec<InlayHintBadge> = cx
                .background_spawn(async move {
                    if let Some((client, uri)) = client_pair {
                        let params = json!({
                            "textDocument": {"uri": uri.as_str()},
                            "range": {
                                "start": {"line": start_line, "character": 0},
                                "end": {"line": end_line, "character": 0},
                            }
                        });
                        if let Ok(val) = client
                            .request(uri, Arc::<str>::from(text_str.clone()), "textDocument/inlayHint", params)
                            .await
                            && let Ok(Some(raw_hints)) = serde_json::from_value::<Option<Vec<InlayHint>>>(val)
                            && !raw_hints.is_empty()
                        {
                            return raw_hints
                                .into_iter()
                                .take(120)
                                .map(|h| {
                                    let label = match h.label {
                                        InlayHintLabel::String(s) => s,
                                        InlayHintLabel::LabelParts(parts) => parts
                                            .into_iter()
                                            .map(|p| p.value)
                                            .collect::<String>(),
                                    };
                                    InlayHintBadge {
                                        line: h.position.line as usize,
                                        label,
                                        is_type: h.kind == Some(lsp_types::InlayHintKind::TYPE),
                                    }
                                })
                                .collect();
                        }
                    }
                    // Lightweight local heuristic hints (inferred literal/constructor types).
                    extract_local_inlay_hints(&text_str, start_line, end_line)
                })
                .await;

            let _ = this.update(cx, |wb, cx| {
                wb.inlay_hints.insert(key_owned, hints);
                cx.notify();
            });
        }));
    }

    /// Feed LSP `textDocument/foldingRange` candidates into `EditorState`.
    pub(super) fn refresh_folding_ranges(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let Some((client, uri)) = self.language_document(key).filter(|(c, _)| c.folding_range) else {
            return;
        };
        let Some(doc) = self.source_documents.get(key) else {
            return;
        };
        let editor = doc.editor.downgrade();
        let source = Arc::<str>::from(doc.editor.read(cx).value().to_string());
        cx.spawn(async move |_, cx| {
            let folds = cx
                .background_spawn(async move {
                    let params = json!({"textDocument": {"uri": uri.as_str()}});
                    let val = client
                        .request(uri, source, "textDocument/foldingRange", params)
                        .await
                        .ok()?;
                    let ranges: Vec<FoldingRange> = serde_json::from_value(val).ok()?;
                    Some(
                        ranges
                            .into_iter()
                            .filter(|r| r.end_line > r.start_line)
                            .map(|r| FoldRange::new(r.start_line as usize, r.end_line as usize))
                            .collect::<Vec<_>>(),
                    )
                })
                .await;
            if let Some(folds) = folds
                && !folds.is_empty()
            {
                let _ = editor.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folds, cx);
                });
            }
        })
        .detach();
    }

    /// Keyboard-triggered Hover (`Ctrl+Q`): shows DataTip / LSP Hover / Local Symbol Hover right at caret.
    pub(crate) fn trigger_keyboard_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text_rope, offset) = editor.read_with(cx, |ed, _| (ed.text().clone(), ed.cursor()));
        let provider = editor.read(cx).lsp().hover_provider.clone();
        let Some(provider) = provider else {
            return;
        };
        let symbol_range = ide_index::identifier_at(&text_rope.to_string(), offset)
            .map(|(r, _)| r)
            .unwrap_or(offset..offset);
        let task = provider.hover(&text_rope, offset, window, cx);
        cx.spawn(async move |_, cx| {
            if let Ok(Some(hover)) = task.await {
                let _ = editor.update(cx, |ed, cx| {
                    ed.present_hover(symbol_range, hover, cx);
                });
            }
        })
        .detach();
    }

    /// Go to Type Definition (`textDocument/typeDefinition`) or Implementation (`textDocument/implementation`).
    pub(crate) fn go_to_lsp_navigation_target(
        &mut self,
        method: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = (self.panel_workspace.clone(), path);
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (source_str, offset, pos) = editor.read_with(cx, |ed, _| {
            let offset = ed.cursor();
            let pos = ed.text().offset_to_position(offset);
            (ed.value().to_string(), offset, pos)
        });
        let root = self.panel_workspace.clone();
        let client_opt = self.language_document(&key).filter(|(c, _)| match method {
            "textDocument/typeDefinition" => c.type_definition,
            "textDocument/implementation" => c.implementation,
            _ => true,
        });
        let index = self.workspace_index.clone();
        let word = ide_index::identifier_at(&source_str, offset).map(|(_, w)| w);
        let loc_ui = self.ui_locale;

        cx.spawn_in(window, async move |this, cx| {
            let target: Option<SourceLocation> = cx
                .background_spawn(async move {
                    if let Some((client, uri)) = client_opt {
                        let params = json!({
                            "textDocument": {"uri": uri.as_str()},
                            "position": pos,
                        });
                        if let Ok(val) = client
                            .request(uri, Arc::<str>::from(source_str), method, params)
                            .await
                            && let Ok(Some(resp)) =
                                serde_json::from_value::<Option<GotoDefinitionResponse>>(val)
                        {
                            let first = match resp {
                                GotoDefinitionResponse::Scalar(l) => Some((l.uri, l.range.start)),
                                GotoDefinitionResponse::Array(v) => {
                                    v.into_iter().next().map(|l| (l.uri, l.range.start))
                                }
                                GotoDefinitionResponse::Link(v) => v
                                    .into_iter()
                                    .next()
                                    .map(|l| (l.target_uri, l.target_selection_range.start)),
                            };
                            if let Some((t_uri, t_pos)) = first
                                && let Ok(url) = Url::parse(t_uri.as_str())
                                && let Ok(abs) = url.to_file_path()
                                && let Ok(rel) = abs.strip_prefix(&root)
                            {
                                return Some(SourceLocation {
                                    path: rel.to_path_buf(),
                                    line: t_pos.line as usize,
                                    column: t_pos.character as usize,
                                    utf16_column: true,
                                });
                            }
                        }
                    }
                    // Fallback to WorkspaceIndex definitions / subtypes.
                    let w = word?;
                    if method == "textDocument/implementation" {
                        let (_, subs) = index.type_hierarchy(&w);
                        if let Some(sub) = subs.into_iter().next()
                            && let Some(rel) = sub.rel_path
                        {
                            return Some(SourceLocation {
                                path: rel,
                                line: sub.line,
                                column: sub.column,
                                utf16_column: false,
                            });
                        }
                    }
                    index.definitions_by_name(&w).into_iter().next().map(|sym| SourceLocation {
                        path: sym.rel_path,
                        line: sym.line,
                        column: sym.column,
                        utf16_column: false,
                    })
                })
                .await;

            let _ = this.update_in(cx, |wb, window, cx| {
                if let Some(loc) = target {
                    wb.open_source_at(loc, window, cx);
                } else {
                    wb.notify_toast(
                        loc_ui.pick("未找到对应的类型定义或实现。", "No matching type definition or implementation found."),
                        cx,
                    );
                }
            });
        })
        .detach();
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
                self.lsp_restart_attempts.remove(&(workspace.clone(), language));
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
                    if let Some(mirror) = self.ide_surface.split_mirror.as_ref()
                        && mirror.workspace == key.0
                        && mirror.path == key.1
                    {
                        let mirror_ed = mirror.editor.clone();
                        self.connect_language_document(&key, &mirror_ed, cx);
                    }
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
                let key = (workspace, path);
                if let Some(document) = self.source_documents.get(&key) {
                    let editor = document.editor.clone();
                    let mirror_ed = self
                        .ide_surface
                        .split_mirror
                        .as_ref()
                        .filter(|m| m.workspace == key.0 && m.path == key.1)
                        .map(|m| m.editor.clone());
                    let items_for_mirror = mirror_ed.as_ref().map(|_| items.clone());
                    editor.update(cx, |editor, cx| {
                        let rope = editor.text();
                        if !rope.bytes().eq(text.bytes()) {
                            return;
                        }
                        let rope = rope.clone();
                        if let Some(diagnostics) = editor.diagnostics_mut() {
                            diagnostics.reset(&rope);
                            diagnostics.extend(items);
                        }
                        cx.notify();
                    });
                    if let (Some(med), Some(m_items)) = (mirror_ed, items_for_mirror) {
                        med.update(cx, |editor, cx| {
                            let rope = editor.text();
                            if !rope.bytes().eq(text.bytes()) {
                                return;
                            }
                            let rope = rope.clone();
                            if let Some(diagnostics) = editor.diagnostics_mut() {
                                diagnostics.reset(&rope);
                                diagnostics.extend(m_items);
                            }
                            cx.notify();
                        });
                    }
                    self.sync_overview_ruler(&key, cx);
                    cx.notify();
                }
            }
            LanguageEvent::Stopped {
                workspace,
                language,
                error,
            } => {
                let was_stopping = matches!(
                    self.language_servers.remove(&(workspace.clone(), language)),
                    Some(LanguageState::Stopping)
                );
                let affected: Vec<_> = self
                    .source_documents
                    .iter()
                    .filter(|(key, _)| {
                        key.0 == workspace && Language::for_path(&key.1) == Some(language)
                    })
                    .map(|(key, doc)| (key.clone(), doc.editor.clone()))
                    .collect();
                let had_open_docs = !affected.is_empty();
                for (key, editor) in affected {
                    if let Some(doc) = self.source_documents.get_mut(&key) {
                        doc.language_sync.take();
                    }
                    editor.update(cx, |ed, cx| {
                        if let Some(diagnostics) = ed.diagnostics_mut() {
                            diagnostics.clear();
                        }
                        cx.notify();
                    });
                    // Reconnect hybrid local-index fallback providers so IntelliSense never goes dark!
                    self.connect_language_document(&key, &editor, cx);
                    if let Some(mirror) = self.ide_surface.split_mirror.as_ref()
                        && mirror.workspace == key.0
                        && mirror.path == key.1
                    {
                        let mirror_ed = mirror.editor.clone();
                        mirror_ed.update(cx, |ed, cx| {
                            if let Some(diagnostics) = ed.diagnostics_mut() {
                                diagnostics.clear();
                            }
                            cx.notify();
                        });
                        self.connect_language_document(&key, &mirror_ed, cx);
                    }
                    self.sync_overview_ruler(&key, cx);
                }
                if let Some(error) = error {
                    // Exponential-backoff auto-recovery on unexpected LSP server crash (max 3 retries / 2 min).
                    let can_retry = !was_stopping
                        && had_open_docs
                        && ide_plugins::is_extension_enabled(
                            &self.prefs.ide_disabled_plugins,
                            language.extension_id(),
                        )
                        && language.is_available_on_path();
                    let retry_plan = if can_retry {
                        let now = std::time::Instant::now();
                        let entry = self
                            .lsp_restart_attempts
                            .entry((workspace.clone(), language))
                            .or_insert((0, now));
                        if now.duration_since(entry.1) > Duration::from_secs(120) {
                            entry.0 = 0;
                        }
                        entry.0 = entry.0.saturating_add(1);
                        entry.1 = now;
                        if entry.0 <= 3 {
                            let delay_secs = match entry.0 {
                                1 => 1,
                                2 => 3,
                                _ => 8,
                            };
                            Some((entry.0, delay_secs))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some((attempt, delay_secs)) = retry_plan {
                        let ws_retry = workspace.clone();
                        self.notify_toast(
                            format!(
                                "{} {} ({attempt}/3, {delay_secs}s)",
                                self.ui_locale.pick("语言服务意外退出，正在自动恢复", "LSP crashed — auto-restarting"),
                                language.display_name(),
                            ),
                            cx,
                        );
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_secs(delay_secs))
                                .await;
                            let _ = this.update(cx, |wb, cx| {
                                let key = (ws_retry.clone(), language);
                                if !wb.language_servers.contains_key(&key)
                                    && wb.source_documents.keys().any(|(root, p)| {
                                        root == &ws_retry && Language::for_path(p) == Some(language)
                                    })
                                    && ide_plugins::is_extension_enabled(
                                        &wb.prefs.ide_disabled_plugins,
                                        language.extension_id(),
                                    )
                                {
                                    wb.language_servers.insert(key, LanguageState::Starting);
                                    wb.bridge.send(KarCommand::StartLanguageServer {
                                        workspace: ws_retry,
                                        language,
                                    });
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    } else {
                        self.notify_warning(error, cx);
                    }
                }
                self.code_navigation_server_changed(&workspace, language, cx);
                cx.notify();
            }
        }
    }

    /// Return `(Language, display_name, is_ready, is_starting)` for the currently active source file.
    pub(crate) fn active_source_lsp_status(&self) -> Option<(Language, &'static str, bool, bool)> {
        let path = self.active_source_path()?;
        let lang = Language::for_path(&path)?;
        let ws = self.panel_workspace.clone();
        let state = self.language_servers.get(&(ws, lang));
        let is_ready = matches!(state, Some(LanguageState::Ready(_)));
        let is_starting = matches!(
            state,
            Some(LanguageState::Starting | LanguageState::Stopping)
        );
        Some((lang, lang.display_name(), is_ready, is_starting))
    }

    /// Compiler-grade LSP-First Semantic Refactoring Bridge:
    /// When a live compiler-backed LSP (`rust-analyzer`, `clangd`, `roslyn`, `tsserver`, `gopls`,
    /// `basedpyright`, `k`) is Ready for `rel_path`, queries `textDocument/codeAction` with `kind_filter`
    /// + `codeAction/resolve` and applies the compiler's exact multi-file `WorkspaceEdit` (supporting
    /// full generics, overloads, lifetimes, trait bounds, and macro awareness).
    /// When no LSP is active — or if the server returns no matching action — executes `fallback`
    /// (our local Tree-sitter AST engine) seamlessly.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_lsp_compiler_refactor(
        &mut self,
        rel_path: &Path,
        byte_range: std::ops::Range<usize>,
        kind_filter: &'static str,
        title_hints: &'static [&'static str],
        fallback: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = (self.panel_workspace.clone(), rel_path.to_path_buf());
        let client = self
            .language_document(&key)
            .and_then(|(c, _)| c.code_actions.then_some(c));
        let Some(client) = client else {
            // Fast synchronous path when no LSP is running (instant local Tree-sitter AST).
            fallback(self, window, cx);
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let abs = self.panel_workspace.join(rel_path);
        let Ok(uri) = Url::from_file_path(&abs) else {
            fallback(self, window, cx);
            return;
        };
        let Some(doc_uri) = uri.as_str().parse::<lsp_types::Uri>().ok() else {
            fallback(self, window, cx);
            return;
        };
        let (source_str, lsp_range) = editor.read_with(cx, |ed, _| {
            let rope = ed.text();
            let s = byte_range.start.min(rope.len());
            let e = byte_range.end.min(rope.len()).max(s);
            let r = LspRange::new(rope.offset_to_position(s), rope.offset_to_position(e));
            (ed.value().to_string(), r)
        });
        let root = self.panel_workspace.clone();
        let active_uri = uri.clone();
        let editor_entity = editor.clone();
        let weak_wb = cx.weak_entity();
        let can_resolve = client.code_action_resolve;

        cx.spawn_in(window, async move |this, cx| {
            let params = CodeActionParams {
                text_document: TextDocumentIdentifier { uri: doc_uri },
                range: lsp_range,
                context: CodeActionContext {
                    diagnostics: Vec::new(),
                    only: Some(vec![CodeActionKind::from(kind_filter.to_string())]),
                    trigger_kind: None,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            };
            let client_req = client.clone();
            let chosen = cx
                .background_spawn(async move {
                    let param_val = serde_json::to_value(params).ok()?;
                    let val = client_req
                        .request(
                            uri,
                            Arc::<str>::from(source_str),
                            "textDocument/codeAction",
                            param_val,
                        )
                        .await
                        .ok()?;
                    let list = serde_json::from_value::<Option<Vec<CodeActionOrCommand>>>(val)
                        .ok()??;
                    let mut candidates: Vec<CodeAction> = list
                        .into_iter()
                        .filter_map(|item| match item {
                            CodeActionOrCommand::CodeAction(ca) => Some(ca),
                            CodeActionOrCommand::Command(_) => None,
                        })
                        .collect();
                    if candidates.is_empty() {
                        return None;
                    }
                    // Prefer an action whose title matches any hint (e.g. "function", "variable", "inline").
                    let picked = if !title_hints.is_empty() {
                        candidates
                            .iter()
                            .position(|a| {
                                let low = a.title.to_ascii_lowercase();
                                title_hints.iter().any(|h| low.contains(h))
                            })
                            .map(|i| candidates.remove(i))
                            .or_else(|| Some(candidates.remove(0)))
                    } else {
                        Some(candidates.remove(0))
                    }?;
                    if picked.edit.is_none() && can_resolve {
                        let raw = serde_json::to_value(&picked).ok()?;
                        if let Ok(v) = client_req.request_workspace("codeAction/resolve", raw).await
                            && let Ok(resolved) = serde_json::from_value::<CodeAction>(v)
                        {
                            return Some(resolved);
                        }
                    }
                    Some(picked)
                })
                .await;

            let _ = this.update_in(cx, |wb, window, cx| {
                if let Some(action) = chosen
                    && let Some(edit) = action.edit
                {
                    let title = action.title.clone();
                    apply_code_action_workspace_edit(
                        &edit,
                        &active_uri,
                        &root,
                        &editor_entity,
                        &weak_wb,
                        window,
                        cx,
                    );
                    wb.notify_toast(
                        format!(
                            "{}: {title}",
                            wb.ui_locale
                                .pick("编译器 LSP 语义重构完成", "Compiler LSP Refactor")
                        ),
                        cx,
                    );
                } else {
                    fallback(wb, window, cx);
                }
            });
        })
        .detach();
    }

    /// Compiler-backed Macro Expansion Inspector (`⌥⌘E`):
    /// Invokes `rust-analyzer/expandMacro` on Rust files (or `clangd` hover macro expansion on C/C++)
    /// and displays the compiler-expanded code in a floating modal viewer.
    pub(crate) fn expand_macro_active_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let Some(rel_path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let key = (self.panel_workspace.clone(), rel_path.clone());
        let lang = Language::for_path(&rel_path);
        let (source_str, offset, lsp_pos) = editor.read_with(cx, |ed, _| {
            let rope = ed.text();
            let off = ed.cursor();
            (ed.value().to_string(), off, rope.offset_to_position(off))
        });

        if let Some((client, uri)) = self.language_document(&key) {
            let method = match lang {
                Some(Language::Rust) => "rust-analyzer/expandMacro",
                _ => "textDocument/hover",
            };
            let params = json!({
                "textDocument": { "uri": uri.as_str() },
                "position": lsp_pos,
            });
            let is_rust = lang == Some(Language::Rust);
            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_spawn(async move {
                        client
                            .request(uri, Arc::<str>::from(source_str), method, params)
                            .await
                    })
                    .await;
                let _ = this.update_in(cx, |wb, win, cx| {
                    match res {
                        Ok(val) if !val.is_null() => {
                            if is_rust {
                                let name = val["name"]
                                    .as_str()
                                    .unwrap_or("macro_expansion")
                                    .to_string();
                                let expansion = val["expansion"]
                                    .as_str()
                                    .unwrap_or("")
                                    .to_string();
                                if !expansion.trim().is_empty() {
                                    wb.close_all_overlays(cx);
                                    wb.macro_expansion_modal = Some((
                                        format!("Expand Macro · {name}!"),
                                        expansion,
                                    ));
                                    wb.focus_handle.focus(win, cx);
                                    cx.notify();
                                    return;
                                }
                            } else if let Ok(Some(hover)) =
                                serde_json::from_value::<Option<Hover>>(val)
                            {
                                let body = match hover.contents {
                                    HoverContents::Markup(m) => m.value,
                                    HoverContents::Scalar(s) => match s {
                                        lsp_types::MarkedString::String(st) => st,
                                        lsp_types::MarkedString::LanguageString(ls) => ls.value,
                                    },
                                    HoverContents::Array(arr) => arr
                                        .into_iter()
                                        .map(|s| match s {
                                            lsp_types::MarkedString::String(st) => st,
                                            lsp_types::MarkedString::LanguageString(ls) => ls.value,
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n\n"),
                                };
                                if !body.trim().is_empty() {
                                    wb.close_all_overlays(cx);
                                    wb.macro_expansion_modal = Some((
                                        loc.pick("编译器语义 / 宏展开检查器", "Compiler Semantic / Macro Inspector")
                                            .to_string(),
                                        body,
                                    ));
                                    wb.focus_handle.focus(win, cx);
                                    cx.notify();
                                    return;
                                }
                            }
                            wb.notify_toast(
                                loc.pick(
                                    "当前光标处没有可展开的宏调用。",
                                    "No macro invocation found at cursor.",
                                ),
                                cx,
                            );
                        }
                        _ => {
                            wb.notify_toast(
                                loc.pick(
                                    "当前光标处没有可展开的宏或编译器未返回展开结果。",
                                    "No macro expansion returned at cursor.",
                                ),
                                cx,
                            );
                        }
                    }
                });
            })
            .detach();
            return;
        }

        // Local Tree-sitter AST fallback preview when LSP server is not yet started.
        let ast_snippet = crate::ide_ast::ast_expand_selection(&rel_path, &source_str, offset..offset)
            .and_then(|r| source_str.get(r))
            .map(str::to_string)
            .unwrap_or_default();
        let lang_hint = lang
            .map(|l| l.executable())
            .unwrap_or("rust-analyzer / clangd");
        let msg = format!(
            "// 当前未连接编译器 LSP（{lang_hint}），点击状态栏 LSP 按钮启动即可获取完整编译器级宏展开。\n// 当前光标 AST 节点预览：\n\n{ast_snippet}"
        );
        self.close_all_overlays(cx);
        self.macro_expansion_modal = Some((
            loc.pick("宏展开 / AST 节点检查器", "Macro & AST Inspector")
                .to_string(),
            msg,
        ));
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
}

fn extract_signature_params(signature: &str) -> Vec<String> {
    let Some(open) = signature.find('(') else {
        return Vec::new();
    };
    let Some(close) = signature[open + 1..].rfind(')') else {
        return Vec::new();
    };
    let inner = &signature[open + 1..open + 1 + close];
    let mut params = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                let p = inner[start..i].trim();
                if !p.is_empty() {
                    params.push(p.to_string());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        params.push(tail.to_string());
    }
    params
}

fn extract_local_inlay_hints(text: &str, start_line: usize, end_line: usize) -> Vec<InlayHintBadge> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if idx < start_line || idx > end_line {
            continue;
        }
        let t = line.trim();
        // Rust / TS / C# inferred variable binding without explicit type annotation.
        let binding = t
            .strip_prefix("let mut ")
            .or_else(|| t.strip_prefix("let "))
            .or_else(|| t.strip_prefix("const "))
            .or_else(|| t.strip_prefix("var "));
        if let Some(rest) = binding
            && let Some((lhs, rhs)) = rest.split_once('=')
        {
            let lhs = lhs.trim();
            let rhs = rhs.trim().trim_end_matches(';').trim();
            if !lhs.contains(':')
                && !lhs.is_empty()
                && lhs.chars().all(|c| c.is_alphanumeric() || c == '_')
                && let Some(inferred) = infer_simple_expr_type(rhs)
            {
                out.push(InlayHintBadge {
                    line: idx,
                    label: format!("{lhs}: {inferred}"),
                    is_type: true,
                });
                if out.len() >= 60 {
                    break;
                }
            }
        }
    }
    out
}

fn infer_simple_expr_type(rhs: &str) -> Option<String> {
    if rhs.starts_with('"') || rhs.starts_with("String::from(") || rhs.starts_with("format!(") {
        return Some("String".into());
    }
    if rhs == "true" || rhs == "false" {
        return Some("bool".into());
    }
    if rhs.starts_with("vec![") || rhs.starts_with("Vec::new(") {
        return Some("Vec<_>".into());
    }
    if rhs.starts_with("HashMap::new(") || rhs.starts_with("BTreeMap::new(") {
        let ty = rhs.split("::").next().unwrap_or("Map");
        return Some(format!("{ty}<_, _>"));
    }
    if rhs.starts_with("Arc::new(") {
        return Some("Arc<_>".into());
    }
    if rhs.starts_with("Some(") {
        return Some("Option<_>".into());
    }
    if rhs.starts_with("Ok(") || rhs.starts_with("Err(") {
        return Some("Result<_, _>".into());
    }
    if let Some((ty, _)) = rhs.split_once("::new(") {
        let clean = ty.trim().rsplit("::").next().unwrap_or(ty.trim());
        if clean.chars().next().is_some_and(|c| c.is_uppercase())
            && clean.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            return Some(clean.to_string());
        }
    }
    if let Some(after_new) = rhs.strip_prefix("new ")
        && let Some(ty) = after_new.split(['(', '<', '{', ' ']).next()
        && ty.chars().next().is_some_and(|c| c.is_uppercase())
    {
        return Some(ty.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn apply_lsp_text_edits_to_string_handles_utf16_and_multiple_edits() {
        let src = "let a = \"😀\";\nlet b = old_name;\n";
        let edits = vec![
            lsp_types::TextEdit {
                range: lsp_types::Range::new(
                    lsp_types::Position::new(0, 12), // after closing quote (😀 = 2 UTF-16 units)
                    lsp_types::Position::new(0, 13),
                ),
                new_text: " /* ok */;".into(),
            },
            lsp_types::TextEdit {
                range: lsp_types::Range::new(
                    lsp_types::Position::new(1, 8),
                    lsp_types::Position::new(1, 16),
                ),
                new_text: "new_name".into(),
            },
        ];
        let out = apply_lsp_text_edits_to_string(src, &edits).expect("valid edits");
        assert_eq!(out, "let a = \"😀\" /* ok */;\nlet b = new_name;\n");
    }
}
