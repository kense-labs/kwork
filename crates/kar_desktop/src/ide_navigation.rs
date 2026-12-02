//! Language-server locations used by the local IDE navigation panel.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use lsp_types::{DocumentSymbol, DocumentSymbolResponse, Location, Position, SymbolKind};
use serde_json::{Value, json};
use url::Url;

use crate::{ide_language::LanguageClient, ide_search::read_text, workbench::SourceLocation};

const NAVIGATION_LIMIT: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavigationMode {
    Outline,
    References,
}

impl NavigationMode {
    pub(crate) fn supported(self, client: &LanguageClient) -> bool {
        match self {
            Self::Outline => client.document_symbols,
            Self::References => client.references,
        }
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
    }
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
