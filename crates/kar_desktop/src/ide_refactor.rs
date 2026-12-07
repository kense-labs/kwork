//! Validate language-server renames against editable project snapshots.

use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, ensure};
use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, Position, TextEdit, WorkspaceEdit,
};
use serde_json::{Value, json};
use url::Url;

use crate::{
    engine::Engine,
    ide_language::LanguageClient,
    ide_navigation::local_path,
    studio_hub::{MAX_EDITABLE_SOURCE_BYTES, WorkspaceFilePreview},
    workbench::editor_text,
};

const MAX_FILES: usize = 128;
const MAX_SNAPSHOT_BYTES: usize = 16 * MAX_EDITABLE_SOURCE_BYTES;
const MAX_RENAME_EDITS: usize = 10_000;

#[derive(Debug)]
pub struct RenameRequest {
    pub(crate) workspace: PathBuf,
    pub(crate) client: LanguageClient,
    pub(crate) uri: Url,
    pub(crate) position: Position,
    pub(crate) name: String,
    pub(crate) open: BTreeMap<PathBuf, Arc<str>>,
}

#[derive(Debug)]
pub struct RenameFile {
    pub(crate) path: PathBuf,
    pub(crate) before: Arc<str>,
    pub(crate) after: String,
    pub(crate) snapshot: Option<WorkspaceFilePreview>,
    pub(crate) rows: Vec<RenameRow>,
}

#[derive(Debug)]
pub(crate) struct RenameRow {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) line: u32,
}

type Edits = BTreeMap<PathBuf, Vec<TextEdit>>;

pub(crate) async fn prepare_rename(
    engine: &Engine,
    mut request: RenameRequest,
) -> Result<Vec<RenameFile>> {
    let mut closed = BTreeMap::new();
    let mut snapshot_bytes = request.open.values().map(|text| text.len()).sum::<usize>();
    for _ in 0..3 {
        ensure!(
            snapshot_bytes <= MAX_SNAPSHOT_BYTES,
            "Too much source text for one rename"
        );
        let edits = request_rename(&request, &closed).await?;
        let missing: Vec<_> = edits
            .keys()
            .filter(|path| !request.open.contains_key(*path))
            .cloned()
            .collect();
        if missing.is_empty() {
            return edits
                .into_iter()
                .map(|(path, edits)| {
                    let before = request
                        .open
                        .remove(&path)
                        .context("Rename snapshot disappeared")?;
                    plan_file(path.clone(), before, closed.remove(&path), edits)
                })
                .collect();
        }
        ensure!(
            closed.len() + missing.len() <= MAX_FILES,
            "Too many source files for one rename"
        );
        for path in missing {
            let file = engine
                .read_file(&path)
                .await
                .with_context(|| format!("Could not read {}", path.display()))?;
            ensure!(
                file.editable && file.rel_path == path,
                "Cannot edit {}",
                path.display()
            );
            let text = editor_text(&file.content);
            snapshot_bytes += text.len();
            ensure!(
                snapshot_bytes <= MAX_SNAPSHOT_BYTES,
                "Too much source text for one rename"
            );
            closed.insert(path.clone(), file);
            request.open.insert(path, Arc::from(text));
        }
        // Repeat against those exact source snapshots before accepting their ranges.
    }
    Err(anyhow!(
        "The language server changed the rename targets. Preview again."
    ))
}

async fn request_rename(
    request: &RenameRequest,
    closed: &BTreeMap<PathBuf, WorkspaceFilePreview>,
) -> Result<Edits> {
    let mut documents = Vec::new();
    let mut temporary = Vec::new();
    for (path, text) in &request.open {
        let uri = Url::from_file_path(request.workspace.join(path))
            .map_err(|()| anyhow!("Invalid source path: {}", path.display()))?;
        if closed.contains_key(path) {
            temporary.push((uri, Arc::clone(text)));
        } else {
            documents.push((uri, Arc::clone(text)));
        }
    }
    let response = request
        .client
        .request_with_temporary_documents(
            documents,
            temporary,
            "textDocument/rename",
            json!({
                "textDocument": {"uri": request.uri.as_str()},
                "position": request.position,
                "newName": request.name,
            }),
        )
        .await?;
    read_edits(&request.workspace, response)
}

fn read_edits(workspace: &Path, response: Value) -> Result<Edits> {
    let edit = serde_json::from_value::<Option<WorkspaceEdit>>(response)?
        .context("No symbol rename is available at this position")?;
    let mut edits = Edits::new();
    let mut add_edits = |uri: lsp_types::Uri, changes: Vec<TextEdit>| -> Result<()> {
        let path = local_path(workspace, &Url::parse(uri.as_str())?)
            .context("Rename includes locations outside this project")?;
        ensure!(
            edits.insert(path, changes).is_none(),
            "The server repeated a file in the rename"
        );
        Ok(())
    };
    match (edit.changes, edit.document_changes) {
        (Some(changes), None) => {
            for (uri, changes) in changes {
                add_edits(uri, changes)?;
            }
        }
        (None, Some(changes)) => {
            let changes = match changes {
                DocumentChanges::Edits(changes) => changes,
                DocumentChanges::Operations(operations) => operations
                    .into_iter()
                    .map(|op| match op {
                        DocumentChangeOperation::Edit(edit) => Ok(edit),
                        _ => Err(anyhow!(
                            "This rename requires file operations. The preview supports text edits."
                        )),
                    })
                    .collect::<Result<_>>()?,
            };
            for change in changes {
                let edits = change
                    .edits
                    .into_iter()
                    .map(|edit| match edit {
                        OneOf::Left(edit) => edit,
                        OneOf::Right(edit) => edit.text_edit,
                    })
                    .collect();
                add_edits(change.text_document.uri, edits)?;
            }
        }
        (None, None) => {}
        _ => {
            return Err(anyhow!(
                "The server returned two forms of the same workspace edit"
            ));
        }
    }
    edits.retain(|_, changes| !changes.is_empty());
    ensure!(
        !edits.is_empty(),
        "No source changes were returned for this name"
    );
    ensure!(
        edits.len() <= MAX_FILES && edits.values().map(Vec::len).sum::<usize>() <= MAX_RENAME_EDITS,
        "This rename exceeds the preview limit"
    );
    Ok(edits)
}

fn plan_file(
    path: PathBuf,
    before: Arc<str>,
    snapshot: Option<WorkspaceFilePreview>,
    edits: Vec<TextEdit>,
) -> Result<RenameFile> {
    let (after, changes) = apply_text_edits(&path, &before, edits)?;
    let rows = changes
        .into_iter()
        .map(|(_range, line, _to)| RenameRow { line })
        .collect();
    Ok(RenameFile {
        path,
        before,
        after,
        snapshot,
        rows,
    })
}

type TextReplacement = (Range<usize>, u32, String);

