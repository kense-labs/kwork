//! Native GPUI interactive PTY terminal (`TerminalSurface` with full macOS IME
//! `EntityInputHandler`, grid-locked CJK rendering, ANSI 16/256/RGB attributes,
//! dynamic PTY resize, 4,000-line scrollback, selection/copy, and URL Cmd+Click)
//! plus workspace command stream, shared between the bottom drawer and right panel.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};
use uuid::Uuid;

use crate::{
    kar_bridge::KarCommand,
    pty_terminal::{
        InteractivePtySession, PtyCell, PtyRenderSnapshot, encode_control_keystroke,
        encode_mouse_wheel, extract_selection_text, ordered_selection, url_at, word_bounds_at,
    },
    studio_hub::TerminalRunRecord,
    ui_motion::{
        MenuPlacement, Tactile, icon_button_sm, icon_button_xs, isolated_spinner, menu_divider,
        menu_hint, menu_host, menu_icon_item, primary_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm,
    },
    ui_primitives::{
        FS_META, FS_TAG, R_CTRL, R_PILL, R_SM, ROW_H, StudioPalette, UiLocale, mono_font,
        tnum_features,
    },
    workbench::{KarWorkbench, Menu},
};

fn status_dot(color: Hsla) -> Div {
    div().flex_none().size(px(6.)).rounded_full().bg(color)
}

const QUICK_COMMANDS: [(&str, &str); 4] = [
    ("git status", "git status -sb"),
    ("cargo check", "cargo check"),
    ("cargo test", "cargo test"),
    ("目录列表", "ls -la"),
];

const PAD_X: f32 = 12.;
const PAD_Y: f32 = 8.;
const SCROLLBAR_GUTTER: f32 = 8.;

#[derive(Clone, Debug)]
pub enum TerminalSurfaceEvent {
    ViewportReady(u16, u16),
    OpenUrl(String),
    AskAi(String),
    Toast(String),
    FocusRequested,
    ContextMenuRequested(Point<Pixels>),
}

fn utf16_to_byte_offset(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        let len = ch.len_utf16();
        if units + len > utf16_offset {
            return byte_idx;
        }
        units += len;
    }
    text.len()
}

fn utf16_range_to_bytes(text: &str, range_utf16: Range<usize>) -> Range<usize> {
    let start = utf16_to_byte_offset(text, range_utf16.start);
    let end = utf16_to_byte_offset(text, range_utf16.end).max(start);
    start..end
}

fn bytes_range_to_utf16(text: &str, range_bytes: Range<usize>) -> Range<usize> {
    let s = range_bytes.start.min(text.len());
    let e = range_bytes.end.min(text.len()).max(s);
    let s = text.floor_char_boundary(s);
    let e = text.floor_char_boundary(e);
    let start_u16 = text[..s].encode_utf16().count();
    let end_u16 = start_u16 + text[s..e].encode_utf16().count();
    start_u16..end_u16
}

fn terminal_backdrop(s: &StudioPalette, drawer: bool) -> Hsla {
    if drawer { s.stage } else { s.surface }
}

/// Interactive GPUI terminal view implementing `EntityInputHandler` for native macOS IME
/// (Chinese/Japanese/Korean, dead keys, Emoji picker), grid-locked canvas painting,
/// automatic viewport-to-PTY resizing, smooth scrollback, and cell-accurate selection.
pub struct TerminalSurface {
    pub focus_handle: FocusHandle,
    session: Option<Arc<InteractivePtySession>>,
    ime_marked_text: String,
    ime_marked_selected: Range<usize>,
    selection: Option<((usize, usize), (usize, usize))>,
    selecting: bool,
    dragging_scrollbar: bool,
    last_bounds: Option<Bounds<Pixels>>,
    last_cell_size: (Pixels, Pixels),
    last_grid_size: (u16, u16),
    last_cursor_rect: Option<Bounds<Pixels>>,
    cursor_blink_on: bool,
    blink_task: Option<Task<()>>,
    scroll_accum_px: f32,
    font_size: f32,
    dark_theme: bool,
    drawer_style: bool,
    locale: UiLocale,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalSurfaceEvent> for TerminalSurface {}

impl Focusable for TerminalSurface {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalSurface {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let on_focus = cx.on_focus(&focus_handle, window, |this: &mut Self, _, cx| {
            this.start_cursor_blink(cx);
            cx.emit(TerminalSurfaceEvent::FocusRequested);
            cx.notify();
        });
        let on_blur = cx.on_blur(&focus_handle, window, |this: &mut Self, _, cx| {
            this.blink_task = None;
            this.cursor_blink_on = true;
            this.selecting = false;
            this.dragging_scrollbar = false;
            // Clear abandoned preedit on focus loss without sending partial pinyin to shell.
            this.ime_marked_text.clear();
            this.ime_marked_selected = 0..0;
            cx.notify();
        });
        Self {
            focus_handle,
            session: None,
            ime_marked_text: String::new(),
            ime_marked_selected: 0..0,
            selection: None,
            selecting: false,
            dragging_scrollbar: false,
            last_bounds: None,
            last_cell_size: (px(7.8), px(19.)),
            last_grid_size: (0, 0),
            last_cursor_rect: None,
            cursor_blink_on: true,
            blink_task: None,
            scroll_accum_px: 0.,
            font_size: 13.,
            dark_theme: false,
            drawer_style: true,
            locale: UiLocale::Zh,
            _subscriptions: vec![on_focus, on_blur],
        }
    }

    pub fn sync_props(
        &mut self,
        session: Option<Arc<InteractivePtySession>>,
        font_size: f32,
        dark_theme: bool,
        drawer_style: bool,
        locale: UiLocale,
    ) {
        let changed_session = match (&self.session, &session) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if changed_session {
            self.session = session;
            self.selection = None;
            self.selecting = false;
            self.dragging_scrollbar = false;
            self.ime_marked_text.clear();
            self.ime_marked_selected = 0..0;
        }
        self.font_size = font_size.clamp(10., 24.);
        self.dark_theme = dark_theme;
        self.drawer_style = drawer_style;
        self.locale = locale;
    }

    pub fn is_composing(&self) -> bool {
        !self.ime_marked_text.is_empty()
    }

    pub fn grid_size(&self) -> (u16, u16) {
        self.last_grid_size
    }

    pub fn notify_pty_output(&mut self, cx: &mut Context<Self>) {
        self.cursor_blink_on = true;
        cx.notify();
    }

