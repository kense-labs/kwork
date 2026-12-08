//! The IDE tree loads each directory on demand and keeps its state during refresh.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use gpui::{prelude::*, *};
use kui::{
    components::tree_view::{
        TreeActivated, TreeContextRequested, TreeExpansionChanged, TreeIdeStyle, TreeNode,
        TreeSelected, TreeView,
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        pro_icons::{ProIcon, pro_icon},
    },
};
use uuid::Uuid;

use super::{KarWorkbench, Menu};
use crate::{
    ide_files::{self, EntryKind, ProjectEntry},
    ide_plugins::{IdeIconPack, is_extension_enabled},
    ui_motion::{
        MenuPlacement, Tactile, icon_button_sm, menu_icon_item, primary_button_sm, soft_button_sm,
    },
    ui_primitives::{
        FS_META, FS_TAG, FS_UI, R_SM, StudioPalette, UiLocale, render_vs_collapse_all_icon,
        render_vs_new_file_icon,
    },
};

const DIRECTORY_PAGE: usize = 200;

#[derive(Default)]
pub(super) struct IdeFileExplorer {
    workspace: Option<PathBuf>,
    show_hidden: bool,
    tree: Option<Entity<TreeView>>,
    folders: BTreeMap<PathBuf, Listing>,
    expanded: BTreeSet<PathBuf>,
    requests: BTreeMap<PathBuf, Uuid>,
    rows: BTreeMap<SharedString, Row>,
    selected: Option<Row>,
    reveal: Option<PathBuf>,
    filter_open: bool,
    filter_query: String,
    filter_input: Option<Entity<Editor>>,
    pub(super) form: Option<NewEntry>,
    pub(super) input: Option<Entity<Editor>>,
}

struct Listing {
    entries: Vec<ProjectEntry>,
    shown: usize,
}

#[derive(Clone)]
enum Row {
    Entry(PathBuf, EntryKind),
    More(PathBuf),
}

pub(super) struct NewEntry {
    id: Uuid,
    workspace: PathBuf,
    directory: PathBuf,
    kind: EntryKind,
    rename_from: Option<PathBuf>,
    busy: bool,
    error: Option<String>,
}

impl IdeFileExplorer {
    pub(super) fn clear_selected(&mut self) {
        self.selected = None;
    }

    pub(super) fn clear_deleted_path(&mut self, target_rel: &Path) {
        self.expanded
            .retain(|p| p != target_rel && !p.starts_with(target_rel));
        self.folders
            .retain(|p, _| p != target_rel && !p.starts_with(target_rel));
        if self
            .reveal
            .as_deref()
            .is_some_and(|p| p == target_rel || p.starts_with(target_rel))
        {
            self.reveal = None;
        }
        let selected_deleted = match &self.selected {
            Some(Row::Entry(p, _)) | Some(Row::More(p)) => {
                p == target_rel || p.starts_with(target_rel)
            }
            None => false,
        };
        if selected_deleted {
            self.selected = None;
        }
    }

    fn relocate_rows(&mut self, old: &Path, new: &Path) {
        self.requests.retain(|path, _| !path.starts_with(old));
        self.expanded = std::mem::take(&mut self.expanded)
            .into_iter()
            .map(|path| ide_files::relocated(&path, old, new).unwrap_or(path))
            .collect();
        self.folders = std::mem::take(&mut self.folders)
            .into_iter()
            .map(|(path, mut listing)| {
                for entry in &mut listing.entries {
                    if let Some(destination) = ide_files::relocated(&entry.path, old, new) {
                        if entry.path == old
                            && let Some(name) = destination.file_name()
                        {
                            entry.label = name.to_string_lossy().into_owned();
                        }
                        entry.path = destination;
                    }
                }
                (
                    ide_files::relocated(&path, old, new).unwrap_or(path),
                    listing,
                )
            })
            .collect();
        self.reveal = Some(new.to_owned());
    }
}

fn id(path: &Path, prefix: &str) -> SharedString {
    format!(
        "{prefix}:{}",
        URL_SAFE_NO_PAD.encode(path.as_os_str().as_encoded_bytes())
    )
    .into()
}

