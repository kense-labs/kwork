//! Preview and apply semantic renames to local IDE drafts.

use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use gpui::{prelude::*, *};
use gpui_kit::component::input::RopeExt;
use kui::primitives::editor::{EditEvent, Editor, InputMode};
use lsp_types::Position;

use super::KarWorkbench;
use crate::{
    ide_language::Language,
    ide_refactor::{RenameFile, RenameRequest, build_unified_diff_preview, verify_unopened},
    kar_bridge::KarCommand,
    ui_motion::{Tactile, primary_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, mono_font},
};

#[derive(Default)]
pub(super) struct SymbolRename {
    editor: Option<Entity<Editor>>,
    origin: Option<Origin>,
    phase: Phase,
    excluded_files: BTreeSet<PathBuf>,
    task: Option<Task<()>>,
}

struct Origin {
    workspace: PathBuf,
    path: PathBuf,
    position: Position,
    text: Arc<str>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Editing,
    Loading,
    Ready(Vec<RenameFile>),
    Applying,
    Error(String),
}

impl SymbolRename {
    pub(super) fn is_open(&self) -> bool {
        self.origin.is_some()
    }

    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|e| e.read(cx).is_composing())
    }

    pub(super) fn reset(&mut self) {
        self.origin = None;
        self.clear_preview();
    }

    fn clear_preview(&mut self) {
        self.task = None;
        self.excluded_files.clear();
        self.phase = Phase::Editing;
    }
}

impl KarWorkbench {
    pub(crate) fn ide_format_available(&self, path: &std::path::Path) -> bool {
        self.ide_active()
            && self
                .language_document(&(self.panel_workspace.clone(), path.to_owned()))
                .is_some_and(|(client, _)| client.formatting)
    }

