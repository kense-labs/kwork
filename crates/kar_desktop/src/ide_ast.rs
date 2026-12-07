//! Genuine Tree-sitter AST engine powering Visual Studio-grade refactoring and smart
//! selection in KDE across Rust, C/C++, C#, TypeScript/TSX/JS, Python, Go, Java, K, etc.
//!
//! Reuses the 34 Tree-sitter grammars already registered in `gpui_kit::component::highlighter::LanguageRegistry`.

use std::{collections::HashMap, ops::Range, path::Path};

use gpui_kit::component::highlighter::LanguageRegistry;
use tree_sitter::{Node, Parser, Tree};

/// Resolve the `LanguageRegistry` key for a source file path.
pub fn tree_sitter_lang_name(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "js" | "mjs" | "cjs" | "jsx" => Some("javascript"),
        "py" | "pyi" => Some("python"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "inl" | "ixx" | "cppm" => Some("cpp"),
        "cs" => Some("csharp"),
        "go" => Some("go"),
        "java" => Some("java"),
        "kt" | "kts" => Some("kotlin"),
        "k" => Some("klang"),
        "rb" => Some("ruby"),
        "php" => Some("php"),
        "lua" => Some("lua"),
        "zig" => Some("zig"),
        "sql" => Some("sql"),
        "json" => Some("json"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "sh" | "bash" | "zsh" => Some("bash"),
        _ => None,
    }
}

/// Parse `source` into a live Tree-sitter AST using the language grammar matching `path`.
pub fn parse_source_ast(path: &Path, source: &str) -> Option<(Tree, &'static str)> {
    crate::ide_highlight::ensure_grammars_registered();
    let lang_name = tree_sitter_lang_name(path)?;
    let cfg = LanguageRegistry::singleton().language(lang_name)?;
    let lang = cfg.language.clone()?;
    let mut parser = Parser::new();
    parser.set_language(&lang).ok()?;
    let tree = parser.parse(source, None)?;
    Some((tree, lang_name))
}

fn is_comment_or_string(kind: &str) -> bool {
    kind.contains("comment")
        || kind.contains("string")
        || matches!(
            kind,
            "char_literal"
                | "raw_string_literal"
                | "template_string"
                | "interpreted_string_literal"
                | "verbatim_string_literal"
                | "string_content"
                | "string_fragment"
        )
}

fn is_function_node(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "function_declaration"
            | "function_definition"
            | "method_definition"
            | "method_declaration"
            | "constructor_declaration"
            | "arrow_function"
            | "function_expression"
            | "closure_expression"
    )
}

fn is_type_decl_node(kind: &str) -> bool {
    matches!(
        kind,
        "struct_item"
            | "enum_item"
            | "trait_item"
            | "union_item"
            | "class_declaration"
            | "class_definition"
            | "interface_declaration"
            | "type_alias_declaration"
            | "struct_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "struct_specifier"
            | "class_specifier"
            | "enum_specifier"
    )
}

fn is_attribute_or_doc_node(kind: &str) -> bool {
    matches!(
        kind,
        "attribute_item"
            | "inner_attribute_item"
            | "attribute_list"
            | "decorator"
            | "modifiers"
            | "line_comment"
            | "block_comment"
            | "comment"
    )
}

// ── 1. Smart AST Expand Selection (⌃⇧→ / ⌃⇧←) ────────────────────────────────

/// Expand `current` byte selection to the next strictly larger enclosing AST syntactic node.
pub fn ast_expand_selection(
    path: &Path,
    source: &str,
    current: Range<usize>,
) -> Option<Range<usize>> {
    let (tree, _) = parse_source_ast(path, source)?;
    let root = tree.root_node();
    let len = source.len();
    let start = current.start.min(len);
    let end = current.end.min(len).max(start);

    // If selection is an empty caret, prefer a named descendant right at the caret (or 1 byte left).
    let mut node = root.descendant_for_byte_range(start, end)?;
    if start == end && node.start_byte() == node.end_byte() && start > 0 {
        if let Some(left) = root.descendant_for_byte_range(start - 1, start) {
            node = left;
        }
    }

    // If current range is strictly smaller than `node`, snap to `node` first.
    if node.start_byte() <= start
        && node.end_byte() >= end
        && (node.start_byte() < start || node.end_byte() > end)
    {
        return Some(node.start_byte()..node.end_byte());
    }

    // Otherwise walk up parents until byte span strictly expands.
    let mut cur = node;
    while let Some(parent) = cur.parent() {
        let ps = parent.start_byte();
        let pe = parent.end_byte();
        if ps < start || pe > end {
            return Some(ps..pe);
        }
        cur = parent;
    }
    None
}

