//! Transient composer controls for attached files and microphone capture.
use super::*;
use crate::hardware::VOICE_METER_BARS;
use kui::primitives::{family::disabled_motion, glyph, ops_surface::Fold};

struct RecordingMeter {
    workbench: WeakEntity<KarWorkbench>,
    levels: [f32; VOICE_METER_BARS],
}

impl Render for RecordingMeter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = StudioPalette::get(cx);
        if disabled_motion(cx) {
            return pro_icon(ProIcon::Mic, ICON_SM, s.pro.red_ink);
        }
        if let Some(workbench) = self.workbench.upgrade()
            && let Some(recording) = &workbench.read(cx).active_voice_rec
        {
            if let Some(levels) = recording.waveform() {
                self.levels = levels;
            }
            if window.is_visible() {
                window.request_animation_frame();
            }
        }
        div()
            .h(px(20.))
            .flex()
            .items_center()
            .gap(px(2.))
            .children(self.levels.iter().map(|level| {
                div()
                    .w(px(2.))
                    .h(px((3. + 15. * level).round()))
                    .rounded_full()
                    .bg(s.pro.red_ink)
            }))
            .into_any_element()
    }
}

impl KarWorkbench {
    pub(super) fn render_recording_controls(
        &self,
        width: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let workbench = cx.weak_entity();
        let meter = window.use_state(cx, |_, _| RecordingMeter {
            workbench,
            levels: [0.; VOICE_METER_BARS],
        });
        let finish = loc.pick("完成听写", "Finish dictation");
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().px(px(5.)).child(meter))
            .when(width >= 440., |row| {
                row.child(
                    div()
                        .mr(px(4.))
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick("听写中", "Listening")),
                )
            })
            .child(
                icon_button_sm(
                    "cmp-discard-voice",
                    ProIcon::Close,
                    loc.pick("放弃这段录音", "Discard recording"),
                    s,
                )
                .on_press(cx, |this, window, cx| {
                    this.discard_voice_dictation(cx);
                    this.composer_editor.read(cx).focus.clone().focus(window, cx);
                }),
            )
            .child(
                Tactile::ghost("cmp-confirm-voice", s)
                    .size(px(CTRL_SM_H))
                    .flex_none()
                    .face_inset(2.)
                    .radius(R_PILL)
                    .fills(s.ink, s.text)
                    .justify_center()
                    .aria(finish)
                    .tip(finish)
                    .child(glyph::icon(Glyph::Check, ICON, s.card))
                    .on_press(cx, |this, win, cx| {
                        if this.active_voice_rec.is_some() {
                            this.toggle_voice_dictation(win, cx);
                            this.composer_editor.read(cx).focus.clone().focus(win, cx);
                        }
                    }),
            )
    }
}

pub(super) fn is_image_attachment(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
            )
        })
}

pub(super) fn is_code_attachment(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "rs" | "ts"
                    | "tsx"
                    | "js"
                    | "jsx"
                    | "py"
                    | "go"
                    | "java"
                    | "kt"
                    | "swift"
                    | "c"
                    | "cc"
                    | "cpp"
                    | "h"
                    | "hpp"
                    | "cs"
                    | "rb"
                    | "php"
                    | "sh"
                    | "zsh"
                    | "bash"
                    | "sql"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "xml"
                    | "html"
                    | "css"
                    | "scss"
            )
        })
}

fn format_bytes_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    } else if bytes >= 1024 {
        format!("{:.0} KB", (bytes as f64 / 1024.).max(1.))
    } else {
        format!("{bytes} B")
    }
}

fn attachment_subtitle(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    let size = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| format_bytes_short(m.len()));
    match (ext, size) {
        (Some(e), Some(sz)) => format!("{e} · {sz}"),
        (Some(e), None) => e,
        (None, Some(sz)) => sz,
        (None, None) => "FILE".to_owned(),
    }
}