    pub(crate) fn format_ide_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_active() {
            return;
        }
        let Some(path) = self.active_source_path() else {
            return;
        };
        let loc = self.ui_locale;
        let workspace = self.panel_workspace.clone();
        let Some((client, uri)) = self.language_document(&(workspace.clone(), path.clone())) else {
            self.notify_toast(
                loc.pick(
                    "请先为当前文件启用本机语言服务。",
                    "Enable the local language server for this file first.",
                ),
                cx,
            );
            return;
        };
        if !client.formatting {
            self.notify_toast(
                loc.pick(
                    "当前语言服务的文档格式化不可用。",
                    "Document formatting is unavailable with the current language server.",
                ),
                cx,
            );
            return;
        }
        if self.source_is_saving(&path) {
            self.notify_toast(loc.pick("文件正在保存。", "The file is being saved."), cx);
            return;
        }
        let Some(editor) = self.source_editor(&path) else {
            return;
        };
        let before = Arc::<str>::from(editor.read(cx).text().to_string());
        let target = editor.entity_id();
        let original = before.clone();
        let origin = path.clone();
        let result = cx.background_spawn(async move {
            crate::ide_refactor::format_document(client, &origin, uri, original).await
        });
        self.ide_surface.formatting = Some(cx.spawn_in(window, async move |this, cx| {
            let formatted = result.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.ide_active() || this.panel_workspace != workspace {
                    return;
                }
                let Some(editor) = this
                    .source_editor(&path)
                    .filter(|editor| editor.entity_id() == target)
                else {
                    return;
                };
                if this.source_is_saving(&path)
                    || !editor.read(cx).text().bytes().eq(before.bytes())
                {
                    this.notify_toast(
                        loc.pick(
                            "源码已变化。请重新执行格式化。",
                            "The source changed. Run formatting again.",
                        ),
                        cx,
                    );
                    return;
                }
                match formatted {
                    Ok(formatted) if formatted != &*before => {
                        let focused = this.active_source_path().as_ref() == Some(&path);
                        editor.update(cx, |editor, cx| {
                            let previous = editor.cursor_position();
                            editor.replace_all(formatted, window, cx);
                            if focused {
                                let line = (previous.line as usize)
                                    .min(editor.text().lines_len().saturating_sub(1));
                                let length = editor
                                    .text()
                                    .slice_line(line)
                                    .chars()
                                    .take_while(|ch| !matches!(ch, '\r' | '\n'))
                                    .map(char::len_utf16)
                                    .sum::<usize>();
                                editor.set_cursor_position(
                                    Position::new(
                                        line as u32,
                                        previous.character.min(length as u32),
                                    ),
                                    window,
                                    cx,
                                );
                            }
                        });
                        this.notify_toast(loc.pick("已格式化文档。", "Document formatted."), cx);
                    }
                    Ok(_) => this.notify_toast(
                        loc.pick("文档格式已符合要求。", "The document is already formatted."),
                        cx,
                    ),
                    Err(error) => this.notify_warning(error.to_string(), cx),
                }
            });
        }));
    }

    pub(super) fn open_symbol_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ide_active() || self.ide_surface.rename.is_open() {
            return;
        }
        let Some(path) = self.active_source_path() else {
            return;
        };
        let workspace = self.panel_workspace.clone();
        let key = (workspace.clone(), path.clone());
        let loc = self.ui_locale;
        let Some((client, uri)) = self.language_document(&key) else {
            self.notify_toast(
                loc.pick(
                    "请先为当前文件启用本机语言服务。",
                    "Enable the local language server for this file first.",
                ),
                cx,
            );
            return;
        };
        if !client.rename {
            self.notify_toast(
                loc.pick(
                    "当前语言服务的符号重命名不可用。",
                    "Symbol rename is unavailable with the current language server.",
                ),
                cx,
            );
            return;
        }
        let Some(source_entity) = self.active_focused_source_editor() else {
            return;
        };
        self.close_all_overlays(cx);
        let (pos, raw_text, offset) = source_entity.read_with(cx, |s, _| {
            (s.cursor_position(), s.text().to_string(), s.cursor())
        });
        let local_word = crate::ide_index::identifier_at(&raw_text, offset)
            .map(|(_, w)| w)
            .unwrap_or_default();
        let origin_text: Arc<str> = Arc::from(raw_text);
        let origin = Origin {
            workspace,
            path,
            position: pos,
            text: origin_text.clone(),
        };
        if self.ide_surface.rename.editor.is_none() {
            let label = loc.pick("新的符号名称", "New symbol name");
            let input = cx.new(|cx| {
                let mut editor = Editor::new(label, InputMode::Single, window, cx);
                editor.font_size = FS_UI;
                editor
            });
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &EditEvent, window, cx| match event {
                    EditEvent::Changed => {
                        this.ide_surface.rename.clear_preview();
                        cx.notify();
                    }
                    EditEvent::Submitted => this.preview_symbol_rename(cx),
                    EditEvent::Escape => this.close_symbol_rename(window, cx),
                    _ => {}
                },
            )
            .detach();
            self.ide_surface.rename.editor = Some(input);
        }
        self.ide_surface.rename.origin = Some(origin);
        self.ide_surface.rename.clear_preview();
        if let Some(input) = &self.ide_surface.rename.editor {
            input.update(cx, |editor, cx| {
                editor.set_value(local_word.clone(), window, cx);
                editor.set_label(loc.pick("新的符号名称", "New symbol name"));
                editor.set_placeholder(loc.pick("输入新名称", "Enter a new name"));
                editor.focus(window, cx);
            });
            // Refine pre-filled name with LSP prepareRename if supported.
            if client.prepare_rename {
                let input_weak = input.downgrade();
                let initial = local_word;
                cx.spawn_in(window, async move |_, cx| {
                    let prepared = cx
                        .background_spawn(async move {
                            crate::ide_refactor::prepare_rename_placeholder(
                                client,
                                uri,
                                origin_text,
                                pos,
                            )
                            .await
                        })
                        .await;
                    if let Some(ph) = prepared
                        && ph != initial
                    {
                        let _ = input_weak.update_in(cx, |ed, window, cx| {
                            if ed.value() == initial {
                                ed.set_value(ph, window, cx);
                            }
                        });
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub(super) fn close_symbol_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ide_surface.rename.reset();
        if let Some(path) = self.active_source_path() {
            self.focus_source_editor(&path, window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn preview_symbol_rename(&mut self, cx: &mut Context<Self>) {
        let rename = &self.ide_surface.rename;
        if matches!(rename.phase, Phase::Loading | Phase::Applying) {
            return;
        }
        let (Some(origin), Some(input)) = (&rename.origin, &rename.editor) else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() || origin.workspace != self.panel_workspace {
            return;
        }
        let key = (origin.workspace.clone(), origin.path.clone());
        let Some((client, uri)) = self.language_document(&key) else {
            self.report_rename_error(
                self.ui_locale
                    .pick("语言服务已停止。", "The language server has stopped.")
                    .to_owned(),
                cx,
            );
            return;
        };
        let Some(source) = self.source_editor(&origin.path) else {
            return;
        };
        if !source.read(cx).text().bytes().eq(origin.text.bytes()) {
            self.report_rename_error(
                self.ui_locale
                    .pick(
                        "当前源码已变化。请关闭并重新发起重命名。",
                        "The source changed. Close and start the rename again.",
                    )
                    .to_owned(),
                cx,
            );
            return;
        }
        let language = Language::for_path(&origin.path);
        let open = self
            .source_documents
            .iter()
            .filter(|((workspace, path), _)| {
                workspace == &origin.workspace && Language::for_path(path) == language
            })
            .map(|((_, path), doc)| {
                (
                    path.clone(),
                    Arc::from(doc.editor.read(cx).text().to_string()),
                )
            })
            .collect();
        let request = RenameRequest {
            workspace: origin.workspace.clone(),
            client,
            uri,
            position: origin.position,
            name,
            open,
        };
        let (reply, receive) = tokio::sync::oneshot::channel();
        self.ide_surface.rename.phase = Phase::Loading;
        self.bridge
            .send(KarCommand::PreviewSourceRename { request, reply });
        self.ide_surface.rename.task = Some(cx.spawn(async move |this, cx| {
            let result = receive
                .await
                .unwrap_or_else(|_| Err("Rename preview could not finish".to_owned()));
            let _ = this.update(cx, |this, cx| {
                this.ide_surface.rename.phase = match result {
                    Ok(files) => Phase::Ready(files),
                    Err(error) => Phase::Error(error),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn apply_symbol_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rename = &mut self.ide_surface.rename;
        let Some(origin) = &rename.origin else { return };
        if !matches!(rename.phase, Phase::Ready(_)) {
            return;
        }
        let has_selected = matches!(
            &rename.phase,
            Phase::Ready(all_files) if all_files.iter().any(|f| !rename.excluded_files.contains(&f.path))
        );
        if !has_selected {
            self.notify_warning(
                self.ui_locale
                    .pick("请至少勾选一个要修改的文件。", "Select at least one file to apply."),
                cx,
            );
            return;
        }
        let Phase::Ready(all_files) = std::mem::replace(&mut rename.phase, Phase::Applying) else {
            return;
        };
        let files: Vec<RenameFile> = all_files
            .into_iter()
            .filter(|f| !rename.excluded_files.contains(&f.path))
            .collect();
        let workspace = origin.workspace.clone();
        let checked_workspace = workspace.clone();
        let verified = cx.background_spawn(async move {
            verify_unopened(&checked_workspace, &files).map(|()| files)
        });
        rename.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = verified.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let count = result
                    .and_then(|files| this.apply_rename_drafts(&workspace, files, window, cx));
                match count {
                    Ok(count) => {
                        if let Some(task) = this.ide_surface.rename.task.take() {
                            task.detach();
                        }
                        this.close_symbol_rename(window, cx);
                        let message = match this.ui_locale {
                            crate::ui_primitives::UiLocale::Zh => {
                                format!("已修改 {count} 个草稿文件")
                            }
                            crate::ui_primitives::UiLocale::En => {
                                format!("Updated drafts in {count} files")
                            }
                        };
                        this.notify_toast(message, cx);
                    }
                    Err(error) => this.report_rename_error(error.to_string(), cx),
                }
            });
        }));
        cx.notify();
    }

    fn report_rename_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.ide_surface.rename.phase = Phase::Error(error);
        cx.notify();
    }

    pub(super) fn render_symbol_rename(
        &self,
        width: f32,
        height: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rename = &self.ide_surface.rename;
        let Some(origin) = &rename.origin else {
            return div().into_any_element();
        };
        let loc = self.ui_locale;
        let busy = matches!(rename.phase, Phase::Loading | Phase::Applying);
        let valid_name = rename
            .editor
            .as_ref()
            .is_some_and(|editor| !editor.read(cx).value().trim().is_empty());
        let preview_ready = matches!(
            &rename.phase,
            Phase::Ready(files) if files.iter().any(|f| !rename.excluded_files.contains(&f.path))
        );
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(loc.pick("重命名符号", "Rename symbol")),
            )
            .child(
                div()
                    .text_color(s.muted)
                    .text_size(px(FS_META))
                    .truncate()
                    .child(format!(
                        "{}:{}:{}",
                        origin.path.display(),
                        origin.position.line + 1,
                        origin.position.character + 1
                    )),
            )
            .when_some(rename.editor.as_ref(), |content, editor| {
                content.child(
                    div()
                        .bg(s.surface)
                        .border_1()
                        .border_color(s.line_strong)
                        .rounded(px(6.))
                        .px(px(8.))
                        .h(px(31.))
                        .flex()
                        .items_center()
                        .child(div().flex_1().min_w_0().h_full().child(editor.clone())),
                )
            });
        match &rename.phase {
            Phase::Ready(files) => {
                let count = files.iter().map(|file| file.rows.len()).sum::<usize>();
                let label = match loc {
                    crate::ui_primitives::UiLocale::Zh => {
                        format!("{} 个文件 · {count} 处改动", files.len())
                    }
                    crate::ui_primitives::UiLocale::En => {
                        format!("{} files · {count} changes", files.len())
                    }
                };
                let mut list = div()
                    .id("rename-preview-list")
                    .max_h(px((height - 294.).clamp(64., 320.)))
                    .overflow_y_scroll()
                    .text_size(px(FS_META))
                    .flex()
                    .flex_col()
                    .gap(px(4.));
                for (file_idx, file) in files.iter().enumerate() {
                    let included = !rename.excluded_files.contains(&file.path);
                    let toggle_path = file.path.clone();
                    list = list.child(
                        div()
                            .flex_none()
                            .pt(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Tactile::ghost(("rename-file-check", file_idx), s)
                                    .size(px(18.))
                                    .justify_center()
                                    .lit(included)
                                    .child(if included { "✓" } else { "○" })
                                    .on_press(cx, move |this, _, cx| {
                                        if !this.ide_surface.rename.excluded_files.remove(&toggle_path) {
                                            this.ide_surface.rename.excluded_files.insert(toggle_path.clone());
                                        }
                                        cx.notify();
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if included { s.ink } else { s.muted })
                                    .child(file.path.display().to_string()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(s.muted)
                                    .child(format!("{} edits", file.rows.len())),
                            ),
                    );
                    if !included {
                        continue;
                    }
                    let diff_lines = build_unified_diff_preview(&file.before, &file.after, 18);
                    for dl in diff_lines {
                        let (bg, fg, prefix) = match dl.kind {
                            '-' => (s.pro.red_soft, s.pro.red_ink, "-"),
                            '+' => (s.pro.green_soft, s.pro.green_ink, "+"),
                            _ => (s.soft, s.muted, " "),
                        };
                        list = list.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(3.))
                                .px(px(5.))
                                .py(px(1.5))
                                .bg(bg)
                                .font_family(mono_font(cx))
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .min_w(px(28.))
                                        .flex_none()
                                        .text_right()
                                        .text_color(s.muted)
                                        .child(dl.line_no.to_string()),
                                )
                                .child(div().w(px(10.)).flex_none().text_color(fg).child(prefix))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(fg)
                                        .child(dl.text),
                                ),
                        );
                    }
                }
                content = content
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(label),
                    )
                    .child(list)
                    .child(
                        div()
                            .text_color(s.muted)
                            .text_size(px(FS_META))
                            .child(loc.pick(
                                "改动将进入编辑器草稿。保存时写入磁盘。",
                                "Changes become editor drafts. Save to write them to disk.",
                            )),
                    );
            }
            Phase::Error(error) => {
                content = content.child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.pro.red_ink)
                        .child(error.clone()),
                );
            }
            Phase::Loading | Phase::Applying => {
                let step = if matches!(rename.phase, Phase::Loading) {
                    loc.pick("正在准备预览…", "Preparing preview…")
                } else {
                    loc.pick("正在核对文件内容…", "Checking file snapshots…")
                };
                content =
                    content.child(div().text_size(px(FS_META)).text_color(s.muted).child(step));
            }
            Phase::Editing => {}
        }
        let card = div()
            .w(px((width - 40.).clamp(266., 560.)))
            .max_w(relative(0.95))
            .overflow_hidden()
            .p(px(15.))
            .bg(s.card)
            .border_1()
            .border_color(s.line_strong)
            .rounded(px(10.))
            .child(content)
            .child(
                div()
                    .pt(px(10.))
                    .flex()
                    .justify_end()
                    .gap(px(7.))
                    .child(
                        soft_button_sm("rename-symbol-cancel", loc.pick("取消", "Cancel"), s)
                            .on_press(cx, |this, window, cx| this.close_symbol_rename(window, cx)),
                    )
                    .child(
                        soft_button_sm(
                            "rename-symbol-preview",
                            loc.pick("预览改动", "Preview changes"),
                            s,
                        )
                        .disabled(!valid_name || busy)
                        .on_press(cx, |this, _, cx| this.preview_symbol_rename(cx)),
                    )
                    .child(
                        primary_button_sm(
                            "rename-symbol-apply",
                            loc.pick("应用到草稿", "Apply to drafts"),
                            s,
                        )
                        .disabled(!preview_ready)
                        .on_press(cx, |this, window, cx| this.apply_symbol_rename(window, cx)),
                    ),
            );
        self.render_modal(
            "symbol-rename-modal",
            true,
            53.,
            card.into_any_element(),
            Self::close_symbol_rename,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use crate::{prefs::DesktopMode, studio_hub::workspace_preview, workbench::WorkbenchConfig};

    #[::core::prelude::v1::test]
    fn rename_checks_all_drafts_before_editing_and_keeps_undo() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let main = Path::new("main.k");
        let helper = Path::new("helper.k");
        let before = "fn main() { answer(); }\n";
        let helper_before = "fn answer() {}\n";
        std::fs::write(workspace.join(main), before).unwrap();
        std::fs::write(workspace.join(helper), helper_before).unwrap();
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
        let draft = "// existing draft\nfn main() { answer(); }\n";
        let preview = |path: &Path, content: &str| {
            let mut preview = workspace_preview(&workspace, path.to_owned(), content.into(), false);
            preview.editable = true;
            preview
        };
        let plan = |baseline: &str| {
            vec![
                RenameFile {
                    path: helper.into(),
                    before: Arc::from(helper_before),
                    after: "fn resolve() {}\n".into(),
                    snapshot: Some(preview(helper, helper_before)),
                    rows: Vec::new(),
                },
                RenameFile {
                    path: main.into(),
                    before: Arc::from(baseline),
                    after: baseline.replace("answer", "resolve"),
                    snapshot: None,
                    rows: Vec::new(),
                },
            ]
        };
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.set_desktop_mode(DesktopMode::Ide, window, cx);
                wb.workspace_file_loaded(
                    Path::new(main),
                    preview(main, before),
                    wb.desktop_mode,
                    window,
                    cx,
                );
                wb.source_editor(main)
                    .unwrap()
                    .update(cx, |editor, cx| editor.replace_all(draft, window, cx));
                assert!(
                    wb.apply_rename_drafts(&workspace, plan(before), window, cx)
                        .is_err()
                );
                assert!(wb.source_editor(helper).is_none());
                assert_eq!(
                    wb.apply_rename_drafts(&workspace, plan(draft), window, cx)
                        .unwrap(),
                    2
                );
                assert_eq!(
                    wb.source_editor(main).unwrap().read(cx).value(),
                    draft.replace("answer", "resolve")
                );
                assert_eq!(
                    wb.source_editor(helper).unwrap().read(cx).value(),
                    "fn resolve() {}\n"
                );
                assert_eq!(
                    std::fs::read_to_string(workspace.join(main)).unwrap(),
                    before
                );
                assert_eq!(
                    std::fs::read_to_string(workspace.join(helper)).unwrap(),
                    helper_before
                );
            });
        });
        window.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        });
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                assert_eq!(wb.source_editor(main).unwrap().read(cx).value(), draft);
                assert!(wb.source_is_dirty(main));
                assert!(wb.source_is_dirty(helper));
            });
        });
    }
}
