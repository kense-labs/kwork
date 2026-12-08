//! Local IDE editor layout, saved independently for each project.

use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use cap_std::{ambient_authority, fs::Dir};
use gpui::{App, Context, Window};
use serde::{Deserialize, Serialize};

use super::{KarWorkbench, build_tasks::SourceLocation};
use crate::{ide_files::relocated, studio_hub::project_id_for_path};

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Cursor {
    line: usize,
    column: usize,
}

#[derive(Clone, Deserialize, Serialize)]
struct SavedSplit {
    vertical: bool,
    ratio: f32,
    secondary_file: Option<PathBuf>,
    #[serde(default)]
    secondary_tabs: Vec<PathBuf>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Session {
    tabs: Vec<PathBuf>,
    active: Option<PathBuf>,
    cursor: Option<Cursor>,
    split: Option<SavedSplit>,
}

impl Session {
    fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        file.persist(path)?;
        Ok(())
    }

    fn keep_existing_files(&mut self, root: &Path) {
        let directory = Dir::open_ambient_dir(root, ambient_authority()).ok();
        let mut seen = BTreeSet::new();
        self.tabs.retain(|path| {
            session_path(path)
                && seen.insert(path.clone())
                && directory
                    .as_ref()
                    .and_then(|directory| directory.metadata(path).ok())
                    .is_some_and(|metadata| metadata.is_file())
        });
        if self
            .active
            .as_ref()
            .is_some_and(|path| !self.tabs.contains(path))
        {
            self.active = None;
            self.cursor = None;
        }
    }
}

fn session_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.to_str().is_some()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn sort_tabs(tabs: &mut [PathBuf], requested_order: &[PathBuf]) {
    if !requested_order.is_empty() {
        tabs.sort_by_cached_key(|path| {
            requested_order
                .iter()
                .position(|requested| path == requested)
                .unwrap_or(usize::MAX)
        });
    }
}

impl KarWorkbench {
    fn ide_session_path(&self, workspace: &Path) -> PathBuf {
        self.config
            .chat_dir
            .join("ide_sessions")
            .join(format!("{}.json", project_id_for_path(workspace)))
    }

    pub(super) fn checkpoint_ide_session(&self, cx: &App) {
        if !self.ide_active() || !self.panel_workspace.is_dir() {
            return;
        }
        let mut tabs = self.code_tab_order.clone();
        for path in &self.ide_surface.restoring_tabs {
            if self.pending_ide_read(path) && !tabs.contains(path) {
                tabs.push(path.clone());
            }
        }
        let active = self.ide_surface.active_file.clone().filter(|path| {
            session_path(path) && (tabs.contains(path) || self.pending_ide_read(path))
        });
        if let Some(path) = &active
            && !tabs.contains(path)
        {
            tabs.push(path.clone());
        }
        tabs.retain(|path| session_path(path));
        sort_tabs(&mut tabs, &self.ide_surface.restoring_tabs);
        let cursor = active.as_deref().and_then(|path| {
            self.source_editor(path)
                .map(|editor| {
                    let position = editor.read(cx).cursor_position();
                    Cursor {
                        line: position.line as usize,
                        column: position.character as usize,
                    }
                })
                .or_else(|| {
                    let position = self
                        .pending_source_navigation
                        .as_ref()
                        .filter(|position| position.path == path && position.utf16_column)?;
                    Some(Cursor {
                        line: position.line,
                        column: position.column,
                    })
                })
        });
        let split = self.ide_surface.split.as_ref().map(|sp| SavedSplit {
            vertical: sp.direction == super::ide_surface::IdeSplitDirection::Vertical,
            ratio: sp.ratio,
            secondary_file: sp.secondary_file.clone().filter(|p| session_path(p)),
            secondary_tabs: sp
                .secondary_tabs
                .iter()
                .filter(|p| session_path(p))
                .cloned()
                .collect(),
        });
        let path = self.ide_session_path(&self.panel_workspace);
        if let Err(error) = (Session {
            tabs,
            active,
            cursor,
            split,
        })
        .save(&path)
        {
            log::warn!("Could not save the IDE session: {error}");
        }
    }

