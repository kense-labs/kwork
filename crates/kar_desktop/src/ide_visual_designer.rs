//! Visual Studio-grade Visual UI & Shader Live Designer backend for KDE.
//!
//! - Parses HTML / JSX / TSX / XAML / SVG / Vue / Svelte markup into an interactive element tree
//!   with exact source byte spans and line numbers for click-to-jump navigation.
//! - Supports **two-way Property Inspector edits** (text, class/className, CSS inline style,
//!   XAML attributes) written cleanly back into the active source document without disturbing
//!   surrounding code.
//! - Inspects WGSL / GLSL / HLSL / Metal shaders for entry points, resource bindings,
//!   exact GPU `std140`/WGSL struct byte offsets & padded stride, and embedded color constants.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesignerKind {
    Html,
    Jsx,
    Xaml,
    Svg,
    Shader(ShaderLang),
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderLang {
    Wgsl,
    Glsl,
    Hlsl,
    Metal,
}

impl ShaderLang {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wgsl => "WGSL (WebGPU)",
            Self::Glsl => "GLSL (OpenGL/Vulkan)",
            Self::Hlsl => "HLSL (DirectX)",
            Self::Metal => "MSL (Apple Metal)",
        }
    }
}

pub fn detect_designer_kind(path: &Path) -> DesignerKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" | "vue" | "svelte" => DesignerKind::Html,
        "jsx" | "tsx" => DesignerKind::Jsx,
        "xaml" | "axaml" | "xml" => DesignerKind::Xaml,
        "svg" => DesignerKind::Svg,
        "wgsl" => DesignerKind::Shader(ShaderLang::Wgsl),
        "glsl" | "vert" | "frag" | "comp" | "geom" => DesignerKind::Shader(ShaderLang::Glsl),
        "hlsl" | "fx" => DesignerKind::Shader(ShaderLang::Hlsl),
        "metal" => DesignerKind::Shader(ShaderLang::Metal),
        _ => DesignerKind::Unsupported,
    }
}

#[derive(Clone, Debug)]
pub struct DesignElement {
    pub id: usize,
    pub tag: String,
    pub dom_id: Option<String>,
    pub classes: Vec<String>,
    pub inline_style: BTreeMap<String, String>,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub line: usize,
    pub open_tag_span: (usize, usize),
    pub inner_text_span: Option<(usize, usize)>,
    pub children: Vec<DesignElement>,
}

impl DesignElement {
    pub fn display_label(&self) -> String {
        let mut s = format!("<{}", self.tag);
        if let Some(id) = &self.dom_id {
            s.push('#');
            s.push_str(id);
        }
        if let Some(first_cls) = self.classes.first() {
            s.push('.');
            s.push_str(first_cls);
        }
        s.push('>');
        s
    }

    pub fn effective_bg(&self) -> Option<String> {
        self.inline_style
            .get("background")
            .or_else(|| self.inline_style.get("background-color"))
            .or_else(|| self.attr_ci("background"))
            .or_else(|| self.attr_ci("fill"))
            .cloned()
    }

    pub fn effective_fg(&self) -> Option<String> {
        self.inline_style
            .get("color")
            .or_else(|| self.attr_ci("foreground"))
            .or_else(|| self.attr_ci("stroke"))
            .cloned()
    }

    pub fn attr_ci(&self, name: &str) -> Option<&String> {
        self.attributes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }

