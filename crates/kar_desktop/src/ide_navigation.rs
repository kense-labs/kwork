//! Language-server locations used by the local IDE navigation panel.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, DocumentSymbol,
    DocumentSymbolResponse, Location, Position, SymbolKind, TypeHierarchyItem,
};
use serde_json::{Value, json};
use url::Url;

use crate::{
    ide_index::{self, IndexedSymbolKind, WorkspaceIndex},
    ide_language::LanguageClient,
    ide_search::read_text,
    workbench::SourceLocation,
};

const NAVIGATION_LIMIT: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavigationMode {
    Outline,
    References,
    CallHierarchyIncoming,
    CallHierarchyOutgoing,
    TypeHierarchy,
}

impl NavigationMode {
    pub(crate) fn supported(self, client: &LanguageClient) -> bool {
        match self {
            Self::Outline => client.document_symbols,
            Self::References => client.references,
            Self::CallHierarchyIncoming | Self::CallHierarchyOutgoing => client.call_hierarchy,
            Self::TypeHierarchy => client.type_hierarchy,
        }
    }

    pub(crate) fn supports_local_fallback(self) -> bool {
        matches!(
            self,
            Self::CallHierarchyIncoming | Self::CallHierarchyOutgoing | Self::TypeHierarchy
        )
    }
}

#[derive(Debug)]
pub(crate) struct NavigationItem {
    pub(crate) label: String,
    pub(crate) location: SourceLocation,
    pub(crate) kind: Option<SymbolKind>,
    pub(crate) depth: usize,
}

#[derive(Debug, Default)]
pub(crate) struct NavigationResults {
    pub(crate) items: Vec<NavigationItem>,
    pub(crate) external: usize,
    pub(crate) truncated: bool,
}

pub(crate) async fn navigate(
    mode: NavigationMode,
    client: LanguageClient,
    workspace: PathBuf,
    path: PathBuf,
    uri: Url,
    position: Position,
    documents: Vec<(Url, Arc<str>)>,
) -> Result<NavigationResults> {
    let (method, params) = match mode {
        NavigationMode::Outline => (
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": uri.as_str()}}),
        ),
        NavigationMode::References => (
            "textDocument/references",
            json!({
                "textDocument": {"uri": uri.as_str()},
                "position": position,
                "context": {"includeDeclaration": true},
            }),
        ),
        NavigationMode::CallHierarchyIncoming | NavigationMode::CallHierarchyOutgoing => {
            return call_hierarchy_lsp(
                mode == NavigationMode::CallHierarchyIncoming,
                client,
                workspace,
                uri,
                position,
                documents,
            )
            .await;
        }
        NavigationMode::TypeHierarchy => {
            return type_hierarchy_lsp(client, workspace, uri, position, documents).await;
        }
    };
    let previews: BTreeMap<_, _> = if mode == NavigationMode::References {
        documents
            .iter()
            .filter_map(|(uri, text)| Some((local_path(&workspace, uri)?, text.clone())))
            .collect()
    } else {
        BTreeMap::new()
    };
    let response = client
        .request_with_documents(documents, method, params)
        .await?;
    match mode {
        NavigationMode::Outline => outline(&workspace, &path, response),
        NavigationMode::References => references(&workspace, response, previews),
        _ => Ok(NavigationResults::default()),
    }
}