#[allow(clippy::too_many_arguments)]
fn directory_nodes(
    path: &Path,
    folders: &BTreeMap<PathBuf, Listing>,
    expanded: &BTreeSet<PathBuf>,
    rows: &mut BTreeMap<SharedString, Row>,
    loc: UiLocale,
    icon_pack: IdeIconPack,
    git_badges: &BTreeMap<PathBuf, (&'static str, Hsla)>,
    filter_lower: &str,
    default_muted: Hsla,
) -> Vec<TreeNode> {
    let Some(listing) = folders.get(path) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    let entry_limit = if filter_lower.is_empty() {
        listing.shown
    } else {
        listing.entries.len()
    };
    for item in listing.entries.iter().take(entry_limit) {
        let key = id(&item.path, "file");
        let is_dir = item.kind == EntryKind::Directory;
        let is_open = is_dir && expanded.contains(&item.path);
        let label_matches = !filter_lower.is_empty() && item.label.to_lowercase().contains(filter_lower);
        let child_filter = if is_dir && label_matches {
            ""
        } else {
            filter_lower
        };
        let children = if is_open {
            directory_nodes(
                &item.path,
                folders,
                expanded,
                rows,
                loc,
                icon_pack,
                git_badges,
                child_filter,
                default_muted,
            )
        } else {
            Vec::new()
        };
        if !filter_lower.is_empty() && !label_matches && children.is_empty() {
            continue;
        }
        rows.insert(key.clone(), Row::Entry(item.path.clone(), item.kind));
        let (closed_icon, icon_color) =
            icon_pack.file_icon(&item.path, is_dir, false, default_muted);
        let mut node = TreeNode::new(key, item.label.clone(), children)
            .with_icon(closed_icon)
            .with_icon_color(icon_color);
        if is_dir {
            let (open_icon, _) = icon_pack.file_icon(&item.path, true, true, default_muted);
            node = node.folder().with_open_icon(open_icon).with_icon_color(icon_color);
        }
        if let Some(&(badge, col)) = git_badges.get(&item.path) {
            node = node
                .with_badge(badge, col)
                .with_name_color(col);
        }
        nodes.push(node);
    }
    if filter_lower.is_empty() && listing.shown < listing.entries.len() {
        let key = id(path, "more");
        rows.insert(key.clone(), Row::More(path.to_owned()));
        let remain = listing.entries.len() - listing.shown;
        let label = match loc {
            UiLocale::Zh => format!("显示更多 · {remain} 项"),
            UiLocale::En => format!("Show {remain} more"),
        };
        nodes.push(TreeNode::new(key, label, vec![]).with_icon(ProIcon::MoreHorizontal));
    }
    nodes
}

fn ide_tree_style(cx: &App) -> TreeIdeStyle {
    let theme = cx
        .try_global::<crate::ActiveIdeTheme>()
        .map(|g| g.0.clone())
        .unwrap_or_else(crate::ide_theme::atom_one_dark);
    let accent = theme.accent();
    TreeIdeStyle {
        hover_bg: theme.hover_bg(),
        selected_bg: theme.selection_bg(),
        selected_border: accent.opacity(if theme.dark { 0.22 } else { 0.28 }),
        selected_accent: accent,
        indent_guide: theme.indent_guide().opacity(if theme.dark { 0.55 } else { 0.72 }),
        ink: theme.foreground(),
        selected_ink: theme.foreground_bright(),
        muted: theme.muted(),
        chevron: theme.muted(),
    }
}

impl KarWorkbench {
    pub(super) fn ide_entry_rename_pending(&self, workspace: &Path, path: &Path) -> bool {
        self.ide_surface
            .pending_entry_rename
            .as_ref()
            .is_some_and(|(root, old)| root == workspace && path.starts_with(old))
    }

    pub(super) fn focused_ide_file_tree(&self, window: &Window, cx: &App) -> bool {
        self.ide_surface
            .explorer
            .tree
            .as_ref()
            .is_some_and(|tree| tree.read(cx).focus_handle().contains_focused(window, cx))
    }

    fn selected_ide_file_row(&self) -> Option<&Row> {
        let explorer = &self.ide_surface.explorer;
        explorer.selected.as_ref().filter(|row| {
            let key = match row {
                Row::Entry(path, _) => id(path, "file"),
                Row::More(path) => id(path, "more"),
            };
            explorer.rows.contains_key(&key)
        })
    }

    pub(super) fn can_rename_ide_selection(&self) -> bool {
        ide_files::CAN_RENAME
            && self.ide_surface.pending_entry_rename.is_none()
            && self.ide_surface.explorer.workspace.as_ref() == Some(&self.effective_workspace_dir())
            && matches!(self.selected_ide_file_row(), Some(Row::Entry(_, _)))
    }

    pub(super) fn open_ide_rename_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_active()
            || self.ide_surface.explorer.form.is_some()
            || !self.can_rename_ide_selection()
        {
            return;
        }
        let Some(Row::Entry(path, kind)) = self.selected_ide_file_row().cloned() else {
            return;
        };
        let Some(parent) = path.parent().map(Path::to_owned) else {
            return;
        };
        self.open_ide_entry_form(parent, kind, Some(path), window, cx);
    }

    pub(super) fn ensure_ide_explorer(
        &mut self,
        workspace: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ide_surface.explorer.workspace.as_deref() == Some(workspace) {
            if self.ide_surface.explorer.show_hidden != self.tree_show_hidden {
                self.ide_surface.explorer.show_hidden = self.tree_show_hidden;
                self.refresh_ide_explorer(cx);
            }
            return;
        }
        let style = ide_tree_style(cx);
        let tree = cx.new(|cx| {
            let mut tv = TreeView::new(Vec::new(), cx)
                .embedded()
                .ide_compact()
                .context_actions();
            tv.set_ide_style(Some(style));
            tv
        });
        cx.subscribe_in(&tree, window, |wb, _, event: &TreeSelected, _, _| {
            wb.ide_surface.explorer.selected = wb.ide_surface.explorer.rows.get(&event.0).cloned();
        })
        .detach();
        cx.subscribe_in(
            &tree,
            window,
            |wb, _, event: &TreeContextRequested, window, cx| {
                if !wb.ide_active() || wb.ide_surface.explorer.form.is_some() {
                    return;
                }
                let explorer = &mut wb.ide_surface.explorer;
                if let Some(row @ Row::Entry(_, _)) = explorer.rows.get(&event.0) {
                    explorer.selected = Some(row.clone());
                    wb.open_context_menu_at(Menu::IdeFileActions, event.1, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &tree,
            window,
            |wb, _, event: &TreeExpansionChanged, _, cx| {
                let explorer = &mut wb.ide_surface.explorer;
                let Some(Row::Entry(path, EntryKind::Directory)) =
                    explorer.rows.get(&event.id).cloned()
                else {
                    return;
                };
                if event.expanded {
                    explorer.expanded.insert(path.clone());
                    let loading = explorer.requests.contains_key(&path);
                    if explorer.folders.contains_key(&path) {
                        wb.update_ide_explorer_tree(cx);
                    }
                    if !loading {
                        wb.load_ide_directory(path, cx);
                    }
                } else {
                    explorer.expanded.remove(&path);
                    wb.update_ide_explorer_tree(cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(&tree, window, |wb, _, event: &TreeActivated, window, cx| {
            if !wb.ide_active() {
                return;
            }
            let explorer = &mut wb.ide_surface.explorer;
            match explorer.rows.get(&event.0).cloned() {
                Some(Row::Entry(path, EntryKind::File)) => {
                    wb.open_workspace_any_file(path, window, cx)
                }
                Some(Row::More(path)) => {
                    if let Some(folder) = explorer.folders.get_mut(&path) {
                        explorer.reveal = folder
                            .entries
                            .get(folder.shown)
                            .map(|entry| entry.path.clone());
                        folder.shown = folder.shown.saturating_add(DIRECTORY_PAGE);
                        wb.update_ide_explorer_tree(cx);
                    }
                }
                _ => {}
            }
        })
        .detach();
        self.ide_surface.explorer = IdeFileExplorer {
            workspace: Some(workspace.to_owned()),
            tree: Some(tree),
            show_hidden: self.tree_show_hidden,
            ..Default::default()
        };
        self.load_ide_directory(PathBuf::new(), cx);
    }

    pub(super) fn reveal_restored_ide_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tree_show_hidden
            && path
                .iter()
                .any(|name| name.as_encoded_bytes().starts_with(b"."))
        {
            return;
        }
        let workspace = self.panel_workspace.clone();
        self.ensure_ide_explorer(&workspace, window, cx);
        let explorer = &mut self.ide_surface.explorer;
        explorer.reveal = Some(path.to_owned());
        let mut pending = Vec::new();
        for directory in path.ancestors().skip(1) {
            if !directory.as_os_str().is_empty() {
                explorer.expanded.insert(directory.to_owned());
            }
            if !explorer.folders.contains_key(directory)
                && !explorer.requests.contains_key(directory)
            {
                pending.push(directory.to_owned());
            }
        }
        self.update_ide_explorer_tree(cx);
        for directory in pending {
            self.load_ide_directory(directory, cx);
        }
    }

    pub(super) fn refresh_ide_explorer(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.workspace_valid_cache = None;
        let workspace = self.effective_workspace_dir();
        let explorer = &self.ide_surface.explorer;
        if explorer.workspace.as_deref() != Some(&workspace) {
            return;
        }
        let directories: Vec<_> = std::iter::once(PathBuf::new())
            .chain(
                explorer
                    .expanded
                    .iter()
                    .filter(|path| {
                        path.ancestors().skip(1).all(|parent| {
                            parent.as_os_str().is_empty() || explorer.expanded.contains(parent)
                        })
                    })
                    .cloned(),
            )
            .collect();
        for path in directories {
            self.load_ide_directory(path, cx);
        }
    }

    fn load_ide_directory(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        let explorer = &mut self.ide_surface.explorer;
        let Some(workspace) = explorer.workspace.clone() else {
            return;
        };
        let pending = Uuid::new_v4();
        explorer.requests.insert(directory.clone(), pending);
        let hidden = explorer.show_hidden;
        let root = workspace.clone();
        let path = directory.clone();
        let listing =
            cx.background_spawn(async move { ide_files::read_directory(&root, &path, hidden) });
        cx.spawn(async move |this, cx| {
            let result = listing.await;
            let _ = this.update(cx, |wb, cx| {
                let explorer = &mut wb.ide_surface.explorer;
                if explorer.workspace.as_deref() != Some(&workspace)
                    || explorer.requests.get(&directory) != Some(&pending)
                {
                    return;
                }
                explorer.requests.remove(&directory);
                match result {
                    Ok(entries) => {
                        let shown = explorer
                            .folders
                            .get(&directory)
                            .map_or(DIRECTORY_PAGE, |list| list.shown);
                        explorer
                            .folders
                            .insert(directory, Listing { entries, shown });
                        wb.update_ide_explorer_tree(cx);
                    }
                    Err(error) if wb.ide_active() && wb.effective_workspace_dir() == workspace => {
                        let label = wb
                            .ui_locale
                            .pick("无法读取目录", "Could not read the folder");
                        let path = if directory.as_os_str().is_empty() {
                            workspace.as_path()
                        } else {
                            &directory
                        };
                        wb.notify_warning(format!("{label} {} · {error}", path.display()), cx);
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn collapse_all_ide_explorer(&mut self, cx: &mut Context<Self>) {
        self.ide_surface.explorer.expanded.clear();
        self.update_ide_explorer_tree(cx);
        cx.notify();
    }

    pub(super) fn toggle_ide_explorer_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = &mut self.ide_surface.explorer;
        explorer.filter_open = !explorer.filter_open;
        if explorer.filter_open {
            if explorer.filter_input.is_none() {
                let loc = self.ui_locale;
                let input = cx.new(|cx| {
                    let mut ed = Editor::new(
                        loc.pick("筛选文件…", "Filter files…"),
                        InputMode::Search,
                        window,
                        cx,
                    );
                    ed.set_placeholder(loc.pick("筛选已展开的文件…", "Filter files…"));
                    ed.font_size = FS_META;
                    ed
                });
                cx.subscribe_in(&input, window, |wb, ed, event: &EditEvent, window, cx| match event {
                    EditEvent::Changed => {
                        wb.ide_surface.explorer.filter_query = ed.read(cx).value().to_owned();
                        wb.update_ide_explorer_tree(cx);
                        cx.notify();
                    }
                    EditEvent::Escape => {
                        wb.ide_surface.explorer.filter_open = false;
                        wb.ide_surface.explorer.filter_query.clear();
                        ed.update(cx, |e, cx| e.set_value("", window, cx));
                        wb.update_ide_explorer_tree(cx);
                        if let Some(tree) = &wb.ide_surface.explorer.tree {
                            tree.read(cx).focus_handle().focus(window, cx);
                        }
                        cx.notify();
                    }
                    _ => {}
                })
                .detach();
                explorer.filter_input = Some(input);
            }
            if let Some(input) = &explorer.filter_input {
                input.update(cx, |ed, cx| ed.focus(window, cx));
            }
        } else {
            explorer.filter_query.clear();
            if let Some(input) = &explorer.filter_input {
                input.update(cx, |ed, cx| ed.set_value("", window, cx));
            }
            self.update_ide_explorer_tree(cx);
        }
        cx.notify();
    }

    pub(super) fn sync_ide_explorer_style(&mut self, cx: &mut Context<Self>) {
        let style = ide_tree_style(cx);
        if let Some(tree) = &self.ide_surface.explorer.tree {
            tree.update(cx, |tree, cx| {
                tree.set_ide_style(Some(style));
                cx.notify();
            });
        }
        self.update_ide_explorer_tree(cx);
    }

    pub(super) fn update_ide_explorer_tree(&mut self, cx: &mut Context<Self>) {
        let icon_pack = self.prefs.ide_icon_pack;
        let show_git = is_extension_enabled(&self.prefs.ide_disabled_plugins, "ui.git_decorations");
        let theme = cx
            .try_global::<crate::ActiveIdeTheme>()
            .map(|g| g.0.clone())
            .unwrap_or_else(crate::ide_theme::atom_one_dark);
        let style = ide_tree_style(cx);
        let mut git_badges = BTreeMap::new();
        if show_git {
            for file in &self.git_snapshot.files {
                let ch = file.badge_char();
                let color = match ch {
                    "A" | "?" => theme.added(),
                    "D" => theme.deleted(),
                    _ => theme.modified(),
                };
                git_badges.insert(file.path.clone(), (ch, color));
            }
        }
        let explorer = &mut self.ide_surface.explorer;
        if let Some(path) = &explorer.reveal {
            for part in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
                if let Some(parent) = part.parent()
                    && let Some(listing) = explorer.folders.get_mut(parent)
                    && let Some(index) = listing.entries.iter().position(|entry| entry.path == part)
                {
                    listing.shown = listing.shown.max(index + 1);
                }
            }
        }
        let filter_lower = explorer.filter_query.trim().to_lowercase();
        let mut rows = BTreeMap::new();
        let nodes = directory_nodes(
            Path::new(""),
            &explorer.folders,
            &explorer.expanded,
            &mut rows,
            self.ui_locale,
            icon_pack,
            &git_badges,
            &filter_lower,
            theme.muted(),
        );
        explorer.rows = rows;
        if let Some(tree) = &explorer.tree {
            tree.update(cx, |tree, cx| {
                tree.set_ide_style(Some(style));
                tree.replace_expansion(explorer.expanded.iter().map(|path| id(path, "file")));
                tree.replace_nodes(nodes, cx);
                if let Some(path) = explorer.reveal.as_ref()
                    && explorer.rows.contains_key(&id(path, "file"))
                {
                    tree.reveal(
                        id(path, "file"),
                        path.ancestors()
                            .skip(1)
                            .filter(|parent| !parent.as_os_str().is_empty())
                            .map(|parent| id(parent, "file"))
                            .collect(),
                        cx,
                    );
                    explorer.reveal = None;
                }
            });
        }
    }

    pub(super) fn open_ide_create_entry(
        &mut self,
        kind: EntryKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ide_active() || self.ide_surface.explorer.form.is_some() {
            return;
        }
        self.close_all_overlays(cx);
        let workspace = self.effective_workspace_dir();
        if !workspace.is_dir() {
            self.notify_toast(
                self.ui_locale
                    .pick("请先打开本地项目。", "Open a local project first."),
                cx,
            );
            return;
        }
        self.ensure_ide_explorer(&workspace, window, cx);
        let directory = match self.selected_ide_file_row() {
            Some(Row::Entry(path, EntryKind::Directory) | Row::More(path)) => path.clone(),
            Some(Row::Entry(path, EntryKind::File)) => {
                path.parent().unwrap_or(Path::new("")).to_owned()
            }
            None => self
                .active_source_path()
                .and_then(|path| path.parent().map(Path::to_owned))
                .unwrap_or_default(),
        };
        self.open_ide_entry_form(directory, kind, None, window, cx);
    }

    fn open_ide_entry_form(
        &mut self,
        directory: PathBuf,
        kind: EntryKind,
        rename_from: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.effective_workspace_dir();
        let initial = rename_from
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let renaming = rename_from.is_some();
        self.open_ide_file_view(cx);
        if self.ide_surface.explorer.input.is_none() {
            let input = cx.new(|cx| {
                let mut editor = Editor::new("Name", InputMode::Single, window, cx);
                editor.font_size = FS_UI;
                editor
            });
            cx.subscribe_in(
                &input,
                window,
                |wb, _, event: &EditEvent, window, cx| match event {
                    EditEvent::Submitted => wb.create_ide_entry(window, cx),
                    EditEvent::Escape => wb.close_ide_create_entry(window, cx),
                    EditEvent::Changed => {
                        if let Some(form) = &mut wb.ide_surface.explorer.form {
                            form.error = None;
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            )
            .detach();
            self.ide_surface.explorer.input = Some(input);
        }
        self.ide_surface.explorer.form = Some(NewEntry {
            id: Uuid::new_v4(),
            workspace,
            directory,
            kind,
            rename_from,
            busy: false,
            error: None,
        });
        let loc = self.ui_locale;
        let label = match kind {
            EntryKind::File => loc.pick("文件名", "File name"),
            EntryKind::Directory => loc.pick("文件夹名称", "Folder name"),
        };
        if let Some(input) = &self.ide_surface.explorer.input {
            input.update(cx, |input, cx| {
                input.disabled = false;
                input.set_label(label);
                input.set_placeholder(label);
                input.set_value(&initial, window, cx);
                input.focus(window, cx);
                if renaming {
                    input.select_all(window, cx);
                }
            });
        }
        cx.notify();
    }

    pub(super) fn close_ide_create_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .ide_surface
            .explorer
            .form
            .as_ref()
            .is_some_and(|form| form.busy)
        {
            return;
        }
        self.ide_surface.explorer.form = None;
        if let Some(tree) = &self.ide_surface.explorer.tree {
            tree.read(cx).focus_handle().focus(window, cx);
        }
        cx.notify();
    }

    fn create_ide_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = &self.ide_surface.explorer;
        let (Some(form), Some(input)) = (&explorer.form, &explorer.input) else {
            return;
        };
        let name = input.read(cx).value().to_owned();
        if form.busy || name.trim().is_empty() {
            return;
        }
        let workspace = form.workspace.clone();
        let parent = form.directory.clone();
        let kind = form.kind;
        let event = form.id;
        let rename_from = form.rename_from.clone();
        let input = input.clone();
        if let Some(old) = &rename_from {
            let destination = parent.join(&name);
            if destination == *old {
                self.close_ide_create_entry(window, cx);
                return;
            }
            let loc = self.ui_locale;
            let error = if self.launch_in_progress() {
                Some(loc.pick(
                    "请先停止运行或调试，再重命名。",
                    "Stop the run or debug session before renaming.",
                ))
            } else if !self.can_relocate_source_paths(&workspace, old, &destination) {
                Some(loc.pick(
                    "请等当前保存完成，或关闭占用目标路径的标签页，再试一次。",
                    "Wait for saves to finish or close the tab using the destination, then retry.",
                ))
            } else {
                None
            };
            if let Some(error) = error {
                if let Some(form) = &mut self.ide_surface.explorer.form {
                    form.error = Some(error.to_owned());
                    cx.notify();
                }
                return;
            }
            self.ide_surface.pending_entry_rename = Some((workspace.clone(), old.clone()));
        }
        let explorer = &mut self.ide_surface.explorer;
        if let Some(form) = &mut explorer.form {
            form.busy = true;
            form.error = None;
        }
        input.update(cx, |editor, cx| {
            editor.disabled = true;
            cx.notify();
        });
        let root = workspace.clone();
        let directory = parent.clone();
        let renamed = rename_from.clone();
        let create = cx.background_spawn(async move {
            match renamed {
                Some(old) => ide_files::rename_entry(&root, &old, &name),
                None => ide_files::create_entry(&root, &directory, &name, kind),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = create.await;
            let _ = this.update_in(cx, |wb, window, cx| {
                if let Some(old) = &rename_from {
                    wb.ide_surface.pending_entry_rename = None;
                    let destination = done.as_deref().unwrap_or(old);
                    wb.resume_relocated_source_reads(&workspace, old, destination);
                    if let Ok(path) = &done {
                        wb.relocate_source_paths(&workspace, old, path, cx);
                        wb.relocate_launch_paths(&workspace, old, path);
                        if wb.ide_surface.explorer.workspace.as_ref() == Some(&workspace) {
                            wb.ide_surface.explorer.relocate_rows(old, path);
                            wb.update_ide_explorer_tree(cx);
                            wb.refresh_ide_explorer(cx);
                        }
                        wb.bridge
                            .send(crate::kar_bridge::KarCommand::RefreshGitWorkspace {
                                workspace: workspace.clone(),
                            });
                    }
                }
                if !wb.ide_active() || wb.effective_workspace_dir() != workspace {
                    return;
                }
                let explorer = &mut wb.ide_surface.explorer;
                let Some(form) = explorer.form.as_mut().filter(|form| form.id == event) else {
                    return;
                };
                form.busy = false;
                if let Some(input) = &explorer.input {
                    input.update(cx, |input, cx| {
                        input.disabled = false;
                        cx.notify();
                    });
                }
                match done {
                    Ok(_) if rename_from.is_some() => wb.close_ide_create_entry(window, cx),
                    Ok(path) => {
                        explorer.reveal = Some(path.clone());
                        explorer.expanded.extend(
                            parent
                                .ancestors()
                                .filter(|dir| !dir.as_os_str().is_empty())
                                .map(Path::to_owned),
                        );
                        let missing: Vec<_> = parent
                            .ancestors()
                            .skip(1)
                            .filter(|dir| !explorer.folders.contains_key(*dir))
                            .map(Path::to_owned)
                            .collect();
                        wb.close_ide_create_entry(window, cx);
                        for path in missing {
                            wb.load_ide_directory(path, cx);
                        }
                        wb.load_ide_directory(parent, cx);
                        if kind == EntryKind::File {
                            wb.open_workspace_code_tab(path, cx);
                        }
                        wb.bridge
                            .send(crate::kar_bridge::KarCommand::RefreshGitWorkspace { workspace });
                    }
                    Err(error) => {
                        let loc = wb.ui_locale;
                        form.error = Some(match error.kind() {
                            std::io::ErrorKind::AlreadyExists => loc
                                .pick("已有同名条目。", "An entry with this name already exists.")
                                .to_owned(),
                            std::io::ErrorKind::InvalidInput => loc
                                .pick(
                                    "请输入单个文件或文件夹名称。",
                                    "Enter one file or folder name.",
                                )
                                .to_owned(),
                            _ => error.to_string(),
                        });
                        if let Some(input) = &explorer.input {
                            input.update(cx, |editor, cx| editor.focus(window, cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_ide_explorer(
        &self,
        workspace: &Path,
        project: &str,
        valid: bool,
        wide: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let explorer = &self.ide_surface.explorer;
        let active_file = self.active_source_path();
        let header = div()
            .h(px(34.))
            .flex_none()
            .overflow_hidden()
            .pl(px(10.))
            .pr(px(4.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex()
            .items_center()
            .gap(px(1.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_TAG))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.muted)
                    .child(loc.pick("解决方案资源管理器", "SOLUTION EXPLORER")),
            )
            .child(
                icon_button_sm(
                    "ide-filter-tree",
                    ProIcon::Search,
                    loc.pick("筛选文件", "Filter files"),
                    s,
                )
                .size(px(23.))
                .lit(explorer.filter_open)
                .disabled(!valid)
                .on_press(cx, |wb, window, cx| {
                    wb.toggle_ide_explorer_filter(window, cx)
                }),
            )
            .child(
                Tactile::ghost("ide-new-file", s)
                    .size(px(23.))
                    .justify_center()
                    .disabled(!valid)
                    .tip(loc.pick("新建文件 · ⌘N", "New file · ⌘N"))
                    .aria(loc.pick("新建文件", "New file"))
                    .child(render_vs_new_file_icon(13., s.muted))
                    .on_press(cx, |wb, window, cx| {
                        wb.open_ide_create_entry(EntryKind::File, window, cx)
                    }),
            )
            .child(
                icon_button_sm(
                    "ide-new-folder",
                    ProIcon::FolderPlus,
                    loc.pick("新建文件夹", "New folder"),
                    s,
                )
                .size(px(23.))
                .disabled(!valid)
                .on_press(cx, |wb, window, cx| {
                    wb.open_ide_create_entry(EntryKind::Directory, window, cx)
                }),
            )
            .when_some(active_file.filter(|_| wide >= 230.), |row, active_path| {
                row.child(
                    icon_button_sm(
                        "ide-reveal-active",
                        ProIcon::Eye,
                        loc.pick("同步活动文档", "Sync with Active Document"),
                        s,
                    )
                    .size(px(23.))
                    .disabled(!valid)
                    .on_press(cx, move |wb, window, cx| {
                        wb.reveal_restored_ide_file(&active_path, window, cx)
                    }),
                )
            })
            .when(wide >= 210., |row| {
                row.child(
                    Tactile::ghost("ide-toggle-hidden-files", s)
                        .h(px(23.))
                        .px(px(4.))
                        .justify_center()
                        .lit(self.tree_show_hidden)
                        .disabled(!valid)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .ink(if self.tree_show_hidden { s.primary } else { s.muted }, s.ink)
                        .tip(loc.pick("显示/隐藏点文件", "Show / Hide hidden files"))
                        .aria(loc.pick("显示/隐藏点文件", "Show / Hide hidden files"))
                        .child(".*")
                        .on_press(cx, |wb, _, cx| {
                            wb.tree_show_hidden = !wb.tree_show_hidden;
                            wb.prefs.tree_show_hidden = wb.tree_show_hidden;
                            wb.save_prefs();
                            wb.refresh_ide_files(cx);
                            cx.notify();
                        }),
                )
            })
            .when(wide >= 248., |row| {
                row.child(
                    Tactile::ghost("ide-collapse-all", s)
                        .size(px(23.))
                        .justify_center()
                        .disabled(!valid || explorer.expanded.is_empty())
                        .tip(loc.pick("全部折叠", "Collapse All"))
                        .aria(loc.pick("全部折叠", "Collapse All"))
                        .child(render_vs_collapse_all_icon(13., s.muted))
                        .on_press(cx, |wb, _, cx| wb.collapse_all_ide_explorer(cx)),
                )
            })
            .child(
                icon_button_sm(
                    "ide-refresh-tree",
                    ProIcon::Refresh,
                    loc.pick("刷新文件", "Refresh files"),
                    s,
                )
                .size(px(23.))
                .disabled(!valid)
                .on_press(cx, |wb, _, cx| wb.refresh_ide_files(cx)),
            );
        let mut column = div()
            .w(px(wide))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(s.stage)
            .border_r_1()
            .border_color(s.line_soft)
            .child(header);
        if valid {
            if explorer.filter_open
                && let Some(filter_input) = &explorer.filter_input
            {
                column = column.child(
                    div()
                        .px(px(8.))
                        .pt(px(6.))
                        .pb(px(4.))
                        .flex_none()
                        .child(
                            div()
                                .h(px(26.))
                                .px(px(7.))
                                .rounded(px(R_SM))
                                .border_1()
                                .border_color(s.line_strong)
                                .bg(s.surface)
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(pro_icon(ProIcon::Search, 12., s.muted))
                                .child(div().flex_1().min_w_0().h_full().child(filter_input.clone())),
                        ),
                );
            }
            column = column.child(
                div()
                    .px(px(12.))
                    .pt(px(6.))
                    .pb(px(3.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(pro_icon(ProIcon::FolderOpen, 13., s.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(FS_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.ink)
                            .child(project.to_owned()),
                    ),
            );
            if explorer
                .folders
                .get(Path::new(""))
                .is_some_and(|root| root.entries.is_empty())
            {
                column = column.child(
                    div()
                        .px(px(12.))
                        .py(px(4.))
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick("项目文件夹为空", "The project folder is empty")),
                );
            }
            if let Some(tree) = explorer
                .tree
                .as_ref()
                .filter(|_| explorer.workspace.as_deref() == Some(workspace))
            {
                column = column.child(
                    div()
                        .id("ide-explorer-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(tree.clone().cached(div().size_full().style().clone())),
                );
            }
        }
        column.into_any_element()
    }

    pub(super) fn render_ide_file_actions(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = Menu::IdeFileActions;
        let Some(Row::Entry(path, _)) = self.selected_ide_file_row() else {
            return div().into_any_element();
        };
        if self.open_menu != Some(menu) {
            return div().into_any_element();
        }
        let loc = self.ui_locale;
        let relative = path.display().to_string();
        let absolute = self.effective_workspace_dir().join(path);
        let mut rows = vec![
            menu_icon_item(
                "file-actions-new",
                ProIcon::NewChat,
                loc.pick("新建文件", "New file"),
                s,
            )
            .on_press(cx, |wb, window, cx| {
                wb.close_menu(cx);
                wb.open_ide_create_entry(EntryKind::File, window, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "file-actions-folder",
                ProIcon::FolderPlus,
                loc.pick("新建文件夹", "New folder"),
                s,
            )
            .on_press(cx, |wb, window, cx| {
                wb.close_menu(cx);
                wb.open_ide_create_entry(EntryKind::Directory, window, cx);
            })
            .into_any_element(),
        ];
        if self.can_rename_ide_selection() {
            rows.push(
                menu_icon_item(
                    "file-actions-rename",
                    ProIcon::Note,
                    loc.pick("重命名…", "Rename…"),
                    s,
                )
                .on_press(cx, |wb, window, cx| {
                    wb.close_menu(cx);
                    wb.open_ide_rename_entry(window, cx);
                })
                .into_any_element(),
            );
        }
        let full_path = absolute.display().to_string();
        let delete_rel = path.to_path_buf();
        let delete_abs = absolute.clone();
        rows.extend([
            menu_icon_item(
                "file-actions-copy",
                ProIcon::Copy,
                loc.pick("复制相对路径", "Copy relative path"),
                s,
            )
            .on_press(cx, move |wb, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(relative.clone()));
                wb.close_menu(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "file-actions-copy-full",
                ProIcon::Copy,
                loc.pick("复制完整路径", "Copy full path"),
                s,
            )
            .on_press(cx, move |wb, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(full_path.clone()));
                wb.close_menu(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "file-actions-reveal",
                ProIcon::FolderOpen,
                loc.pick("在访达中显示", "Reveal in Finder"),
                s,
            )
            .on_press(cx, move |wb, _, cx| {
                cx.reveal_path(&absolute);
                wb.close_menu(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "file-actions-delete",
                ProIcon::Trash,
                loc.pick("删除…", "Delete…"),
                s,
            )
            .ink(s.pro.red_ink, s.pro.red_ink)
            .on_press(cx, move |wb, window, cx| {
                wb.close_menu(cx);
                let detail = delete_rel.display().to_string();
                let answer = window.prompt(
                    PromptLevel::Warning,
                    wb.ui_locale
                        .pick("确认永久删除所选项？", "Permanently delete this item?"),
                    Some(&detail),
                    &[
                        wb.ui_locale.pick("取消", "Cancel"),
                        wb.ui_locale.pick("删除", "Delete"),
                    ],
                    cx,
                );
                let target_abs = delete_abs.clone();
                let target_rel = delete_rel.clone();
                let delete_ws = wb.effective_workspace_dir();
                cx.spawn_in(window, async move |weak, cx| {
                    if answer.await == Ok(1) {
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                let meta = std::fs::symlink_metadata(&target_abs)?;
                                if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
                                    std::fs::remove_dir_all(&target_abs)
                                } else {
                                    std::fs::remove_file(&target_abs)
                                }
                            })
                            .await;
                        let _ = weak.update_in(cx, |wb, _, cx| match res {
                            Ok(()) => {
                                wb.close_deleted_workspace_paths(&target_rel, cx);
                                wb.refresh_ide_files(cx);
                                wb.bridge.send(
                                    crate::kar_bridge::KarCommand::RefreshGitWorkspace {
                                        workspace: delete_ws,
                                    },
                                );
                                cx.notify();
                            }
                            Err(err) => {
                                wb.notify_warning(format!("{err}"), cx);
                            }
                        });
                    }
                })
                .detach();
            })
            .into_any_element(),
        ]);
        self.render_menu_at_cursor(menu, MenuPlacement::BelowStart, 210., rows, s, cx)
    }

    pub(super) fn render_ide_create_entry(
        &self,
        width: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let explorer = &self.ide_surface.explorer;
        let (Some(form), Some(input)) = (&explorer.form, &explorer.input) else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let renaming = form.rename_from.is_some();
        let title = match (renaming, form.kind) {
            (true, EntryKind::File) => loc.pick("重命名文件", "Rename file"),
            (true, EntryKind::Directory) => loc.pick("重命名文件夹", "Rename folder"),
            (false, EntryKind::File) => loc.pick("新建文件", "New file"),
            (false, EntryKind::Directory) => loc.pick("新建文件夹", "New folder"),
        };
        let submit = match (renaming, form.busy) {
            (true, true) => loc.pick("正在重命名…", "Renaming…"),
            (true, false) => loc.pick("重命名", "Rename"),
            (false, true) => loc.pick("正在创建…", "Creating…"),
            (false, false) => loc.pick("创建", "Create"),
        };
        let path = form.workspace.join(&form.directory).display().to_string();
        let busy = form.busy;
        let valid = !input.read(cx).value().trim().is_empty();
        let card = div()
            .w(px((width - 40.).clamp(250., 480.)))
            .p(px(15.))
            .bg(s.card)
            .border_1()
            .border_color(s.line_strong)
            .rounded(px(10.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .truncate()
                    .child(path),
            )
            .child(
                div()
                    .h(px(31.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .bg(s.surface)
                    .border_1()
                    .border_color(s.line_strong)
                    .rounded(px(6.))
                    .child(div().flex_1().min_w_0().h_full().child(input.clone())),
            )
            .when_some(form.error.as_ref(), |card, error| {
                card.child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.pro.red_ink)
                        .child(error.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        soft_button_sm("ide-create-cancel", loc.pick("取消", "Cancel"), s)
                            .disabled(busy)
                            .on_press(cx, |wb, window, cx| wb.close_ide_create_entry(window, cx)),
                    )
                    .child(
                        primary_button_sm("ide-create-confirm", submit, s)
                            .disabled(busy || !valid)
                            .on_press(cx, |wb, window, cx| wb.create_ide_entry(window, cx)),
                    ),
            );
        self.render_modal(
            "ide-create-entry",
            true,
            53.,
            card.into_any_element(),
            Self::close_ide_create_entry,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prefs::DesktopMode, workbench::WorkbenchConfig};

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[::core::prelude::v1::test]
    fn tree_rename_moves_the_active_k_draft_and_its_entry_point() {
        use crate::{launch_profiles::TargetId, studio_hub::workspace_preview};

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("project");
        let original = Path::new("module/nested/main.k");
        let renamed = Path::new("renamed/nested/main.k");
        let baseline = "// saved\n";
        std::fs::create_dir_all(workspace.join(original.parent().unwrap())).unwrap();
        std::fs::write(workspace.join(original), baseline).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        let editor = window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.ensure_ide_explorer(&workspace, window, cx);
                wb.remember_launch_target(
                    &workspace,
                    TargetId::K {
                        entry: original.to_owned(),
                    },
                );
                let mut preview =
                    workspace_preview(&workspace, original.to_owned(), baseline.to_owned(), false);
                preview.editable = true;
                wb.workspace_file_loaded(original, preview, wb.desktop_mode, window, cx);
                let editor = wb.source_editor(original).unwrap();
                editor.update(cx, |editor, cx| editor.replace_all("// 草稿\n", window, cx));
                wb.ide_surface
                    .explorer
                    .tree
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle()
                    .focus(window, cx);
                editor
            })
        });
        window.run_until_parked();
        window.simulate_keystrokes("home right");
        window.run_until_parked();
        window.simulate_keystrokes("right right");
        window.run_until_parked();
        window.simulate_keystrokes("home f2");
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                assert!(wb.source_is_dirty(original));
                let explorer = &wb.ide_surface.explorer;
                assert!(explorer.expanded.contains(Path::new("module/nested")));
                let form = explorer.form.as_ref().unwrap();
                assert_eq!(form.rename_from.as_deref(), Some(Path::new("module")));
                assert_eq!(explorer.input.as_ref().unwrap().read(cx).value(), "module");
            });
        });
        window.simulate_input("renamed");
        window.simulate_keystrokes("enter");
        window.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(workspace.join(renamed)).unwrap(),
            baseline
        );
        assert!(!workspace.join(original).exists());
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(wb.source_editor(original).is_none());
                assert_eq!(wb.source_editor(renamed), Some(editor.clone()));
                assert_eq!(wb.ide_surface.active_file.as_deref(), Some(renamed));
                assert_eq!(wb.active_source_path().as_deref(), Some(renamed));
                assert_eq!(
                    wb.configured_k_entry(&workspace),
                    Some(workspace.join(renamed))
                );
                assert_eq!(editor.read(cx).value().as_ref(), "// 草稿\n");
                assert!(
                    wb.ide_surface
                        .explorer
                        .expanded
                        .contains(Path::new("renamed/nested"))
                );
                assert!(
                    wb.ide_surface
                        .explorer
                        .rows
                        .contains_key(&id(renamed, "file"))
                );
                editor.update(cx, |editor, cx| editor.replace_all(baseline, window, cx));
            });
        });
        window.update(|_, cx| {
            view.update(cx, |wb, _| assert!(!wb.source_is_dirty(renamed)));
        });
    }

    #[::core::prelude::v1::test]
    fn ide_tree_opens_deep_folders_and_creates_a_source_through_the_file_command() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        let deep = Path::new("modules/one/two/three/four/five");
        std::fs::create_dir_all(workspace.join(deep)).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.ensure_ide_explorer(&workspace, window, cx);
                wb.ide_surface
                    .explorer
                    .tree
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .focus_handle()
                    .focus(window, cx);
            });
        });
        window.run_until_parked();
        window.simulate_keystrokes("home right");
        for _ in 0..5 {
            window.simulate_keystrokes("right right");
        }
        window.simulate_keystrokes("right"); // Open but empty: there is no first child yet.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                let explorer = &wb.ide_surface.explorer;
                assert!(matches!(&explorer.selected, Some(Row::Entry(path, EntryKind::Directory)) if path == deep));
                assert!(explorer.folders.get(deep).is_some_and(|folder| folder.entries.is_empty()));
                wb.open_ide_create_entry(EntryKind::Directory, window, cx);
            });
        });
        window.simulate_input("nested");
        window.simulate_keystrokes("enter");
        let created = deep.join("nested");
        assert!(workspace.join(&created).is_dir());
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                let explorer = &wb.ide_surface.explorer;
                assert!(explorer.form.is_none());
                assert!(matches!(&explorer.selected, Some(Row::Entry(path, EntryKind::Directory)) if path == &created));
            });
        });
        window.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-n"
        } else {
            "ctrl-n"
        });
        window.simulate_input("入口.k");
        window.simulate_keystrokes("enter");
        let file = created.join("入口.k");
        assert_eq!(std::fs::read_to_string(workspace.join(&file)).unwrap(), "");
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                assert_eq!(wb.ide_surface.active_file.as_deref(), Some(file.as_path()));
                assert!(
                    wb.ide_surface
                        .explorer
                        .rows
                        .contains_key(&id(&file, "file"))
                );
                wb.refresh_ide_explorer(cx);
            });
        });
        window.run_until_parked();
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                let explorer = &wb.ide_surface.explorer;
                assert!(explorer.expanded.contains(deep));
                assert!(explorer.rows.contains_key(&id(&file, "file")));
            });
        });
    }

    #[::core::prelude::v1::test]
    fn directory_filter_keeps_children_of_matched_folder_visible() {
        let mut folders = BTreeMap::new();
        folders.insert(
            PathBuf::new(),
            Listing {
                entries: vec![
                    ProjectEntry {
                        path: PathBuf::from("src"),
                        label: "src".into(),
                        kind: EntryKind::Directory,
                    },
                    ProjectEntry {
                        path: PathBuf::from("README.md"),
                        label: "README.md".into(),
                        kind: EntryKind::File,
                    },
                ],
                shown: 2,
            },
        );
        folders.insert(
            PathBuf::from("src"),
            Listing {
                entries: vec![
                    ProjectEntry {
                        path: PathBuf::from("src/main.rs"),
                        label: "main.rs".into(),
                        kind: EntryKind::File,
                    },
                    ProjectEntry {
                        path: PathBuf::from("src/lib.rs"),
                        label: "lib.rs".into(),
                        kind: EntryKind::File,
                    },
                ],
                shown: 2,
            },
        );
        let mut expanded = BTreeSet::new();
        expanded.insert(PathBuf::from("src"));
        let mut rows = BTreeMap::new();
        let nodes = directory_nodes(
            Path::new(""),
            &folders,
            &expanded,
            &mut rows,
            UiLocale::Zh,
            IdeIconPack::AtomMaterial,
            &BTreeMap::new(),
            "src",
            hsla(0., 0., 0.5, 1.),
        );
        assert_eq!(nodes.len(), 1, "Only matched folder `src` should appear at root");
        assert_eq!(nodes[0].name.as_ref(), "src");
        assert_eq!(
            nodes[0].children.len(),
            2,
            "Children of a filter-matched folder must remain visible"
        );
        assert!(rows.contains_key(&id(Path::new("src/main.rs"), "file")));
        assert!(rows.contains_key(&id(Path::new("src/lib.rs"), "file")));
    }

    #[::core::prelude::v1::test]
    fn ide_file_explorer_hover_tracks_every_mouse_move_smoothly() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join("nested")).unwrap();
        let names = [
            "alpha.rs",
            "beta.rs",
            "gamma.rs",
            "delta.rs",
            "epsilon.rs",
            "zeta.rs",
        ];
        let big_source = (0..400)
            .map(|i| format!("pub fn item_{i}(x: usize) -> usize {{ x + {i} }}\n"))
            .collect::<String>();
        for name in &names {
            std::fs::write(workspace.join(name), &big_source).unwrap();
        }
        std::fs::write(workspace.join("nested/child.rs"), "pub fn child() {}\n").unwrap();
        let config = WorkbenchConfig {
            workspace_dir: workspace.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.ensure_ide_explorer(&workspace, window, cx);
                wb.open_workspace_code_tab(PathBuf::from("alpha.rs"), cx);
            });
        });
        window.run_until_parked();
        let _ = window.refresh();
        window.run_until_parked();

        // Sweep the pointer vertically down the File Explorer column (x = 120px) and verify
        // every distinct row immediately updates `TreeView::hovered_id()` on mouse move.
        let mut seen = Vec::new();
        for step in 0..14 {
            let y = 115.0 + step as f32 * 25.0;
            window.simulate_mouse_move(point(px(120.), px(y)), None, Modifiers::default());
            window.run_until_parked();
            let hovered = window.read(|cx| {
                view.read(cx)
                    .ide_surface
                    .explorer
                    .tree
                    .as_ref()
                    .and_then(|t| t.read(cx).hovered_id().cloned())
            });
            if let Some(h) = hovered
                && seen.last() != Some(&h)
            {
                seen.push(h);
            }
        }
        assert!(
            seen.len() >= 5,
            "expected mouse sweep across KDE File Explorer to immediately track at least 5 distinct rows, saw {:?}",
            seen
        );
        for name in &names[..4] {
            let expected = id(Path::new(name), "file");
            assert!(
                seen.contains(&expected),
                "expected hovered sequence {:?} to include {name} ({expected})",
                seen
            );
        }

        // Moving horizontally within the same row keeps hover locked cleanly on that row.
        let last_seen = seen.last().cloned().unwrap();
        let stay_y = 115.0 + 6.0 * 25.0;
        window.simulate_mouse_move(point(px(90.), px(stay_y)), None, Modifiers::default());
        window.run_until_parked();
        let first_h = window.read(|cx| {
            view.read(cx)
                .ide_surface
                .explorer
                .tree
                .as_ref()
                .and_then(|t| t.read(cx).hovered_id().cloned())
        });
        assert!(first_h.is_some(), "expected hovered row at y={stay_y}, prev={last_seen}");
        window.simulate_mouse_move(point(px(150.), px(stay_y)), None, Modifiers::default());
        window.run_until_parked();
        let same_h = window.read(|cx| {
            view.read(cx)
                .ide_surface
                .explorer
                .tree
                .as_ref()
                .and_then(|t| t.read(cx).hovered_id().cloned())
        });
        assert_eq!(same_h, first_h);

        // Moving pointer out of the File Explorer into the code editor must immediately clear hover.
        window.simulate_mouse_move(point(px(520.), px(220.)), None, Modifiers::default());
        window.run_until_parked();
        let after_leave = window.read(|cx| {
            view.read(cx)
                .ide_surface
                .explorer
                .tree
                .as_ref()
                .and_then(|t| t.read(cx).hovered_id().cloned())
        });
        assert_eq!(
            after_leave, None,
            "moving cursor out of the File Explorer should immediately clear row hover"
        );
    }
}
