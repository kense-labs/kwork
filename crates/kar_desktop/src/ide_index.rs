//! Fast background workspace file & multi-language symbol indexer for KDE.
//!
//! Powers:
//! - Unlimited-depth fuzzy Quick Open (`Cmd+P`) via `ignore::WalkBuilder`
//! - Workspace-wide Symbol Search (`Cmd+T`) across Rust, C/C++, C#, TS/JS, Python, Go, K, etc.
//! - Enclosing symbol breadcrumbs for the active cursor line
//! - Local fallback IntelliSense completions, hover signatures, and signature help
//! - Local Call Hierarchy (incoming/outgoing) and Type Hierarchy (supertypes/subtypes)

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use ignore::WalkBuilder;
use lsp_types::{CompletionItem, CompletionItemKind, Documentation, MarkupContent, MarkupKind};

/// Maximum files indexed per workspace to stay responsive on huge monorepos.
pub const MAX_INDEXED_FILES: usize = 20_000;
/// Maximum file size scanned for symbols (skip minified bundles / generated blobs).
const MAX_SYMBOL_FILE_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IndexedSymbolKind {
    Module,
    Struct,
    Class,
    Interface,
    Trait,
    Enum,
    Function,
    Method,
    Constant,
    TypeAlias,
}

impl IndexedSymbolKind {
    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Module => "mod",
            Self::Struct => "struct",
            Self::Class => "class",
            Self::Interface => "iface",
            Self::Trait => "trait",
            Self::Enum => "enum",
            Self::Function => "fn",
            Self::Method => "method",
            Self::Constant => "const",
            Self::TypeAlias => "type",
        }
    }

    pub fn completion_kind(self) -> CompletionItemKind {
        match self {
            Self::Module => CompletionItemKind::MODULE,
            Self::Struct => CompletionItemKind::STRUCT,
            Self::Class => CompletionItemKind::CLASS,
            Self::Interface | Self::Trait => CompletionItemKind::INTERFACE,
            Self::Enum => CompletionItemKind::ENUM,
            Self::Function => CompletionItemKind::FUNCTION,
            Self::Method => CompletionItemKind::METHOD,
            Self::Constant => CompletionItemKind::CONSTANT,
            Self::TypeAlias => CompletionItemKind::TYPE_PARAMETER,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: IndexedSymbolKind,
    pub container: Option<String>,
    pub rel_path: PathBuf,
    /// 0-based start line.
    pub line: usize,
    /// 0-based start column.
    pub column: usize,
    /// 0-based estimated end line of the block/declaration.
    pub end_line: usize,
    /// Concise single-line signature excerpt.
    pub signature: String,
    /// Inherited / implemented base types or traits (for Type Hierarchy).
    pub supertypes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSite {
    pub caller_name: String,
    pub caller_container: Option<String>,
    pub caller_kind: IndexedSymbolKind,
    pub rel_path: PathBuf,
    /// 0-based call line.
    pub line: usize,
    /// 0-based call column.
    pub column: usize,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeRelation {
    pub name: String,
    pub kind: IndexedSymbolKind,
    pub rel_path: Option<PathBuf>,
    pub line: usize,
    pub column: usize,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceIndex {
    pub root: PathBuf,
    pub files: Vec<PathBuf>,
    pub symbols: Vec<WorkspaceSymbol>,
    /// Separate `impl Trait for Type` relations for Type Hierarchy without duplicating
    /// phantom `Struct` symbols in `self.symbols` / Go-to-Symbol search.
    impl_edges: Vec<WorkspaceSymbol>,
    /// Per-file symbol indices into `self.symbols`.
    by_file: HashMap<PathBuf, Vec<usize>>,
    /// Lowercase symbol name -> indices into `self.symbols`.
    by_name: HashMap<String, Vec<usize>>,
    /// Monotonic revision bumped on every rebuild / incremental update.
    pub revision: u64,
}

impl WorkspaceIndex {
    /// Build a complete workspace index on a background thread.
    pub fn build(root: &Path, revision: u64) -> Self {
        let mut files = Vec::new();
        let mut symbols = Vec::new();
        let mut impl_edges = Vec::new();

        let walker = WalkBuilder::new(root)
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                if entry.depth() > 0
                    && matches!(
                        name.as_ref(),
                        ".git"
                            | "target"
                            | "node_modules"
                            | ".next"
                            | "dist"
                            | "build"
                            | "obj"
                            | "bin"
                            | "__pycache__"
                            | ".venv"
                            | ".idea"
                            | ".vs"
                    )
                {
                    return false;
                }
                true
            })
            .build();

        for entry in walker.flatten() {
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let abs = entry.path();
            let Ok(rel) = abs.strip_prefix(root) else {
                continue;
            };
            let rel_buf = rel.to_path_buf();
            files.push(rel_buf.clone());

            if is_symbol_source_file(&rel_buf)
                && entry
                    .metadata()
                    .map(|m| m.len() <= MAX_SYMBOL_FILE_BYTES)
                    .unwrap_or(false)
                && let Ok(text) = std::fs::read_to_string(abs)
            {
                let (file_syms, file_impls) = extract_symbols_and_impls(&rel_buf, &text);
                symbols.extend(file_syms);
                impl_edges.extend(file_impls);
            }
            if files.len() >= MAX_INDEXED_FILES {
                break;
            }
        }

        files.sort();
        let mut index = Self {
            root: root.to_path_buf(),
            files,
            symbols,
            impl_edges,
            by_file: HashMap::new(),
            by_name: HashMap::new(),
            revision,
        };
        index.rebuild_lookups();
        index
    }

    /// Incrementally re-index a single saved or edited file in place.
    pub fn update_file(&mut self, rel_path: &Path, text: &str) {
        if !self.files.iter().any(|p| p == rel_path) {
            self.files.push(rel_path.to_path_buf());
            self.files.sort();
        }
        self.symbols.retain(|s| s.rel_path != rel_path);
        self.impl_edges.retain(|s| s.rel_path != rel_path);
        if is_symbol_source_file(rel_path) && (text.len() as u64) <= MAX_SYMBOL_FILE_BYTES {
            let (file_syms, file_impls) = extract_symbols_and_impls(rel_path, text);
            self.symbols.extend(file_syms);
            self.impl_edges.extend(file_impls);
        }
        self.revision = self.revision.wrapping_add(1);
        self.rebuild_lookups();
    }

    fn rebuild_lookups(&mut self) {
        self.by_file.clear();
        self.by_name.clear();
        for (idx, sym) in self.symbols.iter().enumerate() {
            self.by_file
                .entry(sym.rel_path.clone())
                .or_default()
                .push(idx);
            self.by_name
                .entry(sym.name.to_ascii_lowercase())
                .or_default()
                .push(idx);
        }
    }

    /// Fuzzy search workspace file paths (higher score = better match).
    pub fn search_files(&self, query: &str, limit: usize) -> Vec<PathBuf> {
        let q = query.trim();
        if q.is_empty() {
            return self.files.iter().take(limit).cloned().collect();
        }
        let mut scored: Vec<(i32, &PathBuf)> = self
            .files
            .iter()
            .filter_map(|path| {
                let path_str = path.to_string_lossy();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                let name_score = fuzzy_score(q, &name).map(|s| s + 40);
                let path_score = fuzzy_score(q, &path_str);
                let best = match (name_score, path_score) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }?;
                // Slightly prefer shorter paths on tie.
                Some((best - (path_str.len() as i32 / 8), path))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Fuzzy search workspace symbols by name or `Container::name`.
    pub fn search_symbols(&self, query: &str, limit: usize) -> Vec<WorkspaceSymbol> {
        let q = query.trim();
        if q.is_empty() {
            return self.symbols.iter().take(limit).cloned().collect();
        }
        let mut scored: Vec<(i32, &WorkspaceSymbol)> = self
            .symbols
            .iter()
            .filter_map(|sym| {
                let name_score = fuzzy_score(q, &sym.name).map(|s| s + 30);
                let full_score = sym.container.as_deref().and_then(|c| {
                    let combined = format!("{c}::{}", sym.name);
                    fuzzy_score(q, &combined)
                });
                let best = match (name_score, full_score) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }?;
                Some((best, sym))
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.name.len().cmp(&b.1.name.len()))
                .then_with(|| a.1.rel_path.cmp(&b.1.rel_path))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(_, s)| s.clone())
            .collect()
    }

    /// Symbols in a specific relative file path.
    pub fn file_symbols(&self, rel_path: &Path) -> Vec<WorkspaceSymbol> {
        self.by_file
            .get(rel_path)
            .map(|indices| {
                indices
                    .iter()
                    .filter_map(|&i| self.symbols.get(i).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Enclosing symbol breadcrumb chain for a 0-based line in a file.
    pub fn enclosing_symbols(&self, rel_path: &Path, line: usize) -> Vec<WorkspaceSymbol> {
        let mut matches: Vec<WorkspaceSymbol> = self
            .file_symbols(rel_path)
            .into_iter()
            .filter(|sym| sym.line <= line && line <= sym.end_line)
            .collect();
        // Outer container first, inner symbol last.
        matches.sort_by_key(|sym| (sym.line, std::cmp::Reverse(sym.end_line)));
        matches
    }

    /// Look up exact definitions matching `name`.
    pub fn definitions_by_name(&self, name: &str) -> Vec<WorkspaceSymbol> {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .map(|indices| {
                indices
                    .iter()
                    .filter_map(|&i| self.symbols.get(i).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Local Call Hierarchy: find workspace call sites invoking `target_name` (incoming callers)
    /// and callees invoked inside the body of `target_symbol` (outgoing callees).
    pub fn incoming_calls(
        &self,
        target_name: &str,
        overlays: &HashMap<PathBuf, Arc<str>>,
        limit: usize,
    ) -> Vec<CallSite> {
        if target_name.len() < 2 {
            return Vec::new();
        }
        let mut results = Vec::new();
        for rel in &self.files {
            if !is_symbol_source_file(rel) {
                continue;
            }
            let content = if let Some(ov) = overlays.get(rel) {
                ov.to_string()
            } else if let Ok(text) = std::fs::read_to_string(self.root.join(rel)) {
                text
            } else {
                continue;
            };
            if !content.contains(target_name) {
                continue;
            }
            let file_syms = self.file_symbols(rel);
            for (line_idx, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//")
                    || trimmed.starts_with('#')
                    || trimmed.starts_with("/*")
                    || trimmed.starts_with('*')
                {
                    continue;
                }
                for col in find_call_occurrences(line, target_name) {
                    // Skip the symbol's own declaration line.
                    if is_declaration_line(trimmed, target_name) {
                        continue;
                    }
                    let enclosing = file_syms
                        .iter()
                        .filter(|s| s.line <= line_idx && line_idx <= s.end_line)
                        .max_by_key(|s| s.line);
                    let (caller_name, caller_container, caller_kind) = match enclosing {
                        Some(sym) => (sym.name.clone(), sym.container.clone(), sym.kind),
                        None => (
                            rel.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "<top-level>".into()),
                            None,
                            IndexedSymbolKind::Module,
                        ),
                    };
                    results.push(CallSite {
                        caller_name,
                        caller_container,
                        caller_kind,
                        rel_path: rel.clone(),
                        line: line_idx,
                        column: col,
                        excerpt: truncate_excerpt(trimmed, 96),
                    });
                    if results.len() >= limit {
                        return results;
                    }
                }
            }
        }
        results
    }

    pub fn outgoing_calls(
        &self,
        rel_path: &Path,
        cursor_line: usize,
        source_text: &str,
        limit: usize,
    ) -> Vec<CallSite> {
        let file_syms = extract_symbols(rel_path, source_text);
        let enclosing = file_syms
            .iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    IndexedSymbolKind::Function | IndexedSymbolKind::Method
                ) && s.line <= cursor_line
                    && cursor_line <= s.end_line
            })
            .max_by_key(|s| s.line);
        let (start, end, self_name) = match enclosing {
            Some(sym) => (sym.line, sym.end_line, sym.name.as_str()),
            None => (
                cursor_line.saturating_sub(2),
                cursor_line.saturating_add(30),
                "",
            ),
        };
        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for (line_idx, line) in source_text.lines().enumerate() {
            if line_idx < start || line_idx > end {
                continue;
            }
            let trimmed = line.trim();
            if line_idx == start
                || trimmed.starts_with("//")
                || trimmed.starts_with('#')
                || trimmed.starts_with("/*")
            {
                continue;
            }
            for (callee, col) in extract_call_targets(line) {
                if callee == self_name || is_keyword(&callee) {
                    continue;
                }
                if !seen.insert(callee.clone()) {
                    continue;
                }
                let def = self.definitions_by_name(&callee).into_iter().next();
                let (target_path, target_line, target_col, target_kind, target_container) =
                    match def {
                        Some(d) => (d.rel_path, d.line, d.column, d.kind, d.container),
                        None => (
                            rel_path.to_path_buf(),
                            line_idx,
                            col,
                            IndexedSymbolKind::Function,
                            None,
                        ),
                    };
                results.push(CallSite {
                    caller_name: callee,
                    caller_container: target_container,
                    caller_kind: target_kind,
                    rel_path: target_path,
                    line: target_line,
                    column: target_col,
                    excerpt: truncate_excerpt(trimmed, 96),
                });
                if results.len() >= limit {
                    return results;
                }
            }
        }
        results
    }

    /// Local Type Hierarchy: find supertypes (base classes/traits) and subtypes (implementors/subclasses).
    pub fn type_hierarchy(&self, type_name: &str) -> (Vec<TypeRelation>, Vec<TypeRelation>) {
        let mut supertypes = Vec::new();
        let mut subtypes = Vec::new();
        let mut seen_super = HashSet::new();
        let mut seen_sub = HashSet::new();

        for sym in self.symbols.iter().chain(self.impl_edges.iter()) {
            if sym.name == type_name {
                for base in &sym.supertypes {
                    if seen_super.insert(base.clone()) {
                        let def = self.definitions_by_name(base).into_iter().next();
                        supertypes.push(TypeRelation {
                            name: base.clone(),
                            kind: def
                                .as_ref()
                                .map(|d| d.kind)
                                .unwrap_or(IndexedSymbolKind::Trait),
                            rel_path: def.as_ref().map(|d| d.rel_path.clone()),
                            line: def.as_ref().map(|d| d.line).unwrap_or(sym.line),
                            column: def.as_ref().map(|d| d.column).unwrap_or(0),
                            detail: sym.signature.clone(),
                        });
                    }
                }
            } else if sym.supertypes.iter().any(|b| b == type_name)
                && seen_sub.insert((sym.name.clone(), sym.rel_path.clone(), sym.line))
            {
                subtypes.push(TypeRelation {
                    name: sym.name.clone(),
                    kind: sym.kind,
                    rel_path: Some(sym.rel_path.clone()),
                    line: sym.line,
                    column: sym.column,
                    detail: sym.signature.clone(),
                });
            }
        }
        (supertypes, subtypes)
    }

    /// Build smart local completion items combining current buffer tokens, workspace symbols,
    /// language keywords, and user/plugin snippets.
    pub fn local_completions(
        &self,
        source_text: &str,
        prefix: &str,
        language_id: &str,
        plugin_snippets: &[PluginSnippetEntry],
        limit: usize,
    ) -> Vec<CompletionItem> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut scored: Vec<(i32, CompletionItem)> = Vec::new();
        let p_low = prefix.to_ascii_lowercase();

        // 1. Plugin & built-in snippets (highest boost on exact prefix match).
        for snip in plugin_snippets {
            if !snip.languages.is_empty()
                && !snip
                    .languages
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(language_id))
            {
                continue;
            }
            let score = if p_low.is_empty() {
                50
            } else if let Some(s) = fuzzy_score(prefix, &snip.prefix) {
                s + 60
            } else {
                continue;
            };
            if !seen.insert(format!("snip:{}", snip.prefix)) {
                continue;
            }
            scored.push((
                score,
                CompletionItem {
                    label: snip.prefix.clone(),
                    kind: Some(CompletionItemKind::SNIPPET),
                    detail: Some(snip.description.clone()),
                    insert_text: Some(strip_snippet_placeholders(&snip.body)),
                    documentation: Some(Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: format!(
                            "**{}**\n\n```{}\n{}\n```",
                            snip.description, language_id, snip.body
                        ),
                    })),
                    ..Default::default()
                },
            ));
        }

        // 2. Language keywords.
        for &kw in language_keywords(language_id) {
            let score = if p_low.is_empty() {
                20
            } else if let Some(s) = fuzzy_score(prefix, kw) {
                s + 25
            } else {
                continue;
            };
            if seen.insert(kw.to_string()) {
                scored.push((
                    score,
                    CompletionItem {
                        label: kw.to_string(),
                        kind: Some(CompletionItemKind::KEYWORD),
                        detail: Some(format!("{language_id} keyword")),
                        ..Default::default()
                    },
                ));
            }
        }

        // 3. Identifiers from current buffer (fast single pass).
        for ident in collect_buffer_identifiers(source_text) {
            if ident.len() < 2 || ident == prefix {
                continue;
            }
            let score = if p_low.is_empty() {
                15
            } else if let Some(s) = fuzzy_score(prefix, &ident) {
                s + 35
            } else {
                continue;
            };
            if seen.insert(ident.clone()) {
                scored.push((
                    score,
                    CompletionItem {
                        label: ident,
                        kind: Some(CompletionItemKind::VARIABLE),
                        detail: Some("buffer identifier".to_string()),
                        ..Default::default()
                    },
                ));
            }
        }

        // 4. Workspace symbols from index.
        for sym in &self.symbols {
            let score = if p_low.is_empty() {
                10
            } else if let Some(s) = fuzzy_score(prefix, &sym.name) {
                s + 30
            } else {
                continue;
            };
            if seen.insert(sym.name.clone()) {
                let container = sym
                    .container
                    .as_deref()
                    .map(|c| format!("{c} · "))
                    .unwrap_or_default();
                scored.push((
                    score,
                    CompletionItem {
                        label: sym.name.clone(),
                        kind: Some(sym.kind.completion_kind()),
                        detail: Some(format!(
                            "{container}{}:{}",
                            sym.rel_path.display(),
                            sym.line + 1
                        )),
                        documentation: Some(Documentation::MarkupContent(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: format!(
                                "```{}\n{}\n```\n\n`{}:{}`",
                                language_id,
                                sym.signature,
                                sym.rel_path.display(),
                                sym.line + 1
                            ),
                        })),
                        ..Default::default()
                    },
                ));
            }
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
        scored.into_iter().take(limit).map(|(_, i)| i).collect()
    }

    /// Build a rich Markdown hover card from the workspace symbol index when LSP is unavailable.
    pub fn local_hover_markdown(&self, symbol: &str, language_id: &str) -> Option<String> {
        // Never show cross-language code symbol hovers inside markup/data/doc files (e.g. SVG `x2`).
        if !is_code_language_id(language_id) {
            return None;
        }
        let defs = self.definitions_by_name(symbol);
        if defs.is_empty() {
            return None;
        }
        let mut out = String::new();
        for (i, def) in defs.iter().take(3).enumerate() {
            if i > 0 {
                out.push_str("\n\n---\n\n");
            }
            let scope = def
                .container
                .as_deref()
                .map(|c| format!(" in `{c}`"))
                .unwrap_or_default();
            out.push_str(&format!(
                "```{language_id}\n{}\n```\n\n`{}`{scope} · `{}:{}`",
                def.signature,
                def.kind.short_badge(),
                def.rel_path.display(),
                def.line + 1
            ));
        }
        Some(out)
    }
}

/// Lightweight snippet entry shared between built-in snippets and IDE plugins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSnippetEntry {
    pub prefix: String,
    pub body: String,
    pub description: String,
    pub languages: Vec<String>,
}

/// Built-in idiomatic snippets so IntelliSense feels immediately productive out of the box.
pub fn builtin_snippets() -> Vec<PluginSnippetEntry> {
    vec![
        PluginSnippetEntry {
            prefix: "fn".into(),
            body: "fn ${1:name}(${2:args}) -> ${3:ReturnType} {\n    ${0}\n}".into(),
            description: "Function definition".into(),
            languages: vec!["rust".into(), "klang".into()],
        },
        PluginSnippetEntry {
            prefix: "pfn".into(),
            body: "pub fn ${1:name}(${2:&self}) {\n    ${0}\n}".into(),
            description: "Public function".into(),
            languages: vec!["rust".into()],
        },
        PluginSnippetEntry {
            prefix: "test".into(),
            body: "#[test]\nfn ${1:test_name}() {\n    ${0}\n}".into(),
            description: "Rust unit test".into(),
            languages: vec!["rust".into()],
        },
        PluginSnippetEntry {
            prefix: "impl".into(),
            body: "impl ${1:Type} {\n    ${0}\n}".into(),
            description: "Implementation block".into(),
            languages: vec!["rust".into()],
        },
        PluginSnippetEntry {
            prefix: "match".into(),
            body: "match ${1:expr} {\n    ${2:pat} => ${3:body},\n    _ => ${0}\n}".into(),
            description: "Match expression".into(),
            languages: vec!["rust".into(), "klang".into()],
        },
        PluginSnippetEntry {
            prefix: "iflet".into(),
            body: "if let Some(${1:val}) = ${2:expr} {\n    ${0}\n}".into(),
            description: "if let Some(...)".into(),
            languages: vec!["rust".into()],
        },
        PluginSnippetEntry {
            prefix: "class".into(),
            body: "public class ${1:Name}\n{\n    ${0}\n}".into(),
            description: "C# public class".into(),
            languages: vec!["csharp".into()],
        },
        PluginSnippetEntry {
            prefix: "prop".into(),
            body: "public ${1:string} ${2:Name} { get; set; }".into(),
            description: "C# auto-property".into(),
            languages: vec!["csharp".into()],
        },
        PluginSnippetEntry {
            prefix: "afn".into(),
            body: "async function ${1:name}(${2:args}) {\n  ${0}\n}".into(),
            description: "Async function".into(),
            languages: vec![
                "typescript".into(),
                "tsx".into(),
                "javascript".into(),
                "jsx".into(),
            ],
        },
        PluginSnippetEntry {
            prefix: "def".into(),
            body: "def ${1:name}(${2:self}):\n    ${0:pass}".into(),
            description: "Python function".into(),
            languages: vec!["python".into()],
        },
        PluginSnippetEntry {
            prefix: "func".into(),
            body: "func ${1:name}(${2:args}) ${3:error} {\n\t${0}\n}".into(),
            description: "Go function".into(),
            languages: vec!["go".into()],
        },
    ]
}

/// Convert LSP / TextMate snippet syntax (`${1:default}`, `$0`) into clean inserted text.
pub fn strip_snippet_placeholders(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(close_rel) = body[i + 2..].find('}') {
                    let inner = &body[i + 2..i + 2 + close_rel];
                    if let Some((_, default_val)) = inner.split_once(':') {
                        out.push_str(default_val);
                    }
                    i += 2 + close_rel + 1;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
        }
        let ch = body[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// VS Code / Sublime-style fuzzy scoring (case-insensitive, rewards consecutive hits,
/// word/camelCase/path boundaries, and prefix matches).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let c_chars: Vec<char> = candidate.chars().collect();
    let mut qi = 0usize;
    let mut score: i32 = 0;
    let mut consecutive: i32 = 0;
    let mut prev_matched = false;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if ch.to_ascii_lowercase() == q[qi] {
            score += 10;
            if ci == 0 {
                score += 24;
            }
            if prev_matched {
                consecutive += 1;
                score += 12 + consecutive * 4;
            } else {
                consecutive = 0;
            }
            if ci > 0 {
                let prev = c_chars[ci - 1];
                if matches!(prev, '/' | '\\' | '_' | '-' | '.' | ':')
                    || (prev.is_lowercase() && ch.is_uppercase())
                {
                    score += 18;
                }
            }
            prev_matched = true;
            qi += 1;
            if qi == q.len() {
                // Exact match bonus.
                if c_chars.len() == q.len() {
                    score += 50;
                }
                return Some(score - (c_chars.len() as i32 / 6));
            }
        } else {
            prev_matched = false;
        }
    }
    None
}

pub fn is_symbol_source_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hh"
            | "hpp"
            | "hxx"
            | "cs"
            | "k"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "swift"
    )
}