async fn call_hierarchy_lsp(
    incoming: bool,
    client: LanguageClient,
    workspace: PathBuf,
    uri: Url,
    position: Position,
    documents: Vec<(Url, Arc<str>)>,
) -> Result<NavigationResults> {
    let prep = client
        .request_with_documents(
            documents,
            "textDocument/prepareCallHierarchy",
            json!({"textDocument": {"uri": uri.as_str()}, "position": position}),
        )
        .await?;
    let items: Vec<CallHierarchyItem> = serde_json::from_value(prep).unwrap_or_default();
    let Some(root_item) = items.into_iter().next() else {
        return Ok(NavigationResults::default());
    };
    let mut results = NavigationResults::default();
    if let Ok(root_url) = Url::parse(root_item.uri.as_str())
        && let Some(rel) = local_path(&workspace, &root_url)
    {
        results.items.push(NavigationItem {
            label: format!("● {}", root_item.name),
            location: source_location(rel, root_item.selection_range.start),
            kind: Some(root_item.kind),
            depth: 0,
        });
    }
    let method = if incoming {
        "callHierarchy/incomingCalls"
    } else {
        "callHierarchy/outgoingCalls"
    };
    let reply = client
        .request_workspace(method, json!({"item": root_item}))
        .await?;
    if incoming {
        let calls: Vec<CallHierarchyIncomingCall> =
            serde_json::from_value(reply).unwrap_or_default();
        for call in calls.into_iter().take(NAVIGATION_LIMIT) {
            let Ok(u) = Url::parse(call.from.uri.as_str()) else {
                continue;
            };
            let Some(rel) = local_path(&workspace, &u) else {
                results.external += 1;
                continue;
            };
            let pos = call
                .from_ranges
                .first()
                .map(|r| r.start)
                .unwrap_or(call.from.selection_range.start);
            results.items.push(NavigationItem {
                label: format!("← {}  ({}:{})", call.from.name, rel.display(), pos.line + 1),
                location: source_location(rel, pos),
                kind: Some(call.from.kind),
                depth: 1,
            });
        }
    } else {
        let calls: Vec<CallHierarchyOutgoingCall> =
            serde_json::from_value(reply).unwrap_or_default();
        for call in calls.into_iter().take(NAVIGATION_LIMIT) {
            let Ok(u) = Url::parse(call.to.uri.as_str()) else {
                continue;
            };
            let Some(rel) = local_path(&workspace, &u) else {
                results.external += 1;
                continue;
            };
            let pos = call.to.selection_range.start;
            results.items.push(NavigationItem {
                label: format!("→ {}  ({}:{})", call.to.name, rel.display(), pos.line + 1),
                location: source_location(rel, pos),
                kind: Some(call.to.kind),
                depth: 1,
            });
        }
    }
    Ok(results)
}

async fn type_hierarchy_lsp(
    client: LanguageClient,
    workspace: PathBuf,
    uri: Url,
    position: Position,
    documents: Vec<(Url, Arc<str>)>,
) -> Result<NavigationResults> {
    let prep = client
        .request_with_documents(
            documents,
            "textDocument/prepareTypeHierarchy",
            json!({"textDocument": {"uri": uri.as_str()}, "position": position}),
        )
        .await?;
    let items: Vec<TypeHierarchyItem> = serde_json::from_value(prep).unwrap_or_default();
    let Some(root_item) = items.into_iter().next() else {
        return Ok(NavigationResults::default());
    };
    let mut results = NavigationResults::default();
    if let Ok(u) = Url::parse(root_item.uri.as_str())
        && let Some(rel) = local_path(&workspace, &u)
    {
        results.items.push(NavigationItem {
            label: format!("● {}", root_item.name),
            location: source_location(rel, root_item.selection_range.start),
            kind: Some(root_item.kind),
            depth: 0,
        });
    }
    for (method, prefix) in [
        ("typeHierarchy/supertypes", "▲ "),
        ("typeHierarchy/subtypes", "▼ "),
    ] {
        if let Ok(reply) = client
            .request_workspace(method, json!({"item": root_item}))
            .await
            && let Ok(list) = serde_json::from_value::<Vec<TypeHierarchyItem>>(reply)
        {
            for item in list.into_iter().take(120) {
                let Ok(u) = Url::parse(item.uri.as_str()) else {
                    continue;
                };
                let Some(rel) = local_path(&workspace, &u) else {
                    results.external += 1;
                    continue;
                };
                results.items.push(NavigationItem {
                    label: format!(
                        "{prefix}{}  ({}:{})",
                        item.name,
                        rel.display(),
                        item.selection_range.start.line + 1
                    ),
                    location: source_location(rel, item.selection_range.start),
                    kind: Some(item.kind),
                    depth: 1,
                });
            }
        }
    }
    Ok(results)
}

