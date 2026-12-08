//! Outline and semantic reference results in the IDE explorer.

use std::{path::Path, sync::Arc, time::Duration};

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};
use lsp_types::SymbolKind;
use url::Url;

use super::{KarWorkbench, language::LanguageState};
use crate::{
    ide_language::Language,
    ide_navigation::{self, NavigationMode, NavigationResults},
    ui_motion::{Tactile, icon_button_sm, primary_button_sm},
    ui_primitives::{FS_META, StudioPalette},
};

#[derive(Default)]
pub(super) struct CodeNavigation {
    pub(super) mode: Option<NavigationMode>,
    state: State,
    task: Option<Task<()>>,
    origin: Option<String>,
}

#[derive(Default)]
enum State {
    #[default]
    NoSource,
    Unavailable,
    NeedsServer(Language),
    WaitingForServer(Language),
    Busy,
    Changed,
    Error(String),
    Results(NavigationResults),
}

impl CodeNavigation {
    pub(super) fn hide(&mut self) {
        self.mode = None;
        self.suspend();
    }

    pub(super) fn suspend(&mut self) {
        self.task = None;
        self.origin = None;
        self.state = match self.mode {
            Some(NavigationMode::References) => State::Changed,
            _ => State::NoSource,
        };
    }
}

impl KarWorkbench {
    pub(super) fn open_code_navigation(&mut self, mode: NavigationMode, cx: &mut Context<Self>) {
        if !self.ide_active() {
            return;
        }
        self.ide_surface.search.hide();
        self.ide_surface.plugins_open = false;
        self.ide_surface.sidebar_hidden = false;
        self.ide_surface.show_changes = false;
        self.ide_surface.navigation.mode = Some(mode);
        self.request_code_navigation(cx);
    }

    pub(super) fn refresh_code_outline(&mut self, cx: &mut Context<Self>) {
        if self.ide_surface.navigation.mode == Some(NavigationMode::Outline) {
            self.request_code_navigation(cx);
        }
    }