pub fn is_code_language_id(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "rust"
            | "rs"
            | "c"
            | "cpp"
            | "c++"
            | "csharp"
            | "c#"
            | "cs"
            | "klang"
            | "k"
            | "typescript"
            | "ts"
            | "tsx"
            | "javascript"
            | "js"
            | "jsx"
            | "python"
            | "py"
            | "go"
            | "java"
            | "kotlin"
            | "kt"
            | "swift"
    )
}

/// Extract structural symbols, enclosing block ranges, and type relations from source text.
pub fn extract_symbols(rel_path: &Path, text: &str) -> Vec<WorkspaceSymbol> {
    extract_symbols_and_impls(rel_path, text).0
}

/// Extract structural symbols AND separate `impl Trait for Type` edges (so Go-to-Symbol never
/// lists duplicate phantom Struct entries for trait impls while Type Hierarchy retains all edges).
fn extract_symbols_and_impls(
    rel_path: &Path,
    text: &str,
) -> (Vec<WorkspaceSymbol>, Vec<WorkspaceSymbol>) {
    let ext = rel_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let raw_lines: Vec<&str> = text.lines().collect();
    let clean_lines = strip_comments_and_strings_per_line(text, &ext);
    let clean_refs: Vec<&str> = clean_lines.iter().map(String::as_str).collect();
    let brace_ends = compute_brace_end_lines(&clean_refs);
    let indent_ends = if ext == "py" {
        compute_indent_end_lines(&clean_refs)
    } else {
        Vec::new()
    };

    let mut symbols = Vec::new();
    let mut impl_edges = Vec::new();
    // Track active container scopes: (container_name, end_line).
    let mut containers: Vec<(String, usize)> = Vec::new();

    for (idx, clean_line) in clean_lines.iter().enumerate() {
        while containers.last().is_some_and(|(_, end)| idx > *end) {
            containers.pop();
        }
        let raw_line = raw_lines.get(idx).copied().unwrap_or("");
        let trimmed = clean_line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('#')
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
        {
            continue;
        }

        let end_line = if ext == "py" {
            indent_ends.get(idx).copied().unwrap_or(idx)
        } else {
            brace_ends.get(idx).copied().unwrap_or(idx)
        };
        let current_container = containers.last().map(|(n, _)| n.clone());

        if let Some(parsed) = parse_symbol_line(trimmed, &ext, current_container.as_deref()) {
            let col = find_ident_col(raw_line, &parsed.name);
            let raw_trimmed = raw_line.trim();
            let is_container = matches!(
                parsed.kind,
                IndexedSymbolKind::Struct
                    | IndexedSymbolKind::Class
                    | IndexedSymbolKind::Interface
                    | IndexedSymbolKind::Trait
                    | IndexedSymbolKind::Enum
                    | IndexedSymbolKind::Module
            ) || parsed.opens_container_name.is_some();

            if let Some(scope_name) = parsed.opens_container_name {
                // `impl Trait for Type` records a type relation in `impl_edges` AND opens container scope
                // without duplicating `Type` as a phantom `Struct` in Go-to-Symbol search.
                if let Some((trait_name, for_type)) = parsed.impl_relation {
                    impl_edges.push(WorkspaceSymbol {
                        name: for_type.clone(),
                        kind: IndexedSymbolKind::Struct,
                        container: current_container,
                        rel_path: rel_path.to_path_buf(),
                        line: idx,
                        column: col,
                        end_line,
                        signature: truncate_excerpt(raw_trimmed, 120),
                        supertypes: vec![trait_name],
                    });
                }
                if end_line > idx {
                    containers.push((scope_name, end_line));
                }
                continue;
            }

            let name_for_scope = parsed.name.clone();
            symbols.push(WorkspaceSymbol {
                name: parsed.name,
                kind: parsed.kind,
                container: current_container,
                rel_path: rel_path.to_path_buf(),
                line: idx,
                column: col,
                end_line,
                signature: truncate_excerpt(raw_trimmed, 120),
                supertypes: parsed.supertypes,
            });
            if is_container && end_line > idx {
                containers.push((name_for_scope, end_line));
            }
        }
    }

    (symbols, impl_edges)
}