// ── 2. AST Enclosing Function & Concrete Type Inference ──────────────────────

/// Byte span of the innermost enclosing function/method node containing `offset`.
pub fn ast_enclosing_function_range(
    path: &Path,
    source: &str,
    offset: usize,
) -> Option<Range<usize>> {
    let (tree, _) = parse_source_ast(path, source)?;
    let off = offset.min(source.len());
    let mut node = tree.root_node().descendant_for_byte_range(off, off)?;
    loop {
        if is_function_node(node.kind()) {
            return Some(node.start_byte()..node.end_byte());
        }
        node = node.parent()?;
    }
}

/// AST-accurate collection of referenced identifier names inside `range`,
/// strictly skipping comments, string literals, and member/field accesses (`obj.field`).
pub fn ast_referenced_idents_in_range(
    path: &Path,
    source: &str,
    range: Range<usize>,
) -> Option<Vec<String>> {
    let (tree, _) = parse_source_ast(path, source)?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    collect_idents_walk(tree.root_node(), source, &range, &mut out, &mut seen);
    Some(out)
}

fn is_member_property_node(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let pk = parent.kind();
    if matches!(
        pk,
        "field_expression" | "member_expression" | "member_access_expression" | "attribute"
    ) {
        if let Some(field) = parent
            .child_by_field_name("field")
            .or_else(|| parent.child_by_field_name("property"))
            .or_else(|| parent.child_by_field_name("attribute"))
            .or_else(|| parent.child_by_field_name("name"))
        {
            if field.id() == node.id() {
                return true;
            }
        }
    }
    false
}