fn apply_text_edits(
    path: &Path,
    before: &str,
    edits: Vec<TextEdit>,
) -> Result<(String, Vec<TextReplacement>)> {
    let offsets: Vec<_> = std::iter::once(0)
        .chain(before.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let mut changes = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = byte_offset(before, &offsets, edit.range.start);
        let end = byte_offset(before, &offsets, edit.range.end);
        let range = match (start, end) {
            (Some(start), Some(end)) if start <= end => start..end,
            _ => return Err(anyhow!("Invalid text edit range in {}", path.display())),
        };
        changes.push((
            range,
            edit.range.start.line + 1,
            editor_text(&edit.new_text),
        ));
    }
    changes.sort_by_key(|(range, _, _)| (range.start, range.end));
    ensure!(
        changes
            .windows(2)
            .all(|pair| { pair[0].0.end <= pair[1].0.start && pair[0].0.start != pair[1].0.start }),
        "Overlapping text edits in {}",
        path.display()
    );
    let mut after = before.to_string();
    for (range, _, replacement) in changes.iter().rev() {
        after.replace_range(range.clone(), replacement);
    }
    ensure!(
        after.len() <= MAX_EDITABLE_SOURCE_BYTES && !after.contains('\0'),
        "The text edits would make {} unavailable in the editor",
        path.display()
    );
    Ok((after, changes))
}

pub(crate) async fn format_document(
    client: LanguageClient,
    path: &Path,
    uri: Url,
    text: Arc<str>,
) -> Result<String> {
    let params = json!({
        "textDocument": {"uri": uri.as_str()},
        "options": {"tabSize": 4, "insertSpaces": true},
    });
    let response = client
        .request(uri, text.clone(), "textDocument/formatting", params)
        .await?;
    let edits = serde_json::from_value::<Option<Vec<TextEdit>>>(response)?.unwrap_or_default();
    apply_text_edits(path, &text, edits).map(|(formatted, _)| formatted)
}

fn byte_offset(text: &str, starts: &[usize], position: Position) -> Option<usize> {
    let row = position.line as usize;
    let start = *starts.get(row)?;
    let end = starts.get(row + 1).copied().unwrap_or(text.len());
    let line = text[start..end]
        .trim_end_matches('\n')
        .trim_end_matches('\r');
    utf16_offset(line, position.character).map(|offset| start + offset)
}

fn utf16_offset(text: &str, mut units: u32) -> Option<usize> {
    for (index, ch) in text.char_indices() {
        if units == 0 {
            return Some(index);
        }
        units = units.checked_sub(ch.len_utf16() as u32)?;
    }
    (units == 0).then_some(text.len())
}

pub(crate) fn verify_unopened(workspace: &Path, files: &[RenameFile]) -> Result<()> {
    let root = workspace.canonicalize()?;
    for file in files {
        if let Some(snapshot) = &file.snapshot {
            let path = root.join(&file.path).canonicalize()?;
            ensure!(
                path.starts_with(&root)
                    && crate::ide_search::read_text(&path).as_deref()
                        == Some(snapshot.content.as_str()),
                "{} changed on disk. Preview the rename again.",
                file.path.display()
            );
        }
    }
    Ok(())
}

/// Ask LSP `textDocument/prepareRename` for the exact symbol range/placeholder when supported.
pub(crate) async fn prepare_rename_placeholder(
    client: LanguageClient,
    uri: Url,
    text: Arc<str>,
    position: Position,
) -> Option<String> {
    if !client.prepare_rename {
        return None;
    }
    let params = json!({
        "textDocument": {"uri": uri.as_str()},
        "position": position,
    });
    let value = client
        .request(uri, text.clone(), "textDocument/prepareRename", params)
        .await
        .ok()?;
    if value.is_null() {
        return None;
    }
    if let Some(ph) = value.get("placeholder").and_then(|v| v.as_str()) {
        return Some(ph.to_string());
    }
    let range_val = value.get("range").unwrap_or(&value);
    let range: lsp_types::Range = serde_json::from_value(range_val.clone()).ok()?;
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let start = byte_offset(&text, &starts, range.start)?;
    let end = byte_offset(&text, &starts, range.end)?;
    (start < end && end <= text.len()).then(|| text[start..end].to_string())
}

/// Build unified diff preview lines (`' '`, `'-'`, `'+'`) with 1 line of surrounding context
/// for rich multi-file refactoring previews.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffPreviewLine {
    pub kind: char,
    pub line_no: usize,
    pub text: String,
}

pub(crate) fn build_unified_diff_preview(
    before: &str,
    after: &str,
    max_lines: usize,
) -> Vec<DiffPreviewLine> {
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();
    let len = old_lines.len().max(new_lines.len());
    let mut changed = Vec::new();
    for i in 0..len {
        if old_lines.get(i) != new_lines.get(i) {
            changed.push(i);
        }
    }
    let mut out = Vec::new();
    let mut last_emitted: Option<usize> = None;
    for idx in changed {
        if idx > 0 && last_emitted != Some(idx - 1) && old_lines.get(idx - 1) == new_lines.get(idx - 1) {
            if let Some(ctx) = old_lines.get(idx - 1) {
                out.push(DiffPreviewLine {
                    kind: ' ',
                    line_no: idx,
                    text: (*ctx).to_string(),
                });
            }
        }
        if let Some(o) = old_lines.get(idx) {
            out.push(DiffPreviewLine {
                kind: '-',
                line_no: idx + 1,
                text: (*o).to_string(),
            });
        }
        if let Some(n) = new_lines.get(idx) {
            out.push(DiffPreviewLine {
                kind: '+',
                line_no: idx + 1,
                text: (*n).to_string(),
            });
        }
        last_emitted = Some(idx);
        if out.len() >= max_lines {
            break;
        }
    }
    out
}

/// Check if a source file has an import block that can be organized/sorted.
pub(crate) fn can_organize_imports(text: &str, path: &Path) -> bool {
    let prefix = import_line_prefix(path);
    let Some(prefix) = prefix else {
        return false;
    };
    let mut count = 0usize;
    for line in text.lines().take(120) {
        if line.trim_start().starts_with(prefix) {
            count += 1;
            if count >= 2 {
                return true;
            }
        }
    }
    false
}

fn import_line_prefix(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "rs" | "k" => Some("use "),
        "cs" => Some("using "),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "py" | "java" | "kt" | "swift" => Some("import "),
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" => Some("#include "),
        _ => None,
    }
}

/// Deduplicate and lexicographically sort contiguous top-level single-line import runs.
pub(crate) fn organize_imports_text(text: &str, path: &Path) -> Option<String> {
    let prefix = import_line_prefix(path)?;
    let lines: Vec<&str> = text.lines().collect();
    let trailing_newline = text.ends_with('\n');
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    let mut changed = false;

    while i < lines.len() {
        let is_single_import = |l: &str| {
            let t = l.trim();
            t.starts_with(prefix)
                && !t.ends_with('{')
                && !t.ends_with('(')
                && (t.ends_with(';') || matches!(prefix, "import " | "#include "))
        };
        if is_single_import(lines[i]) {
            let start = i;
            while i < lines.len() && is_single_import(lines[i]) {
                i += 1;
            }
            let slice = &lines[start..i];
            let mut sorted: Vec<String> = slice.iter().map(|s| (*s).to_string()).collect();
            sorted.sort_by_key(|s| s.trim().to_ascii_lowercase());
            sorted.dedup_by(|a, b| a.trim() == b.trim());
            if sorted.len() != slice.len()
                || sorted.iter().zip(slice.iter()).any(|(a, b)| a.as_str() != *b)
            {
                changed = true;
            }
            out.extend(sorted);
        } else {
            out.push(lines[i].to_string());
            i += 1;
        }
    }
    if !changed {
        return None;
    }
    let mut joined = out.join("\n");
    if trailing_newline {
        joined.push('\n');
    }
    Some(joined)
}

