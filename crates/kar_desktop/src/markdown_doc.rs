//! First-class native GPUI Markdown Studio (`MarkdownDocView`) with full parity alongside
//! Word (`DocsView`), Excel (`SheetsView`), and PowerPoint (`SlidesView`):
//! - Live GFM rendered preview (headings, tables, syntax-highlighted code blocks, task lists, quotes, links)
//! - Syntax-styled Markdown editor with full Undo/Redo, Chinese IME, and formatting ribbon
//! - Three seamless modes (`双栏实时` / `源码编辑` / `排版阅读`) + collapsible Document Outline (`大纲目录`)
//! - Full `⌘S` Save, `⇧⌘S` Save As, Document Rename, Selection Pinning (`引用到对话`), Quick Edit, and MCP support.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context as _, Result};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    highlighter::HighlightTheme,
    text::{TextView, TextViewState, TextViewStyle},
};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode, RunStyler},
    pro_icons::ProIcon,
};
use markdown::{ParseOptions, mdast::Node, to_mdast};

use crate::{
    ui_motion::{
        Tactile, icon_button_sm,
        selection::{Group, SelectionStrip},
    },
    ui_primitives::{
        FS_META, FS_READ, FS_TAG, FS_UI, LH_READ, R_CARD, R_CTRL, R_SM, R_XS, StudioPalette,
        UiLocale, effective_code_font_size, mono_font, tnum_features,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownViewMode {
    Edit,
    #[default]
    Split,
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownHeadingItem {
    pub depth: u8,
    pub text: String,
    pub line: usize,
    pub byte_offset: usize,
}

pub struct MarkdownDocView {
    file_path: Option<PathBuf>,
    untitled_name: String,
    editor: Entity<Editor>,
    preview_doc: Entity<TextViewState>,
    saved_text: String,
    dirty: bool,
    revision: u64,
    pub mode: MarkdownViewMode,
    pub outline_open: bool,
    pub zoom: f32,
    gesture_zoom: Option<f32>,
    headings: Vec<MarkdownHeadingItem>,
    status_msg: SharedString,
    preview_scroll: ScrollHandle,
    _sub: Subscription,
}

impl MarkdownDocView {
    pub fn new(
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut initial_text = String::new();
        let mut file_path = None;
        let mut status_msg = SharedString::from("");

        if let Some(p) = path {
            match std::fs::read_to_string(&p) {
                Ok(content) => {
                    initial_text = content.replace("\r\n", "\n");
                    file_path = Some(p);
                }
                Err(err) => {
                    status_msg = SharedString::from(format!("无法读取 Markdown 文件：{err}"));
                }
            }
        } else {
            initial_text = "# 未命名文稿\n\n在此输入正文内容，支持标题、表格、代码块与任务清单。\n".into();
        }

        let init_shared = SharedString::from(initial_text.clone());
        let preview_doc = cx.new(|cx| TextViewState::markdown(&init_shared, cx));

        let styler = build_markdown_run_styler();
        let init_for_ed = initial_text.clone();
        let editor = cx.new(|cx| {
            let mut ed = Editor::new("Markdown 文档编辑器", InputMode::Multi, window, cx);
            ed.set_placeholder("开始编写 Markdown 文稿（支持 # 标题、**加粗**、表格与代码块）…");
            ed.font_size = 14.0;
            ed.set_run_styler(styler);
            ed.set_value(init_for_ed, window, cx);
            ed.set_cursor(0, window, cx);
            ed
        });

        let sub = cx.subscribe_in(&editor, window, |this, ed_ent, ev: &EditEvent, _, cx| {
            if matches!(ev, EditEvent::Changed) {
                let current = ed_ent.read(cx).value().to_owned();
                this.dirty = current != this.saved_text;
                this.revision = this.revision.wrapping_add(1);
                this.headings = extract_markdown_headings(&current);
                let shared = SharedString::from(current);
                this.preview_doc
                    .update(cx, |doc, cx| doc.set_text(&shared, cx));
                cx.notify();
            }
        });

        let headings = extract_markdown_headings(&initial_text);
        let default_mode = if file_path.is_some() {
            MarkdownViewMode::Preview
        } else {
            MarkdownViewMode::Split
        };

        Self {
            file_path,
            untitled_name: "未命名文稿.md".into(),
            editor,
            preview_doc,
            saved_text: initial_text,
            dirty: false,
            revision: 1,
            mode: default_mode,
            outline_open: false,
            zoom: 1.0,
            gesture_zoom: None,
            headings,
            status_msg,
            preview_scroll: ScrollHandle::new(),
            _sub: sub,
        }
    }

    pub fn doc_name(&self) -> String {
        if let Some(ref p) = self.file_path
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            return name.to_owned();
        }
        self.untitled_name.clone()
    }

    pub fn set_untitled_name(&mut self, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let normalized = ensure_markdown_extension(trimmed);
        self.untitled_name = normalized;
        cx.notify();
    }

    pub fn rebind_path(&mut self, new_path: PathBuf, cx: &mut Context<Self>) {
        if let Some(name) = new_path.file_name().and_then(|n| n.to_str()) {
            self.untitled_name = name.to_owned();
        }
        self.file_path = Some(new_path);
        cx.notify();
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.file_path.clone()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn revision(&self) -> Option<u64> {
        Some(self.revision)
    }

    pub fn status(&self) -> SharedString {
        self.status_msg.clone()
    }

    pub fn headings(&self) -> &[MarkdownHeadingItem] {
        &self.headings
    }

    pub fn toggle_outline(&mut self, cx: &mut Context<Self>) {
        self.outline_open = !self.outline_open;
        cx.notify();
    }

    pub fn set_zoom(&mut self, next: f32, cx: &mut Context<Self>) {
        self.gesture_zoom = None;
        self.set_zoom_inner(next, cx);
    }

    fn set_zoom_inner(&mut self, next: f32, cx: &mut Context<Self>) {
        let clamped = next.clamp(0.55, 2.50);
        if (clamped - self.zoom).abs() < 0.002 {
            return;
        }
        self.zoom = clamped;
        let scaled_ed_font = 14.0 * clamped;
        self.editor.update(cx, |ed, cx| {
            ed.font_size = scaled_ed_font;
            cx.notify();
        });
        cx.notify();
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        if factor.is_finite() && factor > 0.0 {
            self.set_zoom(self.zoom * factor, cx);
        }
    }

    /// Quantize continuous trackpad pinch/scroll zoom to 1% steps while accumulating
    /// smooth deltas so GPUI's monochrome glyph atlas never bloats with fractional CJK scales.
    pub fn zoom_by_gesture(&mut self, factor: f32, cx: &mut Context<Self>) {
        if factor.is_finite() && factor > 0.0 {
            let raw = (self.gesture_zoom.unwrap_or(self.zoom) * factor).clamp(0.55, 2.50);
            self.gesture_zoom = Some(raw);
            let quantized = ((raw * 100.0).round() / 100.0).clamp(0.55, 2.50);
            if (quantized - self.zoom).abs() >= 0.005 {
                self.set_zoom_inner(quantized, cx);
            }
        }
    }

    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(1.0, cx);
    }

    pub fn document_text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_owned()
    }

    pub fn set_document_text(
        &mut self,
        text: impl Into<String>,
        mark_dirty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = text.into().replace("\r\n", "\n");
        self.editor
            .update(cx, |ed, cx| ed.set_value(normalized.clone(), window, cx));
        let shared = SharedString::from(normalized.clone());
        self.preview_doc
            .update(cx, |doc, cx| doc.set_text(&shared, cx));
        self.headings = extract_markdown_headings(&normalized);
        if mark_dirty {
            self.dirty = normalized != self.saved_text;
        } else {
            self.saved_text = normalized;
            self.dirty = false;
        }
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }

    pub fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(ref path) = self.file_path else {
            return Ok(());
        };
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("读取 {} 失败", path.display()))?;
        self.set_document_text(content, false, window, cx);
        Ok(())
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != MarkdownViewMode::Preview {
            self.editor.update(cx, |ed, cx| ed.focus(window, cx));
        }
    }

    pub fn location(&self, cx: &App) -> String {
        let text = self.editor.read(cx).value();
        let total_lines = text.split('\n').count().max(1);
        let char_count = text.chars().filter(|c| !c.is_whitespace()).count();
        format!("共 {total_lines} 行 · {char_count} 字")
    }

    pub fn agent_save(
        &mut self,
        dest: Option<&Path>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String> {
        let target = match dest {
            Some(d) => d.to_path_buf(),
            None => self
                .file_path
                .clone()
                .context("尚未指定保存路径，请使用另存为")?,
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.editor.read(cx).value().to_owned();
        std::fs::write(&target, text.as_bytes())
            .with_context(|| format!("写入 {} 失败", target.display()))?;
        self.saved_text = text;
        self.dirty = false;
        self.file_path = Some(target.clone());
        self.revision = self.revision.wrapping_add(1);
        self.status_msg = SharedString::from("");
        cx.notify();
        Ok(target.display().to_string())
    }

    /// Extract `(heading, start_line_1based, end_line_1based, byte_offsets, total_lines, excerpt)`
    /// for `SelectionTarget` (`引用到对话` & `AI 润色` & `Quick Edit`).
    pub fn capture_selection_parts(
        &self,
        cx: &App,
    ) -> (String, usize, usize, Option<(usize, usize)>, usize, String) {
        let text = self.editor.read(cx).value();
        let total_lines = text.lines().count().max(1);
        let sel = self.editor.read(cx).selection();
        let start = sel.start.min(text.len());
        let end = sel.end.min(text.len());

        if start < end {
            let start_line = byte_offset_to_line(text, start);
            let end_line = byte_offset_to_line(text, end.saturating_sub(1).max(start));
            let heading = active_heading_for_line(&self.headings, start_line).unwrap_or_default();
            let raw_slice = text.get(start..end).unwrap_or("").trim();
            let excerpt: String = raw_slice.chars().take(480).collect();
            return (
                heading,
                start_line,
                end_line,
                Some((start, end)),
                total_lines,
                excerpt,
            );
        }

        let cur_line = byte_offset_to_line(text, start);
        let heading = active_heading_for_line(&self.headings, cur_line).unwrap_or_default();
        let lines: Vec<&str> = text.split('\n').collect();
        let line_idx = cur_line.saturating_sub(1).min(lines.len().saturating_sub(1));
        let mut p_start = line_idx;
        let mut p_end = line_idx;
        if !lines.is_empty() && !lines[line_idx].trim().is_empty() {
            while p_start > 0 && !lines[p_start - 1].trim().is_empty() {
                p_start -= 1;
            }
            while p_end + 1 < lines.len() && !lines[p_end + 1].trim().is_empty() {
                p_end += 1;
            }
        }
        let block = lines
            .get(p_start..=p_end)
            .map(|sl| sl.join("\n"))
            .unwrap_or_default();
        let excerpt = if block.trim().is_empty() {
            text.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(240)
                .collect()
        } else {
            block.trim().chars().take(480).collect()
        };
        (heading, p_start + 1, p_end + 1, None, total_lines, excerpt)
    }

    pub fn replace_line_span(
        &mut self,
        start_line_1based: usize,
        end_line_1based: usize,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let text = self.editor.read(cx).value().to_owned();
        let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let s_idx = start_line_1based
            .saturating_sub(1)
            .min(lines.len().saturating_sub(1));
        let e_idx = end_line_1based
            .saturating_sub(1)
            .max(s_idx)
            .min(lines.len().saturating_sub(1));
        let rep_lines: Vec<String> = replacement.replace("\r\n", "\n").split('\n').map(str::to_owned).collect();
        lines.splice(s_idx..=e_idx, rep_lines);
        self.set_document_text(lines.join("\n"), true, window, cx);
        Ok(())
    }

    fn apply_inline_wrap(
        &mut self,
        prefix: &str,
        suffix: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == MarkdownViewMode::Preview {
            self.mode = MarkdownViewMode::Split;
        }
        let current = self.editor.read(cx).value().to_owned();
        let sel = self.editor.read(cx).selection();
        let s = sel.start.min(current.len());
        let e = sel.end.min(current.len());
        let chosen = if s < e {
            current.get(s..e).unwrap_or(placeholder)
        } else {
            placeholder
        };
        let mut next = String::with_capacity(current.len() + prefix.len() + suffix.len() + chosen.len());
        next.push_str(&current[..s]);
        next.push_str(prefix);
        next.push_str(chosen);
        next.push_str(suffix);
        next.push_str(&current[e..]);
        self.set_document_text(next, true, window, cx);
        self.editor.update(cx, |ed, cx| ed.focus(window, cx));
    }

    fn apply_line_prefix(
        &mut self,
        prefix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == MarkdownViewMode::Preview {
            self.mode = MarkdownViewMode::Split;
        }
        let current = self.editor.read(cx).value().to_owned();
        let sel = self.editor.read(cx).selection();
        let pos = sel.start.min(current.len());
        let line_start = current[..pos].rfind('\n').map_or(0, |i| i + 1);
        let line_end = current[pos..]
            .find('\n')
            .map_or(current.len(), |i| pos + i);
        let existing = &current[line_start..line_end];
        let stripped = existing
            .trim_start_matches('#')
            .trim_start_matches("> ")
            .trim_start_matches("- [ ] ")
            .trim_start_matches("- [x] ")
            .trim_start_matches("- ")
            .trim_start();
        let updated_line = if existing.starts_with(prefix) {
            stripped.to_owned()
        } else {
            format!("{prefix}{stripped}")
        };
        let mut next = String::with_capacity(current.len() + prefix.len() + 4);
        next.push_str(&current[..line_start]);
        next.push_str(&updated_line);
        next.push_str(&current[line_end..]);
        self.set_document_text(next, true, window, cx);
        self.editor.update(cx, |ed, cx| ed.focus(window, cx));
    }

    fn insert_block_snippet(
        &mut self,
        snippet: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == MarkdownViewMode::Preview {
            self.mode = MarkdownViewMode::Split;
        }
        let current = self.editor.read(cx).value().to_owned();
        let sel = self.editor.read(cx).selection();
        let pos = sel.end.min(current.len());
        let need_leading_nl = pos > 0 && !current[..pos].ends_with('\n');
        let mut next = String::with_capacity(current.len() + snippet.len() + 4);
        next.push_str(&current[..pos]);
        if need_leading_nl {
            next.push('\n');
        }
        next.push_str(snippet);
        if !snippet.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&current[pos..]);
        self.set_document_text(next, true, window, cx);
        self.editor.update(cx, |ed, cx| ed.focus(window, cx));
    }

    fn render_ribbon(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = if kantor_ui::i18n::lang() == kantor_ui::i18n::Lang::Zh {
            UiLocale::Zh
        } else {
            UiLocale::En
        };

        let tool_btn = |id: &'static str, label: &'static str, tip: &'static str| {
            Tactile::ghost(id, s)
                .h(px(26.))
                .px(px(6.5))
                .radius(R_SM)
                .font_features(tnum_features())
                .text_size(s.font_size(FS_META))
                .font_weight(FontWeight::SEMIBOLD)
                .ink(s.text, s.ink)
                .tip(tip)
                .child(label)
        };

        let sep = || {
            div()
                .w(px(1.))
                .h(px(14.))
                .mx(px(2.))
                .bg(s.line_soft)
                .flex_none()
        };

        let mode_strip = SelectionStrip::options(
            "md-view-mode-strip",
            loc.pick("Markdown 视图模式", "Markdown mode"),
            Group::Choices,
            [
                (MarkdownViewMode::Edit, loc.pick("编辑", "Edit")),
                (MarkdownViewMode::Split, loc.pick("双栏", "Split")),
                (MarkdownViewMode::Preview, loc.pick("预览", "Preview")),
            ],
            self.mode,
            s,
            cx,
            |view, next_mode, win, cx| {
                view.mode = next_mode;
                if next_mode != MarkdownViewMode::Preview {
                    view.editor.update(cx, |ed, cx| ed.focus(win, cx));
                }
                cx.notify();
            },
        );

        div()
            .h(px(38.))
            .px(px(10.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.surface)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .id("md-ribbon-tools")
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        icon_button_sm(
                            "md-toggle-outline",
                            ProIcon::List,
                            loc.pick("文档大纲目录", "Document outline"),
                            s,
                        )
                        .lit(self.outline_open)
                        .on_press(cx, |v, _, cx| {
                            v.outline_open = !v.outline_open;
                            cx.notify();
                        }),
                    )
                    .child(sep())
                    .child(
                        tool_btn("md-fmt-h1", "H1", loc.pick("一级标题", "Heading 1"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("# ", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-h2", "H2", loc.pick("二级标题", "Heading 2"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("## ", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-h3", "H3", loc.pick("三级标题", "Heading 3"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("### ", w, cx)),
                    )
                    .child(sep())
                    .child(
                        tool_btn("md-fmt-bold", "B", loc.pick("加粗 (**文本**)", "Bold"))
                            .on_press(cx, |v, w, cx| v.apply_inline_wrap("**", "**", "加粗文本", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-italic", "I", loc.pick("斜体 (*文本*)", "Italic"))
                            .on_press(cx, |v, w, cx| v.apply_inline_wrap("*", "*", "斜体文本", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-code", "<>", loc.pick("行内代码 (`code`)", "Inline code"))
                            .on_press(cx, |v, w, cx| v.apply_inline_wrap("`", "`", "code", w, cx)),
                    )
                    .child(sep())
                    .child(
                        tool_btn("md-fmt-ul", "• 列表", loc.pick("无序列表", "Bullet list"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("- ", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-task", "☑ 待办", loc.pick("任务清单", "Task list"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("- [ ] ", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-quote", "❝ 引用", loc.pick("引用块", "Blockquote"))
                            .on_press(cx, |v, w, cx| v.apply_line_prefix("> ", w, cx)),
                    )
                    .child(
                        tool_btn("md-fmt-table", "⊞ 表格", loc.pick("插入 Markdown 表格", "Insert table"))
                            .on_press(cx, |v, w, cx| {
                                v.insert_block_snippet(
                                    "\n| 列标题 1 | 列标题 2 | 列标题 3 |\n| :--- | :--- | :--- |\n| 内容 A | 内容 B | 内容 C |\n",
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        tool_btn("md-fmt-codeblock", "代码块", loc.pick("插入代码块", "Insert code block"))
                            .on_press(cx, |v, w, cx| {
                                v.insert_block_snippet("\n```rust\n// 代码示例\n```\n", w, cx);
                            }),
                    )
                    .child(
                        tool_btn("md-fmt-link", "链接", loc.pick("插入超链接", "Insert link"))
                            .on_press(cx, |v, w, cx| {
                                v.apply_inline_wrap("[", "](https://example.com)", "链接文字", w, cx);
                            }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when((self.zoom - 1.0).abs() > 0.015, |row| {
                        row.child(
                            Tactile::soft("md-zoom-reset", s)
                                .h(px(26.))
                                .px(px(7.))
                                .radius(R_SM)
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .tip(loc.pick("点击重置为 100% 缩放 (⌘0)", "Click to reset to 100% zoom (⌘0)"))
                                .child(format!("{}%", (self.zoom * 100.0).round() as i32))
                                .on_press(cx, |v, _, cx| v.reset_zoom(cx)),
                        )
                    })
                    .child(mode_strip),
            )
    }

    fn render_outline_rail(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = if kantor_ui::i18n::lang() == kantor_ui::i18n::Lang::Zh {
            UiLocale::Zh
        } else {
            UiLocale::En
        };
        let mut list = div()
            .id("md-outline-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.));

        if self.headings.is_empty() {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(12.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("使用 # 添加标题以生成目录", "Add # headings to build outline")),
            );
        } else {
            for (ix, h) in self.headings.iter().enumerate() {
                let indent = f32::from(h.depth.saturating_sub(1).min(4)) * 10.0;
                let line_num = h.line;
                let target_offset = h.byte_offset;
                list = list.child(
                    Tactile::ghost(("md-outline-item", ix), s)
                        .w_full()
                        .h(px(26.))
                        .pl(px(8. + indent))
                        .pr(px(8.))
                        .radius(R_SM)
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_left()
                                .text_size(s.font_size(FS_META))
                                .font_weight(if h.depth == 1 {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if h.depth <= 2 { s.ink } else { s.text })
                                .child(h.text.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(mono_font(cx))
                                .font_features(tnum_features())
                                .text_size(px(FS_TAG))
                                .text_color(s.faint)
                                .child(format!("L{line_num}")),
                        )
                        .on_press(cx, move |v, w, cx| {
                            if v.mode == MarkdownViewMode::Preview {
                                v.mode = MarkdownViewMode::Split;
                            }
                            v.editor.update(cx, |ed, cx| {
                                ed.set_cursor(target_offset, w, cx);
                                ed.focus(w, cx);
                            });
                            cx.notify();
                        }),
                );
            }
        }

        div()
            .w(px(196.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(30.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .text_size(s.font_size(FS_TAG))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.muted)
                    .child(loc.pick("文档大纲", "OUTLINE")),
            )
            .child(list)
    }

    fn render_gfm_preview(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let z = self.zoom;
        let mono = mono_font(cx);
        let code_size = px(effective_code_font_size(cx) * z);
        let inline_ink = s.ink;
        let inline_bg = s.ink.opacity(if s.dark { 0.08 } else { 0.055 });

        let mut table = StyleRefinement::default()
            .border_1()
            .border_color(s.line_soft)
            .bg(s.card.opacity(0.65))
            .rounded(px(R_CTRL));
        table.overflow.x = Some(Overflow::Scroll);

        let base_style = TextViewStyle {
            paragraph_gap: rems(0.88 * z),
            heading_base_font_size: px(f32::from(s.font_size(FS_READ)) * z),
            highlight_theme: if s.dark {
                cx.try_global::<crate::ActiveIdeTheme>()
                    .filter(|g| g.0.dark)
                    .map(|g| g.0.to_highlight_theme())
                    .unwrap_or_else(|| crate::ide_theme::atom_one_dark().to_highlight_theme())
            } else {
                HighlightTheme::default_light()
            },
            is_dark: s.dark,
            ..TextViewStyle::default()
        };
        let s_copy = *s;
        let style = base_style
            .heading_font_size(move |level, _| {
                let raw = match level {
                    1 => 23.,
                    2 => 19.,
                    3 => 16.5,
                    4 => 15.,
                    _ => FS_READ,
                };
                px(f32::from(s_copy.font_size(raw)) * z)
            })
            .inline_code(HighlightStyle {
                color: Some(inline_ink),
                background_color: Some(inline_bg),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            })
            .code_block(
                StyleRefinement::default()
                    .font_family(mono.clone())
                    .text_size(code_size)
                    .pt(px(12.))
                    .pb(px(12.))
                    .px(px(14.))
                    .rounded(px(R_CARD))
                    .bg(s.stage)
                    .border_1()
                    .border_color(s.line_soft),
            )
            .table(table)
            .table_head(
                StyleRefinement::default()
                    .bg(s.soft)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ink),
            )
            .table_cell(
                StyleRefinement::default()
                    .py(px(7.))
                    .px(px(10.))
                    .border_color(s.line_soft),
            );

        let md_view = TextView::new(&self.preview_doc)
            .style(style)
            .inline_code_style(
                StyleRefinement::default()
                    .font_family(mono)
                    .text_size(code_size)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(inline_ink)
                    .bg(inline_bg)
                    .px(px(4.))
                    .rounded(px(R_XS)),
            )
            .blockquote_style(
                StyleRefinement::default()
                    .border_l(px(3.))
                    .border_color(s.pro.accent_info)
                    .bg(s.pro.accent_soft.opacity(if s.dark { 0.22 } else { 0.38 }))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(R_SM))
                    .text_color(s.ink),
            )
            .list_style(StyleRefinement::default().text_color(s.muted))
            .on_link_click(|href, _, _, cx| {
                let url = href.as_ref();
                if url.starts_with("http://") || url.starts_with("https://") {
                    cx.open_url(url);
                }
            })
            .selectable(true);

        div()
            .id("md-preview-scroll")
            .track_scroll(&self.preview_scroll)
            .size_full()
            .overflow_y_scroll()
            .bg(if self.mode == MarkdownViewMode::Preview {
                s.stage
            } else {
                s.card
            })
            .p(px(if self.mode == MarkdownViewMode::Preview {
                24.
            } else {
                18.
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, ev: &MouseDownEvent, win, cx| {
                    if ev.click_count >= 2 && view.mode == MarkdownViewMode::Preview {
                        view.mode = MarkdownViewMode::Split;
                        view.editor.update(cx, |ed, cx| ed.focus(win, cx));
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(820.))
                    .mx_auto()
                    .when(self.mode == MarkdownViewMode::Preview, |paper| {
                        paper
                            .p(px(32.))
                            .rounded(px(R_CARD))
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line_soft)
                    })
                    .text_size(px(f32::from(s.font_size(FS_READ)) * z))
                    .line_height(px(f32::from(s.line_height(LH_READ)) * z))
                    .text_color(s.ink)
                    .child(md_view),
            )
            .into_any_element()
    }
}

impl Render for MarkdownDocView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = StudioPalette::get(cx);
        let ribbon = self.render_ribbon(&s, cx);
        let outline = self.outline_open.then(|| self.render_outline_rail(&s, cx));

        let win_w = f32::from(window.viewport_size().width);
        let effective_mode = if self.mode == MarkdownViewMode::Split && win_w < 680. {
            MarkdownViewMode::Edit
        } else {
            self.mode
        };

        let z = self.zoom;
        let editor_pane = div()
            .id("md-editor-pane")
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(s.card)
            .p(px(18.))
            .font_family(mono_font(cx))
            .text_size(px(f32::from(s.font_size(FS_UI)) * z))
            .line_height(px(23. * z))
            .text_color(s.ink)
            .child(self.editor.clone());

        let workspace_row = match effective_mode {
            MarkdownViewMode::Edit => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .child(editor_pane)
                .into_any_element(),
            MarkdownViewMode::Preview => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .child(self.render_gfm_preview(&s, cx))
                .into_any_element(),
            MarkdownViewMode::Split => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .flex_row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .border_r_1()
                        .border_color(s.line_soft)
                        .child(editor_pane),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_gfm_preview(&s, cx)),
                )
                .into_any_element(),
        };

        let weak_self = cx.weak_entity();
        let zoom_gesture_interceptor = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let wheel_weak = weak_self.clone();
                window.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture
                        || !(e.modifiers.control || e.modifiers.platform)
                        || !bounds.contains(&e.position)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let factor = match e.delta {
                        ScrollDelta::Pixels(p) => {
                            let dy = f32::from(p.y);
                            if dy.abs() < 0.05 {
                                return;
                            }
                            (1.0 + dy * 0.0045).clamp(0.84, 1.18)
                        }
                        ScrollDelta::Lines(l) => {
                            if l.y == 0.0 {
                                return;
                            }
                            if l.y > 0.0 { 1.10 } else { 1.0 / 1.10 }
                        }
                    };
                    let _ = wheel_weak.update(cx, |v, cx| v.zoom_by_gesture(factor, cx));
                });
                let pinch_weak = weak_self.clone();
                window.on_mouse_event(move |e: &PinchEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !bounds.contains(&e.position) {
                        return;
                    }
                    cx.stop_propagation();
                    if e.delta.is_finite() && e.delta.abs() > 0.0005 {
                        let factor = (1.0 + e.delta).clamp(0.75, 1.35);
                        let _ = pinch_weak.update(cx, |v, cx| v.zoom_by_gesture(factor, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        div()
            .id("markdown-studio-root")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(s.card)
            .capture_key_down(cx.listener(|view, ev: &KeyDownEvent, win, cx| {
                let cmd = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;
                let shift = ev.keystroke.modifiers.shift;
                let alt = ev.keystroke.modifiers.alt;
                if cmd && !alt {
                    match ev.keystroke.key.as_str() {
                        "b" if !shift => {
                            view.apply_inline_wrap("**", "**", "加粗文本", win, cx);
                            cx.stop_propagation();
                        }
                        "i" if !shift => {
                            view.apply_inline_wrap("*", "*", "斜体文本", win, cx);
                            cx.stop_propagation();
                        }
                        "=" | "+" => {
                            view.zoom_by(1.12, cx);
                            cx.stop_propagation();
                        }
                        "-" | "_" => {
                            view.zoom_by(1.0 / 1.12, cx);
                            cx.stop_propagation();
                        }
                        "0" if !shift => {
                            view.reset_zoom(cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }
            }))
            .child(ribbon)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(zoom_gesture_interceptor)
                    .when_some(outline, |row, rail| row.child(rail))
                    .child(workspace_row),
            )
    }
}

pub fn ensure_markdown_extension(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mdx") {
        name.to_owned()
    } else {
        format!("{name}.md")
    }
}

fn byte_offset_to_line(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn active_heading_for_line(headings: &[MarkdownHeadingItem], line: usize) -> Option<String> {
    headings
        .iter()
        .rev()
        .find(|h| h.line <= line)
        .map(|h| h.text.clone())
}

pub fn extract_markdown_headings(text: &str) -> Vec<MarkdownHeadingItem> {
    let mut out = Vec::new();
    if let Ok(Node::Root(root)) = to_mdast(text, &ParseOptions::gfm()) {
        for child in &root.children {
            if let Node::Heading(h) = child {
                let mut label = String::new();
                collect_mdast_plain_text(child, &mut label);
                let clean = label.trim().to_owned();
                if !clean.is_empty() {
                    let (line, byte_offset) = h
                        .position
                        .as_ref()
                        .map_or((1, 0), |pos| (pos.start.line.max(1), pos.start.offset));
                    out.push(MarkdownHeadingItem {
                        depth: h.depth,
                        text: clean,
                        line,
                        byte_offset,
                    });
                }
            }
        }
    }
    out
}

fn collect_mdast_plain_text(node: &Node, out: &mut String) {
    match node {
        Node::Text(t) => out.push_str(&t.value),
        Node::InlineCode(c) => out.push_str(&c.value),
        _ => {
            if let Some(children) = node.children() {
                for c in children {
                    collect_mdast_plain_text(c, out);
                }
            }
        }
    }
}

fn build_markdown_run_styler() -> RunStyler {
    Rc::new(|text: &str, base: &TextRun| {
        if text.is_empty() {
            return vec![base.clone()];
        }
        let mut runs: Vec<TextRun> = Vec::new();
        let mut in_fence = false;
        let bytes = text.as_bytes();
        let mut pos = 0usize;

        while pos < bytes.len() {
            let nl = text[pos..].find('\n').map_or(bytes.len(), |i| pos + i + 1);
            let line = &text[pos..nl];
            let trimmed = line.trim_start();
            let mut run = base.clone();
            run.len = nl - pos;

            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
                run.color = Hsla {
                    h: 0.58,
                    s: 0.62,
                    l: 0.52,
                    a: 0.92,
                };
            } else if in_fence {
                run.color = base.color.opacity(0.86);
            } else if trimmed.starts_with('#') {
                run.font.weight = FontWeight::BOLD;
                run.color = Hsla {
                    h: 0.60,
                    s: 0.72,
                    l: 0.48,
                    a: 1.0,
                };
            } else if trimmed.starts_with("> ") || trimmed == ">" {
                run.color = base.color.opacity(0.68);
            }
            runs.push(run);
            pos = nl;
        }
        runs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[std::prelude::v1::test]
    fn extracts_gfm_headings_and_line_numbers() {
        let sample = "# 项目概览\n\n简介段落。\n\n## 核心架构\n\n### 渲染管线 (`GPUI`)\n";
        let headings = extract_markdown_headings(sample);
        assert_eq!(headings.len(), 3);
        assert_eq!(headings[0].depth, 1);
        assert_eq!(headings[0].text, "项目概览");
        assert_eq!(headings[0].line, 1);
        assert_eq!(headings[1].depth, 2);
        assert_eq!(headings[1].text, "核心架构");
        assert_eq!(headings[1].line, 5);
        assert_eq!(headings[2].depth, 3);
        assert_eq!(headings[2].text, "渲染管线 (GPUI)");
        assert_eq!(headings[2].line, 7);
    }

    #[std::prelude::v1::test]
    fn preserves_or_appends_markdown_extension() {
        assert_eq!(ensure_markdown_extension("技术方案"), "技术方案.md");
        assert_eq!(ensure_markdown_extension("README.md"), "README.md");
        assert_eq!(ensure_markdown_extension("guide.mdx"), "guide.mdx");
    }
}