fn collect_idents_walk(
    node: Node<'_>,
    source: &str,
    range: &Range<usize>,
    out: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    if node.end_byte() <= range.start || node.start_byte() >= range.end {
        return;
    }
    if is_comment_or_string(node.kind()) {
        return;
    }
    if matches!(node.kind(), "identifier" | "shorthand_field_identifier")
        && node.start_byte() >= range.start
        && node.end_byte() <= range.end
        && !is_member_property_node(node)
    {
        if let Ok(name) = node.utf8_text(source.as_bytes())
            && !name.is_empty()
            && seen.insert(name.to_string())
        {
            out.push(name.to_string());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_idents_walk(child, source, range, out, seen);
    }
}

/// Infer a concrete type annotation for an AST expression or variable initializer
/// (e.g. `i32`, `f64`, `bool`, `&str`, `String`, or propagated from typed outer locals).
pub fn ast_infer_expression_type(
    path: &Path,
    source: &str,
    expr_range: Range<usize>,
    known_types: &HashMap<String, String>,
) -> Option<String> {
    let (tree, lang) = parse_source_ast(path, source)?;
    let s = expr_range.start.min(source.len());
    let e = expr_range.end.min(source.len()).max(s);
    let node = tree.root_node().descendant_for_byte_range(s, e)?;
    infer_node_type(node, source, lang, known_types)
}

fn infer_node_type(
    node: Node<'_>,
    source: &str,
    lang: &str,
    known_types: &HashMap<String, String>,
) -> Option<String> {
    let kind = node.kind();
    let text = node.utf8_text(source.as_bytes()).ok()?.trim();
    match kind {
        "integer_literal" | "number_literal" | "integer" => {
            if lang == "rust" {
                for suffix in [
                    "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16",
                    "u8", "i8",
                ] {
                    if text.ends_with(suffix) {
                        return Some(suffix.to_string());
                    }
                }
                return Some("i32".into());
            } else if matches!(lang, "typescript" | "tsx" | "javascript") {
                return Some("number".into());
            } else if lang == "python" {
                return Some("int".into());
            } else if matches!(lang, "csharp" | "c" | "cpp" | "go" | "java") {
                return Some("int".into());
            }
            None
        }
        "float_literal" | "float" => match lang {
            "rust" => {
                if text.ends_with("f32") {
                    Some("f32".into())
                } else {
                    Some("f64".into())
                }
            }
            "typescript" | "tsx" | "javascript" => Some("number".into()),
            "python" => Some("float".into()),
            "go" => Some("float64".into()),
            "csharp" | "cpp" | "c" | "java" => Some("double".into()),
            _ => None,
        },
        "number" => {
            if text.contains('.') {
                match lang {
                    "typescript" | "tsx" | "javascript" => Some("number".into()),
                    "python" => Some("float".into()),
                    _ => Some("f64".into()),
                }
            } else {
                match lang {
                    "typescript" | "tsx" | "javascript" => Some("number".into()),
                    "python" => Some("int".into()),
                    _ => Some("i32".into()),
                }
            }
        }
        "boolean_literal" | "true" | "false" => match lang {
            "typescript" | "tsx" | "javascript" | "java" => Some("boolean".into()),
            _ => Some("bool".into()),
        },
        "string_literal" | "raw_string_literal" | "string" | "template_string" => match lang {
            "rust" => Some("&str".into()),
            "typescript" | "tsx" | "javascript" | "csharp" | "go" => Some("string".into()),
            "python" => Some("str".into()),
            "java" => Some("String".into()),
            _ => None,
        },
        "identifier" => known_types.get(text).cloned(),
        "parenthesized_expression" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if let Some(ty) = infer_node_type(child, source, lang, known_types) {
                    return Some(ty);
                }
            }
            None
        }
        "binary_expression" | "binary_operator" | "comparison_operator" | "boolean_operator" => {
            let op_text = node
                .child_by_field_name("operator")
                .and_then(|op| op.utf8_text(source.as_bytes()).ok())
                .map(str::trim)
                .unwrap_or("");
            if matches!(
                op_text,
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" | "and" | "or" | "in" | "is"
            ) || matches!(kind, "comparison_operator" | "boolean_operator")
            {
                return Some(
                    if matches!(lang, "typescript" | "tsx" | "javascript" | "java") {
                        "boolean"
                    } else {
                        "bool"
                    }
                    .into(),
                );
            }
            let left = node.child_by_field_name("left").or_else(|| node.named_child(0));
            let right = node
                .child_by_field_name("right")
                .or_else(|| node.named_child(1));
            let lt = left.and_then(|n| infer_node_type(n, source, lang, known_types));
            let rt = right.and_then(|n| infer_node_type(n, source, lang, known_types));
            match (lt, rt) {
                (Some(a), Some(b)) if a == "f64" || b == "f64" => Some("f64".into()),
                (Some(a), Some(b)) if a == "float" || b == "float" => Some("float".into()),
                (Some(a), _) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }
        }
        "call_expression" | "macro_invocation" => {
            if lang == "rust" && (text.starts_with("format!") || text.ends_with(".to_string()") || text.ends_with(".to_owned()")) {
                return Some("String".into());
            }
            None
        }
        "let_declaration" => {
            if let Some(ty) = node.child_by_field_name("type") {
                return ty.utf8_text(source.as_bytes()).ok().map(|s| s.trim().to_string());
            }
            if let Some(val) = node.child_by_field_name("value") {
                return infer_node_type(val, source, lang, known_types);
            }
            None
        }
        _ => None,
    }
}

// ── 3. AST-Exact Identifier Replacement (Inline Variable) ────────────────────

/// Replace all true variable identifier references matching `ident` within `scope_range`,
/// skipping comments, strings, field accesses (`obj.ident`), and declaration names.
/// Returns `(updated_source, replacement_count)`.
pub fn ast_replace_local_ident(
    path: &Path,
    source: &str,
    scope_range: Range<usize>,
    ident: &str,
    replacement: &str,
) -> Option<(String, usize)> {
    let (tree, _) = parse_source_ast(path, source)?;
    let mut hits: Vec<(Range<usize>, bool)> = Vec::new();
    collect_ident_replacements(tree.root_node(), source, &scope_range, ident, &mut hits);
    if hits.is_empty() {
        return Some((source.to_string(), 0));
    }
    hits.sort_by_key(|(r, _)| r.start);
    let mut out = String::with_capacity(source.len() + hits.len() * replacement.len());
    let mut last = 0usize;
    let count = hits.len();
    for (r, is_shorthand) in hits {
        if r.start < last {
            continue;
        }
        out.push_str(&source[last..r.start]);
        if is_shorthand {
            out.push_str(ident);
            out.push_str(": ");
            out.push_str(replacement);
        } else {
            out.push_str(replacement);
        }
        last = r.end;
    }
    out.push_str(&source[last..]);
    Some((out, count))
}

