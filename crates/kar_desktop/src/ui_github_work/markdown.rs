//! Pure-GPUI GitHub Flavored Markdown block renderer and Unified Hunk Diff
//! viewer tailored for Issues, Pull Request descriptions, review comments, and
//! `Files Changed` tabs.

use gpui::{prelude::*, *};

use crate::ui_primitives::{
    FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, LH_CONTROL, LH_UI, R_CTRL, R_XS,
    StudioPalette, mono_font, sub_card_box, tnum_features,
};

// ── GitHub Markdown Block Parser ─────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading { level: u8, text: String },
    CodeBlock { lang: String, code: String },
    TaskItem { checked: bool, text: String },
    BulletItem { text: String },
    NumberedItem { ordinal: String, text: String },
    Blockquote { text: String },
    Divider,
    Paragraph { text: String },
}

/// Cleans lightweight inline Markdown markers (`[label](url)` -> `label`,
/// `**bold**` -> `bold`, `~~strike~~` -> `strike`) for clean readable prose
/// while keeping inline `` `code` `` legible.
pub fn format_inline_markdown_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        // Linked badge image `[![alt](img_url)](link_url)` -> `[alt]`
        if chars[i] == '[' && i + 1 < n && chars[i + 1] == '!' && i + 2 < n && chars[i + 2] == '[' {
            if let Some(alt_rel) = chars[i + 3..].iter().position(|&c| c == ']') {
                let alt_end = i + 3 + alt_rel;
                if alt_end + 1 < n && chars[alt_end + 1] == '(' {
                    if let Some(img_rel) = chars[alt_end + 2..].iter().position(|&c| c == ')') {
                        let img_end = alt_end + 2 + img_rel;
                        if img_end + 2 < n && chars[img_end + 1] == ']' && chars[img_end + 2] == '(' {
                            if let Some(url_rel) = chars[img_end + 3..].iter().position(|&c| c == ')') {
                                let alt: String = chars[i + 3..alt_end].iter().collect();
                                if !alt.trim().is_empty() {
                                    out.push_str(&format!("[{}]", alt.trim()));
                                }
                                i = img_end + 3 + url_rel + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        // Inline link `[label](url)` -> `label` (skip images `![alt](url)` -> `[image: alt]`)
        if chars[i] == '!' && i + 1 < n && chars[i + 1] == '[' {
            if let Some(close_b) = chars[i + 2..].iter().position(|&c| c == ']') {
                let alt_end = i + 2 + close_b;
                if alt_end + 1 < n && chars[alt_end + 1] == '(' {
                    if let Some(close_p) = chars[alt_end + 2..].iter().position(|&c| c == ')') {
                        let alt: String = chars[i + 2..alt_end].iter().collect();
                        if alt.trim().is_empty() {
                            out.push_str("[image]");
                        } else {
                            out.push_str(&format!("[{alt}]"));
                        }
                        i = alt_end + 2 + close_p + 1;
                        continue;
                    }
                }
            }
        }
        if chars[i] == '[' {
            if let Some(close_b) = chars[i + 1..].iter().position(|&c| c == ']') {
                let lbl_end = i + 1 + close_b;
                if lbl_end + 1 < n && chars[lbl_end + 1] == '(' {
                    if let Some(close_p) = chars[lbl_end + 2..].iter().position(|&c| c == ')') {
                        let label: String = chars[i + 1..lbl_end].iter().collect();
                        out.push_str(&label);
                        i = lbl_end + 2 + close_p + 1;
                        continue;
                    }
                }
            }
        }
        // Bold `**text**` or `__text__`
        if i + 1 < n && ((chars[i] == '*' && chars[i + 1] == '*') || (chars[i] == '_' && chars[i + 1] == '_')) {
            let marker = chars[i];
            if let Some(rel) = (i + 2..n.saturating_sub(1))
                .find(|&j| chars[j] == marker && chars[j + 1] == marker)
            {
                for &c in &chars[i + 2..rel] {
                    out.push(c);
                }
                i = rel + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Parses GitHub Issue / PR Markdown into clean structured display blocks.
pub fn parse_github_markdown(input: &str) -> Vec<MarkdownBlock> {
    let normalized = input.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // HTML comment blocks (`<!-- ... -->`) and Markdown reference comments (`[//]: # (...)`)
        if trimmed.starts_with("<!--") {
            while i < lines.len() && !lines[i].contains("-->") {
                i += 1;
            }
            i += 1;
            continue;
        }
        if trimmed.starts_with("[//]: #") || trimmed == "<details>" || trimmed == "</details>" || trimmed == "<br>" || trimmed == "<br/>" || trimmed == "<br />" {
            i += 1;
            continue;
        }
        if let Some(inner) = trimmed
            .strip_prefix("<summary>")
            .and_then(|s| s.strip_suffix("</summary>"))
        {
            blocks.push(MarkdownBlock::Heading {
                level: 4,
                text: format_inline_markdown_text(inner.trim()),
            });
            i += 1;
            continue;
        }

        // Fenced code blocks (` ```lang ` or ` ~~~lang `)
        if let Some(rest) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            let fence = if trimmed.starts_with("```") { "```" } else { "~~~" };
            let lang = rest.trim().to_owned();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with(fence) {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(MarkdownBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Horizontal rule
        if (trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-' || c == ' ') && trimmed.contains("---"))
            || (trimmed.len() >= 3 && trimmed.chars().all(|c| c == '*' || c == ' ') && trimmed.contains("***"))
        {
            blocks.push(MarkdownBlock::Divider);
            i += 1;
            continue;
        }

        // ATX Heading `#`..`####`
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let text = trimmed[hashes + 1..].trim().trim_end_matches('#').trim();
            blocks.push(MarkdownBlock::Heading {
                level: hashes as u8,
                text: format_inline_markdown_text(text),
            });
            i += 1;
            continue;
        }

        // Blockquote `> ...`
        if let Some(q_rest) = trimmed.strip_prefix('>') {
            let mut quote_lines = vec![q_rest.trim_start()];
            i += 1;
            while i < lines.len() {
                if let Some(next_q) = lines[i].trim().strip_prefix('>') {
                    quote_lines.push(next_q.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::Blockquote {
                text: format_inline_markdown_text(&quote_lines.join("\n")),
            });
            continue;
        }

        // GitHub Task Checklist `- [x] ...` / `- [ ] ...` / `* [x] ...`
        if let Some(after_bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            if let Some(rest) = after_bullet
                .strip_prefix("[x] ")
                .or_else(|| after_bullet.strip_prefix("[X] "))
            {
                blocks.push(MarkdownBlock::TaskItem {
                    checked: true,
                    text: format_inline_markdown_text(rest.trim()),
                });
                i += 1;
                continue;
            }
            if let Some(rest) = after_bullet.strip_prefix("[ ] ") {
                blocks.push(MarkdownBlock::TaskItem {
                    checked: false,
                    text: format_inline_markdown_text(rest.trim()),
                });
                i += 1;
                continue;
            }
            blocks.push(MarkdownBlock::BulletItem {
                text: format_inline_markdown_text(after_bullet.trim()),
            });
            i += 1;
            continue;
        }

        // Ordered list `1. ...`
        let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0
            && digits <= 4
            && trimmed.as_bytes().get(digits) == Some(&b'.')
            && trimmed.as_bytes().get(digits + 1) == Some(&b' ')
        {
            let ordinal = trimmed[..=digits].to_owned();
            let text = trimmed[digits + 2..].trim();
            blocks.push(MarkdownBlock::NumberedItem {
                ordinal,
                text: format_inline_markdown_text(text),
            });
            i += 1;
            continue;
        }

        // Regular paragraph (merge consecutive plain lines)
        let mut para = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let nxt = lines[i].trim();
            if nxt.is_empty()
                || nxt.starts_with('#')
                || nxt.starts_with("```")
                || nxt.starts_with("~~~")
                || nxt.starts_with('>')
                || nxt.starts_with("- ")
                || nxt.starts_with("* ")
                || nxt.starts_with("+ ")
                || nxt.starts_with("<!--")
                || nxt == "---"
                || nxt == "***"
            {
                break;
            }
            let d2 = nxt.bytes().take_while(|b| b.is_ascii_digit()).count();
            if d2 > 0 && d2 <= 4 && nxt.as_bytes().get(d2) == Some(&b'.') && nxt.as_bytes().get(d2 + 1) == Some(&b' ') {
                break;
            }
            para.push(nxt);
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph {
            text: format_inline_markdown_text(&para.join("\n")),
        });
    }

    blocks
}

/// Renders structured GitHub Flavored Markdown into crisp pure-GPUI elements.
pub fn render_github_markdown_body(
    raw: &str,
    empty_fallback: &str,
    s: &StudioPalette,
    cx: &App,
) -> Div {
    let blocks = parse_github_markdown(raw);
    if blocks.is_empty() {
        return div()
            .text_size(s.font_size(FS_CONTROL))
            .line_height(s.line_height(LH_UI))
            .text_color(s.muted)
            .child(empty_fallback.to_owned());
    }

    let mono = mono_font(cx);
    let mut col = div().w_full().flex().flex_col().gap(px(8.));

    for block in blocks {
        match block {
            MarkdownBlock::Heading { level, text } => {
                let (fs, top_pad) = match level {
                    1 => (FS_TITLE, 4.0),
                    2 => (FS_SECTION + 1.0, 4.0),
                    3 => (FS_SECTION, 2.0),
                    _ => (FS_CONTROL, 2.0),
                };
                col = col.child(
                    div()
                        .pt(px(top_pad))
                        .when(level <= 2, |d| {
                            d.pb(px(4.)).border_b_1().border_color(s.line_soft)
                        })
                        .text_size(s.font_size(fs))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.ink)
                        .child(text),
                );
            }
            MarkdownBlock::CodeBlock { lang, code } => {
                let mut frame = sub_card_box(s)
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col();
                if !lang.is_empty() {
                    frame = frame.child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .border_b_1()
                            .border_color(s.line_soft)
                            .text_size(s.font_size(FS_TAG))
                            .font_family(mono.clone())
                            .text_color(s.faint)
                            .child(lang),
                    );
                }
                frame = frame.child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .font_family(mono.clone())
                        .text_size(s.font_size(FS_META))
                        .line_height(s.line_height(18.0))
                        .text_color(s.text)
                        .child(code),
                );
                col = col.child(frame);
            }
            MarkdownBlock::TaskItem { checked, text } => {
                col = col.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .pl(px(2.))
                        .child(
                            div()
                                .mt(px(3.))
                                .size(px(13.))
                                .flex_none()
                                .rounded(px(R_XS))
                                .bg(if checked { s.pro.green } else { s.tray })
                                .border_1()
                                .border_color(if checked { s.pro.green } else { s.line_strong })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |b| {
                                    b.text_size(px(9.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child("✓")
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s.font_size(FS_CONTROL))
                                .line_height(s.line_height(LH_UI))
                                .text_color(if checked { s.muted } else { s.text })
                                .child(text),
                        ),
                );
            }
            MarkdownBlock::BulletItem { text } => {
                col = col.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(7.))
                        .pl(px(4.))
                        .child(
                            div()
                                .mt(px(7.5))
                                .size(px(4.))
                                .rounded_full()
                                .bg(s.muted)
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s.font_size(FS_CONTROL))
                                .line_height(s.line_height(LH_UI))
                                .text_color(s.text)
                                .child(text),
                        ),
                );
            }
            MarkdownBlock::NumberedItem { ordinal, text } => {
                col = col.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .pl(px(2.))
                        .child(
                            div()
                                .flex_none()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_META))
                                .line_height(s.line_height(LH_UI))
                                .text_color(s.muted)
                                .child(ordinal),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(s.font_size(FS_CONTROL))
                                .line_height(s.line_height(LH_UI))
                                .text_color(s.text)
                                .child(text),
                        ),
                );
            }
            MarkdownBlock::Blockquote { text } => {
                col = col.child(
                    div()
                        .pl(px(10.))
                        .py(px(2.))
                        .border_l_2()
                        .border_color(s.line_strong)
                        .text_size(s.font_size(FS_CONTROL))
                        .line_height(s.line_height(LH_CONTROL))
                        .text_color(s.muted)
                        .child(text),
                );
            }
            MarkdownBlock::Divider => {
                col = col.child(div().w_full().h(px(1.)).my(px(2.)).bg(s.line_soft));
            }
            MarkdownBlock::Paragraph { text } => {
                col = col.child(
                    div()
                        .text_size(s.font_size(FS_CONTROL))
                        .line_height(s.line_height(LH_UI))
                        .text_color(s.text)
                        .child(text),
                );
            }
        }
    }

    col
}

// ── Unified Hunk Diff Parser & Renderer ──────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Hunk,
    Add,
    Del,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedDiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
    pub marker: char,
    pub content: String,
}

fn parse_hunk_header_starts(header: &str) -> (u64, u64) {
    let mut old_start = 1u64;
    let mut new_start = 1u64;
    for part in header.split_whitespace() {
        if let Some(rest) = part.strip_prefix('-')
            && let Some(num) = rest.split(',').next().and_then(|s| s.parse::<u64>().ok())
        {
            old_start = num;
        } else if let Some(rest) = part.strip_prefix('+')
            && let Some(num) = rest.split(',').next().and_then(|s| s.parse::<u64>().ok())
        {
            new_start = num;
        }
    }
    (old_start, new_start)
}

pub fn parse_unified_diff(patch: &str) -> Vec<ParsedDiffLine> {
    let mut out = Vec::new();
    let mut old_ln = 0u64;
    let mut new_ln = 0u64;
    for raw_line in patch.lines() {
        if raw_line.starts_with("@@") {
            let (o, n) = parse_hunk_header_starts(raw_line);
            old_ln = o;
            new_ln = n;
            out.push(ParsedDiffLine {
                kind: DiffLineKind::Hunk,
                old_line: None,
                new_line: None,
                marker: '@',
                content: raw_line.to_owned(),
            });
        } else if let Some(body) = raw_line.strip_prefix('+') {
            let ln = new_ln;
            new_ln += 1;
            out.push(ParsedDiffLine {
                kind: DiffLineKind::Add,
                old_line: None,
                new_line: Some(ln),
                marker: '+',
                content: body.to_owned(),
            });
        } else if let Some(body) = raw_line.strip_prefix('-') {
            let ln = old_ln;
            old_ln += 1;
            out.push(ParsedDiffLine {
                kind: DiffLineKind::Del,
                old_line: Some(ln),
                new_line: None,
                marker: '-',
                content: body.to_owned(),
            });
        } else if raw_line.starts_with('\\') {
            out.push(ParsedDiffLine {
                kind: DiffLineKind::Context,
                old_line: None,
                new_line: None,
                marker: ' ',
                content: raw_line.to_owned(),
            });
        } else {
            let body = raw_line.strip_prefix(' ').unwrap_or(raw_line);
            let o = old_ln;
            let n = new_ln;
            old_ln += 1;
            new_ln += 1;
            out.push(ParsedDiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(o),
                new_line: Some(n),
                marker: ' ',
                content: body.to_owned(),
            });
        }
    }
    out
}