/// Extract selected expression `range` into a local variable declaration above the current line.
pub(crate) fn extract_variable_text(
    text: &str,
    range: std::ops::Range<usize>,
    path: &Path,
    var_name: &str,
) -> Option<(String, usize)> {
    if range.start >= range.end || range.end > text.len() {
        return None;
    }
    let expr = text[range.start..range.end].trim();
    if expr.is_empty() || expr.contains('\n') {
        return None;
    }
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let indent: String = text[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let decl = match ext.as_str() {
        "rs" | "k" => format!("{indent}let {var_name} = {expr};\n"),
        "ts" | "tsx" | "js" | "jsx" => format!("{indent}const {var_name} = {expr};\n"),
        "cs" => format!("{indent}var {var_name} = {expr};\n"),
        "c" | "cc" | "cpp" | "cxx" | "hpp" => format!("{indent}auto {var_name} = {expr};\n"),
        "py" => format!("{indent}{var_name} = {expr}\n"),
        "go" => format!("{indent}{var_name} := {expr}\n"),
        _ => format!("{indent}let {var_name} = {expr};\n"),
    };

    let mut out = String::with_capacity(text.len() + decl.len());
    out.push_str(&text[..line_start]);
    out.push_str(&decl);
    out.push_str(&text[line_start..range.start]);
    out.push_str(var_name);
    out.push_str(&text[range.end..]);
    let caret_offset = line_start + indent.len() + decl[indent.len()..].find(var_name).unwrap_or(0);
    Some((out, caret_offset))
}

/// Extract selected statements `range` into a helper function placed below the current block.
/// Performs scope & dataflow analysis to automatically synthesize parameters (with inferred types
/// when available) from outer variables referenced in the selection, plus return values for
/// bindings that escape into subsequent lines of the enclosing function.
pub(crate) fn extract_function_text(
    text: &str,
    range: std::ops::Range<usize>,
    path: &Path,
    fn_name: &str,
) -> Option<(String, usize)> {
    if range.start >= range.end || range.end > text.len() {
        return None;
    }
    let body = text[range.start..range.end].trim();
    if body.is_empty() {
        return None;
    }
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let indent: String = text[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. Collect outer variables (and any explicit types) in the enclosing function prior to `range.start`.
    let (fn_start, fn_end) = crate::ide_ast::ast_enclosing_function_range(path, text, range.start)
        .map(|r| (r.start, r.end))
        .unwrap_or_else(|| {
            (
                find_enclosing_fn_start(text, range.start),
                find_enclosing_fn_end(text, range.end),
            )
        });
    let outer_decls = collect_local_bindings(&text[fn_start..range.start], &ext);
    let body_decls = collect_local_bindings(body, &ext);
    let body_decl_names: std::collections::HashSet<&str> =
        body_decls.iter().map(|(n, _)| n.as_str()).collect();
    let body_refs: std::collections::HashSet<String> =
        crate::ide_ast::ast_referenced_idents_in_range(path, text, range.clone())
            .map(|v| v.into_iter().collect())
            .unwrap_or_else(|| collect_referenced_idents(body));

    let mut params: Vec<(String, Option<String>)> = Vec::new();
    let mut seen_params = std::collections::HashSet::new();
    let mut known_types: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (name, ty) in &outer_decls {
        if let Some(t) = ty {
            known_types.insert(name.clone(), t.clone());
        }
        if body_refs.contains(name)
            && !body_decl_names.contains(name.as_str())
            && name != "self"
            && seen_params.insert(name.clone())
        {
            params.push((name.clone(), ty.clone()));
        }
    }

    // 2. Detect variables declared inside `body` that are referenced after `range.end` in the same function.
    let after_refs: std::collections::HashSet<String> =
        crate::ide_ast::ast_referenced_idents_in_range(path, text, range.end..fn_end)
            .map(|v| v.into_iter().collect())
            .unwrap_or_else(|| collect_referenced_idents(&text[range.end..fn_end]));
    let escaping: Vec<(String, Option<String>)> = body_decls
        .iter()
        .filter(|(n, _)| after_refs.contains(n))
        .map(|(n, explicit_ty)| {
            let inferred = explicit_ty.clone().or_else(|| {
                // Use Tree-sitter AST type inference on the binding's initializer expression.
                let needle = format!("{n}");
                let rel_pos = text[range.clone()].find(&needle)?;
                let decl_abs = range.start + rel_pos;
                let line_end = text[decl_abs..]
                    .find('\n')
                    .map_or(range.end, |off| (decl_abs + off).min(range.end));
                let eq_rel = text[decl_abs..line_end].find('=')?;
                let rhs_start = decl_abs + eq_rel + 1;
                let rhs_slice = text[rhs_start..line_end].trim_end_matches(';').trim();
                let trim_lead = text[rhs_start..line_end]
                    .len()
                    .saturating_sub(text[rhs_start..line_end].trim_start().len());
                let expr_start = rhs_start + trim_lead;
                let expr_end = expr_start + rhs_slice.len();
                crate::ide_ast::ast_infer_expression_type(
                    path,
                    text,
                    expr_start..expr_end,
                    &known_types,
                )
            });
            (n.clone(), inferred)
        })
        .collect();

    let call_args = params
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let mut body_lines: Vec<String> = body
        .lines()
        .map(|l| format!("    {}", l.trim_start()))
        .collect();

    let return_var = if escaping.len() == 1 {
        Some(escaping[0].clone())
    } else {
        None
    };

    if let Some((ref ret_name, _)) = return_var {
        match ext.as_str() {
            "rs" | "k" => body_lines.push(format!("    {ret_name}")),
            "py" => body_lines.push(format!("    return {ret_name}")),
            "go" => body_lines.push(format!("    return {ret_name}")),
            _ => body_lines.push(format!("    return {ret_name};")),
        }
    }
    let body_indented = body_lines.join("\n");

    let (call_site, helper_def) = match ext.as_str() {
        "py" => {
            let p_sig = params
                .iter()
                .map(|(n, ty)| match ty {
                    Some(t) => format!("{n}: {t}"),
                    None => n.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let ret_ann = return_var
                .as_ref()
                .and_then(|(_, t)| t.as_ref())
                .map(|t| format!(" -> {t}"))
                .unwrap_or_default();
            let call = match &return_var {
                Some((r, _)) => format!("{r} = {fn_name}({call_args})"),
                None => format!("{fn_name}({call_args})"),
            };
            (call, format!("\n\ndef {fn_name}({p_sig}){ret_ann}:\n{body_indented}\n"))
        }
        "ts" | "tsx" | "js" | "jsx" => {
            let typed = matches!(ext.as_str(), "ts" | "tsx");
            let p_sig = params
                .iter()
                .map(|(n, ty)| {
                    if typed {
                        format!("{n}: {}", ty.as_deref().unwrap_or("any"))
                    } else {
                        n.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let call = match &return_var {
                Some((r, _)) => format!("const {r} = {fn_name}({call_args});"),
                None => format!("{fn_name}({call_args});"),
            };
            (
                call,
                format!("\n\nfunction {fn_name}({p_sig}) {{\n{body_indented}\n}}\n"),
            )
        }
        "go" => {
            let p_sig = params
                .iter()
                .map(|(n, ty)| format!("{n} {}", ty.as_deref().unwrap_or("any")))
                .collect::<Vec<_>>()
                .join(", ");
            let ret_ann = return_var
                .as_ref()
                .map(|(_, t)| format!(" {}", t.as_deref().unwrap_or("any")))
                .unwrap_or_default();
            let call = match &return_var {
                Some((r, _)) => format!("{r} := {fn_name}({call_args})"),
                None => format!("{fn_name}({call_args})"),
            };
            (
                call,
                format!("\n\nfunc {fn_name}({p_sig}){ret_ann} {{\n{body_indented}\n}}\n"),
            )
        }
        "cs" => {
            let p_sig = params
                .iter()
                .map(|(n, ty)| format!("{} {n}", ty.as_deref().unwrap_or("object")))
                .collect::<Vec<_>>()
                .join(", ");
            let ret_ty = return_var
                .as_ref()
                .map(|(_, t)| t.as_deref().unwrap_or("var"))
                .unwrap_or("void");
            let call = match &return_var {
                Some((r, _)) => format!("var {r} = {fn_name}({call_args});"),
                None => format!("{fn_name}({call_args});"),
            };
            (
                call,
                format!("\n\nprivate static {ret_ty} {fn_name}({p_sig})\n{{\n{body_indented}\n}}\n"),
            )
        }
        "c" | "cc" | "cpp" | "cxx" | "hpp" => {
            let p_sig = params
                .iter()
                .map(|(n, ty)| format!("{} {n}", ty.as_deref().unwrap_or("auto")))
                .collect::<Vec<_>>()
                .join(", ");
            let ret_ty = return_var
                .as_ref()
                .map(|(_, t)| t.as_deref().unwrap_or("auto"))
                .unwrap_or("void");
            let call = match &return_var {
                Some((r, _)) => format!("auto {r} = {fn_name}({call_args});"),
                None => format!("{fn_name}({call_args});"),
            };
            (
                call,
                format!("\n\nstatic {ret_ty} {fn_name}({p_sig}) {{\n{body_indented}\n}}\n"),
            )
        }
        _ => {
            let p_sig = params
                .iter()
                .map(|(n, ty)| format!("{n}: {}", ty.as_deref().unwrap_or("_")))
                .collect::<Vec<_>>()
                .join(", ");
            let ret_ann = return_var
                .as_ref()
                .map(|(_, t)| format!(" -> {}", t.as_deref().unwrap_or("_")))
                .unwrap_or_default();
            let call = match &return_var {
                Some((r, _)) => format!("let {r} = {fn_name}({call_args});"),
                None => format!("{fn_name}({call_args});"),
            };
            (
                call,
                format!("\n\nfn {fn_name}({p_sig}){ret_ann} {{\n{body_indented}\n}}\n"),
            )
        }
    };

    let mut out = String::with_capacity(text.len() + helper_def.len() + 32);
    out.push_str(&text[..range.start]);
    if range.start == line_start {
        out.push_str(&indent);
    }
    out.push_str(&call_site);
    out.push_str(&text[range.end..]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    let helper_offset = out.len() + 2;
    out.push_str(&helper_def);
    Some((out, helper_offset))
}

fn find_enclosing_fn_start(text: &str, offset: usize) -> usize {
    let prefix = &text[..offset.min(text.len())];
    for marker in ["fn ", "def ", "function ", "func ", "public ", "private ", "static "] {
        if let Some(pos) = prefix.rfind(marker) {
            return prefix[..pos].rfind('\n').map_or(0, |n| n + 1);
        }
    }
    0
}

fn find_enclosing_fn_end(text: &str, offset: usize) -> usize {
    let mut depth: i32 = 1;
    let bytes = text.as_bytes();
    let mut i = offset.min(bytes.len());
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth <= 0 {
                    return (i + 1).min(bytes.len());
                }
            }
            _ => {}
        }
        i += 1;
    }
    text.len()
}

fn collect_local_bindings(snippet: &str, ext: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in snippet.lines() {
        let trimmed = line.trim();
        // Function parameters inside `fn name(a: i32, b: &str)` / `def f(a: int, b):`
        if (trimmed.starts_with("fn ")
            || trimmed.starts_with("pub fn ")
            || trimmed.starts_with("pub(crate) fn ")
            || trimmed.starts_with("async fn ")
            || trimmed.starts_with("pub async fn ")
            || trimmed.starts_with("def ")
            || trimmed.starts_with("function ")
            || trimmed.starts_with("func "))
            && let Some(open) = trimmed.find('(')
            && let Some(close) = trimmed[open + 1..].find(')')
        {
            let params_raw = &trimmed[open + 1..open + 1 + close];
            for part in params_raw.split(',') {
                let p = part.trim();
                if p.is_empty() || p.contains("self") {
                    continue;
                }
                if let Some((lhs, rhs)) = p.split_once(':') {
                    let name = lhs.trim().trim_start_matches("mut ").trim();
                    let ty = rhs.trim().split('=').next().unwrap_or("").trim();
                    if is_valid_ident(name) && seen.insert(name.to_string()) {
                        out.push((
                            name.to_string(),
                            (!ty.is_empty()).then(|| ty.to_string()),
                        ));
                    }
                } else {
                    let toks: Vec<&str> = p.split_whitespace().collect();
                    if toks.len() == 1 && is_valid_ident(toks[0]) && seen.insert(toks[0].to_string()) {
                        out.push((toks[0].to_string(), None));
                    } else if toks.len() >= 2 {
                        let name = toks[toks.len() - 1];
                        let ty = toks[..toks.len() - 1].join(" ");
                        if is_valid_ident(name) && seen.insert(name.to_string()) {
                            out.push((name.to_string(), Some(ty)));
                        }
                    }
                }
            }
        }
        // Local variable declarations: `let [mut] x [: T] = ...`, `const x = ...`, `var x = ...`, `x := ...`, Python `x = ...`
        if let Some(rest) = trimmed
            .strip_prefix("let mut ")
            .or_else(|| trimmed.strip_prefix("let "))
            .or_else(|| trimmed.strip_prefix("const "))
            .or_else(|| trimmed.strip_prefix("var "))
            .or_else(|| trimmed.strip_prefix("auto "))
            && let Some((lhs, _)) = rest.split_once('=')
        {
            let (name, ty) = match lhs.split_once(':') {
                Some((n, t)) => (n.trim(), Some(t.trim().to_string())),
                None => (lhs.trim(), None),
            };
            if is_valid_ident(name) && seen.insert(name.to_string()) {
                out.push((name.to_string(), ty.filter(|t| !t.is_empty())));
            }
        } else if let Some((lhs, _)) = trimmed.split_once(":=") {
            let name = lhs.trim();
            if is_valid_ident(name) && seen.insert(name.to_string()) {
                out.push((name.to_string(), None));
            }
        } else if ext == "py"
            && !trimmed.starts_with("if ")
            && !trimmed.starts_with("while ")
            && !trimmed.starts_with("return ")
            && let Some((lhs, _)) = trimmed.split_once('=')
            && !lhs.ends_with(['!', '=', '<', '>', '+', '-', '*', '/'])
        {
            let (name, ty) = match lhs.split_once(':') {
                Some((n, t)) => (n.trim(), Some(t.trim().to_string())),
                None => (lhs.trim(), None),
            };
            if is_valid_ident(name) && seen.insert(name.to_string()) {
                out.push((name.to_string(), ty.filter(|t| !t.is_empty())));
            }
        }
    }
    out
}

fn collect_referenced_idents(snippet: &str) -> std::collections::HashSet<String> {
    let mut refs = std::collections::HashSet::new();
    let bytes = snippet.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            in_str = !in_str;
            i += 1;
            continue;
        }
        if in_str {
            if bytes[i] == b'\\' {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let prev = if start > 0 { bytes[start - 1] } else { b' ' };
            if prev != b'.' && prev != b':' {
                refs.insert(snippet[start..i].to_string());
            }
        } else {
            i += 1;
        }
    }
    refs
}

fn is_valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Inline a local variable declaration under/near `cursor_offset` into all subsequent references
/// inside the enclosing function and remove the declaration line.
pub(crate) fn inline_variable_text(
    text: &str,
    cursor_offset: usize,
    path: &Path,
) -> Option<(String, String)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let (fn_start, fn_end) = crate::ide_ast::ast_enclosing_function_range(path, text, cursor_offset)
        .map(|r| (r.start, r.end))
        .unwrap_or_else(|| {
            (
                find_enclosing_fn_start(text, cursor_offset),
                find_enclosing_fn_end(text, cursor_offset),
            )
        });
    let target_name = crate::ide_index::identifier_at(text, cursor_offset)
        .map(|(_, w)| w)
        .unwrap_or_default();

    // Find declaration line within the enclosing function matching `target_name` (or cursor's own line).
    let cursor_line_start = text[..cursor_offset.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let mut decl_span: Option<(usize, usize, String, String)> = None;
    let mut pos = fn_start;
    for raw_line in text[fn_start..fn_end].split_inclusive('\n') {
        let line_end = pos + raw_line.len();
        let trimmed = raw_line.trim();
        let parsed = parse_var_decl_line(trimmed, &ext);
        if let Some((var_name, expr)) = parsed
            && ((pos == cursor_line_start && (target_name.is_empty() || var_name == target_name))
                || (!target_name.is_empty() && var_name == target_name))
        {
            decl_span = Some((pos, line_end, var_name, expr));
            if pos == cursor_line_start {
                break;
            }
        }
        pos = line_end;
    }

    let (d_start, d_end, var_name, expr) = decl_span?;
    let wrapped = if expr.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        || (expr.starts_with('(') && expr.ends_with(')'))
        || (expr.starts_with('"') && expr.ends_with('"'))
    {
        expr.clone()
    } else {
        format!("({expr})")
    };

    // Prefer Tree-sitter AST identifier replacement (skips strings, comments, field accesses).
    if let Some((ast_updated, count)) =
        crate::ide_ast::ast_replace_local_ident(path, text, d_end..fn_end, &var_name, &wrapped)
    {
        if count == 0 {
            return None;
        }
        // Remove the declaration line `d_start..d_end` (all replacements occurred at offsets >= d_end).
        let mut out = String::with_capacity(ast_updated.len());
        out.push_str(&ast_updated[..d_start]);
        out.push_str(&ast_updated[d_end..]);
        return Some((out, var_name));
    }

    let rest_in_fn = &text[d_end..fn_end];
    let (replaced_rest, count) = replace_ident_occurrences(rest_in_fn, &var_name, &wrapped);
    if count == 0 {
        return None;
    }
    let mut out = String::with_capacity(text.len() + replaced_rest.len());
    out.push_str(&text[..d_start]);
    out.push_str(&replaced_rest);
    out.push_str(&text[fn_end..]);
    Some((out, var_name))
}

fn parse_var_decl_line(trimmed: &str, ext: &str) -> Option<(String, String)> {
    let (lhs, rhs) = if let Some(rest) = trimmed
        .strip_prefix("let mut ")
        .or_else(|| trimmed.strip_prefix("let "))
        .or_else(|| trimmed.strip_prefix("const "))
        .or_else(|| trimmed.strip_prefix("var "))
        .or_else(|| trimmed.strip_prefix("auto "))
    {
        rest.split_once('=')?
    } else if let Some(pair) = trimmed.split_once(":=") {
        pair
    } else if ext == "py" && !trimmed.starts_with("if ") && !trimmed.starts_with("return ") {
        let pair = trimmed.split_once('=')?;
        if pair.0.ends_with(['!', '=', '<', '>', '+', '-', '*', '/']) {
            return None;
        }
        pair
    } else {
        return None;
    };
    let name = lhs.split(':').next()?.trim();
    if !is_valid_ident(name) {
        return None;
    }
    let expr = rhs.trim().trim_end_matches(';').trim();
    if expr.is_empty() {
        return None;
    }
    Some((name.to_string(), expr.to_string()))
}

fn replace_ident_occurrences(text: &str, ident: &str, replacement: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut count = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let prev = if start > 0 { bytes[start - 1] } else { b' ' };
            let word = &text[start..i];
            if word == ident && prev != b'.' && prev != b':' {
                out.push_str(replacement);
                count += 1;
            } else {
                out.push_str(word);
            }
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, count)
}

/// Parsed function signature for Change Signature refactoring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FunctionSignature {
    pub name: String,
    pub params: Vec<String>,
    pub decl_param_range: std::ops::Range<usize>,
    pub decl_name_range: std::ops::Range<usize>,
}

/// Parse the function declaration signature on the cursor line (Rust, TS, JS, Python, Go, C#, C++).
pub(crate) fn parse_function_signature(text: &str, cursor_offset: usize) -> Option<FunctionSignature> {
    let line_start = text[..cursor_offset.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |r| line_start + r);
    let line = &text[line_start..line_end];
    let open = line.find('(')?;
    let close = line[open + 1..].find(')').map(|r| open + 1 + r)?;

    let before_paren = line[..open].trim_end();
    let name_end_rel = before_paren.len();
    let name_start_rel = before_paren
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    let name = before_paren[name_start_rel..name_end_rel].to_string();
    if !is_valid_ident(&name) {
        return None;
    }
    let raw_params = &line[open + 1..close];
    let params: Vec<String> = if raw_params.trim().is_empty() {
        Vec::new()
    } else {
        raw_params.split(',').map(|p| p.trim().to_string()).collect()
    };
    Some(FunctionSignature {
        name,
        params,
        decl_param_range: (line_start + open + 1)..(line_start + close),
        decl_name_range: (line_start + name_start_rel)..(line_start + name_end_rel),
    })
}

/// Apply Change Signature (rename + reorder/add/remove parameters) across the declaration file
/// and all provided workspace files, returning `(path, before, after)` diffs for modified files.
pub(crate) fn apply_change_signature(
    decl_path: &Path,
    sig: &FunctionSignature,
    new_name: &str,
    new_params: &[String],
    param_mapping: &[Option<usize>],
    files: &[(PathBuf, String)],
) -> Vec<(PathBuf, String, String)> {
    let mut results = Vec::new();
    let new_params_joined = new_params.join(", ");
    for (path, before) in files {
        let mut current = before.clone();
        if path == decl_path {
            // Update declaration params & name (from back to front to preserve byte offsets).
            let mut updated = String::with_capacity(before.len() + 64);
            updated.push_str(&before[..sig.decl_name_range.start]);
            updated.push_str(new_name);
            updated.push_str(&before[sig.decl_name_range.end..sig.decl_param_range.start]);
            updated.push_str(&new_params_joined);
            updated.push_str(&before[sig.decl_param_range.end..]);
            current = updated;
        }
        // Rewrite call sites `old_name(arg0, arg1, ...)` across every file using Tree-sitter AST first
        // (skips strings, comments, & declarations; handles nested calls & generics accurately).
        let rewritten = crate::ide_ast::ast_rewrite_call_sites(
            path,
            &current,
            &sig.name,
            new_name,
            param_mapping,
            new_params,
        )
        .unwrap_or_else(|| {
            rewrite_call_sites(
                &current,
                &sig.name,
                new_name,
                param_mapping,
                new_params,
                path == decl_path,
            )
        });
        if rewritten != *before {
            results.push((path.clone(), before.clone(), rewritten));
        }
    }
    results
}

fn rewrite_call_sites(
    text: &str,
    old_name: &str,
    new_name: &str,
    param_mapping: &[Option<usize>],
    new_params: &[String],
    skip_decl_line: bool,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while pos < text.len() {
        let Some(rel) = text[pos..].find(old_name) else {
            out.push_str(&text[pos..]);
            break;
        };
        let hit = pos + rel;
        let after_name = hit + old_name.len();
        let prev_ok = hit == 0
            || !text.as_bytes()[hit - 1].is_ascii_alphanumeric()
                && text.as_bytes()[hit - 1] != b'_';
        let next_is_paren = text[after_name..].starts_with('(');
        let line_start = text[..hit].rfind('\n').map_or(0, |i| i + 1);
        let line_prefix = text[line_start..hit].trim();
        let is_decl = skip_decl_line
            && (line_prefix.ends_with("fn")
                || line_prefix.ends_with("def")
                || line_prefix.ends_with("function")
                || line_prefix.ends_with("func"));

        if prev_ok && next_is_paren && !is_decl {
            // Find matching closing paren (single-level balanced).
            let args_start = after_name + 1;
            if let Some(args_end) = find_matching_paren(text, after_name) {
                let raw_args = &text[args_start..args_end];
                let old_args = split_top_level_args(raw_args);
                let new_args: Vec<String> = param_mapping
                    .iter()
                    .enumerate()
                    .map(|(idx, slot)| match slot {
                        Some(old_idx) => old_args
                            .get(*old_idx)
                            .cloned()
                            .unwrap_or_else(|| "Default::default()".into()),
                        None => {
                            let label = new_params
                                .get(idx)
                                .and_then(|p| p.split(':').next())
                                .map(str::trim)
                                .unwrap_or("todo");
                            format!("/* {label} */ Default::default()")
                        }
                    })
                    .collect();
                out.push_str(&text[pos..hit]);
                out.push_str(new_name);
                out.push('(');
                out.push_str(&new_args.join(", "));
                out.push(')');
                pos = args_end + 1;
                continue;
            }
        }
        out.push_str(&text[pos..after_name]);
        pos = after_name;
    }
    out
}

fn find_matching_paren(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = open_idx;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_top_level_args(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let mut args = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                args.push(raw[start..idx].trim().to_string());
                start = idx + 1;
            }
            _ => {}
        }
    }
    args.push(raw[start..].trim().to_string());
    args
}