    pub(super) fn restore_ide_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut session) = Session::load(&self.ide_session_path(&self.panel_workspace)) else {
            return;
        };
        session.keep_existing_files(&self.panel_workspace);
        let saved_split = session.split.take();
        let active = session.active.or_else(|| session.tabs.last().cloned());
        self.ide_surface.restoring_tabs = session.tabs;
        self.sort_restored_ide_tabs();
        for path in self.ide_surface.restoring_tabs.clone() {
            if !self.open_code_tabs.contains_key(&path) {
                self.request_restored_source(path);
            }
        }
        if let Some(sp) = saved_split {
            let valid_sec_tabs: Vec<PathBuf> = sp
                .secondary_tabs
                .into_iter()
                .filter(|p| session_path(p) && self.panel_workspace.join(p).is_file())
                .collect();
            let sec_file = sp
                .secondary_file
                .filter(|p| session_path(p) && self.panel_workspace.join(p).is_file())
                .or_else(|| valid_sec_tabs.last().cloned());
            if let Some(sec_path) = sec_file {
                for p in &valid_sec_tabs {
                    if !self.open_code_tabs.contains_key(p) {
                        self.request_restored_source(p.clone());
                    }
                }
                if !self.open_code_tabs.contains_key(&sec_path) {
                    self.request_restored_source(sec_path.clone());
                }
                self.ide_surface.split = Some(super::ide_surface::IdeSplitState {
                    direction: if sp.vertical {
                        super::ide_surface::IdeSplitDirection::Vertical
                    } else {
                        super::ide_surface::IdeSplitDirection::Horizontal
                    },
                    secondary_file: Some(sec_path),
                    secondary_tabs: valid_sec_tabs,
                    ratio: sp.ratio.clamp(0.22, 0.78),
                    active_pane: super::ide_surface::IdeSplitFocus::Primary,
                });
            }
        }
        let Some(active) = active else {
            return;
        };
        self.reveal_restored_ide_file(&active, window, cx);
        if self.open_code_tabs.contains_key(&active) {
            self.open_workspace_code_tab(active.clone(), cx);
            self.place_source_cursor(&active, window, cx);
        } else {
            self.ide_surface.active_file = Some(active.clone());
            self.pending_source_navigation = session.cursor.map(|cursor| SourceLocation {
                path: active,
                line: cursor.line,
                column: cursor.column,
                utf16_column: true,
            });
        }
    }

    pub(super) fn sort_restored_ide_tabs(&mut self) {
        sort_tabs(&mut self.code_tab_order, &self.ide_surface.restoring_tabs);
    }

    pub(super) fn forget_ide_session_tab(&mut self, path: &Path) {
        self.ide_surface.restoring_tabs.retain(|tab| tab != path);
    }

    pub(super) fn relocate_ide_session(&mut self, workspace: &Path, old: &Path, new: &Path) {
        if self.panel_workspace == workspace {
            for path in &mut self.ide_surface.restoring_tabs {
                if let Some(destination) = relocated(path, old, new) {
                    *path = destination;
                }
            }
        }
        let path = self.ide_session_path(workspace);
        let Some(mut session) = Session::load(&path) else {
            return;
        };
        let mut moved = false;
        for tab in session.tabs.iter_mut().chain(session.active.iter_mut()) {
            if let Some(destination) = relocated(tab, old, new) {
                *tab = destination;
                moved = true;
            }
        }
        if let Some(ref mut sp) = session.split {
            for tab in sp.secondary_tabs.iter_mut().chain(sp.secondary_file.iter_mut()) {
                if let Some(destination) = relocated(tab, old, new) {
                    *tab = destination;
                    moved = true;
                }
            }
        }
        if moved && let Err(error) = session.save(&path) {
            log::warn!("Could not update the IDE session after rename: {error}");
        }
    }
}