/// Renders a GitHub PR file patch with dual line-number gutters and `+`/`-`/`@@`
/// semantic tinting matching GitHub Copilot Desktop's diff viewer.
pub fn render_unified_diff_patch(
    patch: &str,
    empty_note: &str,
    s: &StudioPalette,
    cx: &App,
) -> Div {
    let parsed = parse_unified_diff(patch);
    if parsed.is_empty() {
        return div()
            .px(px(12.))
            .py(px(10.))
            .text_size(s.font_size(FS_META))
            .text_color(s.muted)
            .child(empty_note.to_owned());
    }

    let mono = mono_font(cx);
    let max_lines = 260usize;
    let truncated = parsed.len() > max_lines;
    let mut rows = div()
        .w_full()
        .flex()
        .flex_col()
        .font_family(mono)
        .font_features(tnum_features())
        .text_size(s.font_size(FS_META))
        .line_height(px(18.5));

    let add_bg = s.pro.green.opacity(if s.dark { 0.14 } else { 0.12 });
    let del_bg = s.pro.red.opacity(if s.dark { 0.15 } else { 0.12 });
    let hunk_bg = s.pro.accent_info.opacity(if s.dark { 0.13 } else { 0.09 });

    for line in parsed.iter().take(max_lines) {
        match line.kind {
            DiffLineKind::Hunk => {
                rows = rows.child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(3.))
                        .bg(hunk_bg)
                        .text_size(s.font_size(FS_TAG))
                        .text_color(s.pro.accent_info)
                        .child(line.content.clone()),
                );
            }
            DiffLineKind::Add | DiffLineKind::Del | DiffLineKind::Context => {
                let (bg, marker_fg, text_fg) = match line.kind {
                    DiffLineKind::Add => (add_bg, s.pro.green_ink, s.ink),
                    DiffLineKind::Del => (del_bg, s.pro.red_ink, s.text),
                    DiffLineKind::Context => (transparent_black(), s.faint, s.muted),
                    DiffLineKind::Hunk => unreachable!(),
                };
                let old_str = line
                    .old_line
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                let new_str = line
                    .new_line
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                rows = rows.child(
                    div()
                        .w_full()
                        .bg(bg)
                        .flex()
                        .items_start()
                        .child(
                            div()
                                .w(px(36.))
                                .flex_none()
                                .pr(px(6.))
                                .text_right()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(old_str),
                        )
                        .child(
                            div()
                                .w(px(36.))
                                .flex_none()
                                .pr(px(6.))
                                .border_r_1()
                                .border_color(s.line_soft)
                                .text_right()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.faint)
                                .child(new_str),
                        )
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .text_center()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(marker_fg)
                                .child(line.marker.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr(px(8.))
                                .text_color(text_fg)
                                .child(line.content.clone()),
                        ),
                );
            }
        }
    }

    if truncated {
        rows = rows.child(
            div()
                .px(px(10.))
                .py(px(5.))
                .border_t_1()
                .border_color(s.line_soft)
                .rounded_b(px(R_CTRL))
                .text_size(s.font_size(FS_TAG))
                .text_color(s.faint)
                .child(format!(
                    "… {} more diff lines omitted for smoothness (open on GitHub to view full patch)",
                    parsed.len() - max_lines
                )),
        );
    }

    rows
}
