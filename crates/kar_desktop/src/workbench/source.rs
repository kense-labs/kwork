//! Source documents in the workspace dock. Kar owns disk access and collaborative revisions.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use gpui::*;
use gpui_kit::{
    base::input::DiagnosticSeverity,
    component::input::{
        EditorState, GutterDecoration, GutterDecorationCollection, InputEvent,
        OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane, Position,
        RopeExt, TextDecoration, TextDecorationCollection, ToggleCodeActions,
    },
};
use uuid::Uuid;

use super::{KarWorkbench, RightPaneSurface, WorkspaceLayoutMode, build_tasks::SourceLocation};
use crate::{
    ide_files::relocated,
    kar_bridge::KarCommand,
    prefs::DesktopMode,
    studio_hub::{WorkspaceFilePreview, detect_language},
};

pub(crate) fn init_source_keys(cx: &mut App) {
    use gpui_kit::component::input::{GoToDefinition, Replace, Search, ShowCompletions};
    let source = Some("KwrokSourceEditor");
    cx.bind_keys([
        KeyBinding::new("f12", GoToDefinition, source),
        KeyBinding::new("ctrl-space", ShowCompletions, source),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-.", ToggleCodeActions, source),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-.", ToggleCodeActions, source),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-f", Search, source),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-r", Replace, source),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-f", Search, source),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-h", Replace, source),
    ]);
}

pub(super) type SourceKey = (PathBuf, PathBuf);

#[derive(Clone, Copy)]
pub(super) struct PendingSourceRead {
    id: Uuid,
    mode: DesktopMode,
    restoring: bool,
}

pub(super) struct SourceDocument {
    pub(super) editor: Entity<EditorState>,
    pub(super) breakpoint_markers: GutterDecorationCollection,
    pub(super) overview_markers: OverviewRulerDecorationCollection,
    pub(super) execution_line_markers: TextDecorationCollection,
    pub(super) execution_gutter_markers: GutterDecorationCollection,
    pub(super) coverage_markers: GutterDecorationCollection,
    pub(super) multi_cursor_ranges: Vec<std::ops::Range<usize>>,
    pub(super) ast_selection_stack: Vec<std::ops::Range<usize>>,
    pub(super) conflict_hunks: Vec<crate::ide_git_merge::MergeConflictHunk>,
    pub(super) conflict_banner_collapsed: bool,
    pub(super) edit_generation: u64,
    pub(super) language_sync: Option<Task<()>>,
    last_observed_cursor: (u32, u32, usize, i32),
    disk_text: String,
    disk_crlf: bool,
    saved_text: String,
    revision: Option<u64>,
    retargeted: bool,
    dirty: bool,
    saving: bool,
    diff: bool,
    word_wrap: bool,
    show_whitespaces: bool,
    crlf_override: Option<bool>,
    error: Option<String>,
    _changes: Subscription,
    _cursor_obs: Subscription,
}

#[derive(Default)]
pub(super) struct WorkspaceCodeTabs {
    previews: BTreeMap<PathBuf, WorkspaceFilePreview>,
    order: Vec<PathBuf>,
}

pub(crate) fn editor_text(text: &str) -> String {
    if uses_crlf(text) {
        text.replace("\r\n", "\n")
    } else {
        text.to_owned()
    }
}

fn uses_crlf(text: &str) -> bool {
    text.contains("\r\n")
        && text
            .match_indices('\n')
            .all(|(i, _)| i > 0 && text.as_bytes()[i - 1] == b'\r')
}

fn relocate_code_previews(
    previews: &mut BTreeMap<PathBuf, WorkspaceFilePreview>,
    order: &mut [PathBuf],
    workspace: &Path,
    old: &Path,
    new: &Path,
) {
    for path in order {
        if let Some(destination) = relocated(path, old, new) {
            *path = destination;
        }
    }
    let moved = previews
        .keys()
        .filter_map(|path| Some((path.clone(), relocated(path, old, new)?)))
        .collect::<Vec<_>>();
    for (path, destination) in moved {
        if let Some(mut preview) = previews.remove(&path) {
            preview.rel_path.clone_from(&destination);
            preview.abs_path = workspace.join(&destination);
            preview.language = detect_language(&destination);
            preview.diff_hunks.clear();
            previews.insert(destination, preview);
        }
    }
}

impl KarWorkbench {
    fn source_key(&self, path: &Path) -> SourceKey {
        (self.panel_workspace.clone(), path.to_owned())
    }

    pub(super) fn workspace_source_path(&self, path: PathBuf) -> PathBuf {
        let path = path
            .strip_prefix(&self.panel_workspace)
            .map(Path::to_owned)
            .unwrap_or(path);
        path.strip_prefix(".").map(Path::to_owned).unwrap_or(path)
    }

    pub(super) fn request_workspace_file_read(&mut self, path: PathBuf) {
        self.start_workspace_file_read(path, self.desktop_mode, false);
    }

    pub(super) fn request_restored_source(&mut self, path: PathBuf) {
        if !self.pending_ide_read(&path) {
            self.start_workspace_file_read(path, DesktopMode::Ide, true);
        }
    }

    pub(super) fn ide_pending_source_path(&self) -> Option<&Path> {
        let path = self.ide_surface.active_file.as_deref()?;
        self.pending_ide_read(path).then_some(path)
    }

    pub(super) fn pending_ide_read(&self, path: &Path) -> bool {
        self.pending_source_reads
            .get(path)
            .is_some_and(|read| read.mode == DesktopMode::Ide)
    }

    fn start_workspace_file_read(&mut self, path: PathBuf, mode: DesktopMode, restoring: bool) {
        let id = Uuid::new_v4();
        self.pending_source_reads.insert(
            path.clone(),
            PendingSourceRead {
                id,
                mode,
                restoring,
            },
        );
        if !self.ide_entry_rename_pending(&self.panel_workspace, &path) {
            self.bridge.send(KarCommand::ReadWorkspaceFile {
                workspace: self.panel_workspace.clone(),
                rel_path: path,
                request_id: id,
            });
        }
    }

    pub(super) fn resume_relocated_source_reads(
        &mut self,
        workspace: &Path,
        old: &Path,
        destination: &Path,
    ) {
        if workspace != self.panel_workspace {
            return;
        }
        let moves = self
            .pending_source_reads
            .iter()
            .filter_map(|(path, pending)| {
                Some((path.clone(), relocated(path, old, destination)?, *pending))
            })
            .collect::<Vec<_>>();
        for (previous, next, read) in moves {
            self.pending_source_reads.remove(&previous);
            self.start_workspace_file_read(next, read.mode, read.restoring);
        }
    }