/// Local WorkspaceIndex fallback for Call Hierarchy and Type Hierarchy so hierarchy exploration
/// works immediately across every language even when an external LSP server isn't running!
pub(crate) fn local_hierarchy(
    mode: NavigationMode,
    index: &WorkspaceIndex,
    rel_path: &Path,
    source_text: &str,
    cursor_offset: usize,
    cursor_line: usize,
    overlays: &std::collections::HashMap<PathBuf, Arc<str>>,
) -> (Option<String>, NavigationResults) {
    let symbol = ide_index::identifier_at(source_text, cursor_offset)
        .map(|(_, w)| w)
        .or_else(|| {
            index
                .enclosing_symbols(rel_path, cursor_line)
                .last()
                .map(|s| s.name.clone())
        });
    let Some(symbol) = symbol else {
        return (None, NavigationResults::default());
    };
    let mut results = NavigationResults::default();
    let to_lsp_kind = |k: IndexedSymbolKind| match k {
        IndexedSymbolKind::Module => SymbolKind::MODULE,
        IndexedSymbolKind::Struct => SymbolKind::STRUCT,
        IndexedSymbolKind::Class => SymbolKind::CLASS,
        IndexedSymbolKind::Interface | IndexedSymbolKind::Trait => SymbolKind::INTERFACE,
        IndexedSymbolKind::Enum => SymbolKind::ENUM,
        IndexedSymbolKind::Function => SymbolKind::FUNCTION,
        IndexedSymbolKind::Method => SymbolKind::METHOD,
        IndexedSymbolKind::Constant => SymbolKind::CONSTANT,
        IndexedSymbolKind::TypeAlias => SymbolKind::TYPE_PARAMETER,
    };

    match mode {
        NavigationMode::CallHierarchyIncoming => {
            results.items.push(NavigationItem {
                label: format!("● {symbol} (Callers)"),
                location: SourceLocation {
                    path: rel_path.to_path_buf(),
                    line: cursor_line,
                    column: 0,
                    utf16_column: false,
                },
                kind: Some(SymbolKind::FUNCTION),
                depth: 0,
            });
            for site in index.incoming_calls(&symbol, overlays, 120) {
                let scope = site
                    .caller_container
                    .as_deref()
                    .map(|c| format!("{c}::"))
                    .unwrap_or_default();
                results.items.push(NavigationItem {
                    label: format!(
                        "← {scope}{}  ({}:{})  {}",
                        site.caller_name,
                        site.rel_path.display(),
                        site.line + 1,
                        site.excerpt
                    ),
                    location: SourceLocation {
                        path: site.rel_path,
                        line: site.line,
                        column: site.column,
                        utf16_column: false,
                    },
                    kind: Some(to_lsp_kind(site.caller_kind)),
                    depth: 1,
                });
            }
        }
        NavigationMode::CallHierarchyOutgoing => {
            results.items.push(NavigationItem {
                label: format!("● {symbol} (Callees)"),
                location: SourceLocation {
                    path: rel_path.to_path_buf(),
                    line: cursor_line,
                    column: 0,
                    utf16_column: false,
                },
                kind: Some(SymbolKind::FUNCTION),
                depth: 0,
            });
            for site in index.outgoing_calls(rel_path, cursor_line, source_text, 120) {
                results.items.push(NavigationItem {
                    label: format!(
                        "→ {}  ({}:{})",
                        site.caller_name,
                        site.rel_path.display(),
                        site.line + 1
                    ),
                    location: SourceLocation {
                        path: site.rel_path,
                        line: site.line,
                        column: site.column,
                        utf16_column: false,
                    },
                    kind: Some(to_lsp_kind(site.caller_kind)),
                    depth: 1,
                });
            }
        }
        NavigationMode::TypeHierarchy => {
            results.items.push(NavigationItem {
                label: format!("● {symbol} (Type Hierarchy)"),
                location: SourceLocation {
                    path: rel_path.to_path_buf(),
                    line: cursor_line,
                    column: 0,
                    utf16_column: false,
                },
                kind: Some(SymbolKind::STRUCT),
                depth: 0,
            });
            let (supers, subs) = index.type_hierarchy(&symbol);
            for sup in supers {
                results.items.push(NavigationItem {
                    label: format!("▲ {}  {}", sup.name, sup.detail),
                    location: SourceLocation {
                        path: sup.rel_path.unwrap_or_else(|| rel_path.to_path_buf()),
                        line: sup.line,
                        column: sup.column,
                        utf16_column: false,
                    },
                    kind: Some(to_lsp_kind(sup.kind)),
                    depth: 1,
                });
            }
            for sub in subs {
                let p = sub.rel_path.unwrap_or_else(|| rel_path.to_path_buf());
                results.items.push(NavigationItem {
                    label: format!("▼ {}  ({}:{})", sub.name, p.display(), sub.line + 1),
                    location: SourceLocation {
                        path: p,
                        line: sub.line,
                        column: sub.column,
                        utf16_column: false,
                    },
                    kind: Some(to_lsp_kind(sub.kind)),
                    depth: 1,
                });
            }
        }
        _ => {}
    }

    (Some(symbol), results)
}