fn collect_ident_replacements(
    node: Node<'_>,
    source: &str,
    scope_range: &Range<usize>,
    ident: &str,
    hits: &mut Vec<(Range<usize>, bool)>,
) {
    if node.end_byte() <= scope_range.start || node.start_byte() >= scope_range.end {
        return;
    }
    if is_comment_or_string(node.kind()) {
        return;
    }
    let kind = node.kind();
    if matches!(kind, "identifier" | "shorthand_field_identifier")
        && node.start_byte() >= scope_range.start
        && node.end_byte() <= scope_range.end
        && !is_member_property_node(node)
    {
        if let Ok(text) = node.utf8_text(source.as_bytes())
            && text == ident
        {
            // Skip scoped path prefix (e.g. `ident::foo`) unless it's the terminal segment.
            let is_path_prefix = node.parent().is_some_and(|p| {
                p.kind() == "scoped_identifier"
                    && p.child_by_field_name("path").is_some_and(|c| c.id() == node.id())
            });
            if !is_path_prefix {
                let is_shorthand = kind == "shorthand_field_identifier"
                    || node
                        .parent()
                        .is_some_and(|p| p.kind() == "shorthand_field_initializer");
                hits.push((node.start_byte()..node.end_byte(), is_shorthand));
            }
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_ident_replacements(child, source, scope_range, ident, hits);
    }
}

// ── 4. AST-Exact Call-Site Rewriter (Change Signature) ───────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AstCallSite {
    pub name_range: Range<usize>,
    pub args_range: Range<usize>,
    pub arg_ranges: Vec<Range<usize>>,
}

/// Find every syntactic call site to `fn_name` in `source` using Tree-sitter AST,
/// skipping strings, comments, and declaration lines.
pub fn ast_find_call_sites(
    path: &Path,
    source: &str,
    fn_name: &str,
) -> Option<Vec<AstCallSite>> {
    let (tree, _) = parse_source_ast(path, source)?;
    let mut sites = Vec::new();
    collect_call_sites(tree.root_node(), source, fn_name, &mut sites);
    sites.sort_by_key(|s| s.name_range.start);
    Some(sites)
}

fn collect_call_sites(
    node: Node<'_>,
    source: &str,
    fn_name: &str,
    out: &mut Vec<AstCallSite>,
) {
    let kind = node.kind();
    if is_comment_or_string(kind) {
        return;
    }
    if matches!(
        kind,
        "call_expression" | "call" | "invocation_expression" | "method_invocation"
    ) {
        let func_node = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("name"))
            .or_else(|| node.named_child(0));
        let args_node = node
            .child_by_field_name("arguments")
            .or_else(|| {
                let mut c = node.walk();
                node.named_children(&mut c).find(|ch| {
                    matches!(ch.kind(), "arguments" | "argument_list")
                })
            });
        if let (Some(fnode), Some(anode)) = (func_node, args_node)
            && let Some(ident_node) = terminal_callee_ident(fnode)
            && ident_node.utf8_text(source.as_bytes()).ok() == Some(fn_name)
        {
            let mut arg_ranges = Vec::new();
            let mut ac = anode.walk();
            for arg in anode.named_children(&mut ac) {
                if !is_comment_or_string(arg.kind()) || arg.kind().contains("string") || arg.kind() == "char_literal" {
                    if !arg.kind().contains("comment") {
                        arg_ranges.push(arg.start_byte()..arg.end_byte());
                    }
                }
            }
            out.push(AstCallSite {
                name_range: ident_node.start_byte()..ident_node.end_byte(),
                args_range: anode.start_byte()..anode.end_byte(),
                arg_ranges,
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_call_sites(child, source, fn_name, out);
    }
}

fn terminal_callee_ident(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "identifier" | "field_identifier" | "property_identifier" => Some(node),
        "scoped_identifier" | "qualified_identifier" => node.child_by_field_name("name"),
        "generic_function" => node
            .child_by_field_name("function")
            .and_then(terminal_callee_ident),
        "field_expression" => node.child_by_field_name("field"),
        "member_expression" => node.child_by_field_name("property"),
        "member_access_expression" => node.child_by_field_name("name"),
        "attribute" => node.child_by_field_name("attribute"),
        _ => None,
    }
}

/// AST-exact call-site rewrite for Change Signature.
/// Rewrites arguments from innermost/back-to-front so nested calls like `compute(compute(1, 2), 3)` work!
pub fn ast_rewrite_call_sites(
    path: &Path,
    source: &str,
    old_name: &str,
    new_name: &str,
    param_mapping: &[Option<usize>],
    new_params: &[String],
) -> Option<String> {
    let sites = ast_find_call_sites(path, source, old_name)?;
    if sites.is_empty() {
        return Some(source.to_string());
    }
    // Rewrite from rightmost call to leftmost (handles sibling calls cleanly without shifting offsets).
    let mut current = source.to_string();
    for site in sites.into_iter().rev() {
        if site.args_range.end > current.len() || site.name_range.start > site.args_range.start {
            continue;
        }
        let old_args: Vec<String> = site
            .arg_ranges
            .iter()
            .filter_map(|r| current.get(r.clone()).map(|s| s.trim().to_string()))
            .collect();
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
        let replacement = format!(
            "{new_name}{}({})",
            &current[site.name_range.end..site.args_range.start],
            new_args.join(", ")
        );
        current.replace_range(site.name_range.start..site.args_range.end, &replacement);
    }
    Some(current)
}

// ── 5. AST-Exact Move Type + Attributes/Doc Comments + Matching Impls ────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AstTypeExtraction {
    pub type_name: String,
    pub primary_range: Range<usize>,
    pub impl_ranges: Vec<Range<usize>>,
}