    pub(super) fn receive_workspace_file_read(
        &mut self,
        workspace: &Path,
        requested: &Path,
        request_id: Uuid,
        result: Result<WorkspaceFilePreview, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if workspace != self.panel_workspace
            || self.ide_entry_rename_pending(workspace, requested)
            || !self
                .pending_source_reads
                .get(requested)
                .is_some_and(|read| read.id == request_id)
        {
            return;
        }
        let Some(read) = self.pending_source_reads.remove(requested) else {
            return;
        };
        match result {
            Ok(preview) => self.workspace_file_loaded(requested, preview, read.mode, window, cx),
            Err(error) => {
                if read.restoring {
                    self.forget_ide_session_tab(requested);
                }
                if read.mode == DesktopMode::Ide
                    && self.ide_surface.active_file.as_deref() == Some(requested)
                {
                    self.ide_surface.active_file = match (&self.right_surface, self.desktop_mode) {
                        (RightPaneSurface::CodeFile(path), DesktopMode::Ide) => Some(path.clone()),
                        _ => None,
                    };
                    if read.restoring
                        && self.ide_active()
                        && self.ide_surface.active_file.is_none()
                        && let Some(next) = self.code_tab_order.last().cloned()
                    {
                        self.open_workspace_code_tab(next, cx);
                    }
                }
                if read.mode == self.desktop_mode {
                    if self
                        .pending_source_navigation
                        .as_ref()
                        .is_some_and(|loc| loc.path == requested)
                    {
                        self.pending_source_navigation = None;
                    }
                    if read.restoring {
                        cx.notify();
                    } else {
                        let label = self
                            .ui_locale
                            .pick("无法打开文件", "Could not open the file");
                        self.notify_warning(
                            format!("{label} {} · {error}", requested.display()),
                            cx,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn workspace_file_loaded(
        &mut self,
        requested: &Path,
        preview: WorkspaceFilePreview,
        mode: DesktopMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rel = preview.rel_path.clone();
        let key = rel.to_string_lossy();
        self.code_block_cache.remove(key.as_ref());
        self.patch_review_cache
            .get_mut()
            .remove(&format!("tab-patch-{key}"));
        let in_secondary_split = mode == DesktopMode::Ide
            && self.ide_surface.split.as_ref().is_some_and(|sp| {
                sp.secondary_tabs.contains(&rel) || sp.secondary_file.as_ref() == Some(&rel)
            });
        let secondary_target =
            mode == DesktopMode::Ide && self.ide_surface.is_secondary_split_active();
        if secondary_target || (in_secondary_split && !self.ide_surface.restoring_tabs.contains(&rel)) {
            if let Some(split) = self.ide_surface.split.as_mut() {
                if !split.secondary_tabs.contains(&rel) {
                    split.secondary_tabs.push(rel.clone());
                }
            }
        } else if !self.code_tab_order.contains(&rel) {
            self.code_tab_order.push(rel.clone());
        }
        if mode == DesktopMode::Ide {
            self.sort_restored_ide_tabs();
        }
        self.attach_source_editor(&preview, window, cx);
        self.open_code_tabs.insert(rel.clone(), preview);
        let mut activate = mode == self.desktop_mode;
        if mode == DesktopMode::Ide {
            let active = self
                .ide_surface
                .active_file
                .get_or_insert_with(|| rel.clone());
            if active == &rel || active == requested {
                active.clone_from(&rel);
            } else {
                activate = false;
            }
        }
        if !activate {
            cx.notify();
            return;
        }
        if self.pending_quick_fix_path.as_deref() == Some(rel.as_path()) {
            self.pending_quick_fix_path = None;
            self.place_source_cursor(&rel, window, cx);
            self.trigger_code_actions_active_source(window, cx);
        }
        if let Some(location) = self.pending_source_navigation.as_mut()
            && location.path == requested
        {
            location.path.clone_from(&rel);
        }
        if secondary_target {
            if let Some(split) = self.ide_surface.split.as_mut() {
                split.secondary_file = Some(rel.clone());
            }
            if !matches!(self.right_surface, RightPaneSurface::CodeFile(_)) {
                self.right_surface = RightPaneSurface::CodeFile(rel.clone());
            }
        } else {
            self.right_surface = RightPaneSurface::CodeFile(rel.clone());
        }
        if self.ide_active() {
            self.record_ide_nav(&rel);
        }
        if !self.ide_active() {
            self.main_stage_view = super::MainStageView::Conversation;
            if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
                self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
            }
        }
        self.focus_source_editor(&rel, window, cx);
        self.place_source_cursor(&rel, window, cx);
        self.refresh_code_outline(cx);
    }

    pub(crate) fn source_editor(&self, path: &Path) -> Option<Entity<EditorState>> {
        self.source_documents
            .get(&self.source_key(path))
            .map(|doc| doc.editor.clone())
    }

    pub(crate) fn focus_source_editor(
        &self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source_shows_diff(path) {
            return;
        }
        let target = if self.ide_active() && self.ide_surface.is_secondary_split_active() {
            self.ide_surface
                .split_mirror_editor_for(&self.panel_workspace, path)
                .or_else(|| self.source_editor(path))
        } else {
            self.source_editor(path)
        };
        if let Some(editor) = target {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    pub(crate) fn source_is_dirty(&self, path: &Path) -> bool {
        self.source_documents
            .get(&self.source_key(path))
            .is_some_and(|doc| doc.dirty)
    }

    pub(crate) fn source_is_saving(&self, path: &Path) -> bool {
        self.source_documents
            .get(&self.source_key(path))
            .is_some_and(|doc| doc.saving)
    }

    pub(crate) fn source_error(&self, path: &Path) -> Option<&str> {
        self.source_documents
            .get(&self.source_key(path))?
            .error
            .as_deref()
    }

    pub(crate) fn source_shows_diff(&self, path: &Path) -> bool {
        self.source_documents
            .get(&self.source_key(path))
            .is_some_and(|doc| doc.diff)
    }

    pub(crate) fn toggle_source_diff(&mut self, path: &Path, cx: &mut Context<Self>) {
        let key = self.source_key(path);
        if let Some(doc) = self.source_documents.get_mut(&key) {
            doc.diff = !doc.diff;
            cx.notify();
        }
    }

    pub(crate) fn sync_source_editor_prefs(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wrap = self.prefs.ide_word_wrap;
        let show = self.prefs.ide_show_whitespaces;
        let key = self.source_key(path);
        if let Some(doc) = self.source_documents.get_mut(&key) {
            if doc.word_wrap != wrap {
                doc.word_wrap = wrap;
                doc.editor
                    .update(cx, |ed, cx| ed.set_soft_wrap(wrap, window, cx));
            }
            if doc.show_whitespaces != show {
                doc.show_whitespaces = show;
                doc.editor
                    .update(cx, |ed, cx| ed.set_show_whitespaces(show, window, cx));
            }
        }
    }

    fn visible_ide_source_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::with_capacity(2);
        if let RightPaneSurface::CodeFile(p) = &self.right_surface {
            paths.push(p.clone());
        }
        if let Some(sec) = self
            .ide_surface
            .split
            .as_ref()
            .and_then(|sp| sp.secondary_file.as_ref())
            && !paths.contains(sec)
        {
            paths.push(sec.clone());
        }
        paths
    }

    pub(crate) fn toggle_ide_word_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.ide_word_wrap = !self.prefs.ide_word_wrap;
        let wrap = self.prefs.ide_word_wrap;
        // Only re-wrap currently visible editor(s) synchronously; hidden tabs sync lazily when opened.
        for path in self.visible_ide_source_paths() {
            let key = self.source_key(&path);
            if let Some(doc) = self.source_documents.get_mut(&key) {
                doc.word_wrap = wrap;
                doc.editor
                    .update(cx, |ed, cx| ed.set_soft_wrap(wrap, window, cx));
            }
        }
        if let Some(mirror) = self.ide_surface.split_mirror_editor() {
            mirror.update(cx, |ed, cx| ed.set_soft_wrap(wrap, window, cx));
        }
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn toggle_ide_show_whitespaces(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.ide_show_whitespaces = !self.prefs.ide_show_whitespaces;
        let show = self.prefs.ide_show_whitespaces;
        for path in self.visible_ide_source_paths() {
            let key = self.source_key(&path);
            if let Some(doc) = self.source_documents.get_mut(&key) {
                doc.show_whitespaces = show;
                doc.editor
                    .update(cx, |ed, cx| ed.set_show_whitespaces(show, window, cx));
            }
        }
        if let Some(mirror) = self.ide_surface.split_mirror_editor() {
            mirror.update(cx, |ed, cx| ed.set_show_whitespaces(show, window, cx));
        }
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn active_source_line_ending(&self) -> Option<&'static str> {
        let path = self.active_source_path()?;
        let doc = self.source_documents.get(&self.source_key(&path))?;
        let crlf = doc.crlf_override.unwrap_or(doc.disk_crlf);
        Some(if crlf { "CRLF" } else { "LF" })
    }

    pub(crate) fn toggle_active_source_eol(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = self.source_key(&path);
        let Some(doc) = self.source_documents.get_mut(&key) else {
            return;
        };
        let disk_crlf = doc.disk_crlf;
        let current = doc.crlf_override.unwrap_or(disk_crlf);
        let next = !current;
        doc.crlf_override = Some(next);
        let text_differs = !doc
            .editor
            .read(cx)
            .text()
            .bytes()
            .eq(doc.saved_text.bytes());
        doc.dirty = text_differs || next != disk_crlf;
        let label = if next { "CRLF" } else { "LF" };
        let loc = self.ui_locale;
        self.notify_toast(
            format!("{} {label}", loc.pick("已切换行尾序列为", "Switched line endings to")),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn set_active_source_language(
        &mut self,
        language: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        if let Some(preview) = self.open_code_tabs.get_mut(&path) {
            preview.language = language.to_owned();
        }
        if let Some(editor) = self.source_editor(&path) {
            editor.update(cx, |ed, cx| {
                crate::ide_highlight::update_editor_highlighter(ed, language, cx);
            });
        }
        if let Some(mirror) = self
            .ide_surface
            .split_mirror_editor_for(&self.panel_workspace, &path)
        {
            mirror.update(cx, |ed, cx| {
                crate::ide_highlight::update_editor_highlighter(ed, language, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn active_source_selection_len(&self, cx: &App) -> usize {
        let Some(editor) = self.active_focused_source_editor() else {
            return 0;
        };
        let ed = editor.read(cx);
        let range = ed.selected_range();
        if range.start >= range.end {
            return 0;
        }
        // Count Unicode scalar values (characters), not UTF-8 byte length.
        ed.text().slice(range).chars().count()
    }

    pub(crate) fn dispatch_active_editor_action<A: gpui::Action>(
        &mut self,
        action: &A,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        if self.source_shows_diff(&path) {
            return;
        }
        if let Some(editor) = self.active_focused_source_editor() {
            let boxed = action.boxed_clone();
            editor.update(cx, |ed, cx| ed.focus(window, cx));
            // Dispatch on the next frame tick after focus settles onto the editor so toolbar/menu
            // button clicks reliably execute Undo, Redo, Find, and Replace on the focused editor.
            cx.defer_in(window, move |_, window, cx| {
                editor.update(cx, |ed, cx| ed.focus(window, cx));
                window.dispatch_action(boxed, cx);
            });
            cx.notify();
        }
    }

    pub(crate) fn dispatch_editor_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_active_editor_action(&gpui_kit::component::input::Undo, window, cx);
    }

    pub(crate) fn dispatch_editor_redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_active_editor_action(&gpui_kit::component::input::Redo, window, cx);
    }

    pub(crate) fn dispatch_editor_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_active_editor_action(&gpui_kit::component::input::Search, window, cx);
    }

    pub(crate) fn dispatch_editor_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_active_editor_action(&gpui_kit::component::input::Replace, window, cx);
    }

    pub(crate) fn trigger_code_actions_active_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_active_editor_action(&ToggleCodeActions, window, cx);
    }

    pub(crate) fn trigger_completions_active_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_active_editor_action(&gpui_kit::component::input::ShowCompletions, window, cx);
    }

    pub(crate) fn unfold_all_active_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        if let Some(editor) = self.active_focused_source_editor() {
            editor.update(cx, |ed, cx| {
                ed.set_folding(false, window, cx);
                ed.set_folding(true, window, cx);
            });
            let key = self.source_key(&path);
            self.refresh_folding_ranges(&key, cx);
            self.notify_toast(
                self.ui_locale.pick("已展开当前文件全部折叠块", "Unfolded all regions"),
                cx,
            );
        }
    }

    /// Multi-cursor: select word under caret, or add the next matching occurrence as a new cursor.
    pub(crate) fn select_next_occurrence(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = self.source_key(&path);
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, selected, cursor) = editor.read_with(cx, |ed, _| {
            (ed.value().to_string(), ed.selected_range(), ed.cursor())
        });
        if selected.start == selected.end {
            // Select the word at caret first.
            if let Some((word_range, _)) = crate::ide_index::identifier_at(&text, cursor) {
                editor.update(cx, |ed, cx| ed.set_selected_range(word_range.clone(), cx));
                if let Some(doc) = self.source_documents.get_mut(&key) {
                    doc.multi_cursor_ranges = vec![word_range];
                }
            }
            return;
        }
        let needle = text[selected.clone()].to_string();
        if needle.is_empty() {
            return;
        }
        let existing = self
            .source_documents
            .get(&key)
            .map(|d| d.multi_cursor_ranges.clone())
            .unwrap_or_default();
        let mut tracked = if existing.contains(&selected) {
            existing
        } else {
            vec![selected.clone()]
        };
        let search_from = tracked.last().map(|r| r.end).unwrap_or(selected.end);
        let next_match = find_next_match(&text, &needle, search_from, &tracked);
        if let Some(next_range) = next_match {
            editor.update(cx, |ed, cx| ed.add_selection(next_range.clone(), cx));
            tracked.push(next_range);
            if let Some(doc) = self.source_documents.get_mut(&key) {
                doc.multi_cursor_ranges = tracked;
            }
        }
        cx.notify();
    }

    /// Multi-cursor: select every occurrence of the active selection or word under caret.
    pub(crate) fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = self.source_key(&path);
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, selected, cursor) = editor.read_with(cx, |ed, _| {
            (ed.value().to_string(), ed.selected_range(), ed.cursor())
        });
        let needle = if selected.start < selected.end {
            text[selected].to_string()
        } else if let Some((_, w)) = crate::ide_index::identifier_at(&text, cursor) {
            w
        } else {
            return;
        };
        if needle.is_empty() {
            return;
        }
        let mut ranges = Vec::new();
        let mut offset = 0;
        while let Some(rel) = text[offset..].find(&needle) {
            let s = offset + rel;
            let e = s + needle.len();
            ranges.push(s..e);
            offset = e;
            if ranges.len() >= 200 {
                break;
            }
        }
        if let Some(first) = ranges.first().cloned() {
            editor.update(cx, |ed, cx| {
                ed.set_selected_range(first, cx);
                for extra in ranges.iter().skip(1) {
                    ed.add_selection(extra.clone(), cx);
                }
            });
            let count = ranges.len();
            if let Some(doc) = self.source_documents.get_mut(&key) {
                doc.multi_cursor_ranges = ranges;
            }
            let msg = match self.ui_locale {
                crate::ui_primitives::UiLocale::Zh => format!("已选中全部 {count} 处匹配（多光标）"),
                crate::ui_primitives::UiLocale::En => format!("Selected all {count} occurrences (multi-cursor)"),
            };
            self.notify_toast(msg, cx);
        }
    }

    /// Multi-cursor: add an extra caret directly above or below the current cursor at the same column (`⌥⌘↑` / `⌥⌘↓`).
    pub(crate) fn add_cursor_vertical(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = self.source_key(&path);
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (target_range, existing_base) = editor.read_with(cx, |ed, _| {
            let rope = ed.text();
            let total_lines = rope.lines_len();
            let cur_pos = ed.cursor_position();
            let cur_line = cur_pos.line as usize;
            let next_line = if up {
                cur_line.checked_sub(1)
            } else if cur_line + 1 < total_lines {
                Some(cur_line + 1)
            } else {
                None
            };
            let base_off = ed.cursor();
            let next_off = next_line.map(|ln| {
                let line_len = rope
                    .slice_line(ln)
                    .to_string()
                    .trim_end_matches(['\r', '\n'])
                    .chars()
                    .map(char::len_utf16)
                    .sum::<usize>() as u32;
                let col = cur_pos.character.min(line_len);
                rope.position_to_offset(&Position::new(ln as u32, col))
            });
            (next_off.map(|o| o..o), base_off..base_off)
        });
        if let Some(range) = target_range {
            editor.update(cx, |ed, cx| ed.add_selection(range.clone(), cx));
            if let Some(doc) = self.source_documents.get_mut(&key) {
                if doc.multi_cursor_ranges.is_empty() {
                    doc.multi_cursor_ranges.push(existing_base);
                }
                if !doc.multi_cursor_ranges.contains(&range) {
                    doc.multi_cursor_ranges.push(range);
                }
            }
            cx.notify();
        }
    }

    /// Rectangular / Box Column Selection across `start_line..=end_line` between `col_start..col_end`.
    pub(crate) fn select_column_block(
        &mut self,
        start_line: usize,
        end_line: usize,
        col_start: u32,
        col_end: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let key = self.source_key(&path);
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (lo_line, hi_line) = if start_line <= end_line {
            (start_line, end_line)
        } else {
            (end_line, start_line)
        };
        let (lo_col, hi_col) = if col_start <= col_end {
            (col_start, col_end)
        } else {
            (col_end, col_start)
        };
        let ranges: Vec<std::ops::Range<usize>> = editor.read_with(cx, |ed, _| {
            let rope = ed.text();
            let total = rope.lines_len();
            let mut out = Vec::new();
            for ln in lo_line..=hi_line.min(total.saturating_sub(1)) {
                let line_len = rope
                    .slice_line(ln)
                    .to_string()
                    .trim_end_matches(['\r', '\n'])
                    .chars()
                    .map(char::len_utf16)
                    .sum::<usize>() as u32;
                let s = rope.position_to_offset(&Position::new(ln as u32, lo_col.min(line_len)));
                let e = rope.position_to_offset(&Position::new(ln as u32, hi_col.min(line_len)));
                out.push(s..e);
            }
            out
        });
        if let Some(first) = ranges.first().cloned() {
            editor.update(cx, |ed, cx| {
                ed.set_selected_range(first, cx);
                for r in ranges.iter().skip(1) {
                    ed.add_selection(r.clone(), cx);
                }
            });
            if let Some(doc) = self.source_documents.get_mut(&key) {
                doc.multi_cursor_ranges = ranges;
            }
            cx.notify();
        }
    }

    /// Convert the current multi-line selection into a Visual Studio rectangular Column/Box Selection.
    pub(crate) fn select_column_box_from_selection(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (start_pos, end_pos) = editor.read_with(cx, |ed, _| {
            let sel = ed.selected_range();
            let rope = ed.text();
            (
                rope.offset_to_position(sel.start),
                rope.offset_to_position(sel.end),
            )
        });
        let end_line = if end_pos.line > start_pos.line {
            end_pos.line as usize
        } else {
            (start_pos.line as usize).saturating_add(3)
        };
        let col_end = if end_pos.character != start_pos.character {
            end_pos.character
        } else {
            start_pos.character
        };
        self.select_column_block(
            start_pos.line as usize,
            end_line,
            start_pos.character,
            col_end,
            cx,
        );
    }

    /// Number of active cursors in the currently focused source editor (>= 1 when an editor is active).
    pub(crate) fn active_source_cursor_count(&self) -> usize {
        let Some(path) = self.active_source_path() else {
            return 0;
        };
        let key = self.source_key(&path);
        self.source_documents
            .get(&key)
            .map(|doc| doc.multi_cursor_ranges.len().max(1))
            .unwrap_or(0)
    }

    /// Collapse multi-cursors back to a single primary caret (called on `Escape`).
    pub(crate) fn collapse_multi_cursors_active_source(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.active_source_path() else {
            return false;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return false;
        };
        let key = self.source_key(&path);
        let Some(doc) = self.source_documents.get_mut(&key) else {
            return false;
        };
        if doc.multi_cursor_ranges.len() <= 1 {
            return false;
        }
        doc.multi_cursor_ranges.clear();
        editor.update(cx, |ed, cx| {
            let caret = ed.cursor();
            ed.set_selected_range(caret..caret, cx);
        });
        cx.notify();
        true
    }

    /// Tree-sitter AST Smart Expand Selection (`⌃⇧→`):
    /// Walks syntactically outward (`ident` → `call` → `statement` → `block` → `fn`).
    pub(crate) fn ast_expand_active_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.active_source_path() else {
            return false;
        };
        let key = self.source_key(&path);
        let Some(editor) = self.active_focused_source_editor() else {
            return false;
        };
        let (source, current) = editor.read_with(cx, |ed, _| {
            let sel = ed.selected_range();
            let cur = if sel.is_empty() {
                let c = ed.cursor();
                c..c
            } else {
                sel
            };
            (ed.value().to_string(), cur)
        });
        let Some(expanded) = crate::ide_ast::ast_expand_selection(&path, &source, current.clone())
        else {
            return false;
        };
        if let Some(doc) = self.source_documents.get_mut(&key) {
            if doc.ast_selection_stack.last() != Some(&current) {
                doc.ast_selection_stack.push(current);
            }
            if doc.ast_selection_stack.len() > 32 {
                doc.ast_selection_stack.remove(0);
            }
        }
        editor.update(cx, |ed, cx| {
            ed.set_selected_range(expanded, cx);
        });
        cx.notify();
        true
    }

    /// Tree-sitter AST Smart Shrink Selection (`⌃⇧←`): restores the previous inner syntactic span.
    pub(crate) fn ast_shrink_active_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.active_source_path() else {
            return false;
        };
        let key = self.source_key(&path);
        let prev = self
            .source_documents
            .get_mut(&key)
            .and_then(|doc| doc.ast_selection_stack.pop());
        let Some(prev_range) = prev else {
            return false;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return false;
        };
        editor.update(cx, |ed, cx| {
            ed.set_selected_range(prev_range, cx);
        });
        cx.notify();
        true
    }

    /// Zero-allocation access to cached 3-Way Git merge conflict hunks for `path`.
    pub(crate) fn source_conflict_hunks(
        &self,
        path: &Path,
    ) -> &[crate::ide_git_merge::MergeConflictHunk] {
        self.source_documents
            .get(&self.source_key(path))
            .map(|doc| doc.conflict_hunks.as_slice())
            .unwrap_or(&[])
    }

    pub(crate) fn source_conflict_banner_collapsed(&self, path: &Path) -> bool {
        self.source_documents
            .get(&self.source_key(path))
            .is_some_and(|doc| doc.conflict_banner_collapsed)
    }

    pub(crate) fn toggle_source_conflict_banner(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(doc) = self.source_documents.get_mut(&self.source_key(path)) {
            doc.conflict_banner_collapsed = !doc.conflict_banner_collapsed;
            cx.notify();
        }
    }

    pub(crate) fn update_source_conflict_hunks(&mut self, path: &Path, text: &str) {
        if let Some(doc) = self.source_documents.get_mut(&self.source_key(path)) {
            doc.conflict_hunks = crate::ide_git_merge::parse_conflict_hunks(text);
        }
    }

    pub(crate) fn ide_inline_variable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let cursor = editor.read_with(cx, |ed, _| ed.cursor());
        let p_fb = path.clone();
        self.try_lsp_compiler_refactor(
            &path,
            cursor..cursor,
            "refactor.inline",
            &["inline"],
            move |wb, window, cx| wb.ide_inline_variable_local(&p_fb, window, cx),
            window,
            cx,
        );
    }

