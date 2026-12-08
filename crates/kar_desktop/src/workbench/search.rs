//! Project-wide text search in the local IDE explorer.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{EditEvent, Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};

use super::{KarWorkbench, build_tasks::SourceLocation};
use crate::{
    ide_search::{self, SearchError, SearchOptions, SearchResults},
    ui_motion::{Tactile, icon_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette},
};

#[derive(Default)]
pub(super) struct WorkspaceSearch {
    pub(super) visible: bool,
    editor: Option<Entity<Editor>>,
    replace_editor: Option<Entity<Editor>>,
    include_editor: Option<Entity<Editor>>,
    exclude_editor: Option<Entity<Editor>>,
    show_replace_and_filters: bool,
    options: SearchOptions,
    request: Option<Arc<AtomicBool>>,
    results: Option<Result<SearchResults, SearchError>>,
    selected: usize,
    scroll: ScrollHandle,
}

impl WorkspaceSearch {
    pub(super) fn hide(&mut self) {
        self.visible = false;
        self.suspend();
    }

    pub(super) fn suspend(&mut self) {
        self.cancel();
        self.results = None;
    }

    fn cancel(&mut self) {
        if let Some(previous) = self.request.take() {
            previous.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for WorkspaceSearch {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl KarWorkbench {
    pub(super) fn localize_ide_search(&self, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        if let Some(editor) = &self.ide_surface.search.editor {
            let label = loc.pick("搜索项目文件内容", "Search project file contents");
            editor.update(cx, |editor, cx| {
                editor.set_label(label);
                editor.set_placeholder(label);
                cx.notify();
            });
        }
        if let Some(editor) = &self.ide_surface.search.replace_editor {
            let label = loc.pick("替换为", "Replace with");
            let ph = loc.pick("替换为…", "Replace with…");
            editor.update(cx, |editor, cx| {
                editor.set_label(label);
                editor.set_placeholder(ph);
                cx.notify();
            });
        }
        if let Some(editor) = &self.ide_surface.search.include_editor {
            let label = loc.pick("包含文件", "Files to include");
            let ph = loc.pick("包含 (*.rs, src/)", "Include (*.rs, src/)");
            editor.update(cx, |editor, cx| {
                editor.set_label(label);
                editor.set_placeholder(ph);
                cx.notify();
            });
        }
        if let Some(editor) = &self.ide_surface.search.exclude_editor {
            let label = loc.pick("排除文件", "Files to exclude");
            let ph = loc.pick("排除 (tests/, *.lock)", "Exclude (tests/, *.lock)");
            editor.update(cx, |editor, cx| {
                editor.set_label(label);
                editor.set_placeholder(ph);
                cx.notify();
            });
        }
    }

    fn ide_search_is_shown(&self) -> bool {
        use crate::ide_layout::IdeToolWindowId;
        if self.ide_surface.search.visible {
            return true;
        }
        let layout = &self.prefs.ide_dock_layout;
        (layout.right_open && layout.right_active == Some(IdeToolWindowId::Search))
            || (self.bottom_terminal_open && layout.bottom_active == Some(IdeToolWindowId::Search))
    }

    pub(super) fn ensure_ide_search_ready(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ide_surface.search.editor.is_none() {
            let label = self
                .ui_locale
                .pick("搜索项目文件内容", "Search project file contents");
            let editor = cx.new(|cx| {
                let mut editor = Editor::new(label, InputMode::Combobox, window, cx);
                editor.set_placeholder(label);
                editor.font_size = FS_UI;
                editor
            });
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &EditEvent, window, cx| match *event {
                    EditEvent::Changed => this.refresh_ide_search(cx),
                    EditEvent::Navigate(down) => this.move_ide_search_selection(down, cx),
                    EditEvent::Submitted => {
                        this.open_ide_search_match(this.ide_surface.search.selected, window, cx);
                    }
                    EditEvent::Escape => {
                        this.open_ide_file_view(cx);
                        if let Some(path) = this.active_source_path() {
                            this.focus_source_editor(&path, window, cx);
                        } else {
                            this.focus_handle.focus(window, cx);
                        }
                    }
                    _ => {}
                },
            )
            .detach();
            self.ide_surface.search.editor = Some(editor);
        }
        if self.ide_surface.search.replace_editor.is_none() {
            let loc = self.ui_locale;
            let replace_ed = cx.new(|cx| {
                let mut ed =
                    Editor::new(loc.pick("替换为", "Replace with"), InputMode::Single, window, cx);
                ed.set_placeholder(loc.pick("替换为…", "Replace with…"));
                ed.font_size = FS_META;
                ed
            });
            cx.subscribe_in(&replace_ed, window, |this, _, ev: &EditEvent, window, cx| {
                match *ev {
                    EditEvent::Submitted => this.replace_all_ide_search_matches(window, cx),
                    EditEvent::Escape => {
                        if let Some(path) = this.active_source_path() {
                            this.focus_source_editor(&path, window, cx);
                        } else {
                            this.focus_handle.focus(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .detach();
            let include_ed = cx.new(|cx| {
                let mut ed = Editor::new(
                    loc.pick("包含文件", "Files to include"),
                    InputMode::Single,
                    window,
                    cx,
                );
                ed.set_placeholder(loc.pick("包含 (*.rs, src/)", "Include (*.rs, src/)"));
                ed.font_size = FS_META;
                ed
            });
            cx.subscribe_in(&include_ed, window, |this, ed, ev: &EditEvent, window, cx| {
                match *ev {
                    EditEvent::Changed | EditEvent::Submitted => {
                        this.ide_surface.search.options.include_glob =
                            ed.read(cx).value().to_string();
                        this.refresh_ide_search(cx);
                    }
                    EditEvent::Escape => {
                        if let Some(path) = this.active_source_path() {
                            this.focus_source_editor(&path, window, cx);
                        } else {
                            this.focus_handle.focus(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .detach();
            let exclude_ed = cx.new(|cx| {
                let mut ed = Editor::new(
                    loc.pick("排除文件", "Files to exclude"),
                    InputMode::Single,
                    window,
                    cx,
                );
                ed.set_placeholder(loc.pick("排除 (tests/, *.lock)", "Exclude (tests/, *.lock)"));
                ed.font_size = FS_META;
                ed
            });
            cx.subscribe_in(&exclude_ed, window, |this, ed, ev: &EditEvent, window, cx| {
                match *ev {
                    EditEvent::Changed | EditEvent::Submitted => {
                        this.ide_surface.search.options.exclude_glob =
                            ed.read(cx).value().to_string();
                        this.refresh_ide_search(cx);
                    }
                    EditEvent::Escape => {
                        if let Some(path) = this.active_source_path() {
                            this.focus_source_editor(&path, window, cx);
                        } else {
                            this.focus_handle.focus(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .detach();
            self.ide_surface.search.replace_editor = Some(replace_ed);
            self.ide_surface.search.include_editor = Some(include_ed);
            self.ide_surface.search.exclude_editor = Some(exclude_ed);
        }
    }

    pub(super) fn open_ide_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_active() {
            return;
        }
        self.ide_surface.navigation.hide();
        self.ide_surface.plugins_open = false;
        self.ensure_ide_search_ready(window, cx);
        let search = &mut self.ide_surface.search;
        let was_visible = search.visible;
        search.visible = true;
        self.ide_surface.sidebar_hidden = false;
        self.ide_surface.show_changes = false;
        if let Some(editor) = &search.editor {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        if !was_visible {
            self.refresh_ide_search(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_ide_search(&mut self, cx: &mut Context<Self>) {
        if !self.ide_active() || !self.ide_search_is_shown() {
            return;
        }
        let workspace = self.effective_workspace_dir();
        let search = &mut self.ide_surface.search;
        search.cancel();
        search.results = None;
        search.selected = 0;
        search.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        let Some(query) = search
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).value().to_owned())
            .filter(|query| !query.is_empty())
        else {
            return;
        };
        let options = search.options.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        search.request = Some(cancelled.clone());
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(150)).await;
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let Ok(overlays) = this.update(cx, |this, cx| this.ide_search_overlays(&workspace, cx))
            else {
                return;
            };
            let cancel_search = cancelled.clone();
            let found = executor
                .spawn(async move {
                    ide_search::search(&workspace, &query, options, &overlays, &cancel_search)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let search = &mut this.ide_surface.search;
                if search
                    .request
                    .as_ref()
                    .is_some_and(|request| Arc::ptr_eq(request, &cancelled))
                {
                    search.request = None;
                    search.results = Some(found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn move_ide_search_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let search = &mut self.ide_surface.search;
        let Some(Ok(results)) = &search.results else {
            return;
        };
        if results.count == 0 {
            return;
        }
        search.selected = if down {
            (search.selected + 1) % results.count
        } else {
            (search.selected + results.count - 1) % results.count
        };
        let mut remaining = search.selected;
        for (file_index, file) in results.files.iter().enumerate() {
            if remaining < file.matches.len() {
                search
                    .scroll
                    .scroll_to_item(search.selected + file_index + 1);
                break;
            }
            remaining -= file.matches.len();
        }
        cx.notify();
    }

    fn open_ide_search_match(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_search_is_shown() {
            return;
        }
        let search = &mut self.ide_surface.search;
        let Some(Ok(results)) = &search.results else {
            return;
        };
        let Some((path, matched)) = results
            .files
            .iter()
            .flat_map(|file| file.matches.iter().map(|hit| (&file.path, hit)))
            .nth(index)
        else {
            return;
        };
        search.selected = index;
        let location = SourceLocation {
            path: path.clone(),
            line: matched.line,
            column: matched.utf16_column,
            utf16_column: true,
        };
        self.open_source_at(location, window, cx);
        cx.notify();
    }

    fn replace_all_ide_search_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self
            .ide_surface
            .search
            .editor
            .as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        if query.is_empty() {
            return;
        }
        let replacement = self
            .ide_surface
            .search
            .replace_editor
            .as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let options = self.ide_surface.search.options.clone();
        let (files, was_truncated): (Vec<std::path::PathBuf>, bool) =
            match &self.ide_surface.search.results {
                Some(Ok(res)) => (
                    res.files.iter().map(|f| f.path.clone()).collect(),
                    res.truncated,
                ),
                _ => return,
            };
        let workspace = self.effective_workspace_dir();
        let mut changed_files = 0usize;
        let mut total_replacements = 0usize;
        let mut disk_files: Vec<std::path::PathBuf> = Vec::new();

        for rel in files {
            if let Some(editor) = self.source_editor(&rel) {
                let text = editor.read(cx).value().to_string();
                if let Ok((updated, count)) =
                    ide_search::replace_in_text(&text, &query, &replacement, &options)
                    && count > 0
                {
                    editor.update(cx, |ed, cx| ed.replace_all(&updated, window, cx));
                    changed_files += 1;
                    total_replacements += count;
                }
            } else {
                disk_files.push(rel);
            }
        }

        if disk_files.is_empty() {
            self.refresh_ide_search(cx);
            let msg = format_replace_summary(
                self.ui_locale,
                changed_files,
                total_replacements,
                was_truncated,
            );
            self.notify_toast(msg, cx);
            return;
        }

        let loc = self.ui_locale;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (disk_changed, disk_replacements) = executor
                .spawn(async move {
                    let mut cf = 0usize;
                    let mut tr = 0usize;
                    for rel in disk_files {
                        let abs = workspace.join(&rel);
                        if let Some(text) = ide_search::read_text(&abs)
                            && let Ok((updated, count)) =
                                ide_search::replace_in_text(&text, &query, &replacement, &options)
                            && count > 0
                            && std::fs::write(&abs, &updated).is_ok()
                        {
                            cf += 1;
                            tr += count;
                        }
                    }
                    (cf, tr)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.refresh_ide_search(cx);
                let msg = format_replace_summary(
                    loc,
                    changed_files + disk_changed,
                    total_replacements + disk_replacements,
                    was_truncated,
                );
                wb.notify_toast(msg, cx);
            });
        })
        .detach();
    }

    pub(super) fn render_ide_search(
        &self,
        workspace: &Path,
        width: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let search = &self.ide_surface.search;
        let mut options = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .px(px(9.))
            .pb(px(6.));
        for (index, (mark, label, active)) in [
            (
                "Aa",
                loc.pick("区分大小写", "Match case"),
                search.options.match_case,
            ),
            (
                "Ab",
                loc.pick("全词匹配", "Match whole word"),
                search.options.whole_word,
            ),
            (
                ".*",
                loc.pick("正则表达式", "Regular expression"),
                search.options.regex,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            options = options.child(
                Tactile::ghost(("ide-search-option", index), s)
                    .h(px(23.))
                    .px(px(6.))
                    .text_size(px(FS_META))
                    .lit(active)
                    .aria(label)
                    .tip(label)
                    .child(mark)
                    .on_press(cx, move |this, _, cx| {
                        let options = &mut this.ide_surface.search.options;
                        let chosen = match index {
                            0 => &mut options.match_case,
                            1 => &mut options.whole_word,
                            _ => &mut options.regex,
                        };
                        *chosen = !*chosen;
                        this.refresh_ide_search(cx);
                    }),
            );
        }

        let status = match &search.results {
            Some(Ok(result)) if result.count == 0 => {
                loc.pick("未找到匹配项", "No matches").to_owned()
            }
            Some(Ok(result)) if result.truncated => match loc {
                crate::ui_primitives::UiLocale::Zh => format!("显示前 {} 个匹配项", result.count),
                crate::ui_primitives::UiLocale::En => {
                    format!("Showing the first {} matches", result.count)
                }
            },
            Some(Ok(result)) => match loc {
                crate::ui_primitives::UiLocale::Zh => {
                    format!("{} 个匹配项 · {} 个文件", result.count, result.files.len())
                }
                crate::ui_primitives::UiLocale::En => {
                    format!("{} matches · {} files", result.count, result.files.len())
                }
            },
            Some(Err(SearchError::Pattern(error))) => {
                let detail = error.lines().last().unwrap_or(error);
                format!(
                    "{} · {detail}",
                    loc.pick("正则表达式无效", "Invalid regular expression")
                )
            }
            Some(Err(SearchError::PatternTooLong)) => loc
                .pick("搜索词过长", "Search query is too long")
                .to_owned(),
            Some(Err(SearchError::UnreadableWorkspace)) => loc
                .pick("无法读取项目文件夹", "Could not read the project folder")
                .to_owned(),
            None if search.request.is_some() => loc.pick("正在搜索…", "Searching…").to_owned(),
            None if !workspace.is_dir() => loc
                .pick("打开本地项目以开始搜索", "Open a local project to search")
                .to_owned(),
            None => loc
                .pick("输入要查找的文本", "Enter the text to find")
                .to_owned(),
        };
        let status = div()
            .px(px(10.))
            .pb(px(6.))
            .flex_none()
            .min_w_0()
            .truncate()
            .text_size(px(FS_META))
            .text_color(if search.results.as_ref().is_some_and(Result::is_err) {
                s.pro.red_ink
            } else {
                s.muted
            })
            .child(status);
        let mut list = div()
            .id("ide-search-results")
            .track_scroll(&search.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(5.))
            .pb(px(7.));
        if let Some(Ok(results)) = &search.results {
            let mut index = 0;
            for file in &results.files {
                let path = file.path.display().to_string();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(5.))
                        .py(px(5.))
                        .text_size(px(FS_META))
                        .text_color(s.text)
                        .child(pro_icon(ProIcon::PageDoc, 12., s.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(path.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(s.muted)
                                .child(file.matches.len().to_string()),
                        ),
                );
                for matched in &file.matches {
                    let row = index;
                    index += 1;
                    let line_label = (matched.line + 1).to_string();
                    let aria = format!("{path}:{line_label} · {}", matched.snippet.trim());
                    let excerpt = StyledText::new(matched.snippet.clone()).with_highlights([(
                        matched.highlight.clone(),
                        HighlightStyle {
                            color: Some(s.primary),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    )]);
                    list = list.child(
                        Tactile::ghost(("ide-search-match", row), s)
                            .w_full()
                            .h(px(27.))
                            .px(px(5.))
                            .gap(px(7.))
                            .justify_start()
                            .text_size(px(FS_META))
                            .lit(search.selected == row)
                            .aria(aria)
                            .child(
                                div()
                                    .min_w(px(16.))
                                    .flex_none()
                                    .text_right()
                                    .text_color(s.muted)
                                    .child(line_label),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(excerpt))
                            .on_press(cx, move |this, window, cx| {
                                this.open_ide_search_match(row, window, cx)
                            }),
                    );
                }
            }
        }
        div()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(s.stage)
            .border_r_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(loc.pick("项目搜索", "Search in project")),
                    )
                    .child(
                        icon_button_sm(
                            "ide-search-toggle-replace",
                            ProIcon::Sliders,
                            loc.pick("替换与文件过滤", "Replace & file filters"),
                            s,
                        )
                        .lit(search.show_replace_and_filters)
                        .on_press(cx, |this, _, cx| {
                            this.ide_surface.search.show_replace_and_filters =
                                !this.ide_surface.search.show_replace_and_filters;
                            cx.notify();
                        }),
                    )
                    .child(
                        icon_button_sm(
                            "ide-search-refresh",
                            ProIcon::Refresh,
                            loc.pick("重新搜索", "Search again"),
                            s,
                        )
                        .on_press(cx, |this, _, cx| this.refresh_ide_search(cx)),
                    ),
            )
            .when_some(search.editor.as_ref(), |panel, editor| {
                panel.child(
                    div()
                        .mx(px(9.))
                        .mb(px(5.))
                        .h(px(29.))
                        .px(px(6.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(s.line_strong)
                        .bg(s.surface)
                        .child(div().flex_1().min_w_0().h_full().child(editor.clone())),
                )
            })
            .when(search.show_replace_and_filters, |panel| {
                let replace_ed = search.replace_editor.clone();
                let include_ed = search.include_editor.clone();
                let exclude_ed = search.exclude_editor.clone();
                let has_matches = matches!(&search.results, Some(Ok(r)) if r.count > 0);
                panel.child(
                    div()
                        .mx(px(9.))
                        .mb(px(5.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when_some(replace_ed, |col, ed| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(26.))
                                            .px(px(6.))
                                            .flex()
                                            .items_center()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(s.line_soft)
                                            .bg(s.surface)
                                            .child(div().flex_1().min_w_0().h_full().child(ed)),
                                    )
                                    .child(
                                        soft_button_sm(
                                            "ide-search-replace-all",
                                            loc.pick("全部替换", "Replace All"),
                                            s,
                                        )
                                        .disabled(!has_matches)
                                        .on_press(cx, |this, window, cx| {
                                            this.replace_all_ide_search_matches(window, cx)
                                        }),
                                    ),
                            )
                        })
                        .when_some(include_ed, |col, ed| {
                            col.child(
                                div()
                                    .h(px(24.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .child(div().flex_1().min_w_0().h_full().child(ed)),
                            )
                        })
                        .when_some(exclude_ed, |col, ed| {
                            col.child(
                                div()
                                    .h(px(24.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(s.line_soft)
                                    .bg(s.surface)
                                    .child(div().flex_1().min_w_0().h_full().child(ed)),
                            )
                        }),
                )
            })
            .child(options)
            .child(status)
            .child(list)
            .into_any_element()
    }
}

fn format_replace_summary(
    loc: crate::ui_primitives::UiLocale,
    changed_files: usize,
    total_replacements: usize,
    truncated: bool,
) -> String {
    match (loc, truncated) {
        (crate::ui_primitives::UiLocale::Zh, false) => {
            format!("已在 {changed_files} 个文件中完成 {total_replacements} 处替换")
        }
        (crate::ui_primitives::UiLocale::Zh, true) => {
            format!(
                "已在 {changed_files} 个文件中完成 {total_replacements} 处替换（仅含已显示结果，结果已截断）"
            )
        }
        (crate::ui_primitives::UiLocale::En, false) => {
            format!("Replaced {total_replacements} occurrences across {changed_files} files")
        }
        (crate::ui_primitives::UiLocale::En, true) => {
            format!(
                "Replaced {total_replacements} occurrences across {changed_files} files (displayed subset only; results were truncated)"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::{prefs::DesktopMode, studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn ide_search_uses_the_current_unsaved_buffer_and_jumps_to_the_selected_match() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("project");
        let other = root.join("another project");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::fs::write(workspace.join("main.k"), "fn main() {}\n").unwrap();
        std::fs::write(other.join("other.k"), "new needle\n").unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let executor = app.background_executor.clone();
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        let (sender, _commands) = async_channel::unbounded();
        let source = PathBuf::from("main.k");
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.bridge.tx = sender;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                let mut preview =
                    workspace_preview(&workspace, source.clone(), "fn main() {}\n".into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&source, preview, wb.desktop_mode, window, cx);
                wb.source_editor(&source).unwrap().update(cx, |editor, cx| {
                    editor.replace_all("needle\n😀 needle.second\n", window, cx);
                });
                assert!(wb.handle_ide_keyboard("f", true, window, cx));
                wb.ide_surface
                    .search
                    .editor
                    .as_ref()
                    .unwrap()
                    .update(cx, |editor, cx| {
                        editor.set_value("obsolete", window, cx);
                        editor.set_value("needle", window, cx);
                    });
            })
        });
        window.run_until_parked();
        executor.advance_clock(Duration::from_millis(200));
        window.run_until_parked();

        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                let result = wb
                    .ide_surface
                    .search
                    .results
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap();
                assert_eq!(result.count, 2);
                assert_eq!(result.files[0].path, source);
                assert!(wb.source_is_dirty(&source));
                wb.open_workspace_code_tab("late.k".into(), cx);
            });
        });
        window.simulate_keystrokes("down enter");
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let cursor = wb
                    .source_editor(&source)
                    .unwrap()
                    .read(cx)
                    .cursor_position();
                assert_eq!((cursor.line, cursor.character), (1, 3));
                let preview = workspace_preview(&workspace, "late.k".into(), String::new(), false);
                wb.workspace_file_loaded(Path::new("late.k"), preview, wb.desktop_mode, window, cx);
                assert_eq!(wb.active_source_path().as_deref(), Some(source.as_path()));
                let alias = PathBuf::from("alias.k");
                wb.open_source_at(
                    SourceLocation {
                        path: alias.clone(),
                        line: 0,
                        column: 1,
                        utf16_column: true,
                    },
                    window,
                    cx,
                );
                let mut preview =
                    workspace_preview(&workspace, source.clone(), "fn main() {}\n".into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(&alias, preview, wb.desktop_mode, window, cx);
                let cursor = wb
                    .source_editor(&source)
                    .unwrap()
                    .read(cx)
                    .cursor_position();
                assert_eq!((cursor.line, cursor.character), (0, 1));
                wb.open_ide_folder(other.clone(), window, cx);
            });
        });
        window.run_until_parked();
        executor.advance_clock(Duration::from_millis(200));
        window.run_until_parked();
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                let result = wb
                    .ide_surface
                    .search
                    .results
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap();
                assert_eq!(result.count, 1);
                assert_eq!(result.files[0].path, Path::new("other.k"));
            });
        });
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                assert!(wb.ide_surface.search.results.is_none());
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert!(wb.ide_surface.search.visible);
                assert!(wb.ide_surface.search.request.is_some());
            });
        });
    }
}