pub(crate) fn local_path(workspace: &Path, uri: &Url) -> Option<PathBuf> {
    let absolute = uri.to_file_path().ok()?;
    let relative = absolute.strip_prefix(workspace).ok()?;
    (!relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_))))
    .then(|| relative.to_owned())
}

fn source_location(path: PathBuf, position: Position) -> SourceLocation {
    SourceLocation {
        path,
        line: position.line as usize,
        column: position.character as usize,
        utf16_column: true,
    }
}

fn outline(workspace: &Path, path: &Path, response: Value) -> Result<NavigationResults> {
    let mut results = NavigationResults::default();
    match serde_json::from_value::<Option<DocumentSymbolResponse>>(response)? {
        Some(DocumentSymbolResponse::Nested(symbols)) => {
            push_symbols(&symbols, path, 0, &mut results)
        }
        Some(DocumentSymbolResponse::Flat(symbols)) => {
            for symbol in symbols {
                let Ok(uri) = Url::parse(symbol.location.uri.as_str()) else {
                    continue;
                };
                let Some(path) = local_path(workspace, &uri) else {
                    results.external += 1;
                    continue;
                };
                if results.items.len() == NAVIGATION_LIMIT {
                    results.truncated = true;
                    break;
                }
                results.items.push(NavigationItem {
                    label: symbol.name,
                    location: source_location(path, symbol.location.range.start),
                    kind: Some(symbol.kind),
                    depth: 0,
                });
            }
        }
        None => {}
    }
    Ok(results)
}

fn push_symbols(
    symbols: &[DocumentSymbol],
    path: &Path,
    depth: usize,
    results: &mut NavigationResults,
) {
    for symbol in symbols {
        if results.items.len() == NAVIGATION_LIMIT {
            results.truncated = true;
            return;
        }
        results.items.push(NavigationItem {
            label: symbol.name.clone(),
            location: source_location(path.to_owned(), symbol.selection_range.start),
            kind: Some(symbol.kind),
            depth,
        });
        if let Some(children) = &symbol.children {
            push_symbols(children, path, depth + 1, results);
        }
    }
}

fn references(
    workspace: &Path,
    response: Value,
    mut previews: BTreeMap<PathBuf, Arc<str>>,
) -> Result<NavigationResults> {
    let mut results = NavigationResults::default();
    let mut locations: Vec<_> = serde_json::from_value::<Option<Vec<Location>>>(response)?
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            let Some(path) = Url::parse(item.uri.as_str())
                .ok()
                .and_then(|uri| local_path(workspace, &uri))
            else {
                results.external += 1;
                return None;
            };
            Some((path, item.range.start.line, item.range.start.character))
        })
        .collect();
    locations.sort_unstable();
    locations.dedup();
    results.truncated = locations.len() > NAVIGATION_LIMIT;
    let mut previous_file = None;
    let mut lines = Vec::new();
    for (path, line, column) in locations.into_iter().take(NAVIGATION_LIMIT) {
        if previous_file.as_ref() != Some(&path) {
            let text = previews.remove(&path).or_else(|| {
                let file = workspace.join(&path).canonicalize().ok()?;
                file.starts_with(workspace)
                    .then(|| read_text(&file))
                    .flatten()
                    .map(Arc::from)
            });
            lines = text.map_or_else(Vec::new, |text| {
                text.lines()
                    .map(|line| line.trim().chars().take(140).collect::<String>())
                    .collect()
            });
            previous_file = Some(path.clone());
        }
        let label = lines
            .get(line as usize)
            .filter(|line| !line.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        results.items.push(NavigationItem {
            label,
            location: source_location(path, Position::new(line, column)),
            kind: None,
            depth: 0,
        });
    }
    Ok(results)
}