    fn ide_inline_variable_local(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, cursor) = editor.read_with(cx, |ed, _| (ed.value().to_string(), ed.cursor()));
        let Some((updated, name)) =
            crate::ide_refactor::inline_variable_text(&text, cursor, path)
        else {
            self.notify_toast(
                self.ui_locale.pick(
                    "请将光标放在可内联的局部变量声明或引用上。",
                    "Place cursor on a local variable declaration or usage to inline it.",
                ),
                cx,
            );
            return;
        };
        editor.update(cx, |ed, cx| {
            ed.replace_all(&updated, window, cx);
            ed.focus(window, cx);
        });
        self.notify_toast(
            format!(
                "{} `{name}`",
                self.ui_locale.pick("已内联局部变量", "Inlined local variable")
            ),
            cx,
        );
    }

    pub(crate) fn ide_move_type_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, cursor) = editor.read_with(cx, |ed, _| (ed.value().to_string(), ed.cursor()));
        let Some(plan) = crate::ide_refactor::plan_move_type_to_file(&text, cursor, &path) else {
            self.notify_toast(
                self.ui_locale.pick(
                    "请将光标放在 struct / enum / trait / class / interface 声明行上。",
                    "Place cursor on a struct / enum / trait / class / interface declaration line.",
                ),
                cx,
            );
            return;
        };
        let target_abs = self.effective_workspace_dir().join(&plan.target_rel_path);
        if target_abs.exists() {
            self.notify_warning(
                format!(
                    "{}: {}",
                    self.ui_locale.pick("目标文件已存在", "Target file already exists"),
                    plan.target_rel_path.display()
                ),
                cx,
            );
            return;
        }
        if let Some(parent) = target_abs.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(err) = std::fs::write(&target_abs, &plan.new_file_content) {
            self.notify_warning(format!("Move Type failed: {err}"), cx);
            return;
        }
        editor.update(cx, |ed, cx| {
            ed.replace_all(&plan.updated_source, window, cx);
            ed.focus(window, cx);
        });
        self.refresh_ide_files(cx);
        self.refresh_workspace_index(cx);
        self.open_workspace_code_tab(plan.target_rel_path.clone(), cx);
        self.notify_toast(
            format!(
                "{} `{}` → {}",
                self.ui_locale.pick("已迁移类型", "Moved type"),
                plan.type_name,
                plan.target_rel_path.display()
            ),
            cx,
        );
    }

    pub(crate) fn ide_extract_variable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let range = editor.read_with(cx, |ed, _| ed.selected_range());
        let p_fb = path.clone();
        self.try_lsp_compiler_refactor(
            &path,
            range,
            "refactor.extract",
            &["variable", "local", "const"],
            move |wb, window, cx| wb.ide_extract_variable_local(&p_fb, window, cx),
            window,
            cx,
        );
    }

    fn ide_extract_variable_local(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, range) = editor.read_with(cx, |ed, _| (ed.value().to_string(), ed.selected_range()));
        let Some((updated, caret_off)) =
            crate::ide_refactor::extract_variable_text(&text, range, path, "extracted")
        else {
            self.notify_toast(
                self.ui_locale.pick(
                    "请先选中同一行内的表达式再提取变量。",
                    "Select a single-line expression first to extract a variable.",
                ),
                cx,
            );
            return;
        };
        editor.update(cx, |ed, cx| {
            ed.replace_all(&updated, window, cx);
            ed.set_selected_range(caret_off..(caret_off + "extracted".len()), cx);
            ed.focus(window, cx);
        });
        self.notify_toast(
            self.ui_locale.pick("已提取变量 `extracted`（可直接输入重命名）", "Extracted variable `extracted`"),
            cx,
        );
    }

    pub(crate) fn ide_extract_function(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let range = editor.read_with(cx, |ed, _| ed.selected_range());
        let p_fb = path.clone();
        self.try_lsp_compiler_refactor(
            &path,
            range,
            "refactor.extract",
            &["function", "method"],
            move |wb, window, cx| wb.ide_extract_function_local(&p_fb, window, cx),
            window,
            cx,
        );
    }

    fn ide_extract_function_local(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (text, range) = editor.read_with(cx, |ed, _| (ed.value().to_string(), ed.selected_range()));
        let Some((updated, _)) =
            crate::ide_refactor::extract_function_text(&text, range, path, "extracted_helper")
        else {
            self.notify_toast(
                self.ui_locale.pick(
                    "请先选中要提取的代码段再提取函数。",
                    "Select statements first to extract a function.",
                ),
                cx,
            );
            return;
        };
        editor.update(cx, |ed, cx| {
            ed.replace_all(&updated, window, cx);
            ed.focus(window, cx);
        });
        self.notify_toast(
            self.ui_locale.pick("已提取函数 `extracted_helper`", "Extracted function `extracted_helper`"),
            cx,
        );
    }

    pub(crate) fn ide_organize_imports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_source_path() else {
            return;
        };
        let p_fb = path.clone();
        self.try_lsp_compiler_refactor(
            &path,
            0..0,
            "source.organizeImports",
            &["organize", "import", "sort"],
            move |wb, window, cx| wb.ide_organize_imports_local(&p_fb, window, cx),
            window,
            cx,
        );
    }

    fn ide_organize_imports_local(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let text = editor.read(cx).value().to_string();
        if let Some(updated) = crate::ide_refactor::organize_imports_text(&text, path) {
            editor.update(cx, |ed, cx| {
                ed.replace_all(&updated, window, cx);
                ed.focus(window, cx);
            });
            self.notify_toast(
                self.ui_locale.pick("已整理并去重导入语句", "Organized imports"),
                cx,
            );
        } else {
            self.notify_toast(
                self.ui_locale.pick("导入语句已是有序状态", "Imports are already organized"),
                cx,
            );
        }
    }

    /// Paint diagnostics (right lane) and breakpoints (left lane) on the editor scrollbar track.
    pub(super) fn sync_overview_ruler(&mut self, key: &SourceKey, cx: &mut Context<Self>) {
        let Some(doc) = self.source_documents.get(key) else {
            return;
        };
        let editor = doc.editor.clone();
        let overview = doc.overview_markers.clone();
        let bp_lines = self.breakpoint_lines_for_overview(key);
        let mut marks = Vec::new();
        editor.read_with(cx, |ed, _| {
            let rope = ed.text();
            if let Some(diags) = ed.diagnostics() {
                for entry in diags.iter() {
                    let color: Hsla = match entry.severity {
                        DiagnosticSeverity::Error => rgb(0xE06C75).into(),
                        DiagnosticSeverity::Warning => rgb(0xE5C07B).into(),
                        DiagnosticSeverity::Info => rgb(0x61AFEF).into(),
                        DiagnosticSeverity::Hint => rgb(0x98C379).into(),
                    };
                    marks.push(
                        OverviewRulerDecoration::new(entry.range.clone())
                            .with_lane(OverviewRulerLane::Right)
                            .with_color(color),
                    );
                }
            }
            for (line_1based, color) in bp_lines {
                let row = (line_1based as usize).saturating_sub(1);
                if row < rope.lines_len() {
                    let start = rope.line_start_offset(row);
                    let end = rope.line_end_offset(row).max(start);
                    marks.push(
                        OverviewRulerDecoration::new(start..end)
                            .with_lane(OverviewRulerLane::Left)
                            .with_color(color),
                    );
                }
            }
        });
        overview.set(marks, cx);
    }

    /// Paint Visual Studio-style yellow/amber execution line highlight when paused in the debugger.
    pub(super) fn sync_execution_line_markers(&mut self, cx: &mut Context<Self>) {
        let paused_loc = self.debug_active_frame_location();
        let keys: Vec<SourceKey> = self.source_documents.keys().cloned().collect();
        for key in keys {
            let Some(doc) = self.source_documents.get(&key) else {
                continue;
            };
            let line_markers = doc.execution_line_markers.clone();
            let gutter_markers = doc.execution_gutter_markers.clone();
            let editor = doc.editor.clone();
            let hit_line = paused_loc
                .as_ref()
                .filter(|(ws, rel, _)| ws == &key.0 && rel == &key.1)
                .map(|(_, _, line_1based)| (*line_1based as usize).saturating_sub(1));
            if let Some(row) = hit_line {
                let range = editor.read_with(cx, |ed, _| {
                    let rope = ed.text();
                    if row < rope.lines_len() {
                        let start = rope.line_start_offset(row);
                        let end = rope.line_end_offset(row).max(start);
                        Some(start..end)
                    } else {
                        None
                    }
                });
                if let Some(range) = range {
                    let bg = Hsla::from(rgb(0xE5C07B)).opacity(0.22);
                    let gutter_color: Hsla = rgb(0xE5C07B).into();
                    line_markers.set(
                        vec![TextDecoration::new(
                            range.clone(),
                            HighlightStyle {
                                background_color: Some(bg),
                                ..Default::default()
                            },
                        )],
                        cx,
                    );
                    gutter_markers.set(
                        vec![GutterDecoration::new(range).with_color(gutter_color)],
                        cx,
                    );
                    continue;
                }
            }
            line_markers.clear(cx);
            gutter_markers.clear(cx);
        }
    }

    pub(super) fn active_source_path(&self) -> Option<PathBuf> {
        if self.ide_active() && self.ide_surface.show_changes {
            return None;
        }
        if self.ide_active()
            && self.ide_surface.is_secondary_split_active()
            && let Some(path) = self
                .ide_surface
                .split
                .as_ref()
                .and_then(|s| s.secondary_file.as_ref())
            && self.source_editor(path).is_some()
        {
            return Some(path.clone());
        }
        let RightPaneSurface::CodeFile(path) = &self.right_surface else {
            return None;
        };
        ((self.ide_active() || self.layout_mode != WorkspaceLayoutMode::ChatFocus)
            && self.source_editor(path).is_some())
        .then(|| path.clone())
    }

    pub(super) fn active_focused_source_editor(&self) -> Option<Entity<EditorState>> {
        let path = self.active_source_path()?;
        if self.ide_active()
            && self.ide_surface.is_secondary_split_active()
            && let Some(mirror) = self.ide_surface.split_mirror_editor_for(&self.panel_workspace, &path)
        {
            return Some(mirror);
        }
        self.source_editor(&path)
    }

    pub(super) fn focused_source_editor(&self, window: &Window, cx: &App) -> bool {
        let Some(path) = self.active_source_path() else {
            return false;
        };
        if self.source_shows_diff(&path) {
            return false;
        }
        self.active_focused_source_editor()
            .is_some_and(|editor| editor.focus_handle(cx).contains_focused(window, cx))
    }

    pub(super) fn active_source_cursor_1based(&self, cx: &App) -> Option<(u32, u32)> {
        let editor = self.active_focused_source_editor()?;
        let pos = editor.read(cx).cursor_position();
        Some((pos.line + 1, pos.character + 1))
    }

    pub(super) fn active_source_language(&self) -> Option<&str> {
        let path = self.active_source_path()?;
        self.open_code_tabs
            .get(&path)
            .map(|preview| preview.language.as_str())
    }

    fn apply_source_line_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        transform: impl FnOnce(&str, usize, usize, &str) -> Option<crate::ide_keymap::LineEditResult>,
    ) -> bool {
        let Some(path) = self.active_source_path() else {
            return false;
        };
        if self.source_shows_diff(&path) {
            return false;
        }
        let Some(editor) = self.active_focused_source_editor() else {
            return false;
        };
        let language = self
            .open_code_tabs
            .get(&path)
            .map(|p| p.language.clone())
            .unwrap_or_default();
        let (text, line, col) = {
            let state = editor.read(cx);
            let pos = state.cursor_position();
            let row_str = state.text().slice_line(pos.line as usize).to_string();
            let mut u16_acc = 0u32;
            let mut char_col = 0usize;
            for ch in row_str.chars().take_while(|c| !matches!(c, '\r' | '\n')) {
                if u16_acc >= pos.character {
                    break;
                }
                u16_acc += ch.len_utf16() as u32;
                char_col += 1;
            }
            (state.value().to_string(), pos.line as usize, char_col)
        };
        let Some(next) = transform(&text, line, col, &language) else {
            return false;
        };
        editor.update(cx, |editor, cx| {
            editor.replace_all(next.text, window, cx);
            let row_text = editor.text().slice_line(next.cursor_line);
            let utf16_col: usize = row_text
                .chars()
                .take(next.cursor_col)
                .take_while(|ch| !matches!(ch, '\r' | '\n'))
                .map(char::len_utf16)
                .sum();
            editor.set_cursor_position(
                Position::new(next.cursor_line as u32, utf16_col as u32),
                window,
                cx,
            );
        });
        cx.notify();
        true
    }

    pub(super) fn duplicate_active_source_line(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_source_line_edit(window, cx, |text, line, col, _| {
            Some(crate::ide_keymap::duplicate_line_at(text, line, col))
        })
    }

    pub(super) fn delete_active_source_line(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_source_line_edit(window, cx, |text, line, _, _| {
            Some(crate::ide_keymap::delete_line_at(text, line))
        })
    }

    pub(super) fn toggle_active_source_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_source_line_edit(window, cx, |text, line, col, lang| {
            Some(crate::ide_keymap::toggle_line_comment_at(
                text, line, col, lang,
            ))
        })
    }

    pub(super) fn move_active_source_line(
        &mut self,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_source_line_edit(window, cx, |text, line, col, _| {
            crate::ide_keymap::move_line_at(text, line, col, up)
        })
    }

    pub(super) fn jump_active_source_to_line(
        &mut self,
        input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(_path) = self.active_source_path() else {
            return false;
        };
        let Some(editor) = self.active_focused_source_editor() else {
            return false;
        };
        let total = editor.read(cx).text().lines_len();
        let Some((line, col)) = crate::ide_keymap::parse_go_to_line(input, total) else {
            return false;
        };
        editor.update(cx, |editor, cx| {
            let row_text = editor.text().slice_line(line);
            let utf16_col: usize = row_text
                .chars()
                .take(col)
                .take_while(|ch| !matches!(ch, '\r' | '\n'))
                .map(char::len_utf16)
                .sum();
            editor.set_cursor_position(Position::new(line as u32, utf16_col as u32), window, cx);
            editor.focus(window, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn go_to_definition_active_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_active_editor_action(
            &gpui_kit::component::input::GoToDefinition,
            window,
            cx,
        );
    }

    pub(super) fn source_workspace_has_unsaved_files(&self, workspace: &Path) -> bool {
        self.source_documents
            .iter()
            .any(|((root, _), doc)| root == workspace && (doc.dirty || doc.saving))
    }

    pub(super) fn can_relocate_source_paths(
        &self,
        workspace: &Path,
        old: &Path,
        new: &Path,
    ) -> bool {
        let previews = if workspace == self.panel_workspace {
            Some(&self.open_code_tabs)
        } else {
            self.other_code_workspaces
                .get(workspace)
                .map(|tabs| &tabs.previews)
        };
        !self.source_documents.iter().any(|((root, path), doc)| {
            root == workspace && ((path.starts_with(old) && doc.saving) || path.starts_with(new))
        }) && !previews.is_some_and(|tabs| tabs.keys().any(|path| path.starts_with(new)))
    }

    pub(super) fn relocate_source_paths(
        &mut self,
        workspace: &Path,
        old: &Path,
        new: &Path,
        cx: &mut Context<Self>,
    ) {
        let moved = self
            .source_documents
            .keys()
            .filter(|(root, _)| root == workspace)
            .filter_map(|key| Some((key.clone(), (key.0.clone(), relocated(&key.1, old, new)?))))
            .collect::<Vec<_>>();
        self.relocate_conversation_dock(workspace, old, new);
        self.relocate_ide_session(workspace, old, new);
        self.relocate_breakpoints(workspace, old, new);
        for (key, destination) in moved {
            let Some(mut doc) = self.source_documents.remove(&key) else {
                continue;
            };
            doc.language_sync = None;
            doc.retargeted = true;
            doc.error = None;
            self.language_source_did_close(&key);
            let language = detect_language(&destination.1);
            doc.editor.update(cx, |editor, cx| {
                let lsp = editor.lsp_mut();
                lsp.completion_provider = None;
                lsp.hover_provider = None;
                lsp.definition_provider = None;
                lsp.show_document = None;
                if let Some(diagnostics) = editor.diagnostics_mut() {
                    diagnostics.clear();
                }
                crate::ide_highlight::update_editor_highlighter(editor, &language, cx);
            });
            doc._changes = Self::subscribe_source_changes(&doc.editor, destination.clone(), cx);
            self.connect_language_document(&destination, &doc.editor, cx);
            self.source_documents.insert(destination.clone(), doc);
            self.paint_breakpoints(&destination, cx);
        }
        if self.prefs.ide_workspace.as_deref() == Some(workspace)
            && let Some(path) = self.ide_surface.active_file.as_mut()
            && let Some(destination) = relocated(path, old, new)
        {
            *path = destination;
        }
        if workspace == self.panel_workspace {
            relocate_code_previews(
                &mut self.open_code_tabs,
                &mut self.code_tab_order,
                workspace,
                old,
                new,
            );
            if let RightPaneSurface::CodeFile(path) = &mut self.right_surface
                && let Some(destination) = relocated(path, old, new)
            {
                *path = destination;
            }
            if let Some(location) = self.pending_source_navigation.as_mut()
                && let Some(destination) = relocated(&location.path, old, new)
            {
                location.path = destination;
            }
            self.code_block_cache.clear();
            self.patch_review_cache.get_mut().clear();
            self.ide_surface.relocate_split_paths(workspace, old, new);
            self.refresh_code_outline(cx);
            self.refresh_ide_search(cx);
        } else if let Some(tabs) = self.other_code_workspaces.get_mut(workspace) {
            relocate_code_previews(&mut tabs.previews, &mut tabs.order, workspace, old, new);
        }
    }

    pub(super) fn ide_search_overlays(
        &self,
        workspace: &Path,
        cx: &App,
    ) -> BTreeMap<PathBuf, Arc<str>> {
        self.source_documents
            .iter()
            .filter(|((root, _), doc)| root == workspace && (doc.dirty || doc.saving))
            .map(|((_, path), doc)| {
                (
                    path.clone(),
                    Arc::from(doc.editor.read(cx).text().to_string()),
                )
            })
            .collect()
    }

    pub(super) fn apply_rename_drafts(
        &mut self,
        workspace: &Path,
        files: Vec<crate::ide_refactor::RenameFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<usize> {
        anyhow::ensure!(
            self.ide_active() && workspace == self.panel_workspace,
            "The KDE project changed. Preview the rename again."
        );
        let files: Vec<_> = files
            .into_iter()
            .filter(|file| &*file.before != file.after)
            .collect();
        anyhow::ensure!(
            !files.is_empty(),
            "The new name leaves all source files unchanged"
        );
        for file in &files {
            let key = self.source_key(&file.path);
            let valid = match self.source_documents.get(&key) {
                Some(doc) => {
                    !doc.saving && doc.editor.read(cx).text().bytes().eq(file.before.bytes())
                }
                None => file
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.editable),
            };
            anyhow::ensure!(
                valid,
                "{} changed in the editor. Preview the rename again.",
                file.path.display()
            );
        }
        let active = self.active_source_path();
        let mut drafts = Vec::with_capacity(files.len());
        for file in files {
            let path = file.path;
            if let Some(snapshot) = file.snapshot {
                self.attach_source_editor(&snapshot, window, cx);
                self.open_code_tabs.entry(path.clone()).or_insert(snapshot);
            }
            let editor = self
                .source_editor(&path)
                .context("Could not open the rename target")?;
            if self.open_code_tabs.contains_key(&path) && !self.code_tab_order.contains(&path) {
                self.code_tab_order.push(path.clone());
            }
            drafts.push((path, editor, file.after));
        }
        let count = drafts.len();
        for (path, editor, updated) in drafts {
            editor.update(cx, |editor, cx| {
                let caret = editor.cursor_position();
                editor.replace_all(updated, window, cx);
                if active.as_ref() == Some(&path) {
                    editor.set_cursor_position(caret, window, cx);
                }
            });
        }
        cx.notify();
        Ok(count)
    }

    pub(crate) fn open_source_at(
        &mut self,
        mut location: SourceLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        location.path = self.workspace_source_path(location.path);
        let path = location.path.clone();
        let target_pos = (location.line, location.column);
        self.pending_source_navigation = Some(location);
        self.open_workspace_code_tab(path.clone(), cx);
        self.record_ide_nav_with_pos(&path, Some(target_pos));
        if self.open_code_tabs.contains_key(&path) {
            self.place_source_cursor(&path, window, cx);
        }
    }

    pub(super) fn place_source_cursor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending_source_navigation
            .as_ref()
            .is_some_and(|location| location.path == path)
            && let Some(location) = self.pending_source_navigation.take()
        {
            let key = self.source_key(path);
            let Some(document) = self.source_documents.get_mut(&key) else {
                return;
            };
            document.diff = false;
            let primary_editor = document.editor.clone();
            let target_editor = if self.ide_active() && self.ide_surface.is_secondary_split_active()
            {
                self.ide_surface
                    .split_mirror_editor_for(&self.panel_workspace, path)
                    .unwrap_or(primary_editor)
            } else {
                primary_editor
            };
            target_editor.update(cx, |editor, cx| {
                let text = editor.text();
                let row = location.line.min(text.lines_len().saturating_sub(1));
                let column = if location.utf16_column {
                    location.column
                } else {
                    text.slice_line(row)
                        .chars()
                        .take(location.column)
                        .take_while(|ch| !matches!(ch, '\r' | '\n'))
                        .map(char::len_utf16)
                        .sum::<usize>()
                };
                editor.set_cursor_position(Position::new(row as u32, column as u32), window, cx);
                editor.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn attach_source_editor(
        &mut self,
        preview: &WorkspaceFilePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.source_key(&preview.rel_path);
        if self.source_documents.contains_key(&key) || !preview.editable {
            return;
        }
        let text = editor_text(&preview.content);
        let word_wrap = self.prefs.ide_word_wrap;
        let show_ws = self.prefs.ide_show_whitespaces;
        let editor = cx.new(|cx| {
            let mut input = EditorState::new(window, cx)
                .line_number(true)
                .folding(true)
                .indent_guides(true)
                .searchable(true)
                .soft_wrap(word_wrap)
                .show_whitespaces(show_ws);
            crate::ide_highlight::configure_new_editor_highlighter(
                &mut input,
                &preview.language,
                cx,
            );
            input.set_value(text.clone(), window, cx);
            input
        });
        let changes = Self::subscribe_source_changes(&editor, key.clone(), cx);
        let obs_key = key.clone();
        let cursor_obs = cx.observe(&editor, move |this, ed, cx| {
            let (pos, sel_len, scroll_y) = ed.read_with(cx, |e, _| {
                let p = e.cursor_position();
                let r = e.selected_range();
                (p, r.end.saturating_sub(r.start), f32::from(e.scroll_offset().y) as i32)
            });
            let sig = (pos.line, pos.character, sel_len, scroll_y);
            if let Some(doc) = this.source_documents.get_mut(&obs_key) {
                if doc.last_observed_cursor == sig {
                    return;
                }
                let prev_scroll = doc.last_observed_cursor.3;
                doc.last_observed_cursor = sig;
                // Only notify workbench for live Status Bar / Breadcrumbs / Inlay Hints updates
                // when this document is actually visible in IDE mode.
                if this.ide_active() && this.active_source_path().as_deref() == Some(obs_key.1.as_path()) {
                    if prev_scroll != scroll_y && this.inlay_hints.contains_key(&obs_key) {
                        this.refresh_inlay_hints(&obs_key, cx);
                    }
                    cx.notify();
                }
            }
        });
        let (
            breakpoint_markers,
            overview_markers,
            execution_line_markers,
            execution_gutter_markers,
            coverage_markers,
        ) = editor.update(cx, |editor, cx| {
            (
                editor.create_gutter_decorations_collection(Vec::new(), cx),
                editor.create_overview_ruler_decorations_collection(Vec::new(), cx),
                editor.create_decorations_collection(Vec::new(), cx),
                editor.create_gutter_decorations_collection(Vec::new(), cx),
                editor.create_gutter_decorations_collection(Vec::new(), cx),
            )
        });
        self.connect_language_document(&key, &editor, cx);
        self.maybe_auto_start_language(&key, cx);
        let disk_crlf = uses_crlf(&preview.content);
        let conflict_hunks = if crate::ide_git_merge::has_conflict_markers(&text) {
            crate::ide_git_merge::parse_conflict_hunks(&text)
        } else {
            Vec::new()
        };
        self.source_documents.insert(
            key.clone(),
            SourceDocument {
                editor,
                breakpoint_markers,
                overview_markers,
                execution_line_markers,
                execution_gutter_markers,
                coverage_markers,
                multi_cursor_ranges: Vec::new(),
                ast_selection_stack: Vec::new(),
                conflict_hunks,
                conflict_banner_collapsed: false,
                edit_generation: 0,
                language_sync: None,
                last_observed_cursor: (0, 0, 0, 0),
                disk_text: preview.content.clone(),
                disk_crlf,
                saved_text: text,
                revision: preview.revision,
                retargeted: false,
                dirty: false,
                saving: false,
                diff: false,
                word_wrap,
                show_whitespaces: show_ws,
                crlf_override: None,
                error: None,
                _changes: changes,
                _cursor_obs: cursor_obs,
            },
        );
        self.paint_breakpoints(&key, cx);
        self.sync_overview_ruler(&key, cx);
        self.sync_execution_line_markers(cx);
        self.sync_coverage_markers(cx);
    }

    /// Paint green (covered) / red (uncovered) vertical gutter indicators from `self.coverage_report`.
    pub(crate) fn sync_coverage_markers(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.coverage_report.clone() else {
            for doc in self.source_documents.values() {
                doc.coverage_markers.set(Vec::new(), cx);
            }
            return;
        };
        let ws = self.effective_workspace_dir();
        let green: Hsla = rgb(0x98C379).into();
        let red: Hsla = rgb(0xE06C75).into();
        for ((doc_ws, rel_path), doc) in &self.source_documents {
            if doc_ws != &ws {
                continue;
            }
            let Some(file_cov) = report.files.get(rel_path) else {
                doc.coverage_markers.set(Vec::new(), cx);
                continue;
            };
            let marks: Vec<GutterDecoration> = doc.editor.read_with(cx, |ed, _| {
                let rope = ed.text();
                let total = rope.lines_len();
                file_cov
                    .lines
                    .iter()
                    .filter_map(|(&ln_1, &hits)| {
                        let ln0 = ln_1.saturating_sub(1) as usize;
                        if ln0 >= total {
                            return None;
                        }
                        let start = rope.position_to_offset(&Position::new(ln0 as u32, 0));
                        let end = rope
                            .position_to_offset(&Position::new((ln0 + 1).min(total) as u32, 0))
                            .max(start);
                        let color = if hits > 0 { green } else { red };
                        Some(GutterDecoration::new(start..end).with_color(color.opacity(0.85)))
                    })
                    .collect()
            });
            doc.coverage_markers.set(marks, cx);
        }
    }

    fn run_programmable_plugin_on_save(
        &mut self,
        rel_path: PathBuf,
        content: String,
        cx: &mut Context<Self>,
    ) {
        let has_script_plugins = self.ide_plugin_manifests.iter().any(|m| {
            m.entrypoint.is_some()
                && crate::ide_plugins::is_extension_enabled(&self.prefs.ide_disabled_plugins, &m.id)
        });
        if !has_script_plugins {
            return;
        }
        let chat_dir = self.config.chat_dir.clone();
        let manifests = self.ide_plugin_manifests.clone();
        let disabled = self.prefs.ide_disabled_plugins.clone();
        let ws = self.effective_workspace_dir();
        let req = crate::ide_plugin_runtime::PluginHookRequest {
            hook: "on_save".into(),
            workspace: ws.display().to_string(),
            file: Some(rel_path.display().to_string()),
            content: Some(content),
            prefix: None,
            line: None,
        };
        let diag_key = (ws.clone(), rel_path.clone());
        cx.spawn(async move |this, cx| {
            let (responses, logs) = cx
                .background_spawn(async move {
                    crate::ide_plugin_runtime::dispatch_plugins_for_hook(
                        &chat_dir, &manifests, &disabled, &req,
                    )
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.plugin_runtime_logs.extend(logs);
                if wb.plugin_runtime_logs.len() > 60 {
                    let excess = wb.plugin_runtime_logs.len() - 60;
                    wb.plugin_runtime_logs.drain(..excess);
                }
                let mut lsp_diags: Vec<lsp_types::Diagnostic> = Vec::new();
                for resp in &responses {
                    for d in &resp.diagnostics {
                        let sev = match d.severity.to_ascii_lowercase().as_str() {
                            "error" => lsp_types::DiagnosticSeverity::ERROR,
                            "info" | "information" => lsp_types::DiagnosticSeverity::INFORMATION,
                            "hint" => lsp_types::DiagnosticSeverity::HINT,
                            _ => lsp_types::DiagnosticSeverity::WARNING,
                        };
                        let pos = lsp_types::Position::new(d.line as u32, d.column as u32);
                        let end = lsp_types::Position::new(d.line as u32, (d.column + 12) as u32);
                        lsp_diags.push(lsp_types::Diagnostic {
                            range: lsp_types::Range::new(pos, end),
                            severity: Some(sev),
                            source: Some("kde-plugin".into()),
                            message: d.message.clone(),
                            ..Default::default()
                        });
                    }
                }
                let diag_count = lsp_diags.len();
                if diag_count > 0 {
                    if let Some(doc) = wb.source_documents.get(&diag_key) {
                        let ed = doc.editor.clone();
                        ed.update(cx, |editor, cx| {
                            let rope = editor.text().clone();
                            if let Some(diags) = editor.diagnostics_mut() {
                                if diags.is_empty() {
                                    diags.reset(&rope);
                                }
                                diags.extend(lsp_diags);
                            }
                            cx.notify();
                        });
                        wb.sync_overview_ruler(&diag_key, cx);
                    }
                    wb.notify_toast(
                        format!(
                            "{} ({diag_count})",
                            wb.ui_locale
                                .pick("脚本插件发现诊断提示", "Script plugin diagnostics")
                        ),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn subscribe_source_changes(
        editor: &Entity<EditorState>,
        change_key: SourceKey,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(editor, move |this, editor, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            // Only eagerly clear stale diagnostics when no live LSP server is connected to refresh them;
            // when LSP is active, keep squiggles steady until the debounced sync returns fresh ones!
            if this.language_document(&change_key).is_none() {
                editor.update(cx, |editor, cx| {
                    if let Some(diagnostics) = editor.diagnostics_mut()
                        && !diagnostics.is_empty()
                    {
                        diagnostics.clear();
                        cx.notify();
                    }
                });
            }
            if let Some(doc) = this.source_documents.get_mut(&change_key) {
                doc.edit_generation = doc.edit_generation.wrapping_add(1);
                doc.ast_selection_stack.clear();
                let rope_text = editor.read(cx).text().clone();
                // Zero-allocation fast scan across Rope chunks for conflict markers up to 1 MB;
                // only materializes a single String when markers exist or hunks were previously present.
                let had_conflicts = !doc.conflict_hunks.is_empty();
                let may_have_conflict = had_conflicts
                    || (rope_text.len() <= 1024 * 1024
                        && rope_text.chunks().any(|c| c.contains("<<<<<<<")));
                if may_have_conflict {
                    let buf = rope_text.to_string();
                    doc.conflict_hunks = crate::ide_git_merge::parse_conflict_hunks(&buf);
                    if had_conflicts && doc.conflict_hunks.is_empty() {
                        this.resolved_conflict_files.insert(change_key.1.clone());
                    }
                }
                let text_differs = !rope_text.bytes().eq(doc.saved_text.bytes());
                let eol_differs = doc
                    .crlf_override
                    .is_some_and(|want| want != doc.disk_crlf);
                let dirty = text_differs || eol_differs;
                let dirty_changed = dirty != doc.dirty;
                doc.dirty = dirty;
                if dirty_changed || (this.ide_active() && change_key.0 == this.panel_workspace) {
                    cx.notify();
                }
            }
            this.sync_split_mirror_from_primary(&change_key, &editor, cx);
            this.track_edited_breakpoints(&change_key, cx);
            this.sync_overview_ruler(&change_key, cx);
            this.sync_language_document(&change_key, cx);
            if change_key.0 == this.panel_workspace {
                this.refresh_ide_search(cx);
                this.code_navigation_source_changed(cx);
            }
        })
    }

    pub(super) fn switch_source_workspaces(&mut self, previous: PathBuf, workspace: &Path) {
        self.pending_source_navigation = None;
        self.pending_source_reads.clear();
        self.ide_surface.restoring_tabs.clear();
        self.ide_surface.split = None;
        self.ide_surface.split_mirror = None;
        self.ide_surface.split_drag = None;
        let current = WorkspaceCodeTabs {
            previews: std::mem::take(&mut self.open_code_tabs),
            order: std::mem::take(&mut self.code_tab_order),
        };
        if !current.previews.is_empty() {
            self.other_code_workspaces.insert(previous, current);
        }
        if let Some(restored) = self.other_code_workspaces.remove(workspace) {
            self.open_code_tabs = restored.previews;
            self.code_tab_order = restored.order;
        }
    }

    pub(crate) fn save_workspace_source(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.save_source_document(self.source_key(path), cx);
    }

    pub(super) fn save_all_workspace_sources(&mut self, cx: &mut Context<Self>) {
        let affected: Vec<_> = self
            .source_documents
            .iter()
            .filter(|(_, doc)| doc.dirty && !doc.saving)
            .map(|(key, _)| key.clone())
            .collect();
        for key in affected {
            self.save_source_document(key, cx);
        }
    }

    fn save_source_document(&mut self, key: SourceKey, cx: &mut Context<Self>) {
        if self.ide_entry_rename_pending(&key.0, &key.1) {
            return;
        }
        let Some(doc) = self.source_documents.get_mut(&key) else {
            return;
        };
        if !doc.dirty || doc.saving {
            return;
        }
        let edited = doc.editor.read(cx).value();
        let target_crlf = doc.crlf_override.unwrap_or(doc.disk_crlf);
        let text = if target_crlf {
            edited.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            edited.replace("\r\n", "\n")
        };
        doc.saving = true;
        doc.error = None;
        self.bridge.send(KarCommand::SaveWorkspaceSource {
            workspace: key.0,
            rel_path: key.1,
            baseline: doc.disk_text.clone(),
            revision: doc.revision,
            retargeted: doc.retargeted,
            text,
        });
        cx.notify();
    }

    pub(super) fn source_saved(
        &mut self,
        workspace: PathBuf,
        path: PathBuf,
        text: String,
        result: Result<Option<WorkspaceFilePreview>, String>,
        cx: &mut Context<Self>,
    ) {
        let key = (workspace.clone(), path.clone());
        let Some(doc) = self.source_documents.get_mut(&key) else {
            return;
        };
        doc.saving = false;
        match result {
            Ok(preview) => {
                doc.saved_text = editor_text(&text);
                doc.dirty = !doc
                    .editor
                    .read(cx)
                    .text()
                    .bytes()
                    .eq(doc.saved_text.bytes());
                doc.disk_crlf = uses_crlf(&text);
                doc.disk_text = text;
                doc.crlf_override = None;
                if let Some(mut preview) = preview {
                    if preview.content == doc.disk_text {
                        doc.revision = preview.revision;
                        doc.retargeted = false;
                    }
                    if workspace == self.panel_workspace {
                        // Preserve any manual language override set via the status bar Language Picker.
                        if let Some(prev) = self.open_code_tabs.get(&path)
                            && !prev.language.is_empty()
                        {
                            preview.language = prev.language.clone();
                        }
                        self.open_code_tabs.insert(path.clone(), preview);
                        self.code_block_cache
                            .remove(path.to_string_lossy().as_ref());
                        self.patch_review_cache
                            .get_mut()
                            .remove(&format!("tab-patch-{}", path.to_string_lossy()));
                    } else if let Some(tabs) = self.other_code_workspaces.get_mut(&workspace) {
                        if let Some(prev) = tabs.previews.get(&path)
                            && !prev.language.is_empty()
                        {
                            preview.language = prev.language.clone();
                        }
                        tabs.previews.insert(path.clone(), preview);
                    }
                }
                let in_current = workspace == self.panel_workspace;
                let saved_copy = doc.saved_text.clone();
                let saved_rel = path.clone();
                // If this save was triggered by Merge Conflict "Save & Stage", stage sequentially
                // AFTER disk write succeeds so `git add` never races the save!
                if self
                    .pending_stage_after_save
                    .remove(&(workspace.clone(), path.clone()))
                {
                    self.resolved_conflict_files.remove(&path);
                    self.bridge.send(KarCommand::GitStagePaths {
                        workspace: workspace.clone(),
                        paths: vec![path.clone()],
                    });
                    self.notify_toast(
                        self.ui_locale.pick(
                            "已保存并暂存合并解决结果",
                            "Saved & staged resolved merge file",
                        ),
                        cx,
                    );
                }
                self.bridge
                    .send(KarCommand::RefreshGitWorkspace { workspace });
                self.language_source_did_save(&key);
                if in_current && self.ide_active() {
                    self.refresh_workspace_index(cx);
                    self.maybe_hot_reload_on_save(cx);
                    self.maybe_run_live_tests_on_save(cx);
                    self.run_programmable_plugin_on_save(saved_rel, saved_copy, cx);
                }
            }
            Err(error) => {
                doc.error = Some(error);
            }
        }
        cx.notify();
    }

    pub(crate) fn reload_workspace_source(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source_is_saving(path) {
            return;
        }
        self.confirm_discard_source(path, false, window, cx);
    }

    pub fn close_workspace_code_tab(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source_is_saving(path) {
            self.notify_toast(self.ui_locale.pick("正在保存文件…", "Saving source…"), cx);
            return;
        }
        self.confirm_discard_source(path, true, window, cx);
    }

    fn confirm_discard_source(
        &mut self,
        path: &Path,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.source_is_dirty(path) {
            self.discard_source(path, close, cx);
            return;
        }
        let loc = self.ui_locale;
        let detail = path.display().to_string();
        let answer = window.prompt(
            PromptLevel::Warning,
            loc.pick(
                "放弃这个文件中尚未保存的改动？",
                "Discard unsaved changes to this file?",
            ),
            Some(&detail),
            &[
                loc.pick("继续编辑", "Keep editing"),
                loc.pick("放弃改动", "Discard changes"),
            ],
            cx,
        );
        let key = self.source_key(path);
        cx.spawn_in(window, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update_in(cx, |this, _, cx| {
                    if this.panel_workspace == key.0 && !this.source_is_saving(&key.1) {
                        this.discard_source(&key.1, close, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn discard_source(&mut self, path: &Path, close: bool, cx: &mut Context<Self>) {
        let key = self.source_key(path);
        self.language_source_did_close(&key);
        self.source_documents.remove(&key);
        self.refresh_ide_search(cx);
        self.code_navigation_source_changed(cx);
        if close {
            self.close_code_tab_now(path, cx);
        } else {
            self.request_workspace_file_read(path.to_owned());
        }
        cx.notify();
    }

    /// Close and clean up every open tab, split tab, source document, and navigation
    /// history entry matching `target_rel` (either an exact file or a deleted directory).
    pub(super) fn close_deleted_workspace_paths(&mut self, target_rel: &Path, cx: &mut Context<Self>) {
        let workspace = self.panel_workspace.clone();
        let mut affected = std::collections::BTreeSet::new();
        for path in self.open_code_tabs.keys() {
            if path == target_rel || path.starts_with(target_rel) {
                affected.insert(path.clone());
            }
        }
        for path in &self.code_tab_order {
            if path == target_rel || path.starts_with(target_rel) {
                affected.insert(path.clone());
            }
        }
        if let Some(split) = &self.ide_surface.split {
            for path in &split.secondary_tabs {
                if path == target_rel || path.starts_with(target_rel) {
                    affected.insert(path.clone());
                }
            }
        }
        for (root, path) in self.source_documents.keys() {
            if root == &workspace && (path == target_rel || path.starts_with(target_rel)) {
                affected.insert(path.clone());
            }
        }
        self.pending_source_reads
            .retain(|p, _| p != target_rel && !p.starts_with(target_rel));
        // Filter `nav_history` and parallel `nav_positions` in lockstep so Back/Forward jumps stay aligned.
        let mut next_history = Vec::with_capacity(self.ide_surface.nav_history.len());
        let mut next_positions = Vec::with_capacity(self.ide_surface.nav_positions.len());
        for (i, p) in self.ide_surface.nav_history.iter().enumerate() {
            if p != target_rel && !p.starts_with(target_rel) {
                next_history.push(p.clone());
                next_positions.push(self.ide_surface.nav_positions.get(i).copied().flatten());
            }
        }
        self.ide_surface.nav_history = next_history;
        self.ide_surface.nav_positions = next_positions;
        if self.ide_surface.nav_history.is_empty() {
            self.ide_surface.nav_index = 0;
        } else {
            self.ide_surface.nav_index = self
                .ide_surface
                .nav_index
                .min(self.ide_surface.nav_history.len() - 1);
        }
        self.ide_surface.explorer.clear_deleted_path(target_rel);
        for path in affected {
            self.discard_source(&path, true, cx);
        }
        cx.notify();
    }

    /// Returns true when closing immediately is safe.
    pub(super) fn confirm_close_source_workbench(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.source_documents.values().any(|doc| doc.saving) {
            self.notify_toast(self.ui_locale.pick("正在保存文件…", "Saving source…"), cx);
            return false;
        }
        let count = self
            .source_documents
            .values()
            .filter(|doc| doc.dirty)
            .count();
        if count == 0 {
            return true;
        }
        let loc = self.ui_locale;
        let detail = format!(
            "{count} {}",
            loc.pick("个文件有未保存的改动。", "files have unsaved changes.")
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            loc.pick("关闭工作台？", "Close the workbench?"),
            Some(&detail),
            &[
                loc.pick("继续编辑", "Keep editing"),
                loc.pick("放弃改动并关闭", "Discard changes and close"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update_in(cx, |this, window, cx| {
                    this.checkpoint_ide_session(cx);
                    this.teardown_browser_floating_popup(cx);
                    if quit {
                        cx.quit();
                    } else {
                        window.remove_window();
                    }
                });
            }
        })
        .detach();
        false
    }
}

fn find_next_match(
    text: &str,
    needle: &str,
    search_from: usize,
    existing: &[std::ops::Range<usize>],
) -> Option<std::ops::Range<usize>> {
    let scan = |start_at: usize| -> Option<std::ops::Range<usize>> {
        let mut pos = start_at.min(text.len());
        while let Some(rel) = text[pos..].find(needle) {
            let s = pos + rel;
            let e = s + needle.len();
            let candidate = s..e;
            if !existing.iter().any(|r| r == &candidate) {
                return Some(candidate);
            }
            pos = e;
        }
        None
    };
    scan(search_from).or_else(|| scan(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn ide_projects_reopen_saved_tabs_in_order_and_skip_missing_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("project");
        let other_project = root.join("another");
        let active = Path::new("src/main.k");
        let first = Path::new("first.k");
        let missing = Path::new("missing.k");
        let closed = Path::new("closed.k");
        let text = "// header\n// 📁 project\n";
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::create_dir(&other_project).unwrap();
        for path in [first, active, missing, closed] {
            std::fs::write(workspace.join(path), text).unwrap();
        }
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            docs_dir: root.join("docs"),
            chat_dir: root.join("chats"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let preview = |path: &Path| {
            let mut preview = workspace_preview(&workspace, path.to_owned(), text.into(), false);
            preview.editable = true;
            preview
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config.clone(), window, cx));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                for path in [first, active, missing, closed] {
                    wb.open_workspace_code_tab(path.to_owned(), cx);
                    let request = wb.pending_source_reads[path].id;
                    wb.receive_workspace_file_read(
                        &workspace,
                        path,
                        request,
                        Ok(preview(path)),
                        window,
                        cx,
                    );
                }
                wb.close_workspace_code_tab(closed, window, cx);
                wb.open_workspace_code_tab(active.to_owned(), cx);
                wb.source_editor(active).unwrap().update(cx, |editor, cx| {
                    editor.set_cursor_position(Position::new(1, 6), window, cx);
                });
                wb.open_ide_folder(other_project.clone(), window, cx);
                assert!(wb.code_tab_order.is_empty());
            });
        });
        std::fs::remove_file(workspace.join(missing)).unwrap();
        let (second_view, second_window) = app.add_window_view(|window, cx| {
            let mut workbench = KarWorkbench::new(config, window, cx);
            workbench.set_desktop_mode(DesktopMode::Ide, window, cx);
            workbench.open_ide_folder(workspace.clone(), window, cx);
            workbench
        });
        second_window.update(|window, cx| {
            second_view.update(cx, |wb, cx| {
                for path in [active, first] {
                    if let Some(read) = wb.pending_source_reads.get(path) {
                        wb.receive_workspace_file_read(
                            &workspace,
                            path,
                            read.id,
                            Ok(preview(path)),
                            window,
                            cx,
                        );
                    }
                }
                assert_eq!(wb.code_tab_order, [first, active]);
                assert_eq!(wb.active_source_path().as_deref(), Some(active));
                assert!(!wb.pending_source_reads.contains_key(missing));
                assert!(!wb.open_code_tabs.contains_key(closed));
                let position = wb.source_editor(active).unwrap().read(cx).cursor_position();
                assert_eq!((position.line, position.character), (1, 6));
            });
        });
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[::core::prelude::v1::test]
    fn loading_source_follows_folder_rename_without_leaking_into_kwork() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("project");
        let old = Path::new("module/first.k");
        let new = Path::new("renamed/first.k");
        let previous = Path::new("module/previous.k");
        let text = "// first\n// second\n";
        std::fs::create_dir_all(workspace.join("module")).unwrap();
        std::fs::write(workspace.join(old), text).unwrap();
        std::fs::write(workspace.join(previous), text).unwrap();
        std::fs::write(workspace.join("other.k"), text).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            docs_dir: root.join("docs"),
            chat_dir: root.join("chats"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let preview = |path: &Path| {
                    let mut preview =
                        workspace_preview(&workspace, path.to_owned(), text.to_owned(), false);
                    preview.editable = true;
                    preview
                };
                wb.workspace_file_loaded(
                    previous,
                    preview(previous),
                    DesktopMode::Kwork,
                    window,
                    cx,
                );
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.open_source_at(
                    SourceLocation {
                        path: workspace.join(old),
                        line: 1,
                        column: 3,
                        utf16_column: true,
                    },
                    window,
                    cx,
                );
                let first = wb.pending_source_reads[old].id;
                assert_eq!(wb.ide_pending_source_path(), Some(old));
                let folder = Path::new("module");
                wb.ide_surface.pending_entry_rename = Some((workspace.clone(), folder.to_owned()));
                let stale_preview = preview(old);
                let renamed =
                    crate::ide_files::rename_entry(&workspace, folder, "renamed").unwrap();
                wb.receive_workspace_file_read(
                    &workspace,
                    old,
                    first,
                    Err("The file moved".into()),
                    window,
                    cx,
                );
                assert_eq!(wb.pending_source_reads[old].id, first);
                assert!(wb.toast.is_none());
                wb.ide_surface.pending_entry_rename = None;
                wb.resume_relocated_source_reads(&workspace, folder, &renamed);
                wb.relocate_source_paths(&workspace, folder, &renamed, cx);
                assert_eq!(wb.ide_pending_source_path(), Some(new));
                assert!(!wb.pending_source_reads.contains_key(old));
                let next = wb.pending_source_reads[new].id;
                assert_ne!(first, next);
                wb.receive_workspace_file_read(
                    &workspace,
                    old,
                    first,
                    Ok(stale_preview),
                    window,
                    cx,
                );
                assert!(!wb.open_code_tabs.contains_key(old));
                wb.receive_workspace_file_read(&workspace, new, next, Ok(preview(new)), window, cx);
                assert_eq!(wb.active_source_path().as_deref(), Some(new));
                let cursor = wb.source_editor(new).unwrap().read(cx).cursor_position();
                assert_eq!((cursor.line, cursor.character), (1, 3));

                let other = Path::new("other.k");
                wb.open_workspace_code_tab(other.to_owned(), cx);
                let request_id = wb.pending_source_reads[other].id;
                wb.set_desktop_mode(DesktopMode::Kwork, window, cx);
                wb.receive_workspace_file_read(
                    &workspace,
                    other,
                    request_id,
                    Ok(preview(other)),
                    window,
                    cx,
                );
                assert_eq!(
                    wb.right_surface,
                    RightPaneSurface::CodeFile("renamed/previous.k".into())
                );
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                assert_eq!(wb.active_source_path().as_deref(), Some(other));
            })
        });
    }

    #[::core::prelude::v1::test]
    fn source_draft_survives_switching_workspaces() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("first");
        let next = temp.path().join("second");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&next).unwrap();
        let root = root.canonicalize().unwrap();
        let next = next.canonicalize().unwrap();
        let path = PathBuf::from("src.rs");
        let mut preview = workspace_preview(&root, path.clone(), "// original\r\n".into(), false);
        preview.editable = true;
        let config = WorkbenchConfig {
            workspace_dir: root.clone(),
            docs_dir: temp.path().join("docs"),
            chat_dir: temp.path().join("chats"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (workbench, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            let editor = workbench.update(cx, |workbench, cx| {
                workbench.workspace_file_loaded(&path, preview, workbench.desktop_mode, window, cx);
                workbench.source_editor(&path).unwrap()
            });
            assert_eq!(editor.read(cx).value().as_ref(), "// original\n");
            editor.update(cx, |editor, cx| {
                editor.replace_all("// 自己的修改 🦀\n", window, cx)
            });
        });
        window.update(|window, cx| {
            workbench.update(cx, |workbench, cx| {
                assert!(workbench.source_is_dirty(&path));
                workbench.config.workspace_dir = next.clone();
                workbench.sync_workspace_panels(window, cx);
                assert!(workbench.source_editor(&path).is_none());
                workbench.config.workspace_dir = root.clone();
                workbench.sync_workspace_panels(window, cx);
                assert!(workbench.source_is_dirty(&path));
                assert_eq!(
                    workbench
                        .source_editor(&path)
                        .unwrap()
                        .read(cx)
                        .value()
                        .as_ref(),
                    "// 自己的修改 🦀\n"
                );
            });
        });
    }
}