    pub(super) fn code_navigation_source_changed(&mut self, cx: &mut Context<Self>) {
        match self.ide_surface.navigation.mode {
            Some(NavigationMode::Outline) => self.request_code_navigation(cx),
            Some(NavigationMode::References)
                if self.ide_active()
                    && matches!(
                        self.ide_surface.navigation.state,
                        State::Busy | State::Results(_)
                    ) =>
            {
                self.ide_surface.navigation.suspend();
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn code_navigation_server_changed(
        &mut self,
        workspace: &Path,
        language: Language,
        cx: &mut Context<Self>,
    ) {
        if !self.ide_active() || self.panel_workspace != workspace {
            return;
        }
        let navigation = &self.ide_surface.navigation;
        let awaiting = matches!(navigation.state, State::NeedsServer(current) | State::WaitingForServer(current) if current == language);
        if (awaiting || navigation.mode == Some(NavigationMode::Outline))
            && self
                .active_source_path()
                .as_deref()
                .and_then(Language::for_path)
                == Some(language)
        {
            self.request_code_navigation(cx);
        }
    }

    fn request_code_navigation(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self
            .ide_surface
            .navigation
            .mode
            .filter(|_| self.ide_active())
        else {
            return;
        };
        self.ide_surface.navigation.task = None;
        self.ide_surface.navigation.origin = None;
        let Some(path) = self.active_source_path() else {
            self.ide_surface.navigation.state = State::NoSource;
            cx.notify();
            return;
        };
        let workspace = self.panel_workspace.clone();
        let key = (workspace.clone(), path.clone());
        let Some(editor) = self.active_focused_source_editor() else {
            return;
        };
        let (source_text, cursor_offset, position) = editor.read_with(cx, |ed, _| {
            (ed.value().to_string(), ed.cursor(), ed.cursor_position())
        });

        let lsp_ready = self
            .language_document(&key)
            .filter(|(c, _)| mode.supported(c));

        // Call Hierarchy & Type Hierarchy always work immediately via LSP + local WorkspaceIndex fallback!
        if lsp_ready.is_none() && mode.supports_local_fallback() {
            let index = self.workspace_index.clone();
            let rel_path = path.clone();
            let overlays: std::collections::HashMap<std::path::PathBuf, Arc<str>> = self
                .source_documents
                .iter()
                .filter(|((ws, _), _)| ws == &workspace)
                .map(|((_, rel), doc)| (rel.clone(), Arc::<str>::from(doc.editor.read(cx).value().to_string())))
                .collect();
            self.ide_surface.navigation.state = State::Busy;
            self.ide_surface.navigation.task = Some(cx.spawn(async move |this, cx| {
                let (origin, results) = cx
                    .background_spawn(async move {
                        ide_navigation::local_hierarchy(
                            mode,
                            &index,
                            &rel_path,
                            &source_text,
                            cursor_offset,
                            position.line as usize,
                            &overlays,
                        )
                    })
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    if wb.ide_surface.navigation.mode != Some(mode) {
                        return;
                    }
                    wb.ide_surface.navigation.origin = origin;
                    wb.ide_surface.navigation.state = State::Results(results);
                    cx.notify();
                });
            }));
            cx.notify();
            return;
        }

        let Some(language) = Language::for_path(&path) else {
            self.ide_surface.navigation.state = State::Unavailable;
            cx.notify();
            return;
        };
        let Some((client, uri)) = self.language_document(&key) else {
            self.ide_surface.navigation.state =
                match self.language_servers.get(&(workspace, language)) {
                    Some(LanguageState::Starting | LanguageState::Stopping) => {
                        State::WaitingForServer(language)
                    }
                    _ => State::NeedsServer(language),
                };
            cx.notify();
            return;
        };
        if !mode.supported(&client) {
            self.ide_surface.navigation.state = State::Unavailable;
            cx.notify();
            return;
        }
        let filename = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        self.ide_surface.navigation.origin = Some(match mode {
            NavigationMode::Outline => filename.into_owned(),
            _ => format!(
                "{filename}:{}:{}",
                position.line + 1,
                position.character + 1
            ),
        });
        let source = Arc::<str>::from(source_text);
        let mut documents = vec![(uri.clone(), source)];
        if mode == NavigationMode::References {
            documents.extend(
                self.ide_search_overlays(&workspace, cx)
                    .into_iter()
                    .filter_map(|(file, text)| {
                        if file == path || Language::for_path(&file) != Some(language) {
                            return None;
                        }
                        Some((Url::from_file_path(workspace.join(file)).ok()?, text))
                    }),
            );
        }
        self.ide_surface.navigation.state = State::Busy;
        let executor = cx.background_executor().clone();
        self.ide_surface.navigation.task = Some(cx.spawn(async move |this, cx| {
            if mode == NavigationMode::Outline {
                executor.timer(Duration::from_millis(120)).await;
            }
            let result = executor
                .spawn(ide_navigation::navigate(
                    mode, client, workspace, path, uri, position, documents,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ide_surface.navigation.state = match result {
                    Ok(results) => State::Results(results),
                    Err(error) => State::Error(error.to_string()),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn render_code_navigation(
        &self,
        width: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let navigation = &self.ide_surface.navigation;
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .px(px(7.))
            .h(px(37.))
            .flex_none()
            .overflow_hidden();
        for (mode, id, label, icon) in [
            (
                NavigationMode::Outline,
                "ide-outline-tab",
                loc.pick("大纲", "Outline"),
                ProIcon::List,
            ),
            (
                NavigationMode::References,
                "ide-references-tab",
                loc.pick("引用", "Refs"),
                ProIcon::Link,
            ),
            (
                NavigationMode::CallHierarchyIncoming,
                "ide-callers-tab",
                loc.pick("调用方", "Callers"),
                ProIcon::ArrowLeft,
            ),
            (
                NavigationMode::CallHierarchyOutgoing,
                "ide-callees-tab",
                loc.pick("被调方", "Callees"),
                ProIcon::ArrowRight,
            ),
            (
                NavigationMode::TypeHierarchy,
                "ide-types-tab",
                loc.pick("类型层级", "Types"),
                ProIcon::Grid,
            ),
        ] {
            header = header.child(
                Tactile::ghost(id, s)
                    .h(px(24.))
                    .px(px(5.))
                    .text_size(px(11.))
                    .lit(navigation.mode == Some(mode))
                    .aria(label)
                    .tip(label)
                    .when(width >= 295., |button| button.child(label))
                    .when(width < 295., |button| {
                        button.child(pro_icon(icon, 12., s.text))
                    })
                    .on_press(cx, move |this, _, cx| this.open_code_navigation(mode, cx)),
            );
        }
        let mut body = div()
            .id("ide-navigation-results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(5.))
            .pb(px(7.));
        let status = match &navigation.state {
            State::NoSource => loc
                .pick("先打开一个源文件", "Open a source file first")
                .to_owned(),
            State::Unavailable => loc
                .pick(
                    "当前语言服务没有提供此导航",
                    "This navigation is unavailable for the current language",
                )
                .to_owned(),
            State::NeedsServer(_) => loc
                .pick(
                    "启用当前文件的语言服务",
                    "Enable the language server for this file",
                )
                .to_owned(),
            State::WaitingForServer(_) => loc
                .pick("正在等待语言服务…", "Waiting for the language server…")
                .to_owned(),
            State::Busy => loc
                .pick(
                    "正在读取语言服务器结果…",
                    "Reading language server results…",
                )
                .to_owned(),
            State::Changed => loc
                .pick(
                    "点击「查找引用」更新结果",
                    "Choose Find references to refresh results",
                )
                .to_owned(),
            State::Error(error) => error.clone(),
            State::Results(results) if results.items.is_empty() => loc
                .pick("未找到项目内位置", "No locations in this project")
                .to_owned(),
            State::Results(results) => match navigation.mode {
                Some(NavigationMode::Outline) => navigation.origin.clone().unwrap_or_default(),
                Some(NavigationMode::CallHierarchyIncoming) => {
                    format!("{} {}", results.items.len(), loc.pick("处调用方", "incoming callers"))
                }
                Some(NavigationMode::CallHierarchyOutgoing) => {
                    format!("{} {}", results.items.len(), loc.pick("处被调方", "outgoing callees"))
                }
                Some(NavigationMode::TypeHierarchy) => {
                    format!("{} {}", results.items.len(), loc.pick("个相关类型", "related types"))
                }
                _ => {
                    let count = results.items.len();
                    format!(
                        "{count} {}",
                        loc.pick("处引用和声明", "references and declarations")
                    )
                }
            },
        };
        body = body.child(
            div()
                .px(px(5.))
                .py(px(5.))
                .text_size(px(FS_META))
                .text_color(if matches!(navigation.state, State::Error(_)) {
                    s.pro.red_ink
                } else {
                    s.muted
                })
                .child(status),
        );
        if navigation.mode == Some(NavigationMode::References)
            && let Some(origin) = &navigation.origin
        {
            body = body.child(
                div()
                    .px(px(5.))
                    .pb(px(5.))
                    .truncate()
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(origin.clone()),
            );
        }
        match &navigation.state {
            State::NeedsServer(language) => {
                let language = *language;
                body = body.child(
                    div().px(px(5.)).py(px(3.)).child(
                        primary_button_sm(
                            "ide-navigation-enable-server",
                            loc.pick("启用语言服务", "Enable language server"),
                            s,
                        )
                        .on_press(cx, move |this, _, cx| {
                            this.toggle_language(language, cx);
                            this.request_code_navigation(cx);
                        }),
                    ),
                );
            }
            State::Results(results) => {
                let mut last_file = None;
                for (index, item) in results.items.iter().enumerate() {
                    let path = item.location.path.as_path();
                    if navigation.mode == Some(NavigationMode::References)
                        && last_file != Some(path)
                    {
                        body = body.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(5.))
                                .py(px(5.))
                                .text_color(s.text)
                                .text_size(px(FS_META))
                                .child(pro_icon(ProIcon::PageDoc, 12., s.muted))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(path.display().to_string()),
                                ),
                        );
                        last_file = Some(path);
                    }
                    let location = item.location.clone();
                    let row = location.line + 1;
                    let column = location.column + 1;
                    let position = if item.kind.is_some() {
                        row.to_string()
                    } else {
                        format!("{row}:{column}")
                    };
                    let tooltip = format!("{} · {}:{row}:{column}", item.label, path.display());
                    body = body.child(
                        Tactile::ghost(("ide-navigation-item", index), s)
                            .w_full()
                            .h(px(27.))
                            .pl(px(5. + item.depth.min(5) as f32 * 8.))
                            .pr(px(5.))
                            .gap(px(5.))
                            .justify_start()
                            .text_size(px(FS_META))
                            .aria(tooltip.clone())
                            .tip(tooltip)
                            .when_some(item.kind, |row, kind| {
                                row.child(pro_icon(symbol_icon(kind), 12., s.primary))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(item.label.clone()),
                            )
                            .child(div().flex_none().text_color(s.muted).child(position))
                            .on_press(cx, move |this, window, cx| {
                                this.open_source_at(location.clone(), window, cx)
                            }),
                    );
                }
                if results.external > 0 || results.truncated {
                    let warning = match (results.external > 0, results.truncated) {
                        (true, true) => loc.pick(
                            "列表已截断，工作区外的位置已略过。",
                            "Results are limited to the first locations in this workspace.",
                        ),
                        (true, false) => loc.pick(
                            "已略过工作区外的位置。",
                            "Locations outside this workspace are omitted.",
                        ),
                        _ => loc.pick("列表已截断。", "Result limit reached."),
                    };
                    body = body.child(
                        div()
                            .px(px(5.))
                            .py(px(6.))
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(warning),
                    );
                }
            }
            _ => {}
        }
        div()
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(s.stage)
            .border_r_1()
            .border_color(s.line_soft)
            .child(
                header.child(div().flex_1().min_w_0()).child(
                    icon_button_sm(
                        "ide-navigation-close",
                        ProIcon::Close,
                        loc.pick("关闭代码导航", "Close code navigation"),
                        s,
                    )
                    .on_press(cx, |this, _, cx| this.open_ide_file_view(cx)),
                ),
            )
            .child(body)
            .into_any_element()
    }
}

fn symbol_icon(kind: SymbolKind) -> ProIcon {
    match kind {
        SymbolKind::FUNCTION | SymbolKind::METHOD | SymbolKind::CONSTRUCTOR => ProIcon::Code,
        SymbolKind::MODULE | SymbolKind::NAMESPACE | SymbolKind::PACKAGE => ProIcon::Folder,
        SymbolKind::STRUCT | SymbolKind::CLASS | SymbolKind::INTERFACE | SymbolKind::ENUM => {
            ProIcon::Grid
        }
        _ => ProIcon::PageDoc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prefs::DesktopMode, studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn shift_f12_opens_references_for_the_current_source_in_ide_mode() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let source = "fn main() {}\n";
        std::fs::write(workspace.join("main.k"), source).unwrap();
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
                wb.prefs.ide_auto_start_lsp = false;
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                let mut preview =
                    workspace_preview(&workspace, "main.k".into(), source.into(), false);
                preview.editable = true;
                wb.workspace_file_loaded(Path::new("main.k"), preview, wb.desktop_mode, window, cx);
            });
        });
        window.simulate_keystrokes("shift-f12");
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert_eq!(
                    wb.ide_surface.navigation.mode,
                    Some(NavigationMode::References)
                );
                assert!(matches!(
                    wb.ide_surface.navigation.state,
                    State::NeedsServer(Language::K)
                ));
                wb.open_ide_search(window, cx);
                assert!(wb.ide_surface.navigation.mode.is_none());
                assert!(wb.ide_surface.search.visible);
            });
        });
    }
}