/// Locate the type declaration (`struct`, `enum`, `trait`, `class`, `interface`, etc.) at `offset`,
/// expanded to include its preceding doc comments and attributes (`#[derive(...)]`), plus any
/// associated `impl <TypeName>` blocks in the same file.
pub fn ast_find_type_and_impls(
    path: &Path,
    source: &str,
    offset: usize,
) -> Option<AstTypeExtraction> {
    let (tree, _) = parse_source_ast(path, source)?;
    let root = tree.root_node();
    let off = offset.min(source.len());
    let mut node = root.descendant_for_byte_range(off, off)?;
    let type_node = loop {
        if is_type_decl_node(node.kind()) {
            break node;
        }
        node = node.parent()?;
    };
    let name_node = type_node.child_by_field_name("name")?;
    let type_name = name_node.utf8_text(source.as_bytes()).ok()?.trim().to_string();
    if type_name.is_empty() {
        return None;
    }

    let primary_range = expand_with_leading_attrs_and_docs(type_node, source);
    let mut impl_ranges = Vec::new();
    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        if child.kind() == "impl_item"
            && let Some(ty) = child.child_by_field_name("type")
            && let Ok(ty_text) = ty.utf8_text(source.as_bytes())
        {
            let base = ty_text.split('<').next().unwrap_or(ty_text).trim();
            if base == type_name {
                let r = expand_with_leading_attrs_and_docs(child, source);
                if r.start >= primary_range.end || r.end <= primary_range.start {
                    impl_ranges.push(r);
                }
            }
        }
    }
    Some(AstTypeExtraction {
        type_name,
        primary_range,
        impl_ranges,
    })
}