fn find_ident_col(line: &str, name: &str) -> usize {
    if name.is_empty() {
        return 0;
    }
    let bytes = line.as_bytes();
    let is_ident_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0usize;
    while let Some(rel) = line[start..].find(name) {
        let pos = start + rel;
        let end = pos + name.len();
        let left_ok = pos == 0 || !is_ident_byte(bytes[pos - 1]);
        let right_ok = end >= bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return pos;
        }
        start = pos + 1;
        while start < bytes.len() && !line.is_char_boundary(start) {
            start += 1;
        }
    }
    line.find(name).unwrap_or(0)
}

/// Produce per-line code views with comments, regular strings, Rust raw strings (`r#"..."#`),
/// char literals (`'{'`), JS template literals (`` `...` ``), and Python triple-quoted strings
/// blanked out across lines so neither brace-depth tracking nor symbol extraction ever matches
/// embedded JS/HTML/test fixtures or comments.
fn strip_comments_and_strings_per_line(text: &str, ext: &str) -> Vec<String> {
    let is_rust = ext == "rs" || ext == "k";
    let is_python = ext == "py";
    let is_js_ts = matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs");

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LexState {
        Code,
        BlockComment(usize), // nesting depth (Rust supports nested `/* /* */ */`)
        DoubleString,
        RustRawString(usize), // number of `#` delimiters
        JsTemplate,
        PyTripleDouble,
        PyTripleSingle,
    }

    let mut out = Vec::new();
    let mut state = LexState::Code;

    for line in text.lines() {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut buf = String::with_capacity(len);
        let mut i = 0usize;

        while i < len {
            match state {
                LexState::Code => {
                    let b = bytes[i];
                    if is_python && b == b'#' {
                        break;
                    }
                    if !is_python && b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                        break;
                    }
                    if !is_python && b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                        state = LexState::BlockComment(1);
                        i += 2;
                        continue;
                    }
                    if is_python
                        && i + 2 < len
                        && ((b == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"')
                            || (b == b'\'' && bytes[i + 1] == b'\'' && bytes[i + 2] == b'\''))
                    {
                        state = if b == b'"' {
                            LexState::PyTripleDouble
                        } else {
                            LexState::PyTripleSingle
                        };
                        i += 3;
                        continue;
                    }
                    // Rust raw string: `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
                    if is_rust && (b == b'r' || ((b == b'b' || b == b'c') && i + 1 < len && bytes[i + 1] == b'r')) {
                        let left_boundary = i == 0
                            || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
                        if left_boundary {
                            let r_pos = if b == b'r' { i } else { i + 1 };
                            let mut j = r_pos + 1;
                            let mut hashes = 0usize;
                            while j < len && bytes[j] == b'#' {
                                hashes += 1;
                                j += 1;
                            }
                            if j < len && bytes[j] == b'"' {
                                state = LexState::RustRawString(hashes);
                                buf.push('"');
                                buf.push('"');
                                i = j + 1;
                                continue;
                            }
                        }
                    }
                    if b == b'"' {
                        state = LexState::DoubleString;
                        buf.push('"');
                        buf.push('"');
                        i += 1;
                        continue;
                    }
                    if is_js_ts && b == b'`' {
                        state = LexState::JsTemplate;
                        buf.push('"');
                        buf.push('"');
                        i += 1;
                        continue;
                    }
                    // Single-quoted strings (JS/TS/Python) or char literals (Rust/C/C++/C#/Java/Go).
                    if b == b'\'' {
                        if is_js_ts || is_python {
                            i += 1;
                            while i < len {
                                if bytes[i] == b'\\' {
                                    i = (i + 2).min(len);
                                } else if bytes[i] == b'\'' {
                                    i += 1;
                                    break;
                                } else {
                                    i += 1;
                                }
                            }
                            buf.push(' ');
                            continue;
                        } else {
                            // Char literal like `'{'`, `'\''`, `'\x7f'`, `'\u{1234}'` — distinguish from Rust lifetime `'a`.
                            if i + 1 < len && bytes[i + 1] == b'\\' {
                                let mut j = i + 2;
                                if j < len {
                                    j += 1;
                                }
                                while j < len && bytes[j] != b'\'' && j - i <= 12 {
                                    j += 1;
                                }
                                if j < len && bytes[j] == b'\'' {
                                    buf.push(' ');
                                    i = j + 1;
                                    continue;
                                }
                            } else if let Some(ch) = line[i + 1..].chars().next() {
                                let close = i + 1 + ch.len_utf8();
                                if close < len && bytes[close] == b'\'' {
                                    buf.push(' ');
                                    i = close + 1;
                                    continue;
                                }
                            }
                        }
                    }
                    if let Some(ch) = line[i..].chars().next() {
                        buf.push(ch);
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                LexState::BlockComment(depth) => {
                    if is_rust && bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                        state = LexState::BlockComment(depth + 1);
                        i += 2;
                    } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                        state = if depth <= 1 {
                            LexState::Code
                        } else {
                            LexState::BlockComment(depth - 1)
                        };
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                LexState::DoubleString => {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(len);
                    } else if bytes[i] == b'"' {
                        state = LexState::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                LexState::RustRawString(hashes) => {
                    if bytes[i] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes
                            && i + 1 + matched < len
                            && bytes[i + 1 + matched] == b'#'
                        {
                            matched += 1;
                        }
                        if matched == hashes {
                            state = LexState::Code;
                            i += 1 + hashes;
                            continue;
                        }
                    }
                    i += 1;
                }
                LexState::JsTemplate => {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(len);
                    } else if bytes[i] == b'`' {
                        state = LexState::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                LexState::PyTripleDouble => {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(len);
                    } else if i + 2 < len
                        && bytes[i] == b'"'
                        && bytes[i + 1] == b'"'
                        && bytes[i + 2] == b'"'
                    {
                        state = LexState::Code;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
                LexState::PyTripleSingle => {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(len);
                    } else if i + 2 < len
                        && bytes[i] == b'\''
                        && bytes[i + 1] == b'\''
                        && bytes[i + 2] == b'\''
                    {
                        state = LexState::Code;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        // Single-line double-quoted strings in JS/TS/Python/C/C++/Go/Java/C# do not span unescaped newlines.
        if state == LexState::DoubleString && !is_rust {
            state = LexState::Code;
        }
        out.push(buf);
    }
    out
}

struct ParsedLine {
    name: String,
    kind: IndexedSymbolKind,
    supertypes: Vec<String>,
    opens_container_name: Option<String>,
    impl_relation: Option<(String, String)>,
}

fn parse_symbol_line(trimmed: &str, ext: &str, container: Option<&str>) -> Option<ParsedLine> {
    match ext {
        "rs" | "k" => parse_rust_or_k_line(trimmed, container),
        "py" => parse_python_line(trimmed, container),
        "go" => parse_go_line(trimmed),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => parse_ts_js_line(trimmed, container),
        "cs" | "java" | "kt" | "swift" => parse_csharp_java_line(trimmed, container),
        "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => {
            parse_cpp_line(trimmed, container)
        }
        _ => None,
    }
}

fn strip_rust_vis(s: &str) -> &str {
    let mut rest = s.trim();
    loop {
        if let Some(r) = rest.strip_prefix("pub(")
            && let Some((_, after)) = r.split_once(')')
        {
            rest = after.trim_start();
            continue;
        }
        let mut stripped = false;
        for kw in ["pub ", "async ", "unsafe ", "const ", "extern "] {
            if let Some(r) = rest.strip_prefix(kw) {
                rest = r.trim_start();
                stripped = true;
            }
        }
        if rest.starts_with("\"C\" ") {
            rest = rest[4..].trim_start();
            stripped = true;
        }
        if !stripped {
            break;
        }
    }
    rest
}

fn parse_rust_or_k_line(trimmed: &str, container: Option<&str>) -> Option<ParsedLine> {
    if trimmed.starts_with("use ") || trimmed.starts_with("let ") || trimmed.starts_with("return ")
    {
        return None;
    }
    let rest = strip_rust_vis(trimmed);
    if let Some(r) = rest.strip_prefix("fn ") {
        let name = take_ident(r)?;
        let kind = if container.is_some() {
            IndexedSymbolKind::Method
        } else {
            IndexedSymbolKind::Function
        };
        return Some(ParsedLine {
            name,
            kind,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("struct ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Struct,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("enum ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Enum,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("trait ") {
        let name = take_ident(r)?;
        let supertypes = parse_colon_supertypes(r);
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Trait,
            supertypes,
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("mod ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Module,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("type ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::TypeAlias,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    // Rust/K `const` declarations (including `pub(crate) const FOO: T = ...`), ignoring `const fn`
    // and JS-style `const x = ...` (Rust/K constants always carry a type annotation `:`).
    let mut vis_only = trimmed;
    loop {
        if let Some(r) = vis_only.strip_prefix("pub(")
            && let Some((_, after)) = r.split_once(')')
        {
            vis_only = after.trim_start();
            continue;
        }
        if let Some(r) = vis_only.strip_prefix("pub ") {
            vis_only = r.trim_start();
            continue;
        }
        break;
    }
    if let Some(r) = vis_only.strip_prefix("const ")
        && !r.starts_with("fn ")
        && !r.starts_with("unsafe ")
    {
        let name = take_ident(r)?;
        let after_name = r[name.len()..].trim_start();
        if after_name.starts_with(':') {
            return Some(ParsedLine {
                name,
                kind: IndexedSymbolKind::Constant,
                supertypes: Vec::new(),
                opens_container_name: None,
                impl_relation: None,
            });
        }
    }
    if let Some(r) = rest.strip_prefix("impl")
        && (r.starts_with(' ') || r.starts_with('<'))
    {
        let after_gen = skip_generics(r.trim_start());
        let header = after_gen
            .split('{')
            .next()
            .unwrap_or(after_gen)
            .split(" where ")
            .next()
            .unwrap_or(after_gen)
            .trim();
        if let Some((trait_part, type_part)) = header.split_once(" for ") {
            let trait_name = last_path_ident(trait_part)?;
            let type_name = last_path_ident(type_part)?;
            return Some(ParsedLine {
                name: type_name.clone(),
                kind: IndexedSymbolKind::Struct,
                supertypes: vec![trait_name.clone()],
                opens_container_name: Some(type_name.clone()),
                impl_relation: Some((trait_name, type_name)),
            });
        } else if let Some(type_name) = last_path_ident(header) {
            return Some(ParsedLine {
                name: type_name.clone(),
                kind: IndexedSymbolKind::Struct,
                supertypes: Vec::new(),
                opens_container_name: Some(type_name),
                impl_relation: None,
            });
        }
    }
    None
}

fn parse_python_line(trimmed: &str, container: Option<&str>) -> Option<ParsedLine> {
    let rest = trimmed.strip_prefix("async ").unwrap_or(trimmed);
    if let Some(r) = rest.strip_prefix("class ") {
        let name = take_ident(r)?;
        let mut supertypes = Vec::new();
        if let Some(open) = r.find('(')
            && let Some(close) = r[open + 1..].find(')')
        {
            for base in r[open + 1..open + 1 + close].split(',') {
                if let Some(id) = last_path_ident(base) {
                    supertypes.push(id);
                }
            }
        }
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Class,
            supertypes,
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("def ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: if container.is_some() {
                IndexedSymbolKind::Method
            } else {
                IndexedSymbolKind::Function
            },
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    None
}

fn parse_go_line(trimmed: &str) -> Option<ParsedLine> {
    if let Some(r) = trimmed.strip_prefix("func ") {
        let r = r.trim_start();
        if let Some(after_recv) = r.strip_prefix('(')
            && let Some((_, rest)) = after_recv.split_once(')')
        {
            let name = take_ident(rest.trim_start())?;
            return Some(ParsedLine {
                name,
                kind: IndexedSymbolKind::Method,
                supertypes: Vec::new(),
                opens_container_name: None,
                impl_relation: None,
            });
        }
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Function,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = trimmed.strip_prefix("type ") {
        let name = take_ident(r)?;
        let kind = if r.contains(" interface") {
            IndexedSymbolKind::Interface
        } else if r.contains(" struct") {
            IndexedSymbolKind::Struct
        } else {
            IndexedSymbolKind::TypeAlias
        };
        return Some(ParsedLine {
            name,
            kind,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    None
}

fn parse_ts_js_line(trimmed: &str, container: Option<&str>) -> Option<ParsedLine> {
    let mut rest = trimmed;
    for kw in [
        "export ",
        "default ",
        "declare ",
        "abstract ",
        "async ",
        "public ",
        "private ",
        "protected ",
        "static ",
        "readonly ",
    ] {
        if let Some(r) = rest.strip_prefix(kw) {
            rest = r.trim_start();
        }
    }
    if let Some(r) = rest.strip_prefix("function ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Function,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("class ") {
        let name = take_ident(r)?;
        let supertypes = parse_extends_implements(r);
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Class,
            supertypes,
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("interface ") {
        let name = take_ident(r)?;
        let supertypes = parse_extends_implements(r);
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Interface,
            supertypes,
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("enum ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::Enum,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if let Some(r) = rest.strip_prefix("type ") {
        let name = take_ident(r)?;
        return Some(ParsedLine {
            name,
            kind: IndexedSymbolKind::TypeAlias,
            supertypes: Vec::new(),
            opens_container_name: None,
            impl_relation: None,
        });
    }
    if container.is_some()
        && let Some((before_paren, _)) = rest.split_once('(')
    {
        let cand = before_paren.trim();
        if is_valid_ident(cand) && !is_keyword(cand) && trimmed.contains('{') {
            return Some(ParsedLine {
                name: cand.to_string(),
                kind: IndexedSymbolKind::Method,
                supertypes: Vec::new(),
                opens_container_name: None,
                impl_relation: None,
            });
        }
    }
    None
}

fn parse_csharp_java_line(trimmed: &str, container: Option<&str>) -> Option<ParsedLine> {
    let mut rest = trimmed;
    loop {
        let mut changed = false;
        for kw in [
            "public ",
            "private ",
            "protected ",
            "internal ",
            "static ",
            "abstract ",
            "sealed ",
            "partial ",
            "virtual ",
            "override ",
            "async ",
            "readonly ",
            "final ",
            "open ",
        ] {
            if let Some(r) = rest.strip_prefix(kw) {
                rest = r.trim_start();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (kw, kind) in [
        ("class ", IndexedSymbolKind::Class),
        ("record ", IndexedSymbolKind::Class),
        ("struct ", IndexedSymbolKind::Struct),
        ("interface ", IndexedSymbolKind::Interface),
        ("enum ", IndexedSymbolKind::Enum),
        ("namespace ", IndexedSymbolKind::Module),
    ] {
        if let Some(r) = rest.strip_prefix(kw) {
            let name = take_ident(r)?;
            let supertypes = if matches!(kind, IndexedSymbolKind::Class | IndexedSymbolKind::Struct | IndexedSymbolKind::Interface) {
                let mut v = parse_colon_supertypes(r);
                v.extend(parse_extends_implements(r));
                v
            } else {
                Vec::new()
            };
            return Some(ParsedLine {
                name,
                kind,
                supertypes,
                opens_container_name: None,
                impl_relation: None,
            });
        }
    }
    if container.is_some()
        && let Some((before_paren, _)) = rest.split_once('(')
        && !trimmed.ends_with(';')
    {
        let words: Vec<&str> = before_paren.split_whitespace().collect();
        if words.len() >= 2
            && let Some(&last) = words.last()
        {
            let clean = last.split('<').next().unwrap_or(last);
            if is_valid_ident(clean) && !is_keyword(clean) {
                return Some(ParsedLine {
                    name: clean.to_string(),
                    kind: IndexedSymbolKind::Method,
                    supertypes: Vec::new(),
                    opens_container_name: None,
                    impl_relation: None,
                });
            }
        }
    }
    None
}

fn parse_cpp_line(trimmed: &str, container: Option<&str>) -> Option<ParsedLine> {
    if trimmed.starts_with("return ") || trimmed.starts_with("if ") || trimmed.starts_with("while ")
    {
        return None;
    }
    for (kw, kind) in [
        ("class ", IndexedSymbolKind::Class),
        ("struct ", IndexedSymbolKind::Struct),
        ("enum class ", IndexedSymbolKind::Enum),
        ("enum ", IndexedSymbolKind::Enum),
        ("namespace ", IndexedSymbolKind::Module),
    ] {
        if let Some(r) = trimmed.strip_prefix(kw)
            && !trimmed.ends_with(';')
        {
            let name = take_ident(r)?;
            let supertypes = parse_colon_supertypes(r);
            return Some(ParsedLine {
                name,
                kind,
                supertypes,
                opens_container_name: None,
                impl_relation: None,
            });
        }
    }
    if let Some((before_paren, after)) = trimmed.split_once('(')
        && after.contains(')')
        && !trimmed.ends_with(';')
    {
        let tokens: Vec<&str> = before_paren.split_whitespace().collect();
        if tokens.len() >= 2
            && let Some(&raw_name) = tokens.last()
        {
            let clean = raw_name
                .trim_start_matches(['*', '&'])
                .rsplit("::")
                .next()
                .unwrap_or(raw_name);
            if is_valid_ident(clean) && !is_keyword(clean) {
                return Some(ParsedLine {
                    name: clean.to_string(),
                    kind: if container.is_some() || raw_name.contains("::") {
                        IndexedSymbolKind::Method
                    } else {
                        IndexedSymbolKind::Function
                    },
                    supertypes: Vec::new(),
                    opens_container_name: None,
                    impl_relation: None,
                });
            }
        }
    }
    None
}

fn compute_brace_end_lines(lines: &[&str]) -> Vec<usize> {
    let mut ends: Vec<usize> = (0..lines.len()).collect();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut depth: usize = 0;
    for (idx, &line) in lines.iter().enumerate() {
        let mut opens = 0usize;
        let mut closes = 0usize;
        let mut in_str = false;
        let mut prev = '\0';
        for ch in line.chars() {
            if ch == '"' && prev != '\\' {
                in_str = !in_str;
            } else if !in_str {
                if ch == '{' {
                    opens += 1;
                } else if ch == '}' {
                    closes += 1;
                }
            }
            prev = ch;
        }
        if opens > 0 {
            stack.push((idx, depth));
        }
        depth = depth.saturating_add(opens);
        for _ in 0..closes {
            depth = depth.saturating_sub(1);
            while stack.last().is_some_and(|&(_, start_depth)| depth <= start_depth) {
                if let Some((start_line, _)) = stack.pop() {
                    ends[start_line] = idx;
                }
            }
        }
    }
    for (start_line, _) in stack {
        ends[start_line] = lines.len().saturating_sub(1);
    }
    ends
}

fn compute_indent_end_lines(lines: &[&str]) -> Vec<usize> {
    let mut ends: Vec<usize> = (0..lines.len()).collect();
    for (idx, &line) in lines.iter().enumerate() {
        if !line.trim_end().ends_with(':') {
            continue;
        }
        let base_indent = line.len() - line.trim_start().len();
        let mut last_body = idx;
        for (j, &next) in lines.iter().enumerate().skip(idx + 1) {
            let t = next.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let indent = next.len() - next.trim_start().len();
            if indent <= base_indent {
                break;
            }
            last_body = j;
        }
        ends[idx] = last_body;
    }
    ends
}

fn take_ident(s: &str) -> Option<String> {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .take_while(|&(i, ch)| {
            if i == 0 {
                ch.is_alphabetic() || ch == '_'
            } else {
                ch.is_alphanumeric() || ch == '_'
            }
        })
        .last()
        .map(|(i, ch)| i + ch.len_utf8())?;
    Some(s[..end].to_string())
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn skip_generics(s: &str) -> &str {
    if !s.starts_with('<') {
        return s;
    }
    let mut depth = 0usize;
    for (i, ch) in s.char_indices() {
        if ch == '<' {
            depth += 1;
        } else if ch == '>' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return s[i + 1..].trim_start();
            }
        }
    }
    s
}

fn last_path_ident(s: &str) -> Option<String> {
    let base = s.split('<').next().unwrap_or(s).trim();
    let tail = base.rsplit("::").next().unwrap_or(base).rsplit('.').next().unwrap_or(base);
    take_ident(tail.trim_start_matches(['&', '*', ' ']))
}

fn parse_colon_supertypes(after_name: &str) -> Vec<String> {
    let header = after_name.split('{').next().unwrap_or(after_name);
    let Some((_, rhs)) = header.split_once(':') else {
        return Vec::new();
    };
    rhs.split([',', '+'])
        .filter_map(|part| {
            let p = part
                .trim()
                .trim_start_matches("public ")
                .trim_start_matches("protected ")
                .trim_start_matches("private ")
                .trim_start_matches("virtual ");
            last_path_ident(p)
        })
        .filter(|id| !is_keyword(id) && id != "Sized" && id != "Send" && id != "Sync")
        .collect()
}

fn parse_extends_implements(after_name: &str) -> Vec<String> {
    let header = after_name.split('{').next().unwrap_or(after_name);
    let mut out = Vec::new();
    for kw in [" extends ", " implements "] {
        if let Some((_, rest)) = header.split_once(kw) {
            let segment = rest
                .split(" implements ")
                .next()
                .unwrap_or(rest)
                .split(" extends ")
                .next()
                .unwrap_or(rest);
            for item in segment.split(',') {
                if let Some(id) = last_path_ident(item)
                    && !is_keyword(&id)
                {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn find_call_occurrences(line: &str, name: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = line.as_bytes();
    let mut offset = 0;
    while let Some(rel) = line[offset..].find(name) {
        let start = offset + rel;
        let end = start + name.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_rest = line[end..].trim_start();
        let right_ok = right_rest.starts_with('(') || right_rest.starts_with("::<");
        if left_ok && right_ok {
            hits.push(start);
        }
        offset = end;
    }
    hits
}

fn extract_call_targets(line: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' && i > 0 {
            let mut end = i;
            while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let mut start = end;
            while start > 0 && is_ident_byte(bytes[start - 1]) {
                start -= 1;
            }
            if start < end {
                let ident = &line[start..end];
                if is_valid_ident(ident) {
                    out.push((ident.to_string(), start));
                }
            }
        }
        i += 1;
    }
    out
}

fn is_declaration_line(trimmed: &str, name: &str) -> bool {
    let rest = strip_rust_vis(trimmed);
    let patterns = [
        format!("fn {name}"),
        format!("def {name}"),
        format!("func {name}"),
        format!("function {name}"),
    ];
    patterns.iter().any(|p| rest.starts_with(p.as_str()))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn collect_buffer_identifiers(text: &str) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut start: Option<usize> = None;
    for (i, ch) in text.char_indices() {
        if ch.is_alphanumeric() || ch == '_' {
            if start.is_none() && (ch.is_alphabetic() || ch == '_') {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            let word = &text[s..i];
            if word.len() >= 2 && word.len() <= 64 {
                *counts.entry(word).or_insert(0) += 1;
            }
        }
    }
    if let Some(s) = start {
        let word = &text[s..];
        if word.len() >= 2 && word.len() <= 64 {
            *counts.entry(word).or_insert(0) += 1;
        }
    }
    let mut items: Vec<(&str, usize)> = counts.into_iter().collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    items
        .into_iter()
        .take(256)
        .map(|(w, _)| w.to_string())
        .collect()
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "loop"
            | "match"
            | "switch"
            | "case"
            | "return"
            | "break"
            | "continue"
            | "fn"
            | "def"
            | "func"
            | "function"
            | "let"
            | "const"
            | "var"
            | "mut"
            | "pub"
            | "struct"
            | "enum"
            | "class"
            | "trait"
            | "interface"
            | "impl"
            | "type"
            | "mod"
            | "use"
            | "import"
            | "from"
            | "as"
            | "new"
            | "sizeof"
            | "typeof"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
            | "true"
            | "false"
            | "self"
            | "Self"
            | "super"
            | "this"
            | "catch"
            | "throw"
            | "await"
            | "async"
    )
}

fn language_keywords(lang: &str) -> &'static [&'static str] {
    match lang.to_ascii_lowercase().as_str() {
        "rust" | "rs" => &[
            "fn", "pub", "let", "mut", "const", "static", "struct", "enum", "trait", "impl",
            "match", "if", "else", "for", "while", "loop", "async", "await", "return", "where",
            "use", "mod", "crate", "self", "Self", "Option", "Result", "Some", "None", "Ok", "Err",
            "Vec", "String", "HashMap", "Arc",
        ],
        "csharp" | "cs" => &[
            "public", "private", "protected", "internal", "class", "struct", "record", "interface",
            "enum", "namespace", "using", "async", "await", "return", "var", "readonly", "static",
            "override", "virtual", "sealed", "Task", "List", "Dictionary", "string", "bool",
        ],
        "cpp" | "c" | "c++" => &[
            "class", "struct", "namespace", "template", "typename", "constexpr", "const", "auto",
            "virtual", "override", "public", "private", "protected", "return", "nullptr",
            "std::vector", "std::string", "std::unique_ptr", "std::optional",
        ],
        "typescript" | "tsx" | "javascript" | "jsx" => &[
            "const", "let", "function", "async", "await", "interface", "type", "class", "extends",
            "implements", "export", "import", "return", "readonly", "Promise", "Record",
        ],
        "python" | "py" => &[
            "def", "class", "async", "await", "return", "import", "from", "with", "yield", "match",
            "case", "None", "True", "False", "self", "dataclass",
        ],
        "go" => &[
            "func", "type", "struct", "interface", "package", "import", "return", "defer", "go",
            "chan", "select", "range", "make", "append", "error", "context",
        ],
        "klang" | "k" => &[
            "fn", "struct", "enum", "trait", "impl", "let", "mut", "match", "if", "else", "for",
            "while", "return", "pub", "mod", "use",
        ],
        _ => &[],
    }
}

fn truncate_excerpt(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Extract the identifier immediately before `offset` (for completion prefix or hover).
pub fn identifier_prefix_at(text: &str, offset: usize) -> (usize, String) {
    let clamped = offset.min(text.len());
    let mut start = clamped;
    while start > 0 {
        let prev = text[..start].chars().next_back().unwrap();
        if prev.is_alphanumeric() || prev == '_' {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    (start, text[start..clamped].to_string())
}

/// Extract the full identifier spanning `offset` (for hover / go-to-definition / hierarchy).
pub fn identifier_at(text: &str, offset: usize) -> Option<(std::ops::Range<usize>, String)> {
    if text.is_empty() {
        return None;
    }
    let clamped = offset.min(text.len());
    let mut start = clamped;
    while start > 0 {
        let prev = text[..start].chars().next_back().unwrap();
        if prev.is_alphanumeric() || prev == '_' {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut end = clamped;
    while end < text.len() {
        let next = text[end..].chars().next().unwrap();
        if next.is_alphanumeric() || next == '_' {
            end += next.len_utf8();
        } else {
            break;
        }
    }
    if start == end {
        return None;
    }
    let word = &text[start..end];
    if is_valid_ident(word) {
        Some((start..end, word.to_string()))
    } else {
        None
    }
}

/// Inspect active call expression around `offset` to compute `(callee_name, active_param_index)`
/// for local Signature Help fallback.
pub fn call_context_at(text: &str, offset: usize) -> Option<(String, usize)> {
    let clamped = offset.min(text.len());
    let slice = &text[..clamped];
    let bytes = slice.as_bytes();
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut open_pos = None;
    let mut in_quote: Option<u8> = None;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                // Count preceding backslashes to see if this quote is escaped.
                let mut bs = 0usize;
                let mut k = i;
                while k > 0 && bytes[k - 1] == b'\\' {
                    bs += 1;
                    k -= 1;
                }
                if bs % 2 == 0 {
                    in_quote = None;
                }
            }
            continue;
        }
        match b {
            b'"' | b'\'' => {
                // Check if this closing quote is escaped.
                let mut bs = 0usize;
                let mut k = i;
                while k > 0 && bytes[k - 1] == b'\\' {
                    bs += 1;
                    k -= 1;
                }
                if bs % 2 == 0 {
                    in_quote = Some(b);
                }
            }
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    open_pos = Some(i);
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => commas += 1,
            b';' | b'{' | b'}' if depth == 0 => return None,
            _ => {}
        }
    }
    let open = open_pos?;
    let (_, callee) = identifier_prefix_at(text, open);
    if callee.is_empty() || is_keyword(&callee) {
        return None;
    }
    Some((callee, commas))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rust_symbols_breadcrumbs_and_type_hierarchy() {
        let src = r#"
pub trait Renderer {
    fn draw(&self);
}

pub struct MetalRenderer {
    frames: u64,
}

impl Renderer for MetalRenderer {
    fn draw(&self) {
        self.flush();
    }
}

impl MetalRenderer {
    pub fn flush(&self) {}
}
"#;
        let path = PathBuf::from("src/render.rs");
        let mut idx = WorkspaceIndex::default();
        idx.update_file(&path, src);

        let found = idx.search_symbols("Metal", 10);
        assert!(found.iter().any(|s| s.name == "MetalRenderer"));

        let crumbs = idx.enclosing_symbols(&path, 11);
        assert!(crumbs.iter().any(|s| s.name == "draw"));

        let (supers, subs) = idx.type_hierarchy("Renderer");
        assert!(supers.is_empty());
        assert!(subs.iter().any(|r| r.name == "MetalRenderer"));

        let (metal_supers, _) = idx.type_hierarchy("MetalRenderer");
        assert!(metal_supers.iter().any(|r| r.name == "Renderer"));

        let outgoing = idx.outgoing_calls(&path, 11, src, 20);
        assert!(outgoing.iter().any(|c| c.caller_name == "flush"));
    }

    #[test]
    fn fuzzy_scoring_ranks_exact_and_camel_matches_highest() {
        let s1 = fuzzy_score("wsIdx", "WorkspaceIndex").unwrap();
        let s2 = fuzzy_score("wsIdx", "was_not_an_index_file").unwrap();
        assert!(s1 > s2);
        assert!(fuzzy_score("zzz", "WorkspaceIndex").is_none());
    }

    #[test]
    fn strips_snippet_placeholders_and_detects_call_context() {
        assert_eq!(
            strip_snippet_placeholders("fn ${1:hello}(${2:x: i32}) { ${0} }"),
            "fn hello(x: i32) {  }"
        );
        let code = "let y = compute_sum(alpha, beta";
        assert_eq!(
            call_context_at(code, code.len()),
            Some(("compute_sum".to_string(), 1))
        );
    }

    #[test]
    fn large_workspace_2000_files_indexing_and_fuzzy_lookup_stress_test() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();

        // Generate 2,000 multi-language source files across 10 deeply nested module trees.
        for m in 0..10 {
            let dir = root.join(format!("crates/mod_{m:02}/src/nested"));
            std::fs::create_dir_all(&dir).unwrap();
            for f in 0..200 {
                let id = m * 200 + f;
                let (ext, content) = match id % 3 {
                    0 => (
                        "rs",
                        format!(
                            "pub struct ServiceNode{id} {{ pub count: usize }}\n\
                             impl ServiceNode{id} {{\n\
                                 pub fn dispatch_{id}(&self) -> usize {{ core_router_anchor() + self.count }}\n\
                             }}\n"
                        ),
                    ),
                    1 => (
                        "ts",
                        format!(
                            "export class WidgetController{id} {{\n\
                                 render_{id}() {{ return core_router_anchor(); }}\n\
                             }}\n"
                        ),
                    ),
                    _ => (
                        "py",
                        format!(
                            "class PipelineWorker{id}:\n\
                                 def execute_{id}(self):\n\
                                     return core_router_anchor()\n"
                        ),
                    ),
                };
                std::fs::write(dir.join(format!("unit_{f:03}.{ext}")), content).unwrap();
            }
        }
        std::fs::write(
            root.join("crates/mod_00/src/nested/router.rs"),
            "pub fn core_router_anchor() -> usize { 42 }\n",
        )
        .unwrap();

        let started = std::time::Instant::now();
        let index = WorkspaceIndex::build(root, 1);
        let elapsed = started.elapsed();

        assert_eq!(
            index.files.len(),
            2001,
            "Unlimited-depth WorkspaceIndex must discover all 2,001 nested files"
        );
        assert!(
            index.symbols.len() >= 4000,
            "WorkspaceIndex must extract 4,000+ symbols across Rust/TS/Python (got {})",
            index.symbols.len()
        );
        assert!(
            elapsed.as_secs() < 15,
            "Indexing 2,001 files should complete swiftly (took {elapsed:?})"
        );

        let sym_hits = index.search_symbols("ServiceNode1998", 10);
        assert!(
            sym_hits.iter().any(|s| s.name == "ServiceNode1998"),
            "Fuzzy workspace symbol lookup must locate ServiceNode1998 in 2,001-file repo"
        );
        let py_hits = index.search_symbols("PipelineWorker1502", 10);
        assert!(
            py_hits.iter().any(|s| s.name == "PipelineWorker1502"),
            "Fuzzy workspace symbol lookup must locate Python class PipelineWorker1502"
        );
        let empty = std::collections::HashMap::new();
        let callers = index.incoming_calls("core_router_anchor", &empty, 50);
        assert_eq!(
            callers.len(),
            50,
            "Incoming call hierarchy must scale cleanly with result cap across 2,000 callers"
        );
    }

    #[test]
    fn raw_strings_comments_and_non_code_hover_do_not_pollute_index() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/webview.rs"),
            r#####"
pub(crate) const REAL_CONST: usize = 42;
pub struct RealStruct;
impl std::fmt::Display for RealStruct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ok")
    }
}
/*
struct FakeInBlockComment;
pub fn fake_in_comment() {}
*/
// const FAKE_LINE_COMMENT: i32 = 1;
const JS_BUNDLE: &str = r#"
const x2 = Math.min(vw, r.right);
function fakeInsideRawString() { return 1; }
"#;
"#####,
        )
        .unwrap();

        let index = WorkspaceIndex::build(root, 1);
        assert!(
            index.search_symbols("x2", 20).is_empty(),
            "JS inside Rust raw string must never be indexed as a workspace symbol"
        );
        assert!(
            index.search_symbols("fake", 20).is_empty(),
            "Comments and raw strings must never produce fake symbols"
        );
        let const_hits = index.search_symbols("REAL_CONST", 10);
        assert!(
            const_hits
                .iter()
                .any(|s| s.name == "REAL_CONST" && s.kind == IndexedSymbolKind::Constant),
            "pub(crate) const REAL_CONST must be indexed as Constant"
        );
        let struct_hits: Vec<_> = index
            .search_symbols("RealStruct", 20)
            .into_iter()
            .filter(|s| s.name == "RealStruct")
            .collect();
        assert_eq!(
            struct_hits.len(),
            1,
            "impl Trait for RealStruct must not duplicate RealStruct in workspace symbol search"
        );
        let (supertypes, _subtypes) = index.type_hierarchy("RealStruct");
        assert!(
            supertypes.iter().any(|e| e.name == "Display"),
            "Type hierarchy must still discover impl_edges (Display)"
        );

        assert!(
            index.local_hover_markdown("REAL_CONST", "svg").is_none(),
            "Non-code languages like SVG must never display cross-language code hover cards"
        );
        assert!(
            index.local_hover_markdown("REAL_CONST", "json").is_none(),
            "JSON must never display cross-language code hover cards"
        );
        assert!(
            index.local_hover_markdown("REAL_CONST", "rust").is_some(),
            "Rust files should still get local hover markdown"
        );

        let src = r#"render_box("a, b; c)", 42)"#;
        let cursor = src.find("42").unwrap();
        let (callee, active_param) = call_context_at(src, cursor).expect("call context inside second arg");
        assert_eq!(callee, "render_box");
        assert_eq!(
            active_param, 1,
            "Commas, semicolons, and parens inside string literals must not break active_param"
        );
    }
}