    fn start_cursor_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_blink_on = true;
        self.blink_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(540))
                    .await;
                let keep = weak
                    .update(cx, |this, cx| {
                        this.cursor_blink_on = !this.cursor_blink_on;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn reset_cursor_blink(&mut self, cx: &mut Context<Self>) {
        if self.blink_task.is_some() {
            self.start_cursor_blink(cx);
        } else {
            self.cursor_blink_on = true;
        }
    }

    fn send_text_to_pty(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        if let Some(ref pty) = self.session {
            let _ = pty.write_bytes(text.as_bytes());
            cx.notify();
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let pty = self.session.as_ref()?;
        let snap = pty.snapshot(self.dark_theme);
        let text = extract_selection_text(&snap, a, b);
        (!text.is_empty()).then_some(text)
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let msg = self
            .locale
            .pick("已复制终端选中文本", "Copied terminal selection")
            .to_owned();
        cx.emit(TerminalSurfaceEvent::Toast(msg));
        true
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
            && let Some(ref pty) = self.session
        {
            self.selection = None;
            let _ = pty.write_paste(&text);
            self.reset_cursor_blink(cx);
            cx.notify();
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(ref pty) = self.session else {
            return;
        };
        let snap = pty.snapshot(self.dark_theme);
        if snap.rows == 0 || snap.cols == 0 {
            return;
        }
        self.selection = Some((
            (0, 0),
            (
                snap.rows.saturating_sub(1) as usize,
                snap.cols.saturating_sub(1) as usize,
            ),
        ));
        cx.notify();
    }

    fn hit_cell(&self, pos: Point<Pixels>, snap: &PtyRenderSnapshot) -> Option<(usize, usize)> {
        let bounds = self.last_bounds?;
        if snap.rows == 0 || snap.cols == 0 {
            return None;
        }
        let (cell_w, line_h) = self.last_cell_size;
        let cw = f32::from(cell_w).max(1.);
        let lh = f32::from(line_h).max(1.);
        let rel_x = (f32::from(pos.x - bounds.left()) - PAD_X).max(0.);
        let rel_y = (f32::from(pos.y - bounds.top()) - PAD_Y).max(0.);
        let col = ((rel_x / cw).floor() as usize).min(snap.cols.saturating_sub(1) as usize);
        let row = ((rel_y / lh).floor() as usize).min(snap.rows.saturating_sub(1) as usize);
        Some((row, col))
    }

    fn scroll_to_scrollbar_y(&mut self, y: Pixels, cx: &mut Context<Self>) -> bool {
        let Some(bounds) = self.last_bounds else {
            return false;
        };
        let Some(ref pty) = self.session else {
            return false;
        };
        let snap = pty.snapshot(self.dark_theme);
        if snap.scrollback_len == 0 || snap.alternate_screen {
            return false;
        }
        let track_top = f32::from(bounds.top()) + 6.;
        let track_h = (f32::from(bounds.size.height) - 12.).max(16.);
        let frac = ((f32::from(y) - track_top) / track_h).clamp(0., 1.);
        let offset = (((1. - frac) * (snap.scrollback_len as f32)).round() as usize)
            .min(snap.scrollback_len);
        if pty.scroll_to_offset(offset) {
            self.selection = None;
            cx.notify();
            true
        } else {
            false
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;

        // While IME composition is active (e.g. Chinese Pinyin candidate selection), never
        // intercept Enter/Backspace/Arrows/Space so macOS NSTextInputClient owns the event.
        if !self.ime_marked_text.is_empty() {
            return;
        }

        // macOS Cmd+C / Cmd+V / Cmd+A inside terminal
        if m.platform && !m.control && !m.alt && !m.shift {
            match ks.key.to_ascii_lowercase().as_str() {
                "c" => {
                    if self.copy_selection(cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    return;
                }
                "v" => {
                    self.paste_clipboard(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                "a" => {
                    self.select_all(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        // Shift+PageUp / Shift+PageDown / Shift+Home / Shift+End scroll scrollback locally
        if m.shift && !m.control && !m.platform && !m.alt {
            match ks.key.as_str() {
                "pageup" | "pagedown" => {
                    if let Some(ref pty) = self.session {
                        let page = (self.last_grid_size.0.saturating_sub(2) as isize).max(4);
                        let delta = if ks.key == "pageup" { page } else { -page };
                        if pty.scroll_lines(delta) {
                            self.selection = None;
                            cx.notify();
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                "home" | "end" => {
                    if let Some(ref pty) = self.session {
                        let target = if ks.key == "home" { usize::MAX } else { 0 };
                        if pty.scroll_to_offset(target) {
                            self.selection = None;
                            cx.notify();
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let app_cursor = self
            .session
            .as_ref()
            .is_some_and(|p| p.snapshot(self.dark_theme).application_cursor);

        if let Some(bytes) = encode_control_keystroke(ks, app_cursor, false) {
            if let Some(ref pty) = self.session {
                self.selection = None;
                let _ = pty.write_bytes(&bytes);
                self.reset_cursor_blink(cx);
                cx.notify();
            }
            window.prevent_default();
            cx.stop_propagation();
        }
        // Ordinary printable characters deliberately fall through untouched so GPUI hands them
        // to macOS `NSTextInputClient` (`EntityInputHandler::replace_text_in_range` / IME).
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref pty) = self.session else {
            return;
        };
        let line_h = self.last_cell_size.1.max(px(16.));
        let dy = f32::from(ev.delta.pixel_delta(line_h).y);
        if dy.abs() < 0.01 {
            return;
        }
        let snap = pty.snapshot(self.dark_theme);
        if snap.mouse_protocol_mode != vt100::MouseProtocolMode::None || snap.alternate_screen {
            let step = f32::from(line_h) * 0.85;
            self.scroll_accum_px += dy;
            let notches = (self.scroll_accum_px / step).trunc() as isize;
            if notches != 0 {
                self.scroll_accum_px -= (notches as f32) * step;
                let (row, col) = self
                    .hit_cell(ev.position, &snap)
                    .unwrap_or((0, 0));
                let up = notches > 0;
                for _ in 0..notches.unsigned_abs().min(5) {
                    if let Some(bytes) = encode_mouse_wheel(
                        up,
                        row as u16,
                        col as u16,
                        snap.mouse_protocol_mode,
                        snap.mouse_protocol_encoding,
                        snap.alternate_screen,
                        snap.application_cursor,
                    ) {
                        let _ = pty.write_bytes(&bytes);
                    }
                }
                cx.stop_propagation();
            }
            return;
        }

        // Normal screen scrollback: positive dy (natural scroll up / wheel up) moves into history.
        let step = f32::from(line_h).max(12.);
        self.scroll_accum_px += dy;
        let lines = (self.scroll_accum_px / step).trunc() as isize;
        if lines != 0 {
            self.scroll_accum_px -= (lines as f32) * step;
            if pty.scroll_lines(lines) {
                self.selection = None;
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.last_bounds = Some(bounds);
        let s = StudioPalette::get(cx);
        let focused = self.focus_handle.is_focused(window);
        let family = mono_font(cx);
        let font_sz = px(self.font_size);
        let line_h = px((self.font_size * 1.48).round().max(16.));
        let font_id = cx.text_system().resolve_font(&font(family.clone()));
        let cell_w = cx
            .text_system()
            .ch_advance(font_id, font_sz)
            .unwrap_or(px(self.font_size * 0.6))
            .max(px(5.));
        self.last_cell_size = (cell_w, line_h);

        let bg_color = terminal_backdrop(&s, self.drawer_style);
        window.paint_quad(fill(bounds, bg_color));

        // Compute exact grid size from real painted bounds and resize PTY dynamically.
        let usable_bounds =
            f32::from(bounds.size.width) >= 160. && f32::from(bounds.size.height) >= 64.;
        if usable_bounds {
            let inner_w = (f32::from(bounds.size.width) - PAD_X * 2. - SCROLLBAR_GUTTER).max(40.);
            let inner_h = (f32::from(bounds.size.height) - PAD_Y * 2.).max(20.);
            let target_cols = ((inner_w / f32::from(cell_w)).floor() as u16).clamp(24, 300);
            let target_rows = ((inner_h / f32::from(line_h)).floor() as u16).clamp(4, 120);
            if (target_rows, target_cols) != self.last_grid_size {
                self.last_grid_size = (target_rows, target_cols);
                if let Some(ref pty) = self.session {
                    pty.resize(target_rows, target_cols);
                } else {
                    cx.emit(TerminalSurfaceEvent::ViewportReady(target_rows, target_cols));
                }
            } else if self.session.is_none() {
                cx.emit(TerminalSurfaceEvent::ViewportReady(target_rows, target_cols));
            }
        }

        let origin = point(bounds.left() + px(PAD_X), bounds.top() + px(PAD_Y));

        let Some(snap) = self.session.as_ref().map(|p| p.snapshot(s.dark)) else {
            self.last_cursor_rect = Some(Bounds::new(origin, size(cell_w, line_h)));
            window.handle_input(
                &self.focus_handle,
                ElementInputHandler::new(bounds, cx.entity()),
                cx,
            );
            return;
        };

        let sel_ordered = self.selection.map(|(a, b)| ordered_selection(a, b));
        let sel_bg = if s.dark {
            s.pro.accent_info.opacity(0.28)
        } else {
            s.pro.accent_info.opacity(0.20)
        };
        let default_fg = s.ink;

        let mut base_style = window.text_style();
        base_style.font_family = family.clone();
        base_style.font_size = font_sz.into();

        let cursor_r = snap.cursor_row as usize;
        let cursor_c = snap.cursor_col as usize;
        let cursor_cell_wide = snap
            .rows_data
            .get(cursor_r)
            .and_then(|row| row.cells.get(cursor_c))
            .is_some_and(|cell| cell.wide);
        let cursor_w = if cursor_cell_wide {
            cell_w * 2.
        } else {
            cell_w
        };
        let cursor_origin = point(
            origin.x + cell_w * (cursor_c as f32),
            origin.y + line_h * (cursor_r as f32),
        );
        self.last_cursor_rect = Some(Bounds::new(cursor_origin, size(cursor_w, line_h)));

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Pass 1: Explicit cell backgrounds, inverse video fills, and selection highlights.
            for (r, row) in snap.rows_data.iter().enumerate() {
                let y = origin.y + line_h * (r as f32);
                if y > bounds.bottom() {
                    break;
                }
                let cols = row.cells.len();
                let mut c = 0usize;
                while c < cols {
                    let cell = &row.cells[c];
                    if cell.wide_continuation {
                        c += 1;
                        continue;
                    }
                    let span = if cell.wide { 2usize } else { 1usize };
                    let effective_bg = if cell.inverse {
                        Some(cell.fg.unwrap_or(default_fg))
                    } else {
                        cell.bg
                    };
                    if let Some(bg) = effective_bg {
                        let x = origin.x + cell_w * (c as f32);
                        window.paint_quad(fill(
                            Bounds::new(point(x, y), size(cell_w * (span as f32), line_h)),
                            bg,
                        ));
                    }
                    c += span;
                }

                if let Some(((r0, c0), (r1, c1))) = sel_ordered
                    && r >= r0
                    && r <= r1
                    && cols > 0
                {
                    let mut sc = if r == r0 { c0.min(cols - 1) } else { 0 };
                    let mut ec = if r == r1 { c1.min(cols - 1) } else { cols - 1 };
                    if row.cells[sc].wide_continuation && sc > 0 {
                        sc -= 1;
                    }
                    if row.cells[ec].wide && ec + 1 < cols {
                        ec += 1;
                    }
                    if sc <= ec {
                        let sx = origin.x + cell_w * (sc as f32);
                        let sw = cell_w * ((ec - sc + 1) as f32);
                        window.paint_quad(fill(Bounds::new(point(sx, y), size(sw, line_h)), sel_bg));
                    }
                }
            }

            // Pass 2: Grid-locked text painting (fast batched ASCII runs + exact-slot wide/CJK cells).
            for (r, row) in snap.rows_data.iter().enumerate() {
                let y = origin.y + line_h * (r as f32);
                if y > bounds.bottom() {
                    break;
                }
                let cols = row.cells.len();
                let mut c = 0usize;
                while c < cols {
                    let cell = &row.cells[c];
                    if cell.wide_continuation {
                        c += 1;
                        continue;
                    }
                    if cell.text.is_empty() {
                        if cell.underline {
                            let fg = resolved_cell_fg(cell, default_fg, bg_color);
                            let x = origin.x + cell_w * (c as f32);
                            window.paint_quad(fill(
                                Bounds::new(point(x, y + line_h - px(2.)), size(cell_w, px(1.))),
                                fg,
                            ));
                        }
                        c += 1;
                        continue;
                    }

                    let is_simple_ascii = !cell.wide
                        && cell.text.len() == 1
                        && cell.text.as_bytes()[0].is_ascii_graphic();

                    if is_simple_ascii {
                        let start_c = c;
                        let run_fg = resolved_cell_fg(cell, default_fg, bg_color);
                        let run_bold = cell.bold;
                        let run_italic = cell.italic;
                        let run_underline = cell.underline;
                        let mut buf = String::new();
                        while c < cols {
                            let cur = &row.cells[c];
                            if cur.wide || cur.wide_continuation {
                                break;
                            }
                            let cur_is_ascii = (cur.text.len() == 1
                                && cur.text.as_bytes()[0].is_ascii_graphic())
                                || (cur.text.is_empty() && !cur.underline && !cur.inverse);
                            if !cur_is_ascii {
                                break;
                            }
                            if !cur.text.is_empty() {
                                let cur_fg = resolved_cell_fg(cur, default_fg, bg_color);
                                if cur_fg != run_fg
                                    || cur.bold != run_bold
                                    || cur.italic != run_italic
                                    || cur.underline != run_underline
                                {
                                    break;
                                }
                                buf.push_str(&cur.text);
                            } else {
                                // Only fold interior spaces if another matching graphic char follows shortly.
                                let next_matches = row
                                    .cells
                                    .get(c + 1)
                                    .is_some_and(|nx| {
                                        !nx.wide
                                            && !nx.wide_continuation
                                            && nx.text.len() == 1
                                            && nx.text.as_bytes()[0].is_ascii_graphic()
                                            && resolved_cell_fg(nx, default_fg, bg_color) == run_fg
                                            && nx.bold == run_bold
                                            && nx.italic == run_italic
                                            && nx.underline == run_underline
                                    });
                                if next_matches {
                                    buf.push(' ');
                                } else {
                                    break;
                                }
                            }
                            c += 1;
                        }
                        if !buf.is_empty() {
                            let run = make_text_run(
                                &base_style,
                                buf.len(),
                                run_fg,
                                run_bold,
                                run_italic,
                                run_underline,
                            );
                            let shaped = window.text_system().shape_line(
                                SharedString::from(buf),
                                font_sz,
                                &[run],
                                None,
                            );
                            let x = origin.x + cell_w * (start_c as f32);
                            let _ = shaped.paint(
                                point(x, y),
                                line_h,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    } else {
                        // Wide CJK, emoji, box-drawing, or non-ASCII cell: lock to exact grid slot!
                        let span = if cell.wide { 2usize } else { 1usize };
                        let fg = resolved_cell_fg(cell, default_fg, bg_color);
                        let run = make_text_run(
                            &base_style,
                            cell.text.len(),
                            fg,
                            cell.bold,
                            cell.italic,
                            cell.underline,
                        );
                        let shaped = window.text_system().shape_line(
                            SharedString::from(cell.text.clone()),
                            font_sz,
                            &[run],
                            None,
                        );
                        let slot_w = cell_w * (span as f32);
                        let dx = ((slot_w - shaped.width) * 0.5).max(px(0.));
                        let x = origin.x + cell_w * (c as f32) + dx;
                        let _ =
                            shaped.paint(point(x, y), line_h, TextAlign::Left, None, window, cx);
                        c += span;
                    }
                }
            }

            // Pass 3: Exact terminal cursor at (cursor_row, cursor_col)
            if snap.cursor_visible && self.ime_marked_text.is_empty() {
                let cursor_rect = Bounds::new(
                    cursor_origin + point(px(0.), px(1.)),
                    size(cursor_w, (line_h - px(2.)).max(px(10.))),
                );
                if focused {
                    if self.cursor_blink_on {
                        window.paint_quad(
                            fill(cursor_rect, default_fg.opacity(0.88)).corner_radii(px(1.5)),
                        );
                        // Repaint glyph underneath the block cursor in inverted contrast color
                        if let Some(cell) = snap
                            .rows_data
                            .get(cursor_r)
                            .and_then(|row| row.cells.get(cursor_c))
                            && !cell.text.is_empty()
                            && !cell.wide_continuation
                        {
                            let run = make_text_run(
                                &base_style,
                                cell.text.len(),
                                bg_color,
                                cell.bold,
                                cell.italic,
                                false,
                            );
                            let shaped = window.text_system().shape_line(
                                SharedString::from(cell.text.clone()),
                                font_sz,
                                &[run],
                                None,
                            );
                            let dx = if cell.wide || !cell.text.is_ascii() {
                                ((cursor_w - shaped.width) * 0.5).max(px(0.))
                            } else {
                                px(0.)
                            };
                            let _ = shaped.paint(
                                point(cursor_origin.x + dx, cursor_origin.y),
                                line_h,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                } else {
                    window.paint_quad(outline(
                        cursor_rect,
                        default_fg.opacity(0.42),
                        BorderStyle::Solid,
                    ));
                }
            }

            // Pass 4: Live IME Preedit / Composition Overlay right at the terminal cursor!
            if !self.ime_marked_text.is_empty() {
                let preedit_run = make_text_run(
                    &base_style,
                    self.ime_marked_text.len(),
                    default_fg,
                    false,
                    false,
                    false,
                );
                let shaped = window.text_system().shape_line(
                    SharedString::from(self.ime_marked_text.clone()),
                    font_sz,
                    &[preedit_run],
                    None,
                );
                let pre_w = (shaped.width + px(8.)).max(cell_w * 2.);
                let max_x = (bounds.right() - px(PAD_X) - pre_w).max(bounds.left() + px(PAD_X));
                let pre_x = cursor_origin.x.min(max_x);
                let pre_y = cursor_origin.y.min((bounds.bottom() - line_h).max(bounds.top()));
                let pre_rect = Bounds::new(point(pre_x, pre_y), size(pre_w, line_h));
                let pre_bg: Hsla = if s.dark {
                    rgb(0x23262e).into()
                } else {
                    rgb(0xeef4fc).into()
                };
                window.paint_quad(fill(pre_rect, pre_bg).corner_radii(px(3.)));
                window.paint_quad(fill(
                    Bounds::new(
                        point(pre_rect.left() + px(2.), pre_rect.bottom() - px(1.5)),
                        size((pre_w - px(4.)).max(px(2.)), px(1.5)),
                    ),
                    s.pro.accent_info,
                ));
                let _ = shaped.paint(
                    point(pre_x + px(4.), pre_y),
                    line_h,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                self.last_cursor_rect = Some(pre_rect);
            }

            // Pass 5: Thin right-edge scrollbar thumb whenever scrollback history exists.
            if snap.scrollback_len > 0 && !snap.alternate_screen {
                let total_lines = (snap.scrollback_len + snap.rows as usize).max(1) as f32;
                let visible_ratio = ((snap.rows as f32) / total_lines).clamp(0.08, 1.);
                let track_h = (f32::from(bounds.size.height) - 12.).max(16.);
                let thumb_h = (track_h * visible_ratio).max(20.);
                let scroll_frac =
                    1. - (snap.scrollback_offset as f32 / (snap.scrollback_len as f32)).clamp(0., 1.);
                let thumb_y = f32::from(bounds.top()) + 6. + (track_h - thumb_h) * scroll_frac;
                let thumb_x = f32::from(bounds.right()) - 6.;
                window.paint_quad(
                    fill(
                        Bounds::new(point(px(thumb_x), px(thumb_y)), size(px(3.5), px(thumb_h))),
                        s.muted.opacity(if snap.scrollback_offset > 0 { 0.55 } else { 0.25 }),
                    )
                    .corner_radii(px(2.)),
                );
            }
        });

        // Register native GPUI ElementInputHandler so macOS NSTextInputClient delivers Chinese/CJK IME!
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, cx.entity()),
            cx,
        );
    }
}

fn resolved_cell_fg(cell: &PtyCell, default_fg: Hsla, bg_color: Hsla) -> Hsla {
    let mut fg = if cell.inverse {
        cell.bg.unwrap_or(bg_color)
    } else {
        cell.fg.unwrap_or(default_fg)
    };
    if cell.dim {
        fg = fg.opacity(0.62);
    }
    fg
}

fn make_text_run(
    base: &TextStyle,
    len: usize,
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
) -> TextRun {
    let mut st = base.clone();
    st.font_weight = if bold {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    };
    st.font_style = if italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    let mut run = st.to_run(len);
    run.color = color;
    if underline {
        run.underline = Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        });
    }
    run
}

impl EntityInputHandler for TerminalSurface {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = utf16_range_to_bytes(&self.ime_marked_text, range_utf16);
        *adjusted_range = Some(bytes_range_to_utf16(&self.ime_marked_text, r.clone()));
        Some(self.ime_marked_text[r].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: bytes_range_to_utf16(&self.ime_marked_text, self.ime_marked_selected.clone()),
            reversed: false,
        })
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.ime_marked_text.encode_utf16().count())
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_selected = utf16_range_to_bytes(&self.ime_marked_text, range_utf16);
        cx.notify();
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if self.ime_marked_text.is_empty() {
            None
        } else {
            Some(0..self.ime_marked_text.encode_utf16().count())
        }
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_marked_text.is_empty() {
            let committed = std::mem::take(&mut self.ime_marked_text);
            self.ime_marked_selected = 0..0;
            self.send_text_to_pty(&committed, cx);
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn paste(&mut self, item: ClipboardItem, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text()
            && let Some(ref pty) = self.session
        {
            self.ime_marked_text.clear();
            self.ime_marked_selected = 0..0;
            self.selection = None;
            let _ = pty.write_paste(&text);
            self.reset_cursor_blink(cx);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_text.clear();
        self.ime_marked_selected = 0..0;
        self.selection = None;
        if !text.is_empty() {
            let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
            self.send_text_to_pty(&normalized, cx);
        }
        self.reset_cursor_blink(cx);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replace = range_utf16
            .map(|r| utf16_range_to_bytes(&self.ime_marked_text, r))
            .unwrap_or(0..self.ime_marked_text.len());
        self.ime_marked_text.replace_range(replace.clone(), new_text);
        let base = replace.start;
        self.ime_marked_selected = new_selected_range_utf16
            .map(|sel| {
                let s = utf16_to_byte_offset(new_text, sel.start);
                let e = utf16_to_byte_offset(new_text, sel.end).max(s);
                (base + s)..(base + e)
            })
            .unwrap_or_else(|| {
                let end = self.ime_marked_text.len();
                end..end
            });
        if let Some(ref pty) = self.session {
            pty.scroll_to_bottom();
        }
        self.selection = None;
        self.reset_cursor_blink(cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(mut rect) = self.last_cursor_rect {
            let max_y = (element_bounds.bottom() - rect.size.height).max(element_bounds.top());
            rect.origin.x = rect
                .origin
                .x
                .clamp(element_bounds.left(), element_bounds.right());
            rect.origin.y = rect.origin.y.clamp(element_bounds.top(), max_y);
            Some(rect)
        } else {
            let h = self.last_cell_size.1.max(px(18.));
            Some(Bounds::new(
                element_bounds.origin + point(px(PAD_X), px(PAD_Y)),
                size(self.last_cell_size.0.max(px(8.)), h),
            ))
        }
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.ime_marked_text.encode_utf16().count())
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.session.as_ref().is_some_and(|p| p.is_alive())
    }

    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> TextInputConfiguration {
        TextInputConfiguration {
            autocorrect: false,
            suggestions: false,
            input_action: TextInputAction::Enter,
            ..Default::default()
        }
    }
}

impl Render for TerminalSurface {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let drag_active = self.selecting || self.dragging_scrollbar;
        let drag_entity = cx.weak_entity();
        let drag_capture = drag_active.then(|| {
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let move_ent = drag_entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if !phase.capture() {
                            return;
                        }
                        let Some(ent) = move_ent.upgrade() else {
                            return;
                        };
                        ent.update(cx, |this, cx| {
                            if ev.pressed_button != Some(MouseButton::Left) {
                                if this.selecting || this.dragging_scrollbar {
                                    this.selecting = false;
                                    this.dragging_scrollbar = false;
                                    cx.notify();
                                }
                                return;
                            }
                            if this.dragging_scrollbar {
                                this.scroll_to_scrollbar_y(ev.position.y, cx);
                                return;
                            }
                            if this.selecting
                                && let Some(ref pty) = this.session
                            {
                                let snap = pty.snapshot(this.dark_theme);
                                if let Some(head) = this.hit_cell(ev.position, &snap)
                                    && let Some((anchor, _)) = this.selection
                                {
                                    this.selection = Some((anchor, head));
                                    cx.notify();
                                }
                            }
                        });
                    });
                    let up_ent = drag_entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if !phase.capture() || ev.button != MouseButton::Left {
                            return;
                        }
                        if let Some(ent) = up_ent.upgrade() {
                            ent.update(cx, |this, cx| {
                                this.dragging_scrollbar = false;
                                if this.selecting {
                                    this.selecting = false;
                                    if let Some((a, b)) = this.selection
                                        && a == b
                                    {
                                        this.selection = None;
                                        cx.notify();
                                    }
                                }
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        });

        div()
            .id("pty-interactive-surface")
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.emit(TerminalSurfaceEvent::FocusRequested);
                    window.focus(&this.focus_handle, cx);
                    let Some(ref pty) = this.session else {
                        cx.stop_propagation();
                        return;
                    };
                    let snap = pty.snapshot(this.dark_theme);
                    // Clicking the right-edge scrollbar track jumps/drags scrollback history
                    if snap.scrollback_len > 0
                        && !snap.alternate_screen
                        && let Some(bounds) = this.last_bounds
                        && ev.position.x >= bounds.right() - px(SCROLLBAR_GUTTER + 4.)
                    {
                        this.dragging_scrollbar = true;
                        this.selecting = false;
                        this.scroll_to_scrollbar_y(ev.position.y, cx);
                        cx.stop_propagation();
                        return;
                    }
                    let Some((row, col)) = this.hit_cell(ev.position, &snap) else {
                        this.selection = None;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    };

                    // Cmd+Click opens detected http(s):// URL in Kwork's built-in browser
                    if ev.modifiers.platform
                        && let Some(url) = url_at(&snap, row, col)
                    {
                        cx.emit(TerminalSurfaceEvent::OpenUrl(url));
                        cx.stop_propagation();
                        return;
                    }

                    if ev.click_count >= 3 {
                        let last_c = snap.cols.saturating_sub(1) as usize;
                        this.selection = Some(((row, 0), (row, last_c)));
                        this.selecting = false;
                    } else if ev.click_count == 2 {
                        if let Some(r_data) = snap.rows_data.get(row)
                            && let Some((c0, c1)) = word_bounds_at(r_data, col)
                        {
                            this.selection = Some(((row, c0), (row, c1)));
                        }
                        this.selecting = false;
                    } else {
                        this.selection = Some(((row, col), (row, col)));
                        this.selecting = true;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    if this.selecting || this.dragging_scrollbar {
                        this.selecting = false;
                        this.dragging_scrollbar = false;
                        cx.notify();
                    }
                    return;
                }
                if this.dragging_scrollbar {
                    this.scroll_to_scrollbar_y(ev.position.y, cx);
                    return;
                }
                if !this.selecting {
                    return;
                }
                let Some(ref pty) = this.session else {
                    return;
                };
                let snap = pty.snapshot(this.dark_theme);
                if let Some(head) = this.hit_cell(ev.position, &snap)
                    && let Some((anchor, _)) = this.selection
                {
                    this.selection = Some((anchor, head));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_scrollbar = false;
                    if this.selecting {
                        this.selecting = false;
                        // Clear degenerate 1-cell click-without-drag so cursor stays clean.
                        if let Some((a, b)) = this.selection
                            && a == b
                        {
                            this.selection = None;
                            cx.notify();
                        }
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.selecting = false;
                    this.dragging_scrollbar = false;
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.emit(TerminalSurfaceEvent::FocusRequested);
                    window.focus(&this.focus_handle, cx);
                    cx.emit(TerminalSurfaceEvent::ContextMenuRequested(ev.position));
                    cx.stop_propagation();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        entity.update(cx, |surface, cx| surface.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            )
            .when_some(drag_capture, |root, cap| root.child(cap))
    }
}

// ── KarWorkbench Integration (Header + Interactive Terminal + Command Stream) ──

impl KarWorkbench {
    pub fn ensure_interactive_pty(&mut self, cx: &mut Context<Self>) {
        let (rows, cols) = {
            let (r, c) = self.terminal_surface.read(cx).grid_size();
            (if r >= 4 { r } else { 24 }, if c >= 24 { c } else { 96 })
        };
        self.ensure_interactive_pty_with_size(rows, cols, cx);
    }

    pub fn ensure_interactive_pty_with_size(
        &mut self,
        rows: u16,
        cols: u16,
        cx: &mut Context<Self>,
    ) {
        let cwd = self.effective_workspace_dir();
        let needs_spawn = self
            .active_pty
            .as_ref()
            .is_none_or(|p| p.cwd != cwd || !p.is_alive());
        if needs_spawn {
            let rows = if rows >= 4 { rows } else { 24 };
            let cols = if cols >= 24 { cols } else { 96 };
            match InteractivePtySession::spawn(&self.config.chat_dir, &cwd, rows, cols) {
                Ok(pty) => {
                    let dirty_rx = pty.dirty_rx.clone();
                    let pty_ptr = std::sync::Arc::downgrade(&pty);
                    self.active_pty = Some(pty.clone());
                    let surface = self.terminal_surface.clone();
                    cx.spawn(async move |weak, cx| {
                        while dirty_rx.recv().await.is_ok() {
                            let Some(alive_pty) = pty_ptr.upgrade() else {
                                break;
                            };
                            let open = weak
                                .update(cx, |wb, cx| {
                                    let is_current = wb
                                        .active_pty
                                        .as_ref()
                                        .is_some_and(|cur| std::sync::Arc::ptr_eq(cur, &alive_pty));
                                    if is_current {
                                        surface.update(cx, |s, cx| s.notify_pty_output(cx));
                                        cx.notify();
                                    }
                                })
                                .is_ok();
                            if !open {
                                break;
                            }
                        }
                    })
                    .detach();
                    cx.notify();
                }
                Err(err) => {
                    self.notify_warning(format!("启动交互终端失败：{err}"), cx);
                }
            }
        }
    }

    pub fn run_terminal_command_str(
        &mut self,
        raw_cmd: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Uuid> {
        let cmd = raw_cmd.into().trim().to_owned();
        if cmd.is_empty() {
            return None;
        }
        self.terminal_cmd_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        Some(self.enqueue_terminal_command(self.effective_workspace_dir(), cmd, None, cx))
    }

    pub(crate) fn enqueue_terminal_command(
        &mut self, cwd: std::path::PathBuf, cmd: String, invocation: Option<(std::path::PathBuf, Vec<std::ffi::OsString>)>, cx: &mut Context<Self>,
    ) -> Uuid {
        let id = self.register_terminal_run(cwd.clone(), cmd.clone(), cx);
        self.bridge.send(match invocation {
            Some((program, args)) => KarCommand::RunBuildCommand { id, cwd, command: cmd, program, args, env: Default::default() },
            None => KarCommand::RunWorkspaceCommand { id, cwd, command: cmd },
        });
        id
    }

    pub(crate) fn register_terminal_run(
        &mut self, cwd: std::path::PathBuf, cmd: String, cx: &mut Context<Self>,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let started_at = chrono::Local::now().format("%H:%M:%S").to_string();
        self.terminal_runs.push(TerminalRunRecord {
            id,
            command: cmd,
            cwd,
            output: String::new(),
            running: true,
            exit_code: None,
            started_at,
            started_instant: std::time::Instant::now(),
            duration_ms: None,
        });
        if self.terminal_runs.len() > 24
            && let Some(oldest) = self.terminal_runs.iter().position(|run| !run.running)
        {
            let discarded = self.terminal_runs.remove(oldest);
            self.build_task_diagnostics.remove(&discarded.id);
        }
        cx.notify();
        id
    }

    pub fn submit_terminal_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = self.terminal_cmd_input.read(cx).value(cx).trim().to_owned();
        if cmd.is_empty() {
            self.notify_warning("请输入要在当前工作目录执行的终端命令", cx);
            return;
        }
        self.run_terminal_command_str(cmd, window, cx);
    }

    pub(crate) fn render_terminal_dock_body(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_command_stream(false, s, window, cx)
    }

    pub(crate) fn render_bottom_terminal_drawer(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.test_explorer_visible() {
            self.render_test_explorer(s, cx)
        } else if !self.ide_active() && self.windows_build_visible() {
            self.render_windows_build(s, cx)
        } else if self.debugger_visible() {
            self.render_debugger(s, cx)
        } else {
            self.render_command_stream(true, s, window, cx)
        }
    }

    fn render_command_stream(
        &mut self,
        drawer: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let cwd = self.effective_workspace_dir();
        let workspace_name = cwd
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or_else(|| cwd.to_str().unwrap_or("."));
        let view_id = match (drawer, self.ide_active()) {
            (true, true) => "ide-terminal-drawer",
            (true, false) => "terminal-drawer",
            (false, _) => "terminal-panel",
        };

        let ide_dock = drawer && self.ide_active();
        // Default to interactive PTY shell unless user explicitly switches to `命令流` (Tasks).
        // In IDE mode, `dock_header` exposes dedicated Visual Studio `输出 (Output)` and `终端 (Terminal)` tabs.
        let explicit_mode_state = window.use_keyed_state((view_id, 10usize), cx, |_, _| None::<bool>);
        let reveal_build_task = drawer && std::mem::take(&mut self.reveal_build_task);
        if reveal_build_task {
            if ide_dock {
                self.set_ide_output_visible(true);
            } else {
                explicit_mode_state.update(cx, |mode, _| *mode = Some(false));
            }
        }
        let in_pty = if ide_dock {
            !self.ide_output_visible()
        } else {
            explicit_mode_state.read(cx).unwrap_or(true)
        };

        let surface_measured = self.terminal_surface.read(cx).grid_size().0 > 0;
        if in_pty
            && surface_measured
            && self.active_pty.as_ref().is_none_or(|p| p.cwd != cwd)
        {
            self.ensure_interactive_pty(cx);
        }

        let is_open = self.open_menu == Some(Menu::TerminalPresets);
        let terminal_editor = self.terminal_cmd_input.read(cx).editor();
        let stream_focus = terminal_editor.focus_handle(cx);
        let pty_focus = self.pty_focus.clone();

        if self.pty_needs_focus {
            self.pty_needs_focus = false;
            self.blur_active_browser_webview();
            if in_pty {
                window.focus(&pty_focus, cx);
            } else {
                window.focus(&stream_focus, cx);
            }
        }

        let scroll_state = window.use_keyed_state((view_id, 1usize), cx, |window, cx| {
            if in_pty {
                window.focus(&pty_focus, cx);
            } else {
                window.focus(&stream_focus, cx);
            }
            ScrollHandle::new()
        });
        let scroll = scroll_state.read(cx).clone();
        if !in_pty && (reveal_build_task || scroll.max_offset().y + scroll.offset().y <= px(2.)) {
            scroll.scroll_to_bottom();
        }

        let has_cargo = self
            .workspace_tree
            .iter()
            .any(|file| file.name == "Cargo.toml");
        let mut quick_actions = Vec::new();
        for (ix, (_, command)) in QUICK_COMMANDS.iter().enumerate() {
            if (*command == "git status -sb" && !self.git_snapshot.is_repo)
                || (command.starts_with("cargo ") && !has_cargo)
            {
                continue;
            }
            let pty_opt = self.active_pty.clone();
            quick_actions.push(
                menu_icon_item(("terminal-preset", ix), ProIcon::Terminal, *command, s)
                    .on_press(cx, move |this, win, cx| {
                        this.close_menu(cx);
                        this.blur_active_browser_webview();
                        if in_pty
                            && let Some(ref pty) = pty_opt
                            && pty.is_alive()
                        {
                            let _ = pty.send_line(command);
                            win.focus(&this.pty_focus, cx);
                        } else {
                            this.terminal_cmd_input
                                .update(cx, |input, cx| input.set_value(*command, win, cx));
                            win.focus(&this.terminal_cmd_input.focus_handle(cx), cx);
                        }
                    })
                    .into_any_element(),
            );
        }
        let quick_menu = self.render_menu(
            Menu::TerminalPresets,
            MenuPlacement::BelowEnd,
            196.,
            quick_actions,
            s,
            cx,
        );

        let exp_for_strip = explicit_mode_state.clone();
        let mode_strip = SelectionStrip::options(
            (view_id, 20usize),
            loc.pick("终端模式", "Terminal mode"),
            Group::Choices,
            [
                (true, loc.pick("交互终端", "Shell")),
                (false, loc.pick("命令流", "Tasks")),
            ],
            in_pty,
            s,
            cx,
            move |wb, next_pty, win, cx| {
                exp_for_strip.update(cx, |v, _| *v = Some(next_pty));
                wb.blur_active_browser_webview();
                if next_pty {
                    wb.ensure_interactive_pty(cx);
                    win.focus(&wb.pty_focus, cx);
                } else {
                    let f = wb.terminal_cmd_input.focus_handle(cx);
                    win.focus(&f, cx);
                }
                cx.notify();
            },
        );

        let pty_snap = if in_pty {
            if let Some(ref pty) = self.active_pty {
                let snap = pty.snapshot(s.dark);
                for port in &snap.detected_ports {
                    if !self.detected_dev_ports.contains(port) {
                        self.detected_dev_ports.push(*port);
                    }
                }
                Some(snap)
            } else {
                None
            }
        } else {
            None
        };

        let pty_alive = pty_snap.as_ref().is_some_and(|sn| sn.running);
        let pty_tail_for_ai = pty_snap
            .as_ref()
            .map(|sn| sn.plain_tail.clone())
            .unwrap_or_default();
        let pty_has_err = pty_snap.as_ref().is_some_and(|sn| sn.has_error_hint);
        let pty_scroll_off = pty_snap.as_ref().map_or(0, |sn| sn.scrollback_offset);
        let pty_exit_detail = pty_snap.as_ref().and_then(|sn| sn.exit_detail.clone());
        let pty_dims = pty_snap
            .as_ref()
            .filter(|sn| sn.cols > 0 && sn.rows > 0)
            .map(|sn| format!("{}×{}", sn.cols, sn.rows));

        // Top compact header bar
        let clear_cwd = cwd.clone();
        let mut header = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(if ide_dock { 28. } else { ROW_H }))
            .px(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(if ide_dock { s.stage } else { s.tray })
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .font_features(tnum_features())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(!ide_dock, |row| row.child(div().flex_none().child(mode_strip)))
                    .when(ide_dock && !in_pty, |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FS_TAG))
                                .text_color(s.muted)
                                .child(loc.pick("生成与任务输出", "Build & task output")),
                        )
                    })
                    .when(in_pty, |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .flex_shrink(1.0)
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(status_dot(if pty_alive {
                                    s.pro.green
                                } else {
                                    s.pro.red
                                }))
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(120.))
                                        .truncate()
                                        .child(workspace_name.to_owned()),
                                )
                                .when_some(pty_dims.clone(), |d, dims| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .font_family(mono_font(cx))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(dims),
                                    )
                                }),
                        )
                    })
                    .children(self.detected_dev_ports.iter().take(1).copied().map(|port| {
                        let url = format!("http://localhost:{port}");
                        soft_button_sm(
                            ("term-port-pill", port as usize),
                            format!("localhost:{port} ↗"),
                            s,
                        )
                        .flex_none()
                        .whitespace_nowrap()
                        .on_press(cx, move |wb, win, cx| {
                            wb.open_url_in_browser(&url, false, win, cx);
                        })
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(in_pty && pty_has_err && !ide_dock, |row| {
                        let tail = pty_tail_for_ai.clone();
                        row.child(
                            soft_button_sm("pty-ask-ai", loc.pick("报错追问 AI", "Ask AI"), s)
                                .on_press(cx, move |wb, win, cx| {
                                    let excerpt: String = tail
                                        .lines()
                                        .rev()
                                        .take(36)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    let q = format!(
                                        "请分析以下终端报错并给出修复方案：\n```\n{excerpt}\n```"
                                    );
                                    wb.fill_starter_prompt(&q, win, cx);
                                }),
                        )
                    })
                    .when(in_pty, |row| {
                        row.child(
                            icon_button_sm(
                                "pty-ctrl-c",
                                ProIcon::Pause,
                                loc.pick("发送中断信号 (Ctrl+C)", "Send Ctrl+C"),
                                s,
                            )
                            .on_press(cx, |wb, win, cx| {
                                if let Some(ref pty) = wb.active_pty {
                                    let _ = pty.send_interrupt();
                                }
                                win.focus(&wb.pty_focus, cx);
                            }),
                        )
                        .child(
                            icon_button_sm(
                                "pty-restart",
                                ProIcon::Refresh,
                                loc.pick("重启交互 Shell", "Restart shell"),
                                s,
                            )
                            .on_press(cx, |wb, win, cx| {
                                let alive = wb.active_pty.as_ref().is_some_and(|p| p.is_alive());
                                wb.confirm_or_run(
                                    "restart-pty",
                                    alive && wb.prefs.confirm_terminal_close,
                                    "当前终端进程仍在运行，再次点击确认重启终端",
                                    cx,
                                    |wb, cx| {
                                        if let Some(old) = wb.active_pty.take() {
                                            old.terminate();
                                        }
                                        wb.ensure_interactive_pty(cx);
                                        wb.pty_needs_focus = true;
                                    },
                                );
                                win.focus(&wb.pty_focus, cx);
                            }),
                        )
                    })
                    .child(menu_host(
                        icon_button_sm(
                            "terminal-presets",
                            ProIcon::List,
                            loc.pick("填入常用命令", "Quick commands"),
                            s,
                        )
                        .lit(is_open)
                        .on_press(cx, move |wb, _, cx| {
                            wb.toggle_menu(Menu::TerminalPresets, cx);
                        }),
                        quick_menu,
                    ))
                    .child(
                        icon_button_sm(
                            "terminal-clear-history",
                            ProIcon::Trash,
                            loc.pick("清屏", "Clear"),
                            s,
                        )
                        .on_press(cx, move |this, win, cx| {
                            if in_pty {
                                if let Some(ref pty) = this.active_pty {
                                    let _ = pty.clear_screen();
                                }
                                win.focus(&this.pty_focus, cx);
                            } else {
                                this.terminal_runs
                                    .retain(|run| run.cwd != clear_cwd || run.running);
                                this.build_task_diagnostics
                                    .retain(|id, _| this.terminal_runs.iter().any(|run| &run.id == id));
                            }
                            cx.notify();
                        }),
                    ),
            );

        if drawer && !ide_dock {
            header = header.child(
                icon_button_sm(
                    "terminal-hide",
                    ProIcon::Close,
                    loc.pick("收起终端", "Hide terminal"),
                    s,
                )
                .on_press(cx, move |this, win, cx| {
                    let has_running_task =
                        this.terminal_runs.iter().any(|r| r.running) || (in_pty && pty_alive);
                    let need_confirm = has_running_task && this.prefs.confirm_terminal_close;
                    if need_confirm {
                        let composer_f = this.composer_editor.focus_handle(cx);
                        this.confirm_or_run(
                            "close-bottom-terminal",
                            true,
                            "终端内仍有活跃会话，再次点击收起（或直接按快捷键切换）",
                            cx,
                            |wb, cx| {
                                wb.set_bottom_terminal_open(false, cx);
                            },
                        );
                        if !this.bottom_terminal_open {
                            win.focus(&composer_f, cx);
                        }
                    } else {
                        this.set_bottom_terminal_open(false, cx);
                        win.focus(&this.composer_editor.focus_handle(cx), cx);
                    }
                }),
            );
        }

        let font_sz = self.prefs.code_font_size;
        let line_height = px((font_sz * 1.48).round());

        let content_area: AnyElement = if in_pty {
            let pty_clone = self.active_pty.clone();
            self.terminal_surface.update(cx, |surface, _| {
                surface.sync_props(pty_clone, font_sz, s.dark, drawer, loc);
            });

            let surface_el = self.terminal_surface.clone();
            let has_exited_banner = !pty_alive && self.active_pty.is_some();
            let scroll_pill = (pty_scroll_off > 0).then(|| {
                let label = if loc == UiLocale::Zh {
                    format!("↑ {pty_scroll_off} 行 · 回到最新")
                } else {
                    format!("↑ {pty_scroll_off} lines · Jump to bottom")
                };
                div()
                    .absolute()
                    .right(px(14.))
                    .bottom(px(if has_exited_banner { 58. } else { 12. }))
                    .child(
                        Tactile::soft("pty-jump-bottom", s)
                            .h(px(26.))
                            .px(px(10.))
                            .radius(R_PILL)
                            .fills(s.card, s.soft)
                            .outlined(s.line, s.line_strong)
                            .gap(px(5.))
                            .child(pro_icon(ProIcon::ChevronDown, 12., s.muted))
                            .child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.ink)
                                    .child(label),
                            )
                            .on_press(cx, |wb, win, cx| {
                                if let Some(ref pty) = wb.active_pty {
                                    pty.scroll_to_bottom();
                                }
                                win.focus(&wb.pty_focus, cx);
                                cx.notify();
                            }),
                    )
            });

            let exited_banner = has_exited_banner.then(|| {
                let detail = pty_exit_detail
                    .unwrap_or_else(|| loc.pick("终端会话已结束", "Terminal session ended").into());
                div()
                    .absolute()
                    .left(px(12.))
                    .right(px(12.))
                    .bottom(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(R_CTRL))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(status_dot(s.pro.red))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(detail),
                            ),
                    )
                    .child(
                        primary_button_sm(
                            "pty-relaunch-exited",
                            loc.pick("重新启动", "Restart"),
                            s,
                        )
                        .flex_none()
                        .whitespace_nowrap()
                        .on_press(cx, |wb, win, cx| {
                            if let Some(old) = wb.active_pty.take() {
                                old.terminate();
                            }
                            wb.ensure_interactive_pty(cx);
                            win.focus(&wb.pty_focus, cx);
                            cx.notify();
                        }),
                    )
            });

            let has_sel = self.terminal_surface.read(cx).selected_text().is_some();
            let mut ctx_rows: Vec<AnyElement> = vec![
                menu_icon_item("pty-ctx-copy", ProIcon::Copy, loc.pick("复制", "Copy"), s)
                    .disabled(!has_sel)
                    .child(menu_hint("⌘C", s))
                    .on_press(cx, |wb, _, cx| {
                        wb.close_menu(cx);
                        wb.terminal_surface.update(cx, |surf, cx| {
                            surf.copy_selection(cx);
                        });
                    })
                    .into_any_element(),
                menu_icon_item(
                    "pty-ctx-paste",
                    ProIcon::ClipboardDoc,
                    loc.pick("粘贴", "Paste"),
                    s,
                )
                .child(menu_hint("⌘V", s))
                .on_press(cx, |wb, _, cx| {
                    wb.close_menu(cx);
                    wb.terminal_surface.update(cx, |surf, cx| {
                        surf.paste_clipboard(cx);
                    });
                })
                .into_any_element(),
                menu_icon_item(
                    "pty-ctx-select-all",
                    ProIcon::Check,
                    loc.pick("全选当前屏", "Select screen"),
                    s,
                )
                .child(menu_hint("⌘A", s))
                .on_press(cx, |wb, _, cx| {
                    wb.close_menu(cx);
                    wb.terminal_surface.update(cx, |surf, cx| {
                        surf.select_all(cx);
                    });
                })
                .into_any_element(),
            ];
            if has_sel {
                ctx_rows.push(menu_divider(s).into_any_element());
                ctx_rows.push(
                    menu_icon_item(
                        "pty-ctx-ask-ai",
                        ProIcon::Sparkles,
                        loc.pick("选中内容追问 AI", "Ask AI about selection"),
                        s,
                    )
                    .on_press(cx, |wb, win, cx| {
                        wb.close_menu(cx);
                        if let Some(sel) = wb.terminal_surface.read(cx).selected_text() {
                            let q = format!("请分析以下终端输出：\n```\n{sel}\n```");
                            wb.fill_starter_prompt(&q, win, cx);
                        }
                    })
                    .into_any_element(),
                );
            }
            ctx_rows.push(menu_divider(s).into_any_element());
            ctx_rows.push(
                menu_icon_item("pty-ctx-clear", ProIcon::Trash, loc.pick("清屏", "Clear"), s)
                    .on_press(cx, |wb, win, cx| {
                        wb.close_menu(cx);
                        wb.terminal_surface.update(cx, |surf, cx| {
                            surf.selection = None;
                            if let Some(ref pty) = surf.session {
                                let _ = pty.clear_screen();
                            }
                            cx.notify();
                        });
                        win.focus(&wb.pty_focus, cx);
                    })
                    .into_any_element(),
            );
            let pty_ctx_menu = self.render_menu_at_cursor(
                Menu::TerminalContext,
                MenuPlacement::BelowStart,
                196.,
                ctx_rows,
                s,
                cx,
            );

            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(surface_el)
                .when_some(scroll_pill, |box_el, pill| box_el.child(pill))
                .when_some(exited_banner, |box_el, banner| box_el.child(banner))
                .child(pty_ctx_menu)
                .into_any_element()
        } else {
            let mut lines = div()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_col()
                .font_family(mono_font(cx))
                .text_size(px(font_sz))
                .line_height(line_height)
                .text_color(s.ink);

            let mut run_count = 0usize;
            for run in self.terminal_runs.iter().filter(|r| r.cwd == cwd) {
                run_count += 1;
                let line = div()
                    .min_h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(format!("{workspace_name} $ {}", run.command)),
                    );
                let run_id = run.id;
                let failed = run.exit_code.is_some_and(|code| code != 0);
                let actions = if run.running {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(isolated_spinner(
                            ("terminal-run-spin", run_id.as_u128() as usize),
                            10.,
                            s.muted,
                            window,
                            cx,
                        ))
                        .child(
                            icon_button_xs(
                                SharedString::from(format!("terminal-stop-{run_id}")),
                                ProIcon::Pause,
                                loc.pick("终止命令", "Stop command"),
                                s,
                            )
                            .on_press(cx, move |this, _, _| {
                                this.bridge
                                    .send(KarCommand::KillWorkspaceCommand { id: run_id });
                            }),
                        )
                        .into_any_element()
                } else {
                    let enabled = self.access_mode.is_writable()
                        || matches!(self.access_mode, crate::types::ChatAccessMode::NoneSelected);
                    let out_copy = run.output.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(!out_copy.trim().is_empty(), |d| {
                            d.child(
                                icon_button_xs(
                                    SharedString::from(format!("terminal-copy-{run_id}")),
                                    ProIcon::Copy,
                                    loc.pick("复制输出", "Copy output"),
                                    s,
                                )
                                .on_press(cx, move |this, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        out_copy.clone(),
                                    ));
                                    this.notify_toast(
                                        this.ui_locale.pick("已复制命令输出", "Output copied"),
                                        cx,
                                    );
                                }),
                            )
                        })
                        .when_some(run.exit_code, |d, code| {
                            d.child(
                                div()
                                    .px(px(5.))
                                    .rounded(px(R_PILL))
                                    .bg(if failed { s.pro.red_soft } else { s.tray })
                                    .text_size(px(FS_TAG))
                                    .text_color(if failed { s.pro.red_ink } else { s.muted })
                                    .child(format!("exit {code}")),
                            )
                        })
                        .when(failed && !ide_dock, |d| {
                            d.child(
                                soft_button_sm(
                                    SharedString::from(format!("terminal-explain-{run_id}")),
                                    loc.pick("追问 AI", "Ask AI"),
                                    s,
                                )
                                .disabled(!enabled)
                                .on_press(cx, move |this, win, cx| {
                                    this.draft_terminal_question(run_id, win, cx)
                                }),
                            )
                        })
                        .into_any_element()
                };
                lines = lines.child(line.child(actions));
                if !run.output.is_empty() {
                    lines = lines.child(
                        div()
                            .w_full()
                            .pb(px(6.))
                            .text_color(s.text)
                            .child(run.output.trim_end_matches('\n').to_owned()),
                    );
                }
                if let Some(diagnostics) = self.build_task_diagnostics.get(&run_id) {
                    if let Some(path) = diagnostics.artifact.clone() {
                        lines = lines.child(
                            soft_button_sm(
                                SharedString::from(format!("windows-artifact-{run_id}")),
                                loc.pick("显示 Windows 构建产物", "Show Windows build artifacts"),
                                s,
                            )
                            .on_press(cx, move |_, _, cx| cx.reveal_path(&path)),
                        );
                    }
                    for (index, diagnostic) in diagnostics.items.iter().enumerate() {
                        let place = diagnostic.location.clone();
                        let level = if diagnostic.is_warning {
                            loc.pick("警告", "Warning")
                        } else {
                            loc.pick("错误", "Error")
                        };
                        let description = format!(
                            "{level} · {}:{}:{} · {}",
                            place.path.display(), place.line + 1, place.column + 1, diagnostic.message,
                        );
                        lines = lines.child(
                            Tactile::ghost((SharedString::from(format!("build-diagnostic-{run_id}")), index), s)
                                .w_full().justify_start().px(px(6.))
                                .text_color(if diagnostic.is_warning { s.muted } else { s.pro.red_ink })
                                .aria(description.clone())
                                .child(div().min_w_0().truncate().child(description))
                                .on_press(cx, move |this, window, cx| {
                                    this.open_source_at(place.clone(), window, cx);
                                }),
                        );
                    }
                }
            }
            if ide_dock && run_count == 0 {
                lines = lines.child(
                    div()
                        .py(px(6.))
                        .font_family(crate::ui_primitives::ui_font(cx))
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "尚无生成或任务输出 — 点击工具栏「生成」或按 ⌘F9 / F6 开始构建，也可在下方直接运行命令。",
                            "No build or task output yet — click Build or press ⌘F9 / F6, or run a command below.",
                        )),
                );
            }

            let populated = !terminal_editor.read(cx).value().trim().is_empty();
            let prompt = div()
                .min_h(px(26.))
                .pt(px(4.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .max_w(px(190.))
                        .truncate()
                        .flex_none()
                        .text_color(s.muted)
                        .child(format!("{workspace_name} $")),
                )
                .child(
                    div()
                        .h(px((font_sz + 7.).max(22.)))
                        .flex_1()
                        .min_w_0()
                        .child(terminal_editor.clone()),
                )
                .when(populated, |d| {
                    d.child(
                        Tactile::primary("terminal-submit", s)
                            .flex_none()
                            .size(px(24.))
                            .radius(R_SM)
                            .justify_center()
                            .tip(loc.pick("运行命令", "Run command"))
                            .child(pro_icon(ProIcon::ArrowRight, 12., s.on_primary))
                            .on_press(cx, |this, win, cx| this.submit_terminal_input(win, cx)),
                    )
                });
            let editor_for_focus = terminal_editor.clone();
            div()
                .id("terminal-output-scroll")
                .track_scroll(&scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |wb, _, win, cx| {
                        wb.blur_active_browser_webview();
                        win.focus(&editor_for_focus.focus_handle(cx), cx);
                        win.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .child(lines.child(prompt))
                .into_any_element()
        };

        div()
            .id(view_id)
            .relative()
            .size_full()
            .when(drawer, |d| d.bg(s.surface))
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(drawer, |d| {
                d.child(
                    div()
                        .id("kar-bottom-terminal-resize")
                        .h(px(4.))
                        .flex_none()
                        .cursor_row_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|wb, ev: &MouseDownEvent, _, cx| {
                                wb.blur_active_browser_webview();
                                wb.dragging_terminal = true;
                                wb.terminal_drag_anchor =
                                    Some((f32::from(ev.position.y), wb.bottom_terminal_h));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .child(header)
            .child(content_area)
            .into_any_element()
    }

    fn draft_terminal_question(
        &mut self,
        run_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.terminal_runs.iter().find(|run| run.id == run_id) else {
            return;
        };
        let output = run
            .output
            .lines()
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let question = format!(
            "{}: `{}` ({}: {}, exit {})\n\n{}",
            self.ui_locale
                .pick("请分析这条命令的错误", "Explain this command failure"),
            run.command,
            self.ui_locale.pick("目录", "directory"),
            run.cwd.display(),
            run.exit_code.unwrap_or(-1),
            output
        );
        self.composer_editor.update(cx, |editor, cx| {
            let draft = if editor.value().is_empty() {
                question
            } else {
                format!("{}\n\n{question}", editor.value())
            };
            editor.set_value(draft, window, cx);
        });
        self.reveal_chat_composer(window, cx);
        self.notify_toast(
            self.ui_locale
                .pick("已将报错添加到对话草稿", "Error added to the chat draft"),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalSurface, UiLocale};
    use crate::pty_terminal::InteractivePtySession;
    use gpui::{Bounds, ClipboardItem, EntityInputHandler, TestAppContext, point, px, size};

    #[::core::prelude::v1::test]
    fn terminal_surface_ime_handles_chinese_preedit_commit_unmark_and_cursor_bounds() {
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (surface, w) = app.add_window_view(|w, cx| TerminalSurface::new(w, cx));
        let pty = InteractivePtySession::for_test_bytes(12, 60, b"user@mac % ");

        w.update(|window, cx| {
            surface.update(cx, |s, cx| {
                s.sync_props(Some(pty.clone()), 13., true, true, UiLocale::Zh);
                assert!(s.accepts_text_input(window, cx));
                assert_eq!(s.marked_text_range(window, cx), None);

                // 1. User types Pinyin "ni'hao" -> IME marks preedit without leaking to PTY
                s.replace_and_mark_text_in_range(None, "ni'hao", Some(6..6), window, cx);
                assert!(s.is_composing());
                assert_eq!(s.marked_text_range(window, cx), Some(0..6));
                let mut adjusted = None;
                assert_eq!(
                    s.text_for_range(0..6, &mut adjusted, window, cx).as_deref(),
                    Some("ni'hao")
                );
                assert_eq!(adjusted, Some(0..6));

                // 2. macOS asks for candidate window bounds -> always returns valid rect inside bounds
                let el_bounds = Bounds::new(point(px(20.), px(40.)), size(px(500.), px(240.)));
                let rect = s
                    .bounds_for_range(0..6, el_bounds, window, cx)
                    .expect("IME candidate anchor rect");
                assert!(rect.origin.x >= el_bounds.left());
                assert!(rect.origin.y >= el_bounds.top());

                // 3. User updates preedit to Chinese "你好" (2 UTF-16 units) and then commits
                s.replace_and_mark_text_in_range(Some(0..6), "你好", Some(2..2), window, cx);
                assert_eq!(s.marked_text_range(window, cx), Some(0..2));
                assert_eq!(s.text_length_utf16(window, cx), Some(2));

                s.replace_text_in_range(None, "你好世界", window, cx);
                assert!(!s.is_composing());
                assert_eq!(s.marked_text_range(window, cx), None);

                // 4. Third-party IME commit via unmark_text clears marked text cleanly
                s.replace_and_mark_text_in_range(None, "测试", Some(2..2), window, cx);
                assert!(s.is_composing());
                s.unmark_text(window, cx);
                assert!(!s.is_composing());
                assert_eq!(s.marked_text_range(window, cx), None);
            });
        });
    }

    #[::core::prelude::v1::test]
    fn terminal_surface_handles_surrogate_emoji_ime_out_of_bounds_and_selection_copy() {
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (surface, w) = app.add_window_view(|w, cx| TerminalSurface::new(w, cx));
        let pty = InteractivePtySession::for_test_bytes(
            6,
            40,
            "echo 你好世界 🚀\r\n第二行输出".as_bytes(),
        );

        w.update(|window, cx| {
            surface.update(cx, |s, cx| {
                s.sync_props(Some(pty.clone()), 13., false, true, UiLocale::Zh);

                // Surrogate-pair emoji (2 UTF-16 code units each) + mid-surrogate/OOB query never panics
                s.replace_and_mark_text_in_range(None, "🚀中文", Some(1..99), window, cx);
                assert_eq!(s.text_length_utf16(window, cx), Some(4));
                let mut adjusted = None;
                let sub = s.text_for_range(1..99, &mut adjusted, window, cx).unwrap();
                assert!(!sub.is_empty());

                // Paste clears preedit & selection cleanly
                s.select_all(cx);
                let copied = s.selected_text().expect("selected text");
                assert!(copied.contains("echo 你好世界"));
                assert!(copied.contains("第二行输出"));
                assert!(s.copy_selection(cx));

                s.paste(ClipboardItem::new_string("ls -la\n".into()), window, cx);
                assert!(!s.is_composing());
                assert!(s.selected_text().is_none());
            });
        });
    }
}