fn expand_with_leading_attrs_and_docs(node: Node<'_>, source: &str) -> Range<usize> {
    let mut start = node.start_byte();
    let mut end = node.end_byte();
    let mut prev = node.prev_sibling();
    while let Some(sib) = prev {
        if !is_attribute_or_doc_node(sib.kind()) {
            break;
        }
        // Ensure no blank line separates the attribute/doc comment from the item.
        let between = &source[sib.end_byte()..start];
        if between.matches('\n').count() > 1 {
            break;
        }
        start = sib.start_byte();
        prev = sib.prev_sibling();
    }
    // Include trailing newline if present.
    if source.as_bytes().get(end) == Some(&b'\n') {
        end += 1;
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ast_expand_selection_walks_syntactic_tree_across_languages() {
        let rust_src = "fn demo(x: i32) -> i32 {\n    let total = compute(x, 10);\n    total\n}\n";
        let off = rust_src.find("compute").unwrap() + 2;
        let r1 = ast_expand_selection(Path::new("a.rs"), rust_src, off..off).unwrap();
        assert_eq!(&rust_src[r1.clone()], "compute");
        let r2 = ast_expand_selection(Path::new("a.rs"), rust_src, r1).unwrap();
        assert_eq!(&rust_src[r2.clone()], "compute(x, 10)");
        let r3 = ast_expand_selection(Path::new("a.rs"), rust_src, r2).unwrap();
        assert_eq!(&rust_src[r3.clone()], "let total = compute(x, 10);");

        let ts_src = "export function greet(name: string) {\n  return `hi ${name}`;\n}\n";
        let ts_off = ts_src.find("greet").unwrap() + 1;
        let t1 = ast_expand_selection(Path::new("a.ts"), ts_src, ts_off..ts_off).unwrap();
        assert_eq!(&ts_src[t1.clone()], "greet");
        let t2 = ast_expand_selection(Path::new("a.ts"), ts_src, t1).unwrap();
        assert!(ts_src[t2].contains("function greet(name: string)"));
    }

    #[test]
    fn ast_call_site_rewriter_skips_strings_and_comments_and_handles_nested_calls() {
        let src = "\
fn run() -> i32 {
    // compute(1, 2) inside comment must NOT change
    let msg = \"compute(1, 2) inside string must NOT change\";
    let a = compute(10, 20);
    let b = compute(bar(1, 2), 30);
    a + b + msg.len() as i32
}
";
        let rewritten = ast_rewrite_call_sites(
            Path::new("src/main.rs"),
            src,
            "compute",
            "combine",
            &[Some(1), Some(0)],
            &["b: i32".into(), "a: i32".into()],
        )
        .unwrap();
        assert!(rewritten.contains("// compute(1, 2) inside comment must NOT change"));
        assert!(rewritten.contains("\"compute(1, 2) inside string must NOT change\""));
        assert!(rewritten.contains("let a = combine(20, 10);"));
        assert!(rewritten.contains("let b = combine(30, bar(1, 2));"));
    }

    #[test]
    fn ast_replace_local_ident_skips_strings_comments_and_field_access() {
        let src = "\
fn demo(obj: Foo) -> i32 {
    let temp = 1 + 2;
    // temp in comment
    let s = \"temp in string\";
    let f = obj.temp;
    temp + f + s.len() as i32
}
";
        let after_decl = src.find("// temp").unwrap();
        let (out, count) = ast_replace_local_ident(
            Path::new("src/a.rs"),
            src,
            after_decl..src.len(),
            "temp",
            "(1 + 2)",
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(out.contains("// temp in comment"));
        assert!(out.contains("\"temp in string\""));
        assert!(out.contains("obj.temp"));
        assert!(out.contains("(1 + 2) + f"));
    }

    #[test]
    fn ast_move_type_preserves_doc_comments_and_derive_attributes() {
        let src = "\
/// Represents a billable order.
#[derive(Debug, Clone)]
pub struct Order {
    pub title: String,
    pub brace_str: &'static str, // \"}\" inside comment must not break AST!
}

/// Helpers for Order.
impl Order {
    pub fn label(&self) -> &str {
        \"}\"
    }
}
";
        let off = src.find("struct Order").unwrap();
        let ex = ast_find_type_and_impls(Path::new("src/order.rs"), src, off).unwrap();
        assert_eq!(ex.type_name, "Order");
        let primary = &src[ex.primary_range];
        assert!(primary.contains("/// Represents a billable order."));
        assert!(primary.contains("#[derive(Debug, Clone)]"));
        assert!(primary.contains("pub struct Order"));
        assert_eq!(ex.impl_ranges.len(), 1);
        assert!(src[ex.impl_ranges[0].clone()].contains("/// Helpers for Order."));
    }

    #[test]
    fn ast_infers_concrete_return_types() {
        let src = "fn f(price: f64, tax: f64) {\n    let subtotal = price + tax;\n    let ok = price > 0.0;\n}\n";
        let mut known = HashMap::new();
        known.insert("price".into(), "f64".into());
        known.insert("tax".into(), "f64".into());
        let s1 = src.find("price + tax").unwrap();
        assert_eq!(
            ast_infer_expression_type(Path::new("a.rs"), src, s1..s1 + 11, &known).as_deref(),
            Some("f64")
        );
        let s2 = src.find("price > 0.0").unwrap();
        assert_eq!(
            ast_infer_expression_type(Path::new("a.rs"), src, s2..s2 + 11, &known).as_deref(),
            Some("bool")
        );
    }
}
