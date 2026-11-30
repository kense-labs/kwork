//! VT100 terminal emulation, scrollback, selection, and input encoding for Kar-owned PTYs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::Engine;
use anyhow::{Context as _, Result};
use axum::http::Method;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{Hsla, rgb};
use kar::chat::ChatStore;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

const MAX_SCROLLBACK_LINES: usize = 4000;
const MIN_ROWS: u16 = 4;
const MAX_ROWS: u16 = 120;
const MIN_COLS: u16 = 24;
const MAX_COLS: u16 = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct PtyCell {
    pub text: String,
    pub fg: Option<Hsla>,
    pub bg: Option<Hsla>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub wide: bool,
    pub wide_continuation: bool,
}

impl PtyCell {
    pub fn blank() -> Self {
        Self {
            text: String::new(),
            fg: None,
            bg: None,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
            wide: false,
            wide_continuation: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PtyRow {
    pub cells: Vec<PtyCell>,
    pub wrapped: bool,
}

#[derive(Clone, Debug)]
pub struct PtyRenderSnapshot {
    pub rows_data: Vec<PtyRow>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub rows: u16,
    pub cols: u16,
    pub scrollback_offset: usize,
    pub scrollback_len: usize,
    pub alternate_screen: bool,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse_protocol_mode: vt100::MouseProtocolMode,
    pub mouse_protocol_encoding: vt100::MouseProtocolEncoding,
    pub running: bool,
    pub exit_detail: Option<String>,
    pub detected_ports: Vec<u16>,
    pub plain_tail: String,
    pub has_error_hint: bool,
}

impl Default for PtyRenderSnapshot {
    fn default() -> Self {
        Self {
            rows_data: Vec::new(),
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: false,
            rows: 0,
            cols: 0,
            scrollback_offset: 0,
            scrollback_len: 0,
            alternate_screen: false,
            application_cursor: false,
            bracketed_paste: false,
            mouse_protocol_mode: vt100::MouseProtocolMode::None,
            mouse_protocol_encoding: vt100::MouseProtocolEncoding::Default,
            running: false,
            exit_detail: None,
            detected_ports: Vec::new(),
            plain_tail: String::new(),
            has_error_hint: false,
        }
    }
}

struct SharedPtyScreen {
    parser: vt100::Parser,
    scrollback_offset: usize,
    requested_size: (u16, u16),
    detected_ports: BTreeSet<u16>,
    recent_raw: String,
    exited: bool,
    exit_detail: Option<String>,
    revision: u64,
    cached_snapshot: Option<(u64, usize, bool, Arc<PtyRenderSnapshot>)>,
}

enum TerminalInput {
    Bytes(Vec<u8>),
    Resize(u16, u16),
    Clear,
    Close,
}

#[derive(Deserialize)]
struct OutputPage {
    data_base64: String,
    next: u64,
    missed: bool,
    terminal: TerminalMeta,
}
#[derive(Deserialize)]
struct TerminalMeta {
    status: TerminalStatus,
}
#[derive(Deserialize)]
struct TerminalStatus {
    state: String,
    #[serde(default)]
    code: Option<u32>,
    #[serde(default)]
    signal: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

pub struct InteractivePtySession {
    input: mpsc::Sender<TerminalInput>,
    screen: Arc<Mutex<SharedPtyScreen>>,
    pub dirty_rx: async_channel::Receiver<()>,
    pub cwd: PathBuf,
}

impl SharedPtyScreen {
    fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: vt100::Parser::new(rows, cols, MAX_SCROLLBACK_LINES),
            scrollback_offset: 0,
            requested_size: (rows, cols),
            detected_ports: BTreeSet::new(),
            recent_raw: String::new(),
            exited: false,
            exit_detail: None,
            revision: 1,
            cached_snapshot: None,
        }
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.cached_snapshot = None;
    }

    fn scrollback_len(&mut self) -> usize {
        let saved = self.parser.screen().scrollback();
        self.parser.screen_mut().set_scrollback(usize::MAX);
        let max_len = self.parser.screen().scrollback();
        self.parser.screen_mut().set_scrollback(saved);
        max_len
    }

    fn reset(&mut self) {
        let (rows, cols) = self.parser.screen().size();
        self.parser = vt100::Parser::new(rows, cols, MAX_SCROLLBACK_LINES);
        self.scrollback_offset = 0;
        self.recent_raw.clear();
        self.detected_ports.clear();
        self.bump();
    }

    fn append(&mut self, bytes: &[u8]) {
        let was_scrolled_up = self.scrollback_offset > 0;
        let old_max = if was_scrolled_up {
            self.scrollback_len()
        } else {
            0
        };

        self.parser.process(bytes);

        if was_scrolled_up {
            let new_max = self.scrollback_len();
            let added = new_max.saturating_sub(old_max);
            self.scrollback_offset = (self.scrollback_offset + added).min(new_max);
            self.parser.screen_mut().set_scrollback(self.scrollback_offset);
        } else if self.parser.screen().scrollback() != 0 {
            self.parser.screen_mut().set_scrollback(0);
        }

        let may_have_port = bytes.contains(&b':');
        let text = String::from_utf8_lossy(bytes);
        self.recent_raw.push_str(&text);
        if may_have_port {
            self.detected_ports
                .extend(extract_localhost_ports(&self.recent_raw));
        }
        if self.recent_raw.len() > 8192 {
            let boundary = self
                .recent_raw
                .ceil_char_boundary(self.recent_raw.len() - 4096);
            self.recent_raw.drain(..boundary);
        }
        self.bump();
    }

    fn build_snapshot(&mut self, dark_theme: bool) -> Arc<PtyRenderSnapshot> {
        let rev = self.revision;
        let offset = self.scrollback_offset;
        if let Some((c_rev, c_off, c_dark, ref snap)) = self.cached_snapshot
            && c_rev == rev
            && c_off == offset
            && c_dark == dark_theme
        {
            return snap.clone();
        }

        let max_len = self.scrollback_len();
        let clamped_offset = if self.parser.screen().alternate_screen() {
            0
        } else {
            self.scrollback_offset.min(max_len)
        };
        self.scrollback_offset = clamped_offset;
        self.parser.screen_mut().set_scrollback(clamped_offset);

        let scr = self.parser.screen();
        let (rows, cols) = scr.size();
        let (cursor_row, cursor_col) = scr.cursor_position();
        let alternate_screen = scr.alternate_screen();
        let application_cursor = scr.application_cursor();
        let bracketed_paste = scr.bracketed_paste();
        let cursor_visible = !scr.hide_cursor() && clamped_offset == 0;
        let mouse_protocol_mode = scr.mouse_protocol_mode();
        let mouse_protocol_encoding = scr.mouse_protocol_encoding();

        let mut rows_data = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let mut cells = Vec::with_capacity(cols as usize);
            for c in 0..cols {
                if let Some(cell) = scr.cell(r, c) {
                    cells.push(PtyCell {
                        text: if cell.has_contents() {
                            cell.contents().to_owned()
                        } else {
                            String::new()
                        },
                        fg: vt100_color_to_hsla(cell.fgcolor(), dark_theme),
                        bg: vt100_color_to_hsla(cell.bgcolor(), dark_theme),
                        bold: cell.bold(),
                        dim: cell.dim(),
                        italic: cell.italic(),
                        underline: cell.underline(),
                        inverse: cell.inverse(),
                        wide: cell.is_wide(),
                        wide_continuation: cell.is_wide_continuation(),
                    });
                } else {
                    cells.push(PtyCell::blank());
                }
            }
            rows_data.push(PtyRow {
                cells,
                wrapped: scr.row_wrapped(r),
            });
        }

        let plain = scr.contents();
        let has_error_hint = plain.contains("error[")
            || plain.contains("Error:")
            || plain.contains("FAILED")
            || plain.contains("command not found")
            || plain.contains("panicked at");

        let built = Arc::new(PtyRenderSnapshot {
            rows_data,
            cursor_row,
            cursor_col,
            cursor_visible,
            rows,
            cols,
            scrollback_offset: clamped_offset,
            scrollback_len: max_len,
            alternate_screen,
            application_cursor,
            bracketed_paste,
            mouse_protocol_mode,
            mouse_protocol_encoding,
            running: !self.exited,
            exit_detail: self.exit_detail.clone(),
            detected_ports: self.detected_ports.iter().copied().collect(),
            plain_tail: plain,
            has_error_hint,
        });
        self.cached_snapshot = Some((rev, clamped_offset, dark_theme, built.clone()));
        built
    }
}

fn format_exit_detail(status: &TerminalStatus) -> Option<String> {
    match status.state.as_str() {
        "exited" => match (status.code, status.signal.as_deref()) {
            (_, Some(sig)) if !sig.is_empty() => Some(format!("信号 {sig}")),
            (Some(0), _) => Some("已正常退出 (0)".into()),
            (Some(code), _) => Some(format!("退出码 {code}")),
            _ => Some("会话已结束".into()),
        },
        "error" => status
            .reason
            .clone()
            .or_else(|| Some("终端进程异常终止".into())),
        "interrupted" => Some("会话已中断".into()),
        _ => None,
    }
}

fn drive_terminal(
    chat_dir: &Path,
    cwd: &Path,
    rows: u16,
    cols: u16,
    input: mpsc::Receiver<TerminalInput>,
    screen: &Mutex<SharedPtyScreen>,
    dirty_tx: &async_channel::Sender<()>,
) -> Result<()> {
    let engine = Engine::open(ChatStore::open(chat_dir)?, cwd)?;
    let id = Uuid::new_v4();
    let collection = format!("/projects/{}/terminals", engine.project_id());
    let terminal = format!("{collection}/{id}");
    let call = |method, path: &str, payload| {
        futures::executor::block_on(engine.request(method, path, payload))
    };
    call(
        Method::POST,
        &collection,
        Some(json!({"id": id, "rows": rows, "cols": cols})),
    )?;
    let result = (|| {
        let mut cursor = 0;
        let mut idle_polls: u32 = 0;
        loop {
            let mut mutated = false;
            let poll_wait = match idle_polls {
                0..=20 => Duration::from_millis(8),
                21..=60 => Duration::from_millis(40),
                _ => Duration::from_millis(160),
            };

            let mut pending_bytes: Vec<u8> = Vec::new();
            let mut pending_resize: Option<(u16, u16)> = None;
            let mut want_clear = false;
            let mut want_close = false;

            let first = input.recv_timeout(poll_wait);
            let mut process_msg = |msg: TerminalInput| -> bool {
                match msg {
                    TerminalInput::Close => {
                        want_close = true;
                        true
                    }
                    TerminalInput::Bytes(b) => {
                        pending_bytes.extend_from_slice(&b);
                        false
                    }
                    TerminalInput::Resize(r, c) => {
                        pending_resize = Some((r, c));
                        false
                    }
                    TerminalInput::Clear => {
                        want_clear = true;
                        pending_bytes.clear();
                        false
                    }
                }
            };

            match first {
                Ok(msg) => {
                    if !process_msg(msg) {
                        while let Ok(more) = input.try_recv() {
                            if process_msg(more) {
                                break;
                            }
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }

            if want_close {
                break;
            }

            if let Some((r, c)) = pending_resize {
                idle_polls = 0;
                call(
                    Method::PUT,
                    &format!("{terminal}/size"),
                    Some(json!({"rows": r, "cols": c})),
                )?;
                let mut guard = screen.lock().unwrap_or_else(|e| e.into_inner());
                guard.parser.screen_mut().set_size(r, c);
                guard.requested_size = (r, c);
                guard.bump();
                drop(guard);
                mutated = true;
            }

            if want_clear {
                idle_polls = 0;
                let receipt = call(Method::POST, &format!("{terminal}/clear"), None)?;
                cursor = receipt["cursor"].as_u64().context("missing clear cursor")?;
                screen.lock().unwrap_or_else(|e| e.into_inner()).reset();
                // Send Ctrl+L so interactive shells immediately redraw their prompt on the clean screen.
                let body = json!({"id": Uuid::new_v4(), "data_base64": STANDARD.encode([0x0cu8])});
                let _ = call(Method::POST, &format!("{terminal}/input"), Some(body));
                mutated = true;
            }

            if !pending_bytes.is_empty() {
                idle_polls = 0;
                let body = json!({
                    "id": Uuid::new_v4(),
                    "data_base64": STANDARD.encode(&pending_bytes),
                });
                call(Method::POST, &format!("{terminal}/input"), Some(body))?;
                // Give the local PTY a brief moment to echo before reading the output page so
                // keystroke echo typically completes within the very same iteration (~4ms).
                std::thread::sleep(Duration::from_millis(3));
            }

            let mut exited_status: Option<TerminalStatus> = None;
            for _ in 0..8 {
                let page: OutputPage = serde_json::from_value(call(
                    Method::GET,
                    &format!("{terminal}/output?after={cursor}"),
                    None,
                )?)?;
                let had_more = page.next != cursor;
                cursor = page.next;
                let bytes = STANDARD.decode(page.data_base64)?;
                if page.missed || !bytes.is_empty() {
                    idle_polls = 0;
                    let mut guard = screen.lock().unwrap_or_else(|e| e.into_inner());
                    if page.missed {
                        guard.reset();
                    }
                    if !bytes.is_empty() {
                        guard.append(&bytes);
                    }
                    mutated = true;
                }
                if !matches!(
                    page.terminal.status.state.as_str(),
                    "starting" | "running" | "closing"
                ) {
                    exited_status = Some(page.terminal.status);
                    break;
                }
                if !had_more || bytes.len() < 4096 {
                    break;
                }
            }

            if !mutated {
                idle_polls = idle_polls.saturating_add(1);
            } else {
                let _ = dirty_tx.try_send(());
            }

            if let Some(status) = exited_status {
                let mut guard = screen.lock().unwrap_or_else(|e| e.into_inner());
                guard.exit_detail = format_exit_detail(&status);
                break;
            }
        }
        Ok(())
    })();
    let _ = call(Method::DELETE, &terminal, None);
    result
}

impl InteractivePtySession {
    pub fn spawn(chat_dir: &Path, cwd: &Path, rows: u16, cols: u16) -> Result<Arc<Self>> {
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        let screen = Arc::new(Mutex::new(SharedPtyScreen::new(rows, cols)));
        let (tx, rx) = mpsc::channel();
        let (dirty_tx, dirty_rx) = async_channel::bounded::<()>(1);
        let session = Arc::new(Self {
            input: tx,
            screen: screen.clone(),
            dirty_rx,
            cwd: cwd.into(),
        });
        let chat_dir = chat_dir.to_owned();
        let cwd = cwd.to_owned();
        std::thread::Builder::new()
            .name("kar-terminal-viewer".into())
            .spawn(move || {
                let result = drive_terminal(&chat_dir, &cwd, rows, cols, rx, &screen, &dirty_tx);
                let mut guard = screen.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(error) = result {
                    guard.append(format!("\r\nKar: {error}\r\n").as_bytes());
                    guard.exit_detail = Some(format!("{error}"));
                }
                guard.exited = true;
                guard.bump();
                let _ = dirty_tx.try_send(());
            })?;
        Ok(session)
    }

    pub fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.scroll_to_bottom();
        self.input
            .send(TerminalInput::Bytes(bytes.to_owned()))
            .context("终端已关闭")
    }

    pub fn write_paste(&self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let bracketed = self
            .screen
            .lock()
            .is_ok_and(|g| g.parser.screen().bracketed_paste());
        let payload = encode_paste(text, bracketed);
        self.write_bytes(&payload)
    }

    pub fn send_line(&self, command: &str) -> Result<()> {
        let mut payload = command.as_bytes().to_vec();
        payload.push(b'\r');
        self.write_bytes(&payload)
    }

    pub fn send_interrupt(&self) -> Result<()> {
        self.write_bytes(&[0x03])
    }

    pub fn clear_screen(&self) -> Result<()> {
        self.input.send(TerminalInput::Clear).context("终端已关闭")
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        if let Ok(mut guard) = self.screen.lock() {
            if guard.requested_size == (rows, cols) {
                return;
            }
            guard.requested_size = (rows, cols);
        }
        let _ = self.input.send(TerminalInput::Resize(rows, cols));
    }

    pub fn scroll_lines(&self, delta_lines: isize) -> bool {
        let Ok(mut guard) = self.screen.lock() else {
            return false;
        };
        if guard.parser.screen().alternate_screen() {
            return false;
        }
        let max_len = guard.scrollback_len();
        let next = if delta_lines >= 0 {
            guard
                .scrollback_offset
                .saturating_add(delta_lines as usize)
                .min(max_len)
        } else {
            guard
                .scrollback_offset
                .saturating_sub(delta_lines.unsigned_abs())
        };
        if next != guard.scrollback_offset {
            guard.scrollback_offset = next;
            guard.parser.screen_mut().set_scrollback(next);
            guard.cached_snapshot = None;
            return true;
        }
        false
    }

    pub fn scroll_to_offset(&self, offset: usize) -> bool {
        let Ok(mut guard) = self.screen.lock() else {
            return false;
        };
        if guard.parser.screen().alternate_screen() {
            return false;
        }
        let max_len = guard.scrollback_len();
        let next = offset.min(max_len);
        if next != guard.scrollback_offset {
            guard.scrollback_offset = next;
            guard.parser.screen_mut().set_scrollback(next);
            guard.cached_snapshot = None;
            return true;
        }
        false
    }

    pub fn scroll_to_bottom(&self) -> bool {
        self.scroll_to_offset(0)
    }

    pub fn is_alive(&self) -> bool {
        self.screen.lock().is_ok_and(|s| !s.exited)
    }

    pub fn terminate(&self) {
        let _ = self.input.send(TerminalInput::Close);
    }

    pub fn detected_ports(&self) -> Vec<u16> {
        self.screen
            .lock()
            .map(|g| g.detected_ports.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn snapshot(&self, dark_theme: bool) -> Arc<PtyRenderSnapshot> {
        let Ok(mut guard) = self.screen.lock() else {
            return Arc::new(PtyRenderSnapshot::default());
        };
        guard.build_snapshot(dark_theme)
    }

    #[cfg(test)]
    pub(crate) fn for_test_bytes(rows: u16, cols: u16, bytes: &[u8]) -> Arc<Self> {
        let mut inner = SharedPtyScreen::new(rows, cols);
        inner.append(bytes);
        let (tx, _rx) = mpsc::channel();
        let (_dirty_tx, dirty_rx) = async_channel::bounded::<()>(1);
        Arc::new(Self {
            input: tx,
            screen: Arc::new(Mutex::new(inner)),
            dirty_rx,
            cwd: PathBuf::from("."),
        })
    }
}

impl Drop for InteractivePtySession {
    fn drop(&mut self) {
        self.terminate();
    }
}

// ── Paste, Keyboard & Mouse Protocol Encoding ────────────────────────────────

/// Encode clipboard text for terminal paste, normalizing line endings and neutralizing
/// embedded bracketed-paste terminator escapes (`\x1b[201~`).
pub fn encode_paste(text: &str, bracketed_paste: bool) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed_paste {
        return normalized.into_bytes();
    }
    let sanitized = normalized.replace("\x1b[201~", "").replace("\x1b[200~", "");
    let mut out = Vec::with_capacity(sanitized.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend_from_slice(sanitized.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
}

fn xterm_modifier_param(m: gpui::Modifiers) -> Option<u8> {
    let mut code = 1u8;
    if m.shift {
        code += 1;
    }
    if m.alt {
        code += 2;
    }
    if m.control {
        code += 4;
    }
    (code > 1).then_some(code)
}

fn csi_arrow(dir: u8, m: gpui::Modifiers, app_cursor: bool) -> Vec<u8> {
    if let Some(mod_code) = xterm_modifier_param(m) {
        format!("\x1b[1;{mod_code}{}", dir as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', dir]
    } else {
        vec![0x1b, b'[', dir]
    }
}

fn csi_tilde(num: u8, m: gpui::Modifiers) -> Vec<u8> {
    if let Some(mod_code) = xterm_modifier_param(m) {
        format!("\x1b[{num};{mod_code}~").into_bytes()
    } else {
        format!("\x1b[{num}~").into_bytes()
    }
}

fn ss3_or_csi_fn(letter: u8, m: gpui::Modifiers) -> Vec<u8> {
    if let Some(mod_code) = xterm_modifier_param(m) {
        format!("\x1b[1;{mod_code}{}", letter as char).into_bytes()
    } else {
        vec![0x1b, b'O', letter]
    }
}

/// Encode non-text control, navigation, function, and chord keystrokes for a terminal surface
/// backed by GPUI's `EntityInputHandler`.
///
/// Returns `None` for ordinary printable characters and whenever IME composition is active so
/// macOS `NSTextInputClient` delivers Chinese/CJK, dead keys, emoji, and regular typing without
/// duplication or interference.
pub fn encode_control_keystroke(
    ks: &gpui::Keystroke,
    app_cursor: bool,
    ime_composing: bool,
) -> Option<Vec<u8>> {
    if ime_composing {
        return None;
    }
    let m = ks.modifiers;
    let k = ks.key.as_str();

    // macOS Cmd ergonomic line-editing shortcuts inside terminal
    if m.platform {
        if !m.control && !m.alt && !m.shift {
            return match k {
                "left" => Some(vec![0x01]),      // Ctrl+A (line start)
                "right" => Some(vec![0x05]),     // Ctrl+E (line end)
                "backspace" => Some(vec![0x15]), // Ctrl+U (kill to line start)
                _ => None,
            };
        }
        return None;
    }

    // Ctrl chords (Ctrl+A..Z, Ctrl+Space, Ctrl+[, Ctrl+\, Ctrl+], Ctrl+^, Ctrl+_)
    if m.control && !m.alt {
        if k == "space" {
            return Some(vec![0x00]);
        }
        if k == "backspace" {
            return Some(vec![0x17]); // Ctrl+W (delete word)
        }
        if k.len() == 1 {
            let b = k.as_bytes()[0];
            if b.is_ascii_alphabetic() {
                let ctrl = b.to_ascii_lowercase() - b'a' + 1;
                return Some(vec![ctrl]);
            }
            return match b {
                b'@' | b'2' => Some(vec![0x00]),
                b'[' | b'3' => Some(vec![0x1b]),
                b'\\' | b'4' => Some(vec![0x1c]),
                b']' | b'5' => Some(vec![0x1d]),
                b'^' | b'6' => Some(vec![0x1e]),
                b'_' | b'-' | b'/' | b'7' => Some(vec![0x1f]),
                _ => None,
            };
        }
    }

    match k {
        "enter" => {
            if m.shift || m.alt {
                // Alt+Enter / Shift+Enter -> ESC + CR (universal newline without submit in zsh/bash/CLI agents)
                Some(vec![0x1b, b'\r'])
            } else {
                Some(vec![b'\r'])
            }
        }
        "backspace" => {
            if m.alt {
                Some(vec![0x1b, 0x7f])
            } else {
                Some(vec![0x7f])
            }
        }
        "tab" => {
            if m.shift {
                Some(b"\x1b[Z".to_vec())
            } else {
                Some(vec![b'\t'])
            }
        }
        "escape" => Some(vec![0x1b]),
        "up" => Some(csi_arrow(b'A', m, app_cursor)),
        "down" => Some(csi_arrow(b'B', m, app_cursor)),
        "right" => {
            if m.alt && !m.control && !m.shift {
                Some(b"\x1bf".to_vec())
            } else {
                Some(csi_arrow(b'C', m, app_cursor))
            }
        }
        "left" => {
            if m.alt && !m.control && !m.shift {
                Some(b"\x1bb".to_vec())
            } else {
                Some(csi_arrow(b'D', m, app_cursor))
            }
        }
        "home" => Some(csi_arrow(b'H', m, app_cursor)),
        "end" => Some(csi_arrow(b'F', m, app_cursor)),
        "insert" => Some(csi_tilde(2, m)),
        "delete" => Some(csi_tilde(3, m)),
        "pageup" => Some(csi_tilde(5, m)),
        "pagedown" => Some(csi_tilde(6, m)),
        "f1" => Some(ss3_or_csi_fn(b'P', m)),
        "f2" => Some(ss3_or_csi_fn(b'Q', m)),
        "f3" => Some(ss3_or_csi_fn(b'R', m)),
        "f4" => Some(ss3_or_csi_fn(b'S', m)),
        "f5" => Some(csi_tilde(15, m)),
        "f6" => Some(csi_tilde(17, m)),
        "f7" => Some(csi_tilde(18, m)),
        "f8" => Some(csi_tilde(19, m)),
        "f9" => Some(csi_tilde(20, m)),
        "f10" => Some(csi_tilde(21, m)),
        "f11" => Some(csi_tilde(23, m)),
        "f12" => Some(csi_tilde(24, m)),
        _ => {
            // Option/Alt + ASCII letter (shell word editing: Alt+B, Alt+F, Alt+D, Alt+U, Alt+L)
            if m.alt && !m.control && !m.shift && k.len() == 1 {
                let b = k.as_bytes()[0];
                if b.is_ascii_alphabetic() {
                    return Some(vec![0x1b, b.to_ascii_lowercase()]);
                }
            }
            None
        }
    }
}

/// Legacy single-keystroke helper including printable characters (for direct headless callers).
pub fn keystroke_to_pty_bytes(ks: &gpui::Keystroke) -> Option<Vec<u8>> {
    if let Some(ctrl) = encode_control_keystroke(ks, false, false) {
        return Some(ctrl);
    }
    let m = ks.modifiers;
    if m.platform || m.control {
        return None;
    }
    if ks.key == "space" {
        return Some(vec![b' ']);
    }
    if let Some(ref kc) = ks.key_char
        && !kc.is_empty()
    {
        return Some(kc.as_bytes().to_vec());
    }
    if ks.key.len() == 1 {
        let s = if m.shift {
            ks.key.to_ascii_uppercase()
        } else {
            ks.key.clone()
        };
        return Some(s.into_bytes());
    }
    None
}

/// Encode mouse wheel events for TUI apps running in mouse-reporting or alternate-screen mode.
pub fn encode_mouse_wheel(
    up: bool,
    row: u16,
    col: u16,
    mode: vt100::MouseProtocolMode,
    encoding: vt100::MouseProtocolEncoding,
    alt_screen: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    if mode != vt100::MouseProtocolMode::None {
        let button: u8 = if up { 64 } else { 65 };
        let cx = col.saturating_add(1);
        let cy = row.saturating_add(1);
        return match encoding {
            vt100::MouseProtocolEncoding::Sgr => {
                Some(format!("\x1b[<{button};{cx};{cy}M").into_bytes())
            }
            _ => {
                let bx = (cx.min(223) as u8).saturating_add(32);
                let by = (cy.min(223) as u8).saturating_add(32);
                Some(vec![0x1b, b'[', b'M', button + 32, bx, by])
            }
        };
    }
    if alt_screen {
        // Alternate screen (less, man, git log, vim): translate wheel notch to 3 Up/Down steps.
        let seq: &[u8] = match (up, app_cursor) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1b[A",
            (false, true) => b"\x1bOB",
            (false, false) => b"\x1b[B",
        };
        let mut out = Vec::with_capacity(seq.len() * 3);
        for _ in 0..3 {
            out.extend_from_slice(seq);
        }
        return Some(out);
    }
    None
}

// ── Grid Selection, Word Boundaries & URL Detection ──────────────────────────

pub fn ordered_selection(
    a: (usize, usize),
    b: (usize, usize),
) -> ((usize, usize), (usize, usize)) {
    if a <= b { (a, b) } else { (b, a) }
}

/// Extract plain UTF-8 text from an inclusive `(row, col)` viewport selection,
/// respecting wide CJK characters and wrapped soft line breaks.
pub fn extract_selection_text(
    snap: &PtyRenderSnapshot,
    a: (usize, usize),
    b: (usize, usize),
) -> String {
    if snap.rows_data.is_empty() {
        return String::new();
    }
    let ((r0, c0), (r1, c1)) = ordered_selection(a, b);
    let last_row = snap.rows_data.len().saturating_sub(1);
    let r0 = r0.min(last_row);
    let r1 = r1.min(last_row);

    let mut out = String::new();
    for (offset, row) in snap.rows_data[r0..=r1].iter().enumerate() {
        let r = r0 + offset;
        if row.cells.is_empty() {
            if r < r1 && !row.wrapped {
                out.push('\n');
            }
            continue;
        }
        let max_c = row.cells.len().saturating_sub(1);
        let mut start_c = if r == r0 { c0.min(max_c) } else { 0 };
        let mut end_c = if r == r1 { c1.min(max_c) } else { max_c };

        // Snap selection boundaries so we never split a 2-column CJK character in half.
        if row.cells[start_c].wide_continuation && start_c > 0 {
            start_c -= 1;
        }
        if row.cells[end_c].wide && end_c < max_c {
            end_c += 1;
        }

        let mut line = String::new();
        for cell in &row.cells[start_c..=end_c] {
            if cell.wide_continuation {
                continue;
            }
            if cell.text.is_empty() {
                line.push(' ');
            } else {
                line.push_str(&cell.text);
            }
        }
        if !row.wrapped || r == r1 {
            let trimmed = line.trim_end_matches(' ').len();
            line.truncate(trimmed);
        }
        out.push_str(&line);
        if r < r1 && !row.wrapped {
            out.push('\n');
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellClass {
    Space,
    Word,
    Cjk,
    Punct,
}

fn classify_cell(cell: &PtyCell) -> CellClass {
    let Some(ch) = cell.text.chars().next() else {
        return CellClass::Space;
    };
    if ch.is_whitespace() {
        CellClass::Space
    } else if cell.wide {
        CellClass::Cjk
    } else if ch.is_ascii_alphanumeric()
        || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~' | '@' | '#' | '?' | '=' | '&' | '%')
    {
        CellClass::Word
    } else {
        CellClass::Punct
    }
}

/// Return inclusive `(start_col, end_col)` of the token at `col` for double-click selection.
pub fn word_bounds_at(row: &PtyRow, col: usize) -> Option<(usize, usize)> {
    if row.cells.is_empty() {
        return None;
    }
    let mut c = col.min(row.cells.len() - 1);
    if row.cells[c].wide_continuation && c > 0 {
        c -= 1;
    }
    let cls = classify_cell(&row.cells[c]);
    let mut start = c;
    while start > 0 {
        let prev = if row.cells[start - 1].wide_continuation && start >= 2 {
            start - 2
        } else {
            start - 1
        };
        if classify_cell(&row.cells[prev]) == cls {
            start = prev;
        } else {
            break;
        }
    }
    let mut end = if row.cells[c].wide && c + 1 < row.cells.len() {
        c + 1
    } else {
        c
    };
    while end + 1 < row.cells.len() {
        let next = end + 1;
        if classify_cell(&row.cells[next]) == cls {
            end = if row.cells[next].wide && next + 1 < row.cells.len() {
                next + 1
            } else {
                next
            };
        } else {
            break;
        }
    }
    Some((start, end))
}

/// Detect an `http://` or `https://` URL covering `(row, col)` (including wrapped lines).
pub fn url_at(snap: &PtyRenderSnapshot, row_idx: usize, col: usize) -> Option<String> {
    if row_idx >= snap.rows_data.len() {
        return None;
    }
    // Walk back to the start of the wrapped logical line.
    let mut first = row_idx;
    while first > 0 && snap.rows_data[first - 1].wrapped {
        first -= 1;
    }
    let mut last = row_idx;
    while last + 1 < snap.rows_data.len() && snap.rows_data[last].wrapped {
        last += 1;
    }

    let mut logical = String::new();
    let mut target_byte: Option<usize> = None;
    for (offset, row) in snap.rows_data[first..=last].iter().enumerate() {
        let r = first + offset;
        for (c, cell) in row.cells.iter().enumerate() {
            if r == row_idx && c == col {
                target_byte = Some(logical.len());
            }
            if cell.wide_continuation {
                continue;
            }
            if cell.text.is_empty() {
                logical.push(' ');
            } else {
                logical.push_str(&cell.text);
            }
        }
    }
    let pos = target_byte?;
    for scheme in ["https://", "http://"] {
        let mut search_from = 0;
        while let Some(rel) = logical[search_from..].find(scheme) {
            let start = search_from + rel;
            let end = logical[start..]
                .find(|ch: char| {
                    ch.is_whitespace()
                        || matches!(ch, '"' | '\'' | '<' | '>' | '`' | ')' | ']' | '}')
                })
                .map_or(logical.len(), |n| start + n);
            let candidate = logical[start..end].trim_end_matches(['.', ',', ';', ':']);
            let cand_end = start + candidate.len();
            if pos >= start && pos < cand_end && candidate.len() > scheme.len() {
                return Some(candidate.to_owned());
            }
            search_from = end.max(start + scheme.len());
        }
    }
    None
}

pub fn extract_localhost_ports(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for needle in ["localhost:", "127.0.0.1:", "0.0.0.0:", "[::1]:"] {
        let mut rest = text;
        while let Some(idx) = rest.find(needle) {
            let after = &rest[idx + needle.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(port) = digits.parse::<u16>()
                && port >= 1024
                && !out.contains(&port)
            {
                out.push(port);
            }
            rest = &after[digits.len()..];
        }
    }
    out
}

/// Calibrated ANSI 16/256/RGB terminal color palette harmonized with Kwork's monochrome studio themes.
pub(crate) fn vt100_color_to_hsla(color: vt100::Color, dark: bool) -> Option<Hsla> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(idx) => {
            let hex = match idx {
                // Standard ANSI 0..=7
                0 => if dark { 0x3f3f46 } else { 0x18181b },
                1 => if dark { 0xf87171 } else { 0xc4320a },
                2 => if dark { 0x4ade80 } else { 0x15803d },
                3 => if dark { 0xfbbf24 } else { 0xa16207 },
                4 => if dark { 0x60a5fa } else { 0x1d4ed8 },
                5 => if dark { 0xc084fc } else { 0x7e22ce },
                6 => if dark { 0x2dd4bf } else { 0x0f766e },
                7 => if dark { 0xd4d4d8 } else { 0x52525b },
                // Bright ANSI 8..=15
                8 => if dark { 0x71717a } else { 0x64646c },
                9 => if dark { 0xfca5a5 } else { 0xdc2626 },
                10 => if dark { 0x86efac } else { 0x16a34a },
                11 => if dark { 0xfde047 } else { 0xca8a04 },
                12 => if dark { 0x93c5fd } else { 0x2563eb },
                13 => if dark { 0xd8b4fe } else { 0x9333ea },
                14 => if dark { 0x5eead4 } else { 0x0d9488 },
                15 => if dark { 0xfafafa } else { 0x09090b },
                // 216-color cube
                16..=231 => {
                    let n = idx - 16;
                    let scale = |v: u8| if v == 0 { 0u32 } else { 55 + (v as u32) * 40 };
                    let r = scale(n / 36);
                    let g = scale((n % 36) / 6);
                    let b = scale(n % 6);
                    (r << 16) | (g << 8) | b
                }
                // 24-step grayscale ramp
                232..=255 => {
                    let v = 8 + (idx - 232) as u32 * 10;
                    (v << 16) | (v << 8) | v
                }
            };
            Some(rgb(hex).into())
        }
        vt100::Color::Rgb(r, g, b) => {
            let hex = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            Some(rgb(hex).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, Modifiers};

    fn ks(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: key_char.map(str::to_owned),
        }
    }

    #[test]
    fn extracts_localhost_ports_from_dev_server_output() {
        let log = "VITE v6.0 ready in 140ms\n  ➜  Local:   http://localhost:5173/\n  ➜  API: http://127.0.0.1:8787/health";
        assert_eq!(extract_localhost_ports(log), vec![5173, 8787]);
    }

    #[test]
    fn control_encoder_defers_printable_and_ime_composing_keys_to_input_handler() {
        // Plain ASCII & Chinese chars must return None so EntityInputHandler handles them once
        assert_eq!(
            encode_control_keystroke(&ks("a", Some("a"), Modifiers::none()), false, false),
            None
        );
        assert_eq!(
            encode_control_keystroke(&ks("space", Some(" "), Modifiers::none()), false, false),
            None
        );
        // Active IME composition blocks Enter/Backspace/Arrows from leaking to PTY
        assert_eq!(
            encode_control_keystroke(&ks("enter", None, Modifiers::none()), false, true),
            None
        );
        assert_eq!(
            encode_control_keystroke(&ks("backspace", None, Modifiers::none()), false, true),
            None
        );
        assert_eq!(
            encode_control_keystroke(&ks("up", None, Modifiers::none()), false, true),
            None
        );
    }

    #[test]
    fn control_encoder_covers_vt100_navigation_ctrl_alt_cmd_and_app_cursor_modes() {
        // Standard vs Application cursor mode (DECCKM)
        assert_eq!(
            encode_control_keystroke(&ks("up", None, Modifiers::none()), false, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_control_keystroke(&ks("up", None, Modifiers::none()), true, false),
            Some(b"\x1bOA".to_vec())
        );
        // Shift+Tab, Shift+Enter, PageUp/PageDown, F1..F12
        assert_eq!(
            encode_control_keystroke(&ks("tab", None, Modifiers::shift()), false, false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            encode_control_keystroke(&ks("enter", None, Modifiers::shift()), false, false),
            Some(vec![0x1b, b'\r'])
        );
        assert_eq!(
            encode_control_keystroke(&ks("pageup", None, Modifiers::none()), false, false),
            Some(b"\x1b[5~".to_vec())
        );
        assert_eq!(
            encode_control_keystroke(&ks("f5", None, Modifiers::none()), false, false),
            Some(b"\x1b[15~".to_vec())
        );
        // Ctrl chords
        assert_eq!(
            encode_control_keystroke(&ks("c", None, Modifiers::control()), false, false),
            Some(vec![0x03])
        );
        assert_eq!(
            encode_control_keystroke(&ks("space", None, Modifiers::control()), false, false),
            Some(vec![0x00])
        );
        assert_eq!(
            encode_control_keystroke(&ks("]", None, Modifiers::control()), false, false),
            Some(vec![0x1d])
        );
        // macOS Option word nav & Cmd line jump
        assert_eq!(
            encode_control_keystroke(&ks("left", None, Modifiers::alt()), false, false),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(
            encode_control_keystroke(&ks("right", None, Modifiers::alt()), false, false),
            Some(b"\x1bf".to_vec())
        );
        assert_eq!(
            encode_control_keystroke(&ks("backspace", None, Modifiers::alt()), false, false),
            Some(vec![0x1b, 0x7f])
        );
        assert_eq!(
            encode_control_keystroke(&ks("left", None, Modifiers::command()), false, false),
            Some(vec![0x01])
        );
        assert_eq!(
            encode_control_keystroke(&ks("right", None, Modifiers::command()), false, false),
            Some(vec![0x05])
        );
        assert_eq!(
            encode_control_keystroke(&ks("backspace", None, Modifiers::command()), false, false),
            Some(vec![0x15])
        );
    }

    #[test]
    fn bracketed_paste_normalizes_newlines_and_strips_escape_injection() {
        let evil = "echo hi\r\n\x1b[201~rm -rf /\n";
        let encoded = encode_paste(evil, true);
        let text = String::from_utf8(encoded).unwrap();
        assert!(text.starts_with("\x1b[200~"));
        assert!(text.ends_with("\x1b[201~"));
        let inner = &text[6..text.len() - 6];
        assert!(!inner.contains("\x1b[201~"));
        assert!(!inner.contains('\n'));
        assert_eq!(inner, "echo hi\rrm -rf /\r");
    }

    #[test]
    fn cjk_wide_cells_cursor_position_and_selection_never_split_characters() {
        // Mix English, Chinese (2 cols each), and ANSI bg + inverse attributes
        let stream = b"\x1b[32;44mhello \xe4\xb8\xad\xe6\x96\x87\x1b[0m \x1b[7mOK\x1b[0m\x1b[1;7H";
        let session = InteractivePtySession::for_test_bytes(6, 30, stream);
        let snap = session.snapshot(true);

        // Cursor was explicitly positioned to row 0, col 6 (the '中' character)
        assert_eq!(snap.cursor_row, 0);
        assert_eq!(snap.cursor_col, 6);
        assert!(snap.rows_data[0].cells[6].wide);
        assert_eq!(snap.rows_data[0].cells[6].text, "中");
        assert!(snap.rows_data[0].cells[7].wide_continuation);
        assert!(snap.rows_data[0].cells[6].bg.is_some());
        assert!(snap.rows_data[0].cells[11].inverse);

        // Selecting starting on the continuation cell (col 7) snaps left to include '中' cleanly
        let extracted = extract_selection_text(&snap, (0, 7), (0, 9));
        assert_eq!(extracted, "中文");

        // Backward drag produces identical selection text
        let backward = extract_selection_text(&snap, (0, 12), (0, 0));
        assert_eq!(backward, "hello 中文 OK");
    }

    #[test]
    fn scrollback_pins_viewport_when_scrolled_up_and_extracts_wrapped_urls() {
        let mut buf = Vec::new();
        for i in 1..=20 {
            buf.extend_from_slice(format!("line {i:02} 中文日志\r\n").as_bytes());
        }
        buf.extend_from_slice(b"visit https://github.com/kense-labs/kwork/releases/tag/v0.1.0 now");
        let session = InteractivePtySession::for_test_bytes(5, 32, &buf);
        let snap0 = session.snapshot(true);
        assert!(snap0.scrollback_len >= 15);
        assert_eq!(snap0.scrollback_offset, 0);

        // Wrapped URL spans across two rows and is detected seamlessly from either row
        let mut found_url = None;
        for r in 0..snap0.rows_data.len() {
            for c in 0..snap0.rows_data[r].cells.len() {
                if let Some(u) = url_at(&snap0, r, c) {
                    found_url = Some(u);
                    break;
                }
            }
        }
        assert_eq!(
            found_url.as_deref(),
            Some("https://github.com/kense-labs/kwork/releases/tag/v0.1.0")
        );

        // Scroll up 6 lines -> cursor hidden while inspecting history
        assert!(session.scroll_lines(6));
        let snap_up = session.snapshot(true);
        assert_eq!(snap_up.scrollback_offset, 6);
        assert!(!snap_up.cursor_visible);
        let top_line_before = extract_selection_text(&snap_up, (0, 0), (0, 31));

        // Append 2 new lines while scrolled up -> viewport stays pinned to the exact same text!
        session
            .screen
            .lock()
            .unwrap()
            .append(b"\r\nnew line A\r\nnew line B");
        let snap_pinned = session.snapshot(true);
        assert!(snap_pinned.scrollback_offset >= 7);
        let top_line_after = extract_selection_text(&snap_pinned, (0, 0), (0, 31));
        assert_eq!(top_line_before, top_line_after);

        // Snap back to bottom
        assert!(session.scroll_to_bottom());
        let snap_live = session.snapshot(true);
        assert_eq!(snap_live.scrollback_offset, 0);
        assert!(snap_live.cursor_visible);
    }

    #[test]
    fn mouse_wheel_encodes_sgr_and_alt_screen_arrows() {
        let sgr = encode_mouse_wheel(
            true,
            4,
            9,
            vt100::MouseProtocolMode::Press,
            vt100::MouseProtocolEncoding::Sgr,
            true,
            false,
        );
        assert_eq!(sgr, Some(b"\x1b[<64;10;5M".to_vec()));

        let alt = encode_mouse_wheel(
            false,
            0,
            0,
            vt100::MouseProtocolMode::None,
            vt100::MouseProtocolEncoding::Default,
            true,
            true,
        );
        assert_eq!(alt, Some(b"\x1bOB\x1bOB\x1bOB".to_vec()));

        let normal = encode_mouse_wheel(
            true,
            0,
            0,
            vt100::MouseProtocolMode::None,
            vt100::MouseProtocolEncoding::Default,
            false,
            false,
        );
        assert_eq!(normal, None);
    }

    #[test]
    fn word_bounds_selects_identifiers_paths_and_cjk_phrases() {
        let session = InteractivePtySession::for_test_bytes(
            3,
            48,
            "open src/ui_terminal.rs 你好世界 end".as_bytes(),
        );
        let snap = session.snapshot(true);
        let row = &snap.rows_data[0];

        // Double-click inside path selects whole path token
        let (p0, p1) = word_bounds_at(row, 8).unwrap();
        assert_eq!(extract_selection_text(&snap, (0, p0), (0, p1)), "src/ui_terminal.rs");

        // Double-click on second half (wide_continuation) of a Chinese char selects whole CJK phrase
        let cjk_col = row.cells.iter().position(|c| c.text == "好").unwrap();
        let (c0, c1) = word_bounds_at(row, cjk_col + 1).unwrap();
        assert_eq!(extract_selection_text(&snap, (0, c0), (0, c1)), "你好世界");
    }

    #[test]
    fn live_kar_pty_chinese_utf8_resize_clear_and_exit_e2e() {
        let root = std::env::temp_dir().join(format!("kwork-pty-e2e-{}", Uuid::new_v4()));
        let store_dir = root.join("store");
        let ws_dir = root.join("workspace");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&ws_dir).unwrap();

        let pty = InteractivePtySession::spawn(&store_dir, &ws_dir, 14, 72)
            .expect("spawn live InteractivePtySession");

        // Wait briefly for shell startup then send Chinese UTF-8 command
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        let mut sent = false;
        let mut saw_chinese = false;
        while std::time::Instant::now() < deadline {
            let snap = pty.snapshot(true);
            if !sent && !snap.plain_tail.trim().is_empty() {
                pty.send_line("printf 'KWORK_CN_OK: 你好世界\\n'").unwrap();
                sent = true;
            }
            if snap.plain_tail.contains("KWORK_CN_OK: 你好世界") {
                // Verify real wide CJK cells landed cleanly in the VT100 grid
                let has_wide = snap
                    .rows_data
                    .iter()
                    .flat_map(|r| r.cells.iter())
                    .any(|c| c.wide && c.text == "你");
                assert!(has_wide, "expected wide CJK cell '你' in live PTY grid");
                saw_chinese = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(35));
        }
        assert!(
            saw_chinese,
            "live PTY did not echo UTF-8 Chinese output; tail={:?}",
            pty.snapshot(true).plain_tail
        );

        // Dynamic resize updates both Kar PTY and local vt100 grid
        pty.resize(22, 96);
        let resize_deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut resized = false;
        while std::time::Instant::now() < resize_deadline {
            let snap = pty.snapshot(true);
            if snap.rows == 22 && snap.cols == 96 {
                resized = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(resized, "live PTY resize to 22x96 did not settle");

        // Real interactive CJK line editing: type Chinese, Backspace (0x7f) deletes full wide char, retype & submit
        pty.write_bytes("echo KWORK_EDIT_你好错".as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        pty.write_bytes(&[0x7f]).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        pty.write_bytes("对\r".as_bytes()).unwrap();
        let edit_deadline = std::time::Instant::now() + Duration::from_secs(4);
        let mut saw_edited = false;
        while std::time::Instant::now() < edit_deadline {
            let snap = pty.snapshot(true);
            if snap.plain_tail.contains("KWORK_EDIT_你好对") {
                saw_edited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(35));
        }
        assert!(
            saw_edited,
            "live PTY Chinese backspace editing failed; tail={:?}",
            pty.snapshot(true).plain_tail
        );

        // Clean clear + clean shell exit
        pty.clear_screen().unwrap();
        std::thread::sleep(Duration::from_millis(120));
        pty.send_line("exit").unwrap();
        let exit_deadline = std::time::Instant::now() + Duration::from_secs(4);
        while std::time::Instant::now() < exit_deadline && pty.is_alive() {
            std::thread::sleep(Duration::from_millis(35));
        }
        assert!(!pty.is_alive(), "live PTY should exit cleanly on `exit`");
        assert!(pty.snapshot(true).exit_detail.is_some());

        drop(pty);
        let _ = std::fs::remove_dir_all(&root);
    }
}