/// Plan for Move Type to Own File refactoring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MoveTypePlan {
    pub type_name: String,
    pub target_rel_path: PathBuf,
    pub updated_source: String,
    pub new_file_content: String,
}

/// Extract the `struct`/`enum`/`trait`/`class`/`interface` (and any matching `impl <Type>`) under
/// `cursor_offset` into a sibling file and insert the language's module/import directive.
pub(crate) fn plan_move_type_to_file(
    text: &str,
    cursor_offset: usize,
    source_path: &Path,
) -> Option<MoveTypePlan> {
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "rs".into());
    // Prefer genuine Tree-sitter AST extraction (preserves `///` doc comments, `#[derive(...)]`,
    // all associated `impl` blocks, and never breaks on braces inside strings or comments).
    let (type_name, moved_body, remaining) = if let Some(ast_ex) =
        crate::ide_ast::ast_find_type_and_impls(source_path, text, cursor_offset)
    {
        let mut ranges: Vec<std::ops::Range<usize>> = Vec::with_capacity(1 + ast_ex.impl_ranges.len());
        ranges.push(ast_ex.primary_range.clone());
        ranges.extend(ast_ex.impl_ranges.iter().cloned());
        ranges.sort_by_key(|r| r.start);

        let mut moved = String::new();
        for (idx, r) in ranges.iter().enumerate() {
            if idx > 0 {
                moved.push_str("\n\n");
            }
            moved.push_str(text[r.clone()].trim_end());
        }
        moved.push('\n');

        let mut rem = String::with_capacity(text.len());
        let mut cursor = 0usize;
        for r in &ranges {
            if r.start > cursor {
                rem.push_str(&text[cursor..r.start]);
            }
            cursor = r.end.max(cursor);
            while text.as_bytes().get(cursor) == Some(&b'\n')
                && rem.ends_with("\n\n")
            {
                cursor += 1;
            }
        }
        if cursor < text.len() {
            rem.push_str(&text[cursor..]);
        }
        (ast_ex.type_name, moved, rem.trim_start_matches('\n').to_string())
    } else {
        let line_start = text[..cursor_offset.min(text.len())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |r| line_start + r);
        let header_line = text[line_start..line_end].trim();

        let type_name = extract_type_name_from_decl(header_line)?;
        let block_end = find_brace_block_end(text, line_start)?;
        let type_block = text[line_start..block_end].trim_end().to_string();

        // Also pick up an associated `impl <TypeName> { ... }` block if present in the file.
        let impl_marker = format!("impl {type_name}");
        let mut remaining = String::with_capacity(text.len());
        remaining.push_str(&text[..line_start]);
        remaining.push_str(text[block_end..].trim_start_matches('\n'));

        let mut moved_body = type_block;
        if let Some(impl_pos) = remaining.find(&impl_marker) {
            let impl_line_start = remaining[..impl_pos].rfind('\n').map_or(0, |i| i + 1);
            if let Some(impl_end) = find_brace_block_end(&remaining, impl_line_start) {
                moved_body.push_str("\n\n");
                moved_body.push_str(remaining[impl_line_start..impl_end].trim_end());
                let mut without_impl = String::with_capacity(remaining.len());
                without_impl.push_str(&remaining[..impl_line_start]);
                without_impl.push_str(remaining[impl_end..].trim_start_matches('\n'));
                remaining = without_impl;
            }
        }
        moved_body.push('\n');
        (type_name, moved_body, remaining)
    };

    let snake = to_snake_case(&type_name);
    let file_name = match ext.as_str() {
        "rs" | "k" => format!("{snake}.{ext}"),
        "py" => format!("{snake}.py"),
        "ts" | "tsx" | "js" | "jsx" | "cs" | "java" => format!("{type_name}.{ext}"),
        _ => format!("{snake}.{ext}"),
    };
    let target_rel_path = match source_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(&file_name),
        _ => PathBuf::from(&file_name),
    };
    let import_directive = match ext.as_str() {
        "rs" => format!("mod {snake};\npub use {snake}::{type_name};\n\n"),
        "ts" | "tsx" | "js" | "jsx" => {
            format!("import {{ {type_name} }} from \"./{type_name}\";\n\n")
        }
        "py" => format!("from .{snake} import {type_name}\n\n"),
        _ => String::new(),
    };
    let updated_source = format!("{import_directive}{remaining}");
    Some(MoveTypePlan {
        type_name,
        target_rel_path,
        updated_source,
        new_file_content: moved_body,
    })
}