    pub fn find_by_id(&self, id: usize) -> Option<&DesignElement> {
        if self.id == id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find_by_id(id) {
                return Some(found);
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
pub struct DesignDocument {
    pub kind: DesignerKind,
    pub roots: Vec<DesignElement>,
    pub total_nodes: usize,
}

impl DesignDocument {
    pub fn find_by_id(&self, id: usize) -> Option<&DesignElement> {
        for r in &self.roots {
            if let Some(found) = r.find_by_id(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn flatten(&self) -> Vec<(usize, &DesignElement)> {
        let mut out = Vec::new();
        fn walk<'a>(nodes: &'a [DesignElement], depth: usize, out: &mut Vec<(usize, &'a DesignElement)>) {
            for n in nodes {
                out.push((depth, n));
                walk(&n.children, depth + 1, out);
            }
        }
        walk(&self.roots, 0, &mut out);
        out
    }
}

fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn line_at_byte(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Parse HTML, JSX/TSX, XAML, or SVG source into a structured `DesignDocument`.
pub fn parse_ui_markup(source: &str, path: &Path) -> DesignDocument {
    let kind = detect_designer_kind(path);
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut next_id = 0usize;
    let mut stack: Vec<DesignElement> = Vec::new();
    let mut roots: Vec<DesignElement> = Vec::new();

    while i < len {
        if bytes[i] != b'<' {
            let text_start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            if let Some(parent) = stack.last_mut() {
                let raw = &source[text_start..i];
                let trimmed = raw.trim();
                if !trimmed.is_empty() && parent.text.is_empty() {
                    let lead = raw.len() - raw.trim_start().len();
                    let trail = raw.len() - raw.trim_end().len();
                    parent.text = trimmed.to_string();
                    parent.inner_text_span = Some((text_start + lead, i - trail));
                }
            }
            continue;
        }

        // Skip HTML/XML comments `<!-- ... -->`
        if source[i..].starts_with("<!--") {
            if let Some(end) = source[i + 4..].find("-->") {
                i = i + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        // Skip doctype / processing instructions `<!...>` / `<?...?>`
        if source[i..].starts_with("<!") || source[i..].starts_with("<?") {
            if let Some(end) = source[i..].find('>') {
                i += end + 1;
            } else {
                break;
            }
            continue;
        }

        // Closing tag `</Tag>`
        if source[i..].starts_with("</") {
            if let Some(end_rel) = source[i..].find('>') {
                let close_tag = source[i + 2..i + end_rel].trim();
                if let Some(pos) = stack
                    .iter()
                    .rposition(|el| el.tag.eq_ignore_ascii_case(close_tag))
                {
                    while stack.len() > pos {
                        let finished = stack.pop().unwrap();
                        if let Some(parent) = stack.last_mut() {
                            parent.children.push(finished);
                        } else {
                            roots.push(finished);
                        }
                    }
                }
                i += end_rel + 1;
                continue;
            } else {
                break;
            }
        }

        // Opening tag `<Tag ...>` (skip TypeScript generics like `<T>` where preceded by identifier)
        if kind == DesignerKind::Jsx && i > 0 {
            let prev = bytes[i - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                i += 1;
                continue;
            }
        }

        let tag_start = i;
        i += 1;
        let name_start = i;
        while i < len
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'_' | b'-' | b':' | b'.'))
        {
            i += 1;
        }
        let tag = source[name_start..i].to_string();
        if tag.is_empty() {
            continue;
        }

        // Scan to matching `>`, respecting quoted strings and JSX `{...}` expressions
        let attr_start = i;
        let mut quote: Option<u8> = None;
        let mut brace_depth = 0usize;
        let mut found_end = None;
        while i < len {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q && bytes.get(i.wrapping_sub(1)) != Some(&b'\\') {
                    quote = None;
                }
            } else {
                match b {
                    b'"' | b'\'' => quote = Some(b),
                    b'{' => brace_depth += 1,
                    b'}' => brace_depth = brace_depth.saturating_sub(1),
                    b'>' if brace_depth == 0 => {
                        found_end = Some(i);
                        i += 1;
                        break;
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        let Some(tag_end_gt) = found_end else {
            break;
        };

        let raw_attrs = source[attr_start..tag_end_gt].trim();
        let self_closing = raw_attrs.ends_with('/') || is_void_tag(&tag);
        let attr_slice = raw_attrs.trim_end_matches('/').trim();
        let attributes = parse_attributes(attr_slice);

        // Skip raw `<script>` / `<style>` bodies
        let tag_lc = tag.to_ascii_lowercase();
        if !self_closing && (tag_lc == "script" || tag_lc == "style") {
            let close_pat = format!("</{tag_lc}");
            if let Some(rel) = source[i..].to_ascii_lowercase().find(&close_pat) {
                i += rel;
                if let Some(gt) = source[i..].find('>') {
                    i += gt + 1;
                }
            }
            continue;
        }

        let mut dom_id = None;
        let mut classes = Vec::new();
        let mut inline_style = BTreeMap::new();
        let mut attr_text = String::new();

        for (k, v) in &attributes {
            let kl = k.to_ascii_lowercase();
            match kl.as_str() {
                "id" | "x:name" | "name" => {
                    if dom_id.is_none() {
                        dom_id = Some(v.clone());
                    }
                }
                "class" | "classname" => {
                    classes.extend(v.split_whitespace().map(|s| s.to_string()));
                }
                "style" => {
                    for decl in v.split(';') {
                        if let Some((pk, pv)) = decl.split_once(':') {
                            let pk = pk.trim().to_ascii_lowercase();
                            let pv = pv.trim().to_string();
                            if !pk.is_empty() && !pv.is_empty() {
                                inline_style.insert(pk, pv);
                            }
                        }
                    }
                }
                "background" | "foreground" | "width" | "height" | "padding" | "margin" => {
                    inline_style.entry(kl).or_insert_with(|| v.clone());
                }
                "content" | "text" | "header" | "title" => {
                    if attr_text.is_empty() {
                        attr_text = v.clone();
                    }
                }
                _ => {}
            }
        }

        let el = DesignElement {
            id: next_id,
            tag,
            dom_id,
            classes,
            inline_style,
            attributes,
            text: attr_text,
            line: line_at_byte(source, tag_start),
            open_tag_span: (tag_start, tag_end_gt + 1),
            inner_text_span: None,
            children: Vec::new(),
        };
        next_id += 1;

        if self_closing {
            if let Some(parent) = stack.last_mut() {
                parent.children.push(el);
            } else {
                roots.push(el);
            }
        } else {
            stack.push(el);
        }
    }

    // Flush any unclosed tags cleanly
    while let Some(finished) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }

    DesignDocument {
        kind,
        roots,
        total_nodes: next_id,
    }
}

fn parse_attributes(raw: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let k_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let key = raw[k_start..i].trim().to_string();
        if key.is_empty() {
            i += 1;
            continue;
        }
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= len {
                break;
            }
            let val = match bytes[i] {
                b'"' | b'\'' => {
                    let q = bytes[i];
                    i += 1;
                    let v_start = i;
                    while i < len && bytes[i] != q {
                        i += 1;
                    }
                    let v = raw[v_start..i].to_string();
                    if i < len {
                        i += 1;
                    }
                    v
                }
                b'{' => {
                    let mut depth = 1usize;
                    i += 1;
                    let v_start = i;
                    while i < len && depth > 0 {
                        if bytes[i] == b'{' {
                            depth += 1;
                        } else if bytes[i] == b'}' {
                            depth -= 1;
                        }
                        if depth > 0 {
                            i += 1;
                        }
                    }
                    let v = raw[v_start..i].trim().to_string();
                    if i < len {
                        i += 1;
                    }
                    v
                }
                _ => {
                    let v_start = i;
                    while i < len && !bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    raw[v_start..i].to_string()
                }
            };
            attrs.push((key, val));
        } else {
            attrs.push((key, "true".to_string()));
        }
    }
    attrs
}

/// Apply a two-way Property Inspector edit back into the exact source string.
pub fn apply_design_property_edit(
    source: &str,
    kind: DesignerKind,
    el: &DesignElement,
    prop: &str,
    value: &str,
) -> Option<String> {
    let prop_trim = prop.trim();
    if prop_trim.is_empty() {
        return None;
    }
    let prop_lc = prop_trim.to_ascii_lowercase();

    // 1. Text content update
    if prop_lc == "text" {
        if let Some((ts, te)) = el.inner_text_span
            && te <= source.len()
            && ts <= te
        {
            let mut out = String::with_capacity(source.len() + value.len());
            out.push_str(&source[..ts]);
            out.push_str(value);
            out.push_str(&source[te..]);
            return Some(out);
        }
        // XAML fallback: update Content="..." or Text="..." attribute
        if kind == DesignerKind::Xaml {
            let target_attr = if el.attr_ci("Content").is_some() {
                "Content"
            } else {
                "Text"
            };
            return upsert_tag_attribute(source, el.open_tag_span, target_attr, value);
        }
        // Otherwise insert inner text right after non-self-closing opening tag
        let (_, open_end) = el.open_tag_span;
        if open_end <= source.len() && !source[el.open_tag_span.0..open_end].ends_with("/>") {
            let mut out = String::with_capacity(source.len() + value.len());
            out.push_str(&source[..open_end]);
            out.push_str(value);
            out.push_str(&source[open_end..]);
            return Some(out);
        }
        return None;
    }

    // 2. Class / className update
    if prop_lc == "class" || prop_lc == "classname" {
        let attr_name = if kind == DesignerKind::Jsx {
            "className"
        } else {
            "class"
        };
        return upsert_tag_attribute(source, el.open_tag_span, attr_name, value);
    }

    // 3. CSS inline style properties (or XAML layout/brush attributes)
    let is_style_prop = matches!(
        prop_lc.as_str(),
        "background"
            | "background-color"
            | "color"
            | "width"
            | "height"
            | "padding"
            | "margin"
            | "border-radius"
            | "font-size"
            | "gap"
            | "display"
    );
    if is_style_prop && kind == DesignerKind::Xaml {
        let xaml_attr = match prop_lc.as_str() {
            "background" | "background-color" => "Background",
            "color" => "Foreground",
            "width" => "Width",
            "height" => "Height",
            "padding" => "Padding",
            "margin" => "Margin",
            "font-size" => "FontSize",
            _ => prop_trim,
        };
        return upsert_tag_attribute(source, el.open_tag_span, xaml_attr, value);
    }
    if is_style_prop && kind != DesignerKind::Jsx {
        let mut style_map = el.inline_style.clone();
        if value.trim().is_empty() {
            style_map.remove(&prop_lc);
        } else {
            style_map.insert(prop_lc, value.trim().to_string());
        }
        let style_str: String = style_map
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("; ");
        return upsert_tag_attribute(source, el.open_tag_span, "style", &style_str);
    }

    // 4. Generic attribute update
    upsert_tag_attribute(source, el.open_tag_span, prop_trim, value)
}

fn upsert_tag_attribute(
    source: &str,
    span: (usize, usize),
    attr: &str,
    value: &str,
) -> Option<String> {
    let (start, end) = span;
    if start >= end || end > source.len() {
        return None;
    }
    let tag_slice = &source[start..end];
    let escaped = value.replace('"', "&quot;");

    // Try replacing existing `attr="..."` or `attr='...'` case-insensitively inside the opening tag
    let lower_tag = tag_slice.to_ascii_lowercase();
    let needle = format!("{}=", attr.to_ascii_lowercase());
    let mut search_from = 0usize;
    while let Some(pos) = lower_tag[search_from..].find(&needle) {
        let abs = search_from + pos;
        let prev_ok = abs > 0 && tag_slice.as_bytes()[abs - 1].is_ascii_whitespace();
        if prev_ok {
            let after_eq = abs + needle.len();
            let rest = &tag_slice[after_eq..];
            let lead_ws = rest.len() - rest.trim_start().len();
            let val_start = after_eq + lead_ws;
            let bytes = tag_slice.as_bytes();
            if val_start < bytes.len() && matches!(bytes[val_start], b'"' | b'\'') {
                let q = bytes[val_start];
                if let Some(close_rel) = tag_slice[val_start + 1..].find(q as char) {
                    let val_end = val_start + 1 + close_rel + 1;
                    let mut new_tag = String::with_capacity(tag_slice.len() + escaped.len());
                    new_tag.push_str(&tag_slice[..val_start]);
                    new_tag.push('"');
                    new_tag.push_str(&escaped);
                    new_tag.push('"');
                    new_tag.push_str(&tag_slice[val_end..]);
                    let mut out = String::with_capacity(source.len() + escaped.len());
                    out.push_str(&source[..start]);
                    out.push_str(&new_tag);
                    out.push_str(&source[end..]);
                    return Some(out);
                }
            }
        }
        search_from = abs + needle.len();
    }

    // Otherwise inject before `/>` or `>`
    let insert_rel = if tag_slice.ends_with("/>") {
        tag_slice.len() - 2
    } else if tag_slice.ends_with('>') {
        tag_slice.len() - 1
    } else {
        return None;
    };
    let inject = format!(" {attr}=\"{escaped}\"");
    let mut out = String::with_capacity(source.len() + inject.len());
    out.push_str(&source[..start + insert_rel]);
    out.push_str(&inject);
    out.push_str(&source[start + insert_rel..]);
    Some(out)
}

/// Parse a CSS hex color (`#RGB`, `#RRGGBB`) into `0xRRGGBB` for live canvas swatch rendering.
pub fn parse_hex_color(input: &str) -> Option<u32> {
    let s = input.trim().trim_start_matches('#');
    if s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        u32::from_str_radix(s, 16).ok()
    } else if s.len() == 3 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut expanded = String::with_capacity(6);
        for ch in s.chars() {
            expanded.push(ch);
            expanded.push(ch);
        }
        u32::from_str_radix(&expanded, 16).ok()
    } else {
        match input.trim().to_ascii_lowercase().as_str() {
            "white" => Some(0xFFFFFF),
            "black" => Some(0x000000),
            "red" | "crimson" => Some(0xEF4444),
            "green" | "emerald" => Some(0x10B981),
            "blue" | "royalblue" => Some(0x3B82F6),
            "yellow" | "amber" => Some(0xF59E0B),
            "purple" | "indigo" => Some(0x6366F1),
            "gray" | "grey" | "slate" => Some(0x64748B),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Shader Live Inspector (WGSL / GLSL / HLSL / Metal)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ShaderEntryPoint {
    pub stage: String,
    pub name: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct ShaderBinding {
    pub group: Option<u32>,
    pub binding: Option<u32>,
    pub name: String,
    pub ty: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderStructField {
    pub name: String,
    pub ty: String,
    pub offset: usize,
    pub size: usize,
    pub align: usize,
}

#[derive(Clone, Debug)]
pub struct ShaderStructLayout {
    pub name: String,
    pub line: usize,
    pub fields: Vec<ShaderStructField>,
    pub total_size: usize,
    pub alignment: usize,
}

#[derive(Clone, Debug)]
pub struct ShaderInspection {
    pub lang: ShaderLang,
    pub entry_points: Vec<ShaderEntryPoint>,
    pub bindings: Vec<ShaderBinding>,
    pub structs: Vec<ShaderStructLayout>,
    pub preview_colors: Vec<(String, u32)>,
}

fn gpu_type_size_align(ty: &str) -> (usize, usize) {
    let t = ty.trim();
    match t {
        "f32" | "i32" | "u32" | "float" | "int" | "uint" | "bool" => (4, 4),
        "f16" | "half" => (2, 2),
        "vec2<f32>" | "vec2<i32>" | "vec2<u32>" | "vec2f" | "vec2" | "float2" | "ivec2" | "uvec2" => (8, 8),
        "vec3<f32>" | "vec3<i32>" | "vec3<u32>" | "vec3f" | "vec3" | "float3" | "ivec3" | "uvec3" => (12, 16),
        "vec4<f32>" | "vec4<i32>" | "vec4<u32>" | "vec4f" | "vec4" | "float4" | "ivec4" | "uvec4" => (16, 16),
        "mat2x2<f32>" | "mat2x2f" | "mat2" | "float2x2" => (16, 8),
        "mat3x3<f32>" | "mat3x3f" | "mat3" | "float3x3" => (48, 16),
        "mat4x4<f32>" | "mat4x4f" | "mat4" | "float4x4" => (64, 16),
        _ => (16, 16),
    }
}

fn align_up(offset: usize, align: usize) -> usize {
    let a = align.max(1);
    (offset + a - 1) & !(a - 1)
}

/// Inspect WGSL, GLSL, HLSL, or Metal shader source for entry points, resource bindings,
/// exact `std140`/WGSL struct byte offsets & strides, and color literals.
pub fn inspect_shader_source(source: &str, lang: ShaderLang) -> ShaderInspection {
    let mut entry_points = Vec::new();
    let mut bindings = Vec::new();
    let mut structs = Vec::new();
    let mut preview_colors = Vec::new();

    let lines: Vec<&str> = source.lines().collect();
    let mut idx = 0usize;
    let mut pending_stage: Option<String> = None;

    while idx < lines.len() {
        let trimmed = lines[idx].trim();

        // Detect entry-point attributes / declarations
        for stage in ["@vertex", "@fragment", "@compute"] {
            if trimmed.contains(stage) {
                pending_stage = Some(stage.trim_start_matches('@').to_string());
            }
        }
        if trimmed.starts_with("fn ")
            && let Some(stage) = pending_stage.take()
        {
            let name = trimmed
                .trim_start_matches("fn ")
                .split('(')
                .next()
                .unwrap_or("main")
                .trim()
                .to_string();
            entry_points.push(ShaderEntryPoint { stage, name, line: idx });
        } else if (trimmed.starts_with("vertex ")
            || trimmed.starts_with("fragment ")
            || trimmed.starts_with("kernel "))
            && trimmed.contains('(')
        {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 3 {
                let stage = parts[0].to_string();
                let name = parts[2].split('(').next().unwrap_or("main").to_string();
                entry_points.push(ShaderEntryPoint { stage, name, line: idx });
            }
        } else if trimmed.starts_with("void main(") {
            entry_points.push(ShaderEntryPoint {
                stage: "main".into(),
                name: "main".into(),
                line: idx,
            });
        }

        // Detect WGSL `@group(X) @binding(Y) var<...> name: Type;`
        if trimmed.contains("@binding(") {
            let group = extract_paren_u32(trimmed, "@group(");
            let binding = extract_paren_u32(trimmed, "@binding(");
            let mut decl_line = trimmed.to_string();
            if !decl_line.contains("var") && idx + 1 < lines.len() {
                decl_line.push(' ');
                decl_line.push_str(lines[idx + 1].trim());
            }
            if let Some(after_var) = decl_line.split("var").nth(1) {
                let cleaned = if let Some((_, rest)) = after_var.split_once('>') {
                    rest.trim()
                } else {
                    after_var.trim()
                };
                if let Some((name_part, ty_part)) = cleaned.split_once(':') {
                    bindings.push(ShaderBinding {
                        group,
                        binding,
                        name: name_part.trim().to_string(),
                        ty: ty_part.trim().trim_end_matches(';').trim().to_string(),
                        line: idx,
                    });
                }
            }
        } else if trimmed.starts_with("layout(") && trimmed.contains("binding") {
            let binding = extract_after_eq_u32(trimmed, "binding");
            let group = extract_after_eq_u32(trimmed, "set");
            let rest = trimmed.split(')').nth(1).unwrap_or("").trim();
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 3 {
                bindings.push(ShaderBinding {
                    group,
                    binding,
                    name: tokens
                        .last()
                        .unwrap_or(&"uniform")
                        .trim_end_matches([';', '{'])
                        .to_string(),
                    ty: tokens[1].to_string(),
                    line: idx,
                });
            }
        }

        // Parse `struct Name { ... }` / `cbuffer Name { ... }` layout with exact GPU byte offsets
        if (trimmed.starts_with("struct ") || trimmed.starts_with("cbuffer "))
            && let Some(name) = trimmed
                .split_whitespace()
                .nth(1)
                .map(|s| s.trim_end_matches(['{', ':']))
                .filter(|s| !s.is_empty())
        {
            let start_line = idx;
            let mut fields = Vec::new();
            let mut cursor_offset = 0usize;
            let mut max_align = 1usize;
            let mut j = idx + 1;
            while j < lines.len() {
                let fl = lines[j].trim();
                if fl.starts_with('}') {
                    break;
                }
                let cleaned = fl.split("//").next().unwrap_or("").trim();
                // Strip leading attributes like `@location(0)` or `@align(16)`
                let mut decl = cleaned;
                while decl.starts_with('@') {
                    if let Some(close) = decl.find(')') {
                        decl = decl[close + 1..].trim();
                    } else {
                        break;
                    }
                }
                let decl = decl.trim_end_matches([',', ';']).trim();
                let parsed_field = if let Some((fname, fty)) = decl.split_once(':') {
                    // WGSL: `field: vec4<f32>`
                    Some((fname.trim().to_string(), fty.trim().to_string()))
                } else {
                    // GLSL/HLSL/Metal: `vec4 color` / `float4x4 mvp`
                    let parts: Vec<&str> = decl.split_whitespace().collect();
                    if parts.len() >= 2 && !parts[0].starts_with('{') {
                        Some((parts[1].trim_end_matches(';').to_string(), parts[0].to_string()))
                    } else {
                        None
                    }
                };
                if let Some((fname, fty)) = parsed_field
                    && !fname.is_empty()
                {
                    let (size, align) = gpu_type_size_align(&fty);
                    cursor_offset = align_up(cursor_offset, align);
                    max_align = max_align.max(align);
                    fields.push(ShaderStructField {
                        name: fname,
                        ty: fty,
                        offset: cursor_offset,
                        size,
                        align,
                    });
                    cursor_offset += size;
                }
                j += 1;
            }
            if !fields.is_empty() {
                let total_size = align_up(cursor_offset, max_align);
                structs.push(ShaderStructLayout {
                    name: name.to_string(),
                    line: start_line,
                    fields,
                    total_size,
                    alignment: max_align,
                });
            }
            idx = j;
        }

        // Extract constant RGB colors like `vec3(0.2, 0.5, 0.9)` / `vec4<f32>(1.0, 0.4, 0.1, 1.0)`
        for pat in ["vec4<f32>(", "vec3<f32>(", "vec4f(", "vec3f(", "vec4(", "vec3(", "float4(", "float3("] {
            if let Some(pos) = trimmed.find(pat) {
                let rest = &trimmed[pos + pat.len()..];
                if let Some(close) = rest.find(')') {
                    let nums: Vec<f32> = rest[..close]
                        .split(',')
                        .filter_map(|t| t.trim().trim_end_matches('f').parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 3
                        && nums[0..3].iter().all(|v| (0.0..=1.0).contains(v))
                    {
                        let r = (nums[0] * 255.0).round() as u32;
                        let g = (nums[1] * 255.0).round() as u32;
                        let b = (nums[2] * 255.0).round() as u32;
                        let hex = (r << 16) | (g << 8) | b;
                        let label = format!("L{} ({:.2}, {:.2}, {:.2})", idx + 1, nums[0], nums[1], nums[2]);
                        if preview_colors.len() < 8 {
                            preview_colors.push((label, hex));
                        }
                    }
                }
            }
        }

        idx += 1;
    }

    ShaderInspection {
        lang,
        entry_points,
        bindings,
        structs,
        preview_colors,
    }
}

fn extract_paren_u32(line: &str, prefix: &str) -> Option<u32> {
    let start = line.find(prefix)? + prefix.len();
    let end = line[start..].find(')')?;
    line[start..start + end].trim().parse::<u32>().ok()
}

fn extract_after_eq_u32(line: &str, key: &str) -> Option<u32> {
    let pos = line.find(key)? + key.len();
    let rest = line[pos..].trim_start();
    let after_eq = rest.strip_prefix('=')?.trim_start();
    let digits: String = after_eq.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_html_tree_and_applies_two_way_property_edits() {
        let src = r##"<section id="hero" class="card p-4" style="background: #1e293b; padding: 16px">
  <h1 class="title">Hello Kwork</h1>
  <button id="cta">Launch</button>
</section>"##;
        let doc = parse_ui_markup(src, Path::new("index.html"));
        assert_eq!(doc.kind, DesignerKind::Html);
        assert_eq!(doc.roots.len(), 1);
        assert_eq!(doc.total_nodes, 3);
        let hero = &doc.roots[0];
        assert_eq!(hero.tag, "section");
        assert_eq!(hero.dom_id.as_deref(), Some("hero"));
        assert_eq!(hero.effective_bg().as_deref(), Some("#1e293b"));
        let h1 = &hero.children[0];
        assert_eq!(h1.text, "Hello Kwork");

        // Two-way edit text on <h1>
        let edited_text =
            apply_design_property_edit(src, DesignerKind::Html, h1, "text", "Visual Studio Grade")
                .expect("text edit");
        assert!(edited_text.contains("<h1 class=\"title\">Visual Studio Grade</h1>"));

        // Two-way edit CSS background on <section>
        let edited_bg =
            apply_design_property_edit(src, DesignerKind::Html, hero, "background", "#2563eb")
                .expect("bg edit");
        assert!(edited_bg.contains("background: #2563eb"));
        assert!(edited_bg.contains("padding: 16px"));
    }

    #[test]
    fn parses_xaml_and_mutates_attributes_two_way() {
        let xaml = r##"<StackPanel x:Name="RootPanel" Background="#111827" Padding="12">
  <Button Name="SaveBtn" Content="Save Project" Width="160" />
</StackPanel>"##;
        let doc = parse_ui_markup(xaml, Path::new("MainWindow.xaml"));
        assert_eq!(doc.kind, DesignerKind::Xaml);
        let panel = &doc.roots[0];
        assert_eq!(panel.dom_id.as_deref(), Some("RootPanel"));
        let btn = &panel.children[0];
        assert_eq!(btn.text, "Save Project");

        let updated = apply_design_property_edit(xaml, DesignerKind::Xaml, btn, "text", "Build All")
            .expect("xaml content update");
        assert!(updated.contains("Content=\"Build All\""));
        let updated_bg =
            apply_design_property_edit(xaml, DesignerKind::Xaml, panel, "background", "#0F172A")
                .expect("xaml bg update");
        assert!(updated_bg.contains("Background=\"#0F172A\""));
    }

    #[test]
    fn inspects_wgsl_shader_struct_std140_byte_offsets_and_colors() {
        let wgsl = r#"
struct CameraUniform {
    view_proj: mat4x4<f32>,
    time: f32,
    light_dir: vec3<f32>,
    tint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    let accent = vec4<f32>(0.2, 0.6, 1.0, 1.0);
    return accent;
}
"#;
        let info = inspect_shader_source(wgsl, ShaderLang::Wgsl);
        assert_eq!(info.entry_points.len(), 1);
        assert_eq!(info.entry_points[0].stage, "fragment");
        assert_eq!(info.entry_points[0].name, "fs_main");
        assert_eq!(info.bindings.len(), 1);
        assert_eq!(info.bindings[0].group, Some(0));
        assert_eq!(info.bindings[0].binding, Some(0));
        assert_eq!(info.bindings[0].name, "camera");

        assert_eq!(info.structs.len(), 1);
        let st = &info.structs[0];
        assert_eq!(st.name, "CameraUniform");
        // view_proj: offset 0, size 64
        // time: offset 64, size 4
        // light_dir (vec3<f32>, align 16): offset 80, size 12
        // tint (vec4<f32>, align 16): offset 96, size 16 -> total 112
        assert_eq!(st.fields[0].offset, 0);
        assert_eq!(st.fields[1].offset, 64);
        assert_eq!(st.fields[2].offset, 80);
        assert_eq!(st.fields[3].offset, 96);
        assert_eq!(st.total_size, 112);

        assert_eq!(info.preview_colors.len(), 1);
        assert_eq!(info.preview_colors[0].1, 0x3399FF);
    }
}