impl KarWorkbench {
    pub(super) fn render_attachment_tray(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let owner = self
            .current_chat_id()
            .map(ElementId::Uuid)
            .unwrap_or_else(|| ElementId::Path(self.config.workspace_dir.as_path().into()));
        window.with_id(owner, |window| {
            let open = !self.pending_attachments.is_empty();
            let retained = window.use_state(cx, |_, _| Vec::<PathBuf>::new());
            if open && *retained.read(cx) != self.pending_attachments {
                retained.update(cx, |paths, _| paths.clone_from(&self.pending_attachments));
            }
            let items = retained.read(cx).clone();
            let has_images = items.iter().any(|p| is_image_attachment(p));
            let tray_h = if has_images { 68. } else { 54. };
            let fold = Fold::get("composer-attachment-tray", open, tray_h, 0.2, window, cx);
            if !fold.mounted() {
                return div();
            }
            let card_bg = if s.dark {
                s.soft.opacity(0.92)
            } else {
                s.card
            };
            let card_border = if s.dark {
                white().opacity(0.10)
            } else {
                black().opacity(0.09)
            };
            let card_border_hover = if s.dark {
                white().opacity(0.22)
            } else {
                black().opacity(0.20)
            };
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .pb(px(8.));
            for path in items {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let subtitle = attachment_subtitle(&path);
                let key = ElementId::Path(path.as_path().into());
                let remove_tip = format!(
                    "{} {name}",
                    self.ui_locale.pick("移除附件", "Remove attachment")
                );
                let tooltip_text = format!("{name} · {subtitle}");

                let card = if is_image_attachment(&path) {
                    let remove_path = path.clone();
                    div()
                        .id((key.clone(), "img"))
                        .relative()
                        .size(px(56.))
                        .flex_none()
                        .rounded(px(10.))
                        .overflow_hidden()
                        .bg(card_bg)
                        .border_1()
                        .border_color(card_border)
                        .hover(move |h| h.border_color(card_border_hover))
                        .tooltip(move |win, cx| Tooltip::new(tooltip_text.clone()).build(win, cx))
                        .child(
                            img(path.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .right(px(3.))
                                .child(
                                    Tactile::ghost((key.clone(), "rm"), s)
                                        .size(px(18.))
                                        .radius(R_PILL)
                                        .justify_center()
                                        .fills(black().opacity(0.62), black().opacity(0.84))
                                        .disabled(!open)
                                        .aria(remove_tip.clone())
                                        .tip(remove_tip)
                                        .child(pro_icon(ProIcon::Close, 10., white()))
                                        .on_press(cx, move |this, _, cx| {
                                            this.pending_attachments
                                                .retain(|item| item != &remove_path);
                                            cx.notify();
                                        }),
                                ),
                        )
                } else {
                    let remove_path = path.clone();
                    let icon_badge: AnyElement = if let Some(kind) = OfficeKind::for_path(&path) {
                        render_office_chip(kind, s).into_any_element()
                    } else if is_code_attachment(&path) {
                        pro_icon(ProIcon::Code, 14., s.pro.accent_info).into_any_element()
                    } else {
                        pro_icon(ProIcon::PageDoc, 14., s.muted).into_any_element()
                    };
                    div()
                        .id((key.clone(), "file"))
                        .relative()
                        .h(px(44.))
                        .min_w(px(124.))
                        .max_w(px(236.))
                        .pl(px(8.))
                        .pr(px(6.))
                        .rounded(px(10.))
                        .bg(card_bg)
                        .border_1()
                        .border_color(card_border)
                        .hover(move |h| h.border_color(card_border_hover))
                        .tooltip(move |win, cx| Tooltip::new(tooltip_text.clone()).build(win, cx))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .size(px(28.))
                                .flex_none()
                                .rounded(px(7.))
                                .bg(s.tray)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_badge),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(FS_TAG))
                                        .text_color(s.muted)
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            Tactile::ghost((key.clone(), "rm"), s)
                                .size(px(20.))
                                .flex_none()
                                .radius(R_PILL)
                                .justify_center()
                                .disabled(!open)
                                .aria(remove_tip.clone())
                                .tip(remove_tip)
                                .child(pro_icon(ProIcon::Close, 11., s.muted))
                                .on_press(cx, move |this, _, cx| {
                                    this.pending_attachments
                                        .retain(|item| item != &remove_path);
                                    cx.notify();
                                }),
                        )
                };
                row = row.child(arrive(card, key, 0, 4., cx));
            }
            fold.wrap(
                0.,
                div().px(px(12.)).child(
                    div()
                        .id("pending-attachment-list")
                        .w_full()
                        .max_h(px(136.))
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(row),
                ),
            )
        })
    }
}
