//! The IDE tree loads each directory on demand and keeps its state during refresh.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use gpui::{prelude::*, *};
use kui::{
    components::tree_view::{
        TreeActivated, TreeExpansionChanged, TreeNode, TreeSelected, TreeView,
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        pro_icons::ProIcon,
    },
};
use uuid::Uuid;

use super::KarWorkbench;
use crate::{
    ide_files::{self, EntryKind, ProjectEntry},
    ui_motion::{icon_button_sm, primary_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, UiLocale},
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
    pub(super) form: Option<NewEntry>,
    input: Option<Entity<Editor>>,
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
    busy: bool,
    error: Option<String>,
}

fn id(path: &Path, prefix: &str) -> SharedString {
    format!(
        "{prefix}:{}",
        URL_SAFE_NO_PAD.encode(path.as_os_str().as_encoded_bytes())
    )
    .into()
}

fn directory_nodes(
    path: &Path,
    folders: &BTreeMap<PathBuf, Listing>,
    expanded: &BTreeSet<PathBuf>,
    rows: &mut BTreeMap<SharedString, Row>,
    loc: UiLocale,
) -> Vec<TreeNode> {
    let Some(listing) = folders.get(path) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for item in listing.entries.iter().take(listing.shown) {
        let key = id(&item.path, "file");
        rows.insert(key.clone(), Row::Entry(item.path.clone(), item.kind));
        let children = if item.kind == EntryKind::Directory && expanded.contains(&item.path) {
            directory_nodes(&item.path, folders, expanded, rows, loc)
        } else {
            Vec::new()
        };
        let node = TreeNode::new(key, item.label.clone(), children);
        nodes.push(if item.kind == EntryKind::Directory {
            node.folder()
        } else {
            node
        });
    }
    if listing.shown < listing.entries.len() {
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

impl KarWorkbench {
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
        let tree = cx.new(|cx| TreeView::new(Vec::new(), cx).embedded());
        cx.subscribe_in(&tree, window, |wb, _, event: &TreeSelected, _, _| {
            wb.ide_surface.explorer.selected = wb.ide_surface.explorer.rows.get(&event.0).cloned();
        })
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

    pub(super) fn refresh_ide_explorer(&mut self, cx: &mut Context<Self>) {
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

    fn update_ide_explorer_tree(&mut self, cx: &mut Context<Self>) {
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
        let mut rows = BTreeMap::new();
        let nodes = directory_nodes(
            Path::new(""),
            &explorer.folders,
            &explorer.expanded,
            &mut rows,
            self.ui_locale,
        );
        explorer.rows = rows;
        if let Some(tree) = &explorer.tree {
            tree.update(cx, |tree, cx| {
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
        let explorer = &self.ide_surface.explorer;
        let selected = explorer.selected.as_ref().filter(|row| {
            let key = match row {
                Row::Entry(path, _) => id(path, "file"),
                Row::More(path) => id(path, "more"),
            };
            explorer.rows.contains_key(&key)
        });
        let directory = match selected {
            Some(Row::Entry(path, EntryKind::Directory) | Row::More(path)) => path.clone(),
            Some(Row::Entry(path, EntryKind::File)) => {
                path.parent().unwrap_or(Path::new("")).to_owned()
            }
            None => self
                .active_source_path()
                .and_then(|path| path.parent().map(Path::to_owned))
                .unwrap_or_default(),
        };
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
                input.set_value("", window, cx);
                input.focus(window, cx);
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
        let explorer = &mut self.ide_surface.explorer;
        let (Some(form), Some(input)) = (&mut explorer.form, &explorer.input) else {
            return;
        };
        let name = input.read(cx).value().to_owned();
        if form.busy || name.trim().is_empty() {
            return;
        }
        form.busy = true;
        form.error = None;
        input.update(cx, |editor, cx| {
            editor.disabled = true;
            cx.notify();
        });
        let workspace = form.workspace.clone();
        let parent = form.directory.clone();
        let kind = form.kind;
        let event = form.id;
        let root = workspace.clone();
        let directory = parent.clone();
        let create =
            cx.background_spawn(
                async move { ide_files::create_entry(&root, &directory, &name, kind) },
            );
        cx.spawn_in(window, async move |this, cx| {
            let done = create.await;
            let _ = this.update_in(cx, |wb, window, cx| {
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
        let header = div()
            .h(px(36.))
            .flex_none()
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(loc.pick("项目文件", "Project files")),
            )
            .child(
                icon_button_sm(
                    "ide-new-file",
                    ProIcon::NewChat,
                    loc.pick("新建文件", "New file"),
                    s,
                )
                .disabled(!valid)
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
                .disabled(!valid)
                .on_press(cx, |wb, window, cx| {
                    wb.open_ide_create_entry(EntryKind::Directory, window, cx)
                }),
            )
            .child(
                icon_button_sm(
                    "ide-refresh-tree",
                    ProIcon::Refresh,
                    loc.pick("刷新文件", "Refresh files"),
                    s,
                )
                .disabled(!valid)
                .on_press(cx, |wb, _, cx| wb.refresh_ide_files(cx)),
            );
        let mut column = div()
            .w(px(wide))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(s.stage)
            .border_r_1()
            .border_color(s.line_soft)
            .child(header);
        if valid {
            column = column.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .flex_none()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(project.to_owned()),
            );
            if explorer
                .folders
                .get(Path::new(""))
                .is_some_and(|root| root.entries.is_empty())
            {
                column = column.child(
                    div()
                        .px(px(10.))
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
                        .overflow_y_scroll()
                        .child(tree.clone()),
                );
            }
        }
        column.into_any_element()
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
        let title = match form.kind {
            EntryKind::File => loc.pick("新建文件", "New file"),
            EntryKind::Directory => loc.pick("新建文件夹", "New folder"),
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
                    .min_h(px(31.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .bg(s.surface)
                    .border_1()
                    .border_color(s.line_strong)
                    .rounded(px(6.))
                    .child(input.clone()),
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
                        primary_button_sm(
                            "ide-create-confirm",
                            if busy {
                                loc.pick("正在创建…", "Creating…")
                            } else {
                                loc.pick("创建", "Create")
                            },
                            s,
                        )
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
}