fn extract_type_name_from_decl(header: &str) -> Option<String> {
    for kw in ["struct ", "enum ", "trait ", "class ", "interface "] {
        if let Some(idx) = header.find(kw) {
            let rest = header[idx + kw.len()..].trim_start();
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if is_valid_ident(&name) {
                return Some(name);
            }
        }
    }
    None
}

fn find_brace_block_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start;
    let mut depth = 0i32;
    let mut saw_brace = false;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                saw_brace = true;
            }
            b'}' => {
                depth -= 1;
                if saw_brace && depth == 0 {
                    let mut end = i + 1;
                    if end < bytes.len() && bytes[end] == b';' {
                        end += 1;
                    }
                    if end < bytes.len() && bytes[end] == b'\n' {
                        end += 1;
                    }
                    return Some(end);
                }
            }
            b';' if !saw_brace => {
                let mut end = i + 1;
                if end < bytes.len() && bytes[end] == b'\n' {
                    end += 1;
                }
                return Some(end);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            for low in ch.to_lowercase() {
                out.push(low);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ide_language::{Language, LanguageEvent, start},
        kar_bridge::KarBridgeEvent,
    };

    #[test]
    fn rename_plans_require_exact_utf16_ranges_and_nonoverlapping_edits() {
        let before = Arc::<str>::from("😀 answer\r\n");
        let edit = |start, end| TextEdit {
            range: lsp_types::Range::new(Position::new(0, start), Position::new(0, end)),
            new_text: "result".to_owned(),
        };
        let plan = |edits| plan_file("main.k".into(), before.clone(), None, edits);
        assert_eq!(plan(vec![edit(3, 9)]).unwrap().after, "😀 result\r\n");
        assert!(plan(vec![edit(1, 9)]).is_err());
        assert!(plan(vec![edit(3, 9), edit(6, 9)]).is_err());
    }

    #[tokio::test]
    #[ignore = "requires the Kense Labs K toolchain"]
    async fn live_k_rename_previews_a_closed_file_and_keeps_open_unsaved_content() -> Result<()> {
        use std::time::Duration;

        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let workspace = root.join("workspace");
        std::fs::create_dir(&workspace)?;
        let main = Arc::<str>::from("import helper;\nfn main() { let n = helper::answer(); }\n");
        let helper = "namespace helper;\nfn answer() -> i32 { 42 }\n";
        std::fs::write(workspace.join("main.k"), &*main)?;
        std::fs::write(workspace.join("helper.k"), helper)?;
        let store = kar::chat::ChatStore::open(root.join("chats"))?;
        let engine = Engine::open(store, &workspace)?;
        let (events, receive) = async_channel::unbounded();
        start(workspace.clone(), Language::K, events);
        let client = match tokio::time::timeout(Duration::from_secs(10), receive.recv()).await?? {
            KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) => client,
            other => return Err(anyhow!("Unexpected language event: {other:?}")),
        };
        assert!(client.rename);
        let request = |open| RenameRequest {
            workspace: workspace.clone(),
            client: client.clone(),
            uri: Url::from_file_path(workspace.join("main.k")).unwrap(),
            position: Position::new(1, 30),
            name: "resolved_answer".into(),
            open,
        };
        let open = BTreeMap::from([("main.k".into(), main.clone())]);
        let files = prepare_rename(&engine, request(open.clone())).await?;
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, Path::new("helper.k"));
        assert!(files[0].snapshot.is_some());
        assert!(files[0].after.contains("fn resolved_answer()"));
        assert!(files[1].after.contains("helper::resolved_answer()"));
        verify_unopened(&workspace, &files)?;
        assert_eq!(std::fs::read_to_string(workspace.join("helper.k"))?, helper);
        let changed = "// external edit\n".to_owned() + helper;
        std::fs::write(workspace.join("helper.k"), &changed)?;
        assert!(verify_unopened(&workspace, &files).is_err());
        let refreshed = prepare_rename(&engine, request(open.clone())).await?;
        assert_eq!(refreshed[0].rows[0].line, 3);
        let mut open = open;
        let unsaved = "// unsaved draft\n".to_owned() + &changed;
        open.insert("helper.k".into(), Arc::from(unsaved));
        let renamed = prepare_rename(&engine, request(open)).await?;
        assert!(renamed[0].snapshot.is_none());
        assert!(
            renamed[0]
                .after
                .starts_with("// unsaved draft\n// external edit\n")
        );
        assert_eq!(renamed[0].rows[0].line, 4);
        assert!(client.formatting);
        let source = Arc::<str>::from("import std;\nfn  main( )  {print( \"hi\" );}\n");
        let uri = Url::from_file_path(workspace.join("main.k")).unwrap();
        let formatted =
            format_document(client.clone(), Path::new("main.k"), uri.clone(), source).await?;
        assert_eq!(formatted, "import std;\nfn main() { print(\"hi\"); }\n");
        assert_eq!(
            format_document(
                client.clone(),
                Path::new("main.k"),
                uri,
                Arc::from(formatted.as_str())
            )
            .await?,
            formatted
        );
        assert_eq!(std::fs::read_to_string(workspace.join("main.k"))?, &*main);
        client.stop();
        Ok(())
    }

    #[test]
    fn semantic_refactor_extract_variable_function_organize_imports_and_unified_diff() {
        // 1. Extract Variable (Rust & Python)
        let rust_src = "fn compute() -> i32 {\n    let total = (10 + 20) * 2;\n    total\n}\n";
        let start = rust_src.find("(10 + 20)").unwrap();
        let end = start + "(10 + 20)".len();
        let (extracted_var, _) =
            extract_variable_text(rust_src, start..end, Path::new("lib.rs"), "extracted").unwrap();
        assert!(extracted_var.contains("let extracted = (10 + 20);"));
        assert!(extracted_var.contains("let total = extracted * 2;"));

        let py_src = "def calc():\n    return (a + b) * 3\n";
        let ps = py_src.find("(a + b)").unwrap();
        let pe = ps + "(a + b)".len();
        let (py_var, _) =
            extract_variable_text(py_src, ps..pe, Path::new("app.py"), "extracted").unwrap();
        assert!(py_var.contains("extracted = (a + b)"));
        assert!(py_var.contains("return extracted * 3"));

        // 2. Extract Function (Rust)
        let fn_start = rust_src.find("    let total").unwrap();
        let fn_end = rust_src.find("    total").unwrap();
        let (extracted_fn, _) = extract_function_text(
            rust_src,
            fn_start..fn_end,
            Path::new("lib.rs"),
            "extracted_helper",
        )
        .unwrap();
        assert!(extracted_fn.contains("extracted_helper();"));
        assert!(extracted_fn.contains("fn extracted_helper()"));

        // 3. Organize Imports (dedup + sort)
        let messy = "use std::path::PathBuf;\nuse std::collections::BTreeMap;\nuse std::path::PathBuf;\n\nfn main() {}\n";
        assert!(can_organize_imports(messy, Path::new("lib.rs")));
        let organized = organize_imports_text(messy, Path::new("lib.rs")).unwrap();
        assert_eq!(
            organized,
            "use std::collections::BTreeMap;\nuse std::path::PathBuf;\n\nfn main() {}\n"
        );

        // 4. Unified diff preview lines
        let diff = build_unified_diff_preview("a\nold_name()\nc\n", "a\nnew_name()\nc\n", 40);
        assert!(diff.iter().any(|l| l.kind == ' ' && l.text == "a"));
        assert!(diff.iter().any(|l| l.kind == '-' && l.text == "old_name()"));
        assert!(diff.iter().any(|l| l.kind == '+' && l.text == "new_name()"));
    }

    #[test]
    fn scope_aware_extract_function_inline_variable_change_signature_and_move_type() {
        // 1. Scope/dataflow-aware Extract Function: captures typed outer locals & returns escaping var.
        let src = "\
fn checkout(price: f64, tax: f64) -> f64 {
    let discount: f64 = 5.0;
    let subtotal = price + tax - discount;
    subtotal * 1.1
}
";
        let sel_start = src.find("    let subtotal").unwrap();
        let sel_end = src.find("    subtotal * 1.1").unwrap();
        let (extracted, _) = extract_function_text(
            src,
            sel_start..sel_end,
            Path::new("src/billing.rs"),
            "calc_subtotal",
        )
        .unwrap();
        assert!(
            extracted.contains("let subtotal = calc_subtotal(price, tax, discount);"),
            "Call site must bind escaping return value and pass captured outer variables: {extracted}"
        );
        assert!(
            extracted.contains("fn calc_subtotal(price: f64, tax: f64, discount: f64) -> f64"),
            "Extracted function must synthesize typed parameters and infer concrete f64 return type: {extracted}"
        );
        assert!(
            extracted.contains("subtotal\n}"),
            "Extracted function must return the escaping local binding: {extracted}"
        );

        // 2. Inline Variable replaces all downstream uses & removes binding.
        let inline_src = "\
fn double_sum(x: i32) -> i32 {
    let doubled = x * 2;
    doubled + doubled
}
";
        let cursor = inline_src.find("doubled").unwrap();
        let (inlined, _) = inline_variable_text(inline_src, cursor, Path::new("src/math.rs")).unwrap();
        assert!(!inlined.contains("let doubled"), "Binding must be removed: {inlined}");
        assert!(
            inlined.contains("(x * 2) + (x * 2)"),
            "All downstream references must be inlined: {inlined}"
        );

        // 3. Change Signature parses declaration and rewrites cross-file call sites.
        let decl_src = "pub fn compute(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
        let caller_src = "fn run() -> i32 {\n    let r = compute(10, 20);\n    r\n}\n";
        let sig = parse_function_signature(decl_src, 8).unwrap();
        assert_eq!(sig.name, "compute");
        assert_eq!(sig.params, vec!["a: i32", "b: i32"]);
        let diffs = apply_change_signature(
            Path::new("src/calc.rs"),
            &sig,
            "combine",
            &["b: i32".into(), "a: i32".into(), "scale: i32".into()],
            &[Some(1), Some(0), None],
            &[
                (PathBuf::from("src/calc.rs"), decl_src.into()),
                (PathBuf::from("src/main.rs"), caller_src.into()),
            ],
        );
        assert_eq!(diffs.len(), 2);
        assert!(diffs[0].2.contains("pub fn combine(b: i32, a: i32, scale: i32) -> i32"));
        assert!(
            diffs[1]
                .2
                .contains("combine(20, 10, /* scale */ Default::default())"),
            "Cross-file call site must reorder args and insert placeholder: {}",
            diffs[1].2
        );

        // 4. Move Type to Own File extracts struct + associated impl and inserts mod/use.
        let type_src = "\
pub struct PaymentCard {
    pub last4: String,
}

impl PaymentCard {
    pub fn masked(&self) -> String {
        format!(\"****{}\", self.last4)
    }
}

pub fn other_fn() {}
";
        let plan = plan_move_type_to_file(type_src, 5, Path::new("src/billing.rs")).unwrap();
        assert_eq!(plan.type_name, "PaymentCard");
        assert_eq!(plan.target_rel_path, PathBuf::from("src/payment_card.rs"));
        assert!(plan.new_file_content.contains("pub struct PaymentCard"));
        assert!(plan.new_file_content.contains("impl PaymentCard"));
        assert!(plan.updated_source.contains("mod payment_card;"));
        assert!(plan.updated_source.contains("pub use payment_card::PaymentCard;"));
        assert!(!plan.updated_source.contains("pub struct PaymentCard"));
        assert!(plan.updated_source.contains("pub fn other_fn()"));
    }
}
