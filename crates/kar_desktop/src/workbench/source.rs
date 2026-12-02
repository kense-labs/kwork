//! Source documents in the workspace dock. Kar owns disk access and collaborative revisions.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use gpui::*;
use gpui_kit::component::input::{
    EditorState, GutterDecorationCollection, InputEvent, Position, RopeExt,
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
    use gpui_kit::component::input::{GoToDefinition, Search, ShowCompletions};
    let source = Some("KwrokSourceEditor");
    cx.bind_keys([
        KeyBinding::new("f12", GoToDefinition, source),
        KeyBinding::new("ctrl-space", ShowCompletions, source),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-f", Search, source),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-f", Search, source),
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
    pub(super) language_sync: Option<Task<()>>,
    disk_text: String,
    saved_text: String,
    revision: Option<u64>,
    retargeted: bool,
    dirty: bool,
    saving: bool,
    diff: bool,
    error: Option<String>,
    _changes: Subscription,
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

fn source_grammar(language: &str) -> String {
    match language {
        "C#" => {
            super::language::register_csharp_grammar();
            "csharp".to_owned()
        }
        "C++" => "cpp".to_owned(),
        "K" => {
            super::klang::register_grammar();
            "klang".to_owned()
        }
        language => language.to_ascii_lowercase(),
    }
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
        if !self.code_tab_order.contains(&rel) {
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
        if let Some(location) = self.pending_source_navigation.as_mut()
            && location.path == requested
        {
            location.path.clone_from(&rel);
        }
        self.right_surface = RightPaneSurface::CodeFile(rel.clone());
        if !self.ide_active() && self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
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
        if !self.source_shows_diff(path)
            && let Some(editor) = self.source_editor(path)
        {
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

    pub(super) fn active_source_path(&self) -> Option<PathBuf> {
        let RightPaneSurface::CodeFile(path) = &self.right_surface else {
            return None;
        };
        ((self.ide_active() || self.layout_mode != WorkspaceLayoutMode::ChatFocus)
            && self.source_editor(path).is_some())
        .then(|| path.clone())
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
                editor.set_highlighter(source_grammar(&language), cx);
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
            "The IDE project changed. Preview the rename again."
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
        self.pending_source_navigation = Some(location);
        self.open_workspace_code_tab(path.clone(), cx);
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
            && let Some(document) = self.source_documents.get_mut(&self.source_key(path))
        {
            document.diff = false;
            document.editor.update(cx, |editor, cx| {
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
        let editor = cx.new(|cx| {
            let mut input = EditorState::new(window, cx)
                .language(source_grammar(&preview.language))
                .line_number(true)
                .folding(true);
            input.set_value(text.clone(), window, cx);
            input
        });
        let changes = Self::subscribe_source_changes(&editor, key.clone(), cx);
        let breakpoint_markers = editor.update(cx, |editor, cx| {
            editor.create_gutter_decorations_collection(Vec::new(), cx)
        });
        self.connect_language_document(&key, &editor, cx);
        self.source_documents.insert(
            key.clone(),
            SourceDocument {
                editor,
                breakpoint_markers,
                language_sync: None,
                disk_text: preview.content.clone(),
                saved_text: text,
                revision: preview.revision,
                retargeted: false,
                dirty: false,
                saving: false,
                diff: false,
                error: None,
                _changes: changes,
            },
        );
        self.paint_breakpoints(&key, cx);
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
            editor.update(cx, |editor, cx| {
                if let Some(diagnostics) = editor.diagnostics_mut()
                    && !diagnostics.is_empty()
                {
                    diagnostics.clear();
                    cx.notify();
                }
            });
            if let Some(doc) = this.source_documents.get_mut(&change_key) {
                let dirty = !editor.read(cx).text().bytes().eq(doc.saved_text.bytes());
                if dirty != doc.dirty {
                    doc.dirty = dirty;
                    cx.notify();
                }
            }
            this.track_edited_breakpoints(&change_key, cx);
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
        let text = if uses_crlf(&doc.disk_text) {
            edited.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            edited.to_string()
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
                doc.disk_text = text;
                if let Some(preview) = preview {
                    if preview.content == doc.disk_text {
                        doc.revision = preview.revision;
                        doc.retargeted = false;
                    }
                    if workspace == self.panel_workspace {
                        self.open_code_tabs.insert(path.clone(), preview);
                        self.code_block_cache
                            .remove(path.to_string_lossy().as_ref());
                        self.patch_review_cache
                            .get_mut()
                            .remove(&format!("tab-patch-{}", path.to_string_lossy()));
                    } else if let Some(tabs) = self.other_code_workspaces.get_mut(&workspace) {
                        tabs.previews.insert(path, preview);
                    }
                }
                self.bridge
                    .send(KarCommand::RefreshGitWorkspace { workspace });
                self.language_source_did_save(&key);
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
