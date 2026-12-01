//! Native system WebView integration (`WKWebView` on macOS, `WebView2` on Windows)
//! with live DOM element picking, console/network error telemetry, agent DOM snapshot/action
//! execution, crash-proof Objective-C delegate proxies, safe downloads, and Retina PNG snapshot
//! capture for zero Z-order bleed in GPUI.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use raw_window_handle::HasWindowHandle;
use serde::{Deserialize, Serialize};

/// Logical rectangle in window coordinates (top-left origin, logical points/pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Captured frame from the live system WebView (either full Retina PNG for AI attachments,
/// or zero-compression raw BGRA8 pixels for `<1ms` 120fps GPUI backing textures).
#[derive(Clone, Debug)]
pub struct CapturedSnapshot {
    pub png_bytes: Vec<u8>,
    pub bgra_bytes: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

/// Console / uncaught error / network failure severity reported by the injected bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleLevel {
    Log,
    Info,
    Warn,
    Error,
}

impl ConsoleLevel {
    pub fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }

    pub fn is_warn(self) -> bool {
        matches!(self, Self::Warn)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// Structured message posted from the injected page script over `window.ipc.postMessage`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserIpcEvent {
    State {
        url: String,
        title: String,
        #[serde(default)]
        ready_state: String,
        #[serde(default)]
        can_go_back: bool,
        #[serde(default)]
        can_go_forward: bool,
        #[serde(default)]
        content_width: u32,
        #[serde(default)]
        scroll_width: u32,
        #[serde(default)]
        inner_width: u32,
        #[serde(default)]
        favicon_url: String,
    },
    Console {
        level: ConsoleLevel,
        message: String,
        #[serde(default)]
        source: String,
        #[serde(default)]
        timestamp_ms: u64,
    },
    Network {
        method: String,
        url: String,
        status: u16,
        ok: bool,
        duration_ms: u32,
        #[serde(default)]
        initiator: String,
        #[serde(default)]
        error: String,
        #[serde(default)]
        timestamp_ms: u64,
    },
    ElementPicked {
        url: String,
        title: String,
        selector: String,
        tag_name: String,
        #[serde(default)]
        component_name: String,
        #[serde(default)]
        text_excerpt: String,
        #[serde(default)]
        html_snippet: String,
        #[serde(default)]
        bounds_summary: String,
        #[serde(default)]
        computed_styles: String,
    },
    FindResult {
        query: String,
        current: usize,
        total: usize,
    },
    Shortcut {
        key: String,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
    },
    ZoomBy {
        factor: f64,
    },
    AnnotationNoteUpdated {
        selector: String,
        note: String,
    },
    AnnotationRemoved {
        selector: String,
    },
    AnnotationClearAll,
    AnnotationPickMore,
    AnnotationDispatch {
        submit_immediately: bool,
        #[serde(default)]
        selector: String,
        #[serde(default)]
        note: String,
    },
    InspectCancelled,
    VideoFullscreen {
        active: bool,
        #[serde(default)]
        origin_rect: Option<LogicalRect>,
    },
    ScrollTopState {
        at_top: bool,
        #[serde(default)]
        inner_scrolled: bool,
    },
    CorruptedStream {
        #[serde(default)]
        url: String,
    },
    CloseRequested,
}

/// Lifecycle & bridge events emitted by a `BrowserWebView`.
#[derive(Clone, Debug)]
pub enum WebViewEvent {
    Navigated(String),
    TitleChanged(String),
    LoadStarted(String),
    LoadProgress(f32),
    LoadFinished(String),
    LoadFailed {
        url: String,
        code: i64,
        message: String,
    },
    HistoryStateChanged {
        url: String,
        can_go_back: bool,
        can_go_forward: bool,
    },
    NewWindowRequested(String),
    CloseRequested,
    DownloadStarted {
        url: String,
        file_name: String,
    },
    DownloadCompleted {
        url: String,
        path: Option<PathBuf>,
        success: bool,
    },
    /// Smooth multiplicative zoom factor from trackpad pinch or `⌘`/`Ctrl` + mouse scroll wheel.
    ZoomBy(f64),
    /// Two-finger double-tap smart zoom toggle (`100% <-> 150%`).
    ZoomToggleSmart,
    /// Throttled readout of WebKit's native 120fps GPU compositor `magnification` (`>= 1.0`).
    MagnificationSynced(f64),
    /// Signals that a native pinch or smart-zoom gesture ended and should be synced after WebKit settles (~240ms).
    MagnificationSettleRequested,
    /// Signals that Safari-style native trackpad pull-to-refresh triggered a reload.
    PullToRefreshTriggered,
    Ipc(BrowserIpcEvent),
}

pub type WebViewEventCallback = Arc<dyn Fn(WebViewEvent) + Send + Sync + 'static>;

/// Device User-Agent & content-mode emulation profile for responsive viewport presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebDeviceEmulation {
    #[default]
    Desktop,
    Mobile,
    Tablet,
}

/// Initialization parameters for mounting a child `BrowserWebView` inside a GPUI window.
pub struct WebViewInit {
    pub initial_url: Option<String>,
    pub initial_html: Option<String>,
    pub bounds: LogicalRect,
    pub visible: bool,
    pub device_emulation: WebDeviceEmulation,
    pub on_event: WebViewEventCallback,
}

static DOWNLOAD_DIR_OVERRIDE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Override the target directory for browser downloads (used by sandboxed E2E tests or preferences).
pub fn set_download_dir_override(dir: Option<PathBuf>) {
    if let Ok(mut guard) = DOWNLOAD_DIR_OVERRIDE.lock() {
        *guard = dir;
    }
}

const MAX_SEARCH_QUERY_CHARS: usize = 1024;

fn strip_ascii_controls(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_ascii_control()).collect()
}

fn is_dangerous_script_scheme(s: &str) -> bool {
    let lower = s.trim_start().to_ascii_lowercase();
    lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("javascript：")
        || lower.starts_with("vbscript：")
}

/// Percent-encode unsafe characters in `data:` / `blob:` / `about:` URIs so Foundation's
/// `NSURL::URLWithString` never returns `nil` on `<`, `>`, spaces, quotes, or raw UTF-8.
pub fn encode_rfc3986_uri_preserving_escapes(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 16);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(bytes[i + 1] as char);
            out.push(bytes[i + 2] as char);
            i += 3;
            continue;
        }
        let safe_ascii = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b':'
                    | b'/'
                    | b'?'
                    | b'#'
                    | b'['
                    | b']'
                    | b'@'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
            );
        if safe_ascii {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
        i += 1;
    }
    out
}

fn canonicalize_http_or_file_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw).ok()?;
    match parsed.scheme() {
        "http" | "https" => {
            let host = parsed.host_str()?;
            if host.is_empty() {
                return None;
            }
            Some(parsed.into())
        }
        "file" => Some(parsed.into()),
        _ => None,
    }
}

/// Sanitize a suggested download filename so malicious `Content-Disposition` headers
/// (`../../.ssh/authorized_keys`, `.bashrc`, NUL/control bytes) can never escape the target folder.
pub fn sanitize_download_filename(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let leaf = cleaned
        .rsplit(['/', '\\'])
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or("");
    let safe_chars: String = leaf
        .chars()
        .map(|c| if c == ':' { '_' } else { c })
        .collect();
    let trimmed = safe_chars.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() {
        return "download.bin".into();
    }
    let clamped: String = trimmed.chars().take(180).collect();
    if clamped.is_empty() {
        "download.bin".into()
    } else {
        clamped
    }
}

/// Pick a non-colliding file path in `dir` (`report.pdf`, `report (1).pdf`, ...).
pub fn unique_download_destination(dir: &Path, suggested_name: &str) -> PathBuf {
    let safe_name = sanitize_download_filename(suggested_name);
    let first = dir.join(&safe_name);
    if !first.exists() {
        return first;
    }
    let path_obj = Path::new(&safe_name);
    let stem = path_obj
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("download");
    let ext = path_obj.extension().and_then(|e| e.to_str()).unwrap_or("");
    for n in 1..10_000u32 {
        let candidate_name = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}", std::process::id()))
}

fn host_prefix_looks_like_authority(prefix: &str) -> bool {
    if prefix.is_empty() || prefix.contains(char::is_whitespace) {
        return false;
    }
    let had_fullwidth_dot = prefix.contains('。');
    let mapped = prefix.replace('。', ".").replace('：', ":");
    let host_only = if let Some(rest) = mapped.strip_prefix('[') {
        let Some((inside, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        inside
    } else {
        mapped.split(':').next().unwrap_or(&mapped)
    };
    if let Some((_, port_part)) = mapped.rsplit_once(':')
        && !mapped.ends_with(']')
        && (!mapped.starts_with('[') || mapped.contains("]:"))
    {
        let Ok(p) = port_part.parse::<u16>() else {
            return false;
        };
        if p == 0 {
            return false;
        }
    }
    if host_only.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if host_only.contains(':') {
        return host_only.chars().all(|c| c.is_ascii_hexdigit() || c == ':');
    }
    let parts: Vec<&str> = host_only.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let is_ipv4 = parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok());
    if is_ipv4 {
        return true;
    }
    if parts.len() == 4 && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        // Reject invalid IPv4 octets like `256.256.256.256`
        return false;
    }
    let tld = parts.last().copied().unwrap_or("");
    let ascii_tld = tld.len() >= 2
        && tld.len() <= 24
        && (tld.starts_with("xn--") || tld.chars().all(|c| c.is_ascii_alphabetic()));
    let known_cjk_idn_tld = !had_fullwidth_dot
        && matches!(
            tld,
            "中国" | "公司" | "网络" | "商城" | "网址" | "在线" | "信息" | "集团" | "中文网"
        );
    if !ascii_tld && !known_cjk_idn_tld {
        return false;
    }
    parts.iter().all(|label| {
        !label.starts_with('-')
            && !label.ends_with('-')
            && if had_fullwidth_dot {
                label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            } else {
                label
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            }
    })
}

/// Normalize Chinese IME fullwidth URL punctuation (`www。baidu。com/s？wd=人工智能`,
/// `localhost：5173/看板`, `：3000`, `https：//...`) without altering natural-language sentences.
fn normalize_ime_url_punctuation(trimmed: &str) -> String {
    if let Some(rest) = trimmed.strip_prefix('：')
        && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return format!(
            ":{}",
            rest.replace('／', "/")
                .replace('？', "?")
                .replace('＆', "&")
                .replace('＝', "=")
        );
    }

    let mut s = trimmed.to_owned();
    for (bad, good) in [
        ("https：//", "https://"),
        ("HTTPS：//", "https://"),
        ("http：//", "http://"),
        ("HTTP：//", "http://"),
        ("file：//", "file://"),
        ("https：／／", "https://"),
        ("http：／／", "http://"),
    ] {
        if let Some(rest) = s.strip_prefix(bad) {
            s = format!("{good}{rest}");
            break;
        }
    }

    if s.contains(char::is_whitespace) {
        return s;
    }

    let (scheme_prefix, after_scheme) = if let Some(rest) = s.strip_prefix("https://") {
        ("https://", rest)
    } else if let Some(rest) = s.strip_prefix("http://") {
        ("http://", rest)
    } else {
        ("", s.as_str())
    };

    let split_idx = after_scheme
        .char_indices()
        .find(|&(_, c)| matches!(c, '/' | '／' | '?' | '？' | '#' | '＃'))
        .map_or(after_scheme.len(), |(idx, _)| idx);
    let authority = &after_scheme[..split_idx];
    let tail = &after_scheme[split_idx..];

    if host_prefix_looks_like_authority(authority) {
        let fixed_auth = authority.replace('。', ".").replace('：', ":");
        let fixed_tail = tail
            .replace('／', "/")
            .replace('？', "?")
            .replace('＆', "&")
            .replace('＝', "=")
            .replace('＃', "#");
        return format!("{scheme_prefix}{fixed_auth}{fixed_tail}");
    }

    s
}

fn parse_port_shorthand(rest: &str) -> Option<String> {
    let split_at = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let port_str = &rest[..split_at];
    let tail = &rest[split_at..];
    let port: u16 = port_str.parse().ok()?;
    if port == 0 {
        return None;
    }
    canonicalize_http_or_file_url(&format!("http://localhost:{port}{tail}"))
}

/// Normalize an omnibox entry (`:5173`, `localhost:3000`, `example.com`, workspace `.html`, or search query)
/// into a canonical, RFC 3986 percent-encoded navigable URL.
/// Returns `None` for empty inputs or blocked schemes (`javascript:`, `vbscript:`).
pub fn normalize_omnibox_input(raw: &str, workspace: Option<&Path>) -> Option<String> {
    let cleaned = strip_ascii_controls(raw);
    let raw_trimmed = cleaned.trim();
    if raw_trimmed.is_empty() || is_dangerous_script_scheme(raw_trimmed) {
        return None;
    }
    let normalized = normalize_ime_url_punctuation(raw_trimmed);
    let trimmed = normalized.as_str();
    if is_dangerous_script_scheme(trimmed) {
        return None;
    }

    // `:3000` or `:5173/dashboard` shorthand -> `http://localhost:...`
    if let Some(rest) = trimmed.strip_prefix(':')
        && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return parse_port_shorthand(rest);
    }

    // Already has a known scheme
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")
    {
        if lower.starts_with("http://0.0.0.0:") {
            let suffix = &trimmed["http://0.0.0.0:".len()..];
            return canonicalize_http_or_file_url(&format!("http://localhost:{suffix}"));
        }
        return canonicalize_http_or_file_url(trimmed);
    }
    if lower.starts_with("data:") || lower.starts_with("blob:") {
        return Some(encode_rfc3986_uri_preserving_escapes(trimmed));
    }
    if lower.starts_with("about:") {
        let rest = &trimmed["about:".len()..];
        if rest.is_empty() || rest.contains(char::is_whitespace) {
            return None;
        }
        return Some(encode_rfc3986_uri_preserving_escapes(trimmed));
    }

    // Localhost / loopback without scheme (`localhost:5173`, `127.0.0.1:8080`, `[::1]:3000`)
    if lower == "localhost"
        || lower.starts_with("localhost:")
        || lower.starts_with("localhost/")
        || lower.starts_with("localhost?")
        || lower.starts_with("127.0.0.1")
        || lower.starts_with("[::1]")
    {
        return canonicalize_http_or_file_url(&format!("http://{trimmed}"));
    }
    if let Some(suffix) = trimmed.strip_prefix("0.0.0.0:") {
        return canonicalize_http_or_file_url(&format!("http://localhost:{suffix}"));
    }

    // Existing local or workspace HTML/SVG/PDF file path
    let candidate = Path::new(trimmed);
    if candidate.is_absolute()
        && candidate.is_file()
        && let Ok(u) = url::Url::from_file_path(candidate)
    {
        return Some(u.into());
    }
    if let Some(ws) = workspace {
        let joined = ws.join(trimmed);
        if joined.is_file()
            && let Ok(canon) = joined.canonicalize()
            && let Ok(u) = url::Url::from_file_path(canon)
        {
            return Some(u.into());
        }
    }

    // Bare domain or IPv4 (`vercel.com`, `docs.rs/gpui`, `192.168.1.10:8080`, `baike.baidu.com/item/人工智能`)
    if !trimmed.contains(char::is_whitespace) {
        let split_idx = trimmed
            .find(['/', '?', '#'])
            .unwrap_or(trimmed.len());
        let host_port = &trimmed[..split_idx];
        if host_prefix_looks_like_authority(host_port) {
            let host = if let Some(rest) = host_port.strip_prefix('[') {
                rest.split(']').next().unwrap_or("")
            } else {
                host_port.split(':').next().unwrap_or(host_port)
            };
            let is_ipv4 = host.split('.').count() == 4
                && host.split('.').all(|part| part.parse::<u8>().is_ok());
            let is_ipv6 = host_port.starts_with('[');
            if is_ipv4 || is_ipv6 {
                return canonicalize_http_or_file_url(&format!("http://{trimmed}"));
            }
            let scheme = if host.ends_with(".local") || host_port.contains(':') {
                "http"
            } else {
                "https"
            };
            if let Some(valid) = canonicalize_http_or_file_url(&format!("{scheme}://{trimmed}")) {
                return Some(valid);
            }
        }
    }

    // Fallback: Bing web search (accessible with low latency in Mainland China & globally)
    let clamped_query: String = raw_trimmed.chars().take(MAX_SEARCH_QUERY_CHARS).collect();
    let mut search = url::Url::parse("https://cn.bing.com/search").ok()?;
    search.query_pairs_mut().append_pair("q", &clamped_query);
    Some(search.into())
}

/// All-frames (`for_main_frame_only = false`) In-Window Video & Element Fullscreen Engine.
///
/// Why this exists: WebKit's native `elementFullscreenEnabled = true` yanks `WKWebView` out of
/// Kwork's window into a separate macOS system Space (`WKFullScreenWindowController`). By keeping
/// `elementFullscreenEnabled = false` and implementing the W3C + WebKit Fullscreen APIs + HTMLVideoElement
/// media fullscreen APIs directly inside the webview coordinated with Kwork's window viewport
/// (`0, 0, window_w, window_h`), video fullscreen stays 100% inside Kwork ("Kwork 多大，视频全屏就多大")!
pub const IN_WINDOW_FULLSCREEN_JS: &str = r#"
(function() {
  'use strict';
  if (window.__kwrokFsInstalled) return;
  try {
    Object.defineProperty(window, '__kwrokFsInstalled', { value: true, configurable: false, enumerable: false, writable: false });
  } catch (_) {
    window.__kwrokFsInstalled = true;
  }

  const isTopFrame = (window === window.top);
  const _ipcPost = (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.kwrokIpc && typeof window.webkit.messageHandlers.kwrokIpc.postMessage === 'function')
    ? window.webkit.messageHandlers.kwrokIpc.postMessage.bind(window.webkit.messageHandlers.kwrokIpc)
    : ((window.ipc && typeof window.ipc.postMessage === 'function') ? window.ipc.postMessage.bind(window.ipc) : null);
  const _stringify = JSON.stringify;

  const notifyHostFullscreen = (active, originRect) => {
    try {
      if (_ipcPost) {
        _ipcPost(_stringify({
          kind: 'video_fullscreen',
          active: !!active,
          origin_rect: originRect || null,
        }));
      }
    } catch (_) {}
  };

  const measureOriginRect = (el) => {
    if (!isTopFrame || !el) {
      return null;
    }
    let targetEl = el;
    if (el === document.documentElement || el === document.body || el.tagName === 'YTD-APP') {
      targetEl =
        document.querySelector('#movie_player, .html5-video-player, video.html5-main-video, video') ||
        null;
      if (!targetEl) return null;
    }
    try {
      const r = targetEl.getBoundingClientRect();
      if (!r || !Number.isFinite(r.width) || !Number.isFinite(r.height)) return null;
      const vw = window.innerWidth || 0;
      const vh = window.innerHeight || 0;
      if (vw < 16 || vh < 16) return null;
      const x1 = Math.max(0, r.left);
      const y1 = Math.max(0, r.top);
      const x2 = Math.min(vw, r.right);
      const y2 = Math.min(vh, r.bottom);
      const w = x2 - x1;
      const h = y2 - y1;
      if (w < 96 || h < 54) return null;
      if (w >= vw * 0.96 && h >= vh * 0.96) return null;
      return { x: x1, y: y1, width: w, height: h };
    } catch (_) {
      return null;
    }
  };

  let fsEl = null;
  let fsNativeVideo = false;
  let fsDisconnectObserver = null;
  let savedScrollX = 0;
  let savedScrollY = 0;
  let styleEl = null;
  let clonedRulesEl = null;
  let shadowStyleRoots = new Set();
  let rawFsPill = null;
  let rawFsHideTimer = 0;
  let hoverVidPill = null;
  let hoverVidTarget = null;
  let hoverVidHideTimer = 0;
  let hoverScrollBound = false;
  let pendingTransition = null;
  let fsMediaQueries = new Set();

  const FS_BASE_CSS = `
    html[data-kwrok-fs-active="true"][data-kwrok-fs-isolate="true"],
    html[data-kwrok-fs-active="true"][data-kwrok-fs-isolate="true"] body {
      overflow: hidden !important;
      width: 100% !important;
      height: 100% !important;
      margin: 0 !important;
      padding: 0 !important;
      background: #000 !important;
    }
    html[data-kwrok-fs-active="true"]:not([data-kwrok-fs-isolate="true"]) {
      background: #000 !important;
    }
    html[data-kwrok-fs-active="true"][data-kwrok-fs-isolate="true"] body > :not([data-kwrok-fs-ancestor="true"]):not([data-kwrok-fullscreen="true"]):not(#__kwrok_fs_exit_pill__):not(script):not(style):not(link) {
      visibility: hidden !important;
      pointer-events: none !important;
    }
    [data-kwrok-fs-ancestor="true"] {
      transform: none !important;
      filter: none !important;
      backdrop-filter: none !important;
      -webkit-backdrop-filter: none !important;
      perspective: none !important;
      contain: none !important;
      clip-path: none !important;
      mask: none !important;
      -webkit-mask: none !important;
      will-change: auto !important;
      opacity: 1 !important;
      z-index: 2147483646 !important;
      overflow: visible !important;
    }
    [data-kwrok-fs-ancestor="true"] > :not([data-kwrok-fs-ancestor="true"]):not([data-kwrok-fullscreen="true"]):not(#__kwrok_fs_exit_pill__):not(script):not(style):not(link) {
      visibility: hidden !important;
      pointer-events: none !important;
    }
    [data-kwrok-fullscreen="true"]:not(html) {
      position: fixed !important;
      inset: 0 !important;
      top: 0 !important;
      left: 0 !important;
      right: 0 !important;
      bottom: 0 !important;
      width: 100% !important;
      height: 100% !important;
      max-width: none !important;
      max-height: none !important;
      min-width: 0 !important;
      min-height: 0 !important;
      margin: 0 !important;
      padding: 0 !important;
      border: none !important;
      border-radius: 0 !important;
      transform: none !important;
      z-index: 2147483647 !important;
      box-sizing: border-box !important;
      visibility: visible !important;
      pointer-events: auto !important;
    }
    :where([data-kwrok-fullscreen="true"]) {
      background: #000;
    }
    [data-kwrok-fullscreen="true"]:not(html):not(body) .html5-video-container,
    [data-kwrok-fullscreen="true"]:not(html):not(body) .bpx-player-video-wrap,
    html[data-kwrok-fullscreen="true"] .html5-video-player.ytp-fullscreen .html5-video-container {
      width: 100% !important;
      height: 100% !important;
      left: 0 !important;
      top: 0 !important;
    }
    [data-kwrok-fullscreen="true"]:not(html):not(body) video,
    html[data-kwrok-fullscreen="true"] .html5-video-player.ytp-fullscreen video.html5-main-video {
      width: 100% !important;
      height: 100% !important;
      max-width: 100% !important;
      max-height: 100% !important;
      left: 0 !important;
      top: 0 !important;
      object-fit: contain !important;
    }
    video[data-kwrok-fullscreen="true"] {
      background: #000 !important;
      object-fit: contain !important;
    }
    iframe[data-kwrok-fullscreen="true"] {
      background: #000 !important;
    }
  `;

  const collectFullscreenRules = (rules, out) => {
    if (!rules) return;
    for (let j = 0; j < rules.length; j++) {
      const rule = rules[j];
      const txt = rule.cssText || '';
      if (txt.includes(':fullscreen') || txt.includes(':-webkit-full-screen')) {
        if (rule.cssRules && rule.media) {
          let inner = [];
          collectFullscreenRules(rule.cssRules, inner);
          if (inner.length) {
            out.push('@media ' + rule.media.mediaText + ' {\n' + inner.join('\n') + '\n}');
          }
        } else {
          out.push(
            txt
              .replace(/:-webkit-full-screen/g, '[data-kwrok-fullscreen="true"]')
              .replace(/:fullscreen/g, '[data-kwrok-fullscreen="true"]')
          );
        }
      }
    }
  };

  const collectRulesFromSheetList = (sheets, skipA, skipB, out) => {
    if (!sheets) return;
    for (let i = 0; i < sheets.length; i++) {
      const sh = sheets[i];
      if (!sh || sh.ownerNode === skipA || sh.ownerNode === skipB) continue;
      let rules;
      try { rules = sh.cssRules; } catch (_) { continue; }
      collectFullscreenRules(rules, out);
    }
  };

  const ensureShadowStyleMounted = (sr) => {
    if (!sr || typeof sr.appendChild !== 'function') return;
    if (!sr.getElementById || !sr.getElementById('__kwrok_fs_style__')) {
      const s = document.createElement('style');
      s.id = '__kwrok_fs_style__';
      s.textContent = FS_BASE_CSS;
      sr.appendChild(s);
    }
    let cloned = [];
    try {
      collectRulesFromSheetList(sr.styleSheets, null, null, cloned);
      collectRulesFromSheetList(sr.adoptedStyleSheets, null, null, cloned);
    } catch (_) {}
    if (cloned.length) {
      let cEl = sr.getElementById ? sr.getElementById('__kwrok_fs_cloned_rules__') : null;
      if (!cEl) {
        cEl = document.createElement('style');
        cEl.id = '__kwrok_fs_cloned_rules__';
        sr.appendChild(cEl);
      }
      cEl.textContent = cloned.join('\n');
    }
    shadowStyleRoots.add(sr);
  };

  const ensureStyleMounted = () => {
    const root = document.head || document.documentElement;
    if (!root) return;
    if (!styleEl || !styleEl.isConnected) {
      styleEl = document.createElement('style');
      styleEl.id = '__kwrok_fs_style__';
      styleEl.textContent = FS_BASE_CSS;
      root.appendChild(styleEl);
    }
    let cloned = [];
    try {
      collectRulesFromSheetList(document.styleSheets, clonedRulesEl, styleEl, cloned);
      collectRulesFromSheetList(document.adoptedStyleSheets, clonedRulesEl, styleEl, cloned);
    } catch (_) {}
    if (cloned.length) {
      if (!clonedRulesEl || !clonedRulesEl.isConnected) {
        clonedRulesEl = document.createElement('style');
        clonedRulesEl.id = '__kwrok_fs_cloned_rules__';
        root.appendChild(clonedRulesEl);
      }
      clonedRulesEl.textContent = cloned.join('\n');
    }
  };

  const removeHoverVidPill = () => {
    if (hoverVidHideTimer) {
      clearTimeout(hoverVidHideTimer);
      hoverVidHideTimer = 0;
    }
    if (hoverVidPill && hoverVidPill.parentNode) {
      hoverVidPill.parentNode.removeChild(hoverVidPill);
    }
    hoverVidPill = null;
    hoverVidTarget = null;
    if (hoverScrollBound) {
      window.removeEventListener('scroll', removeHoverVidPill, true);
      hoverScrollBound = false;
    }
  };

  const clearMarkersInRoot = (root) => {
    if (!root || typeof root.querySelectorAll !== 'function') return;
    const marked = root.querySelectorAll('[data-kwrok-fullscreen], [data-kwrok-fs-ancestor]');
    for (let i = 0; i < marked.length; i++) {
      marked[i].removeAttribute('data-kwrok-fullscreen');
      marked[i].removeAttribute('data-kwrok-fs-ancestor');
    }
  };

  const clearDomMarkers = () => {
    if (fsDisconnectObserver) {
      try { fsDisconnectObserver.disconnect(); } catch (_) {}
      fsDisconnectObserver = null;
    }
    try {
      if (document.documentElement) {
        document.documentElement.removeAttribute('data-kwrok-fs-active');
        document.documentElement.removeAttribute('data-kwrok-fs-isolate');
      }
      clearMarkersInRoot(document);
      for (const sr of shadowStyleRoots) {
        clearMarkersInRoot(sr);
      }
      shadowStyleRoots.clear();
    } catch (_) {}
    if (rawFsPill && rawFsPill.parentNode) {
      rawFsPill.parentNode.removeChild(rawFsPill);
    }
    rawFsPill = null;
    if (rawFsHideTimer) {
      clearTimeout(rawFsHideTimer);
      rawFsHideTimer = 0;
    }
    removeHoverVidPill();
  };

  const showRawVideoExitPill = () => {
    if (!fsEl || fsEl.tagName !== 'VIDEO' || !isTopFrame) return;
    if (!rawFsPill) {
      rawFsPill = document.createElement('button');
      rawFsPill.id = '__kwrok_fs_exit_pill__';
      rawFsPill.type = 'button';
      rawFsPill.textContent = '退出全屏 · Esc';
      rawFsPill.style.cssText = 'position:fixed;top:16px;right:16px;z-index:2147483647;padding:6px 12px;border-radius:999px;border:1px solid rgba(255,255,255,0.22);background:rgba(15,23,42,0.78);backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);color:#f8fafc;font:600 12px/1.3 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;cursor:pointer;transition:opacity 180ms ease;opacity:1;box-shadow:0 6px 20px rgba(0,0,0,0.38);';
      rawFsPill.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        exitInWindowFullscreen(true);
      });
      (document.body || document.documentElement).appendChild(rawFsPill);
    }
    rawFsPill.style.opacity = '1';
    if (rawFsHideTimer) clearTimeout(rawFsHideTimer);
    rawFsHideTimer = setTimeout(() => {
      if (rawFsPill) rawFsPill.style.opacity = '0';
    }, 2200);
  };

  const showRawVideoEnterPill = (vid) => {
    if (fsEl || !vid || vid.tagName !== 'VIDEO' || !vid.controls) return;
    const rect = vid.getBoundingClientRect();
    if (rect.width < 180 || rect.height < 110) return;
    hoverVidTarget = vid;
    if (!hoverVidPill || !hoverVidPill.isConnected) {
      hoverVidPill = document.createElement('button');
      hoverVidPill.id = '__kwrok_raw_vid_fs_btn__';
      hoverVidPill.type = 'button';
      hoverVidPill.textContent = '窗口全屏';
      hoverVidPill.style.cssText = 'position:fixed;z-index:2147483645;padding:4px 10px;border-radius:999px;border:1px solid rgba(255,255,255,0.22);background:rgba(15,23,42,0.76);backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);color:#f8fafc;font:600 11px/1.3 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;cursor:pointer;transition:opacity 150ms ease;box-shadow:0 4px 14px rgba(0,0,0,0.32);';
      hoverVidPill.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        const t = hoverVidTarget;
        if (t && t.isConnected) enterInWindowFullscreen(t, true);
      });
      (document.body || document.documentElement).appendChild(hoverVidPill);
    }
    if (!hoverScrollBound) {
      window.addEventListener('scroll', removeHoverVidPill, { passive: true, capture: true });
      hoverScrollBound = true;
    }
    hoverVidPill.style.top = Math.max(8, Math.round(rect.top + 10)) + 'px';
    hoverVidPill.style.left = Math.max(8, Math.round(rect.right - 78)) + 'px';
    hoverVidPill.style.opacity = '1';
    if (hoverVidHideTimer) clearTimeout(hoverVidHideTimer);
    hoverVidHideTimer = setTimeout(() => {
      if (hoverVidPill) hoverVidPill.style.opacity = '0';
    }, 1800);
  };

  const notifyMediaQueries = () => {
    const active = !!fsEl;
    for (const mq of fsMediaQueries) {
      try { mq.__kwrokNotify(active); } catch (_) {}
    }
  };

  const emitFsEvents = (target, entering, nativeVideo) => {
    const evTarget = (target && target.isConnected) ? target : document;
    try {
      evTarget.dispatchEvent(new Event('fullscreenchange', { bubbles: true, composed: true }));
      evTarget.dispatchEvent(new Event('webkitfullscreenchange', { bubbles: true, composed: true }));
      if (nativeVideo && target) {
        target.dispatchEvent(new Event(entering ? 'webkitbeginfullscreen' : 'webkitendfullscreen', { bubbles: false }));
      }
    } catch (_) {}
    notifyMediaQueries();
    const pumpResize = () => {
      try { window.dispatchEvent(new Event('resize')); } catch (_) {}
    };
    pumpResize();
    setTimeout(pumpResize, 16);
    setTimeout(pumpResize, 64);
    setTimeout(pumpResize, 180);
    setTimeout(pumpResize, 320);
  };

  const flushPendingTransition = () => {
    const cur = pendingTransition;
    if (!cur) return;
    pendingTransition = null;
    if (cur.timer) clearTimeout(cur.timer);
    try { cur.finish(); } catch (_) {}
  };

  const scheduleHostSyncedCompletion = (active, finishFn, fallbackMs) => {
    flushPendingTransition();
    return new Promise((resolve) => {
      const done = () => {
        try { finishFn(); } catch (_) {}
        resolve();
      };
      const entry = {
        active: !!active,
        finish: done,
        timer: setTimeout(() => {
          if (pendingTransition === entry) {
            pendingTransition = null;
            done();
          }
        }, fallbackMs || 48),
      };
      pendingTransition = entry;
    });
  };

  window.__kwrokOnHostFullscreenApplied = (active) => {
    const cur = pendingTransition;
    if (cur && cur.active === !!active) {
      pendingTransition = null;
      if (cur.timer) clearTimeout(cur.timer);
      setTimeout(() => {
        try { cur.finish(); } catch (_) {}
      }, 0);
    } else {
      try { window.dispatchEvent(new Event('resize')); } catch (_) {}
    }
  };

  const enterInWindowFullscreen = (el, nativeVideo) => {
    if (!el || el.nodeType !== 1) return Promise.reject(new TypeError('Invalid element'));
    if (fsEl === el) return Promise.resolve();
    const originRect = measureOriginRect(el);
    if (!fsEl) {
      savedScrollX = window.scrollX || 0;
      savedScrollY = window.scrollY || 0;
    }
    clearDomMarkers();
    ensureStyleMounted();
    fsEl = el;
    fsNativeVideo = !!nativeVideo;
    const isRootFullscreen = (el === document.documentElement || el === document.body);
    if (document.documentElement) {
      document.documentElement.setAttribute('data-kwrok-fs-active', 'true');
      if (!isRootFullscreen) {
        document.documentElement.setAttribute('data-kwrok-fs-isolate', 'true');
      }
    }
    el.setAttribute('data-kwrok-fullscreen', 'true');
    if (typeof el.getRootNode === 'function') {
      const rootNode = el.getRootNode();
      if (typeof ShadowRoot !== 'undefined' && rootNode instanceof ShadowRoot) {
        ensureShadowStyleMounted(rootNode);
      }
    }
    if (!isRootFullscreen) {
      let cur = el.parentElement || (el.parentNode && el.parentNode.host) || null;
      while (cur && cur !== document.documentElement && cur !== document.body) {
        cur.setAttribute('data-kwrok-fs-ancestor', 'true');
        if (typeof cur.getRootNode === 'function') {
          const rn = cur.getRootNode();
          if (typeof ShadowRoot !== 'undefined' && rn instanceof ShadowRoot) {
            ensureShadowStyleMounted(rn);
          }
        }
        cur = cur.parentElement || (cur.parentNode && cur.parentNode.host) || null;
      }
    }
    if (typeof MutationObserver === 'function' && document.documentElement) {
      fsDisconnectObserver = new MutationObserver(() => {
        if (fsEl && !fsEl.isConnected) {
          exitInWindowFullscreen(true);
        }
      });
      try {
        fsDisconnectObserver.observe(document.documentElement, { childList: true, subtree: true });
      } catch (_) {}
    }
    if (!isTopFrame) {
      try { window.parent.postMessage({ __kwrokIframeFs: true, active: true }, '*'); } catch (_) {}
    }
    notifyHostFullscreen(true, originRect);
    if (el.tagName === 'VIDEO') {
      showRawVideoExitPill();
    }
    // Wait until host synchronously expands WKWebView to full Kwork window bounds (or 48ms fallback)
    // BEFORE dispatching `fullscreenchange` and resolving the Promise so players (YouTube, Bilibili,
    // Vimeo) measure the exact full-window `innerWidth`/`innerHeight` on the very first handler run!
    return scheduleHostSyncedCompletion(true, () => {
      if (fsEl !== el) return;
      if (isRootFullscreen) {
        try { window.scrollTo(0, 0); } catch (_) {}
      }
      emitFsEvents(el, true, fsNativeVideo);
    }, 48);
  };

  const broadcastChildExit = (targetEl) => {
    try {
      if (targetEl && targetEl.tagName === 'IFRAME' && targetEl.contentWindow) {
        targetEl.contentWindow.postMessage({ __kwrokHostExitFs: true }, '*');
      }
      const frames = document.querySelectorAll('iframe');
      for (let i = 0; i < frames.length; i++) {
        if (frames[i].contentWindow) {
          frames[i].contentWindow.postMessage({ __kwrokHostExitFs: true }, '*');
        }
      }
    } catch (_) {}
  };

  const exitInWindowFullscreen = (notifyHost) => {
    if (!fsEl) {
      broadcastChildExit(null);
      if (notifyHost) notifyHostFullscreen(false);
      return Promise.resolve();
    }
    const prev = fsEl;
    const wasVid = fsNativeVideo;
    const rx = savedScrollX;
    const ry = savedScrollY;
    fsEl = null;
    fsNativeVideo = false;
    if (!isTopFrame) {
      clearDomMarkers();
      broadcastChildExit(prev);
      try { window.parent.postMessage({ __kwrokIframeFs: true, active: false }, '*'); } catch (_) {}
      if (notifyHost) notifyHostFullscreen(false);
      return scheduleHostSyncedCompletion(false, () => {
        emitFsEvents(prev, false, wasVid);
        try { window.scrollTo(rx, ry); } catch (_) {}
      }, 64);
    }
    if (!notifyHost) {
      clearDomMarkers();
      broadcastChildExit(prev);
      emitFsEvents(prev, false, wasVid);
      try { window.scrollTo(rx, ry); } catch (_) {}
      return Promise.resolve();
    }
    // Keep fullscreen isolation active while the native GPU spring shrinks WKWebView cleanly
    // from full-window back into the docked pane (zero 1-frame full-window webpage flash and
    // zero double-reflow snap!), then strip markers once the host lands at dock_frame.
    notifyHostFullscreen(false);
    return scheduleHostSyncedCompletion(false, () => {
      if (fsEl) return;
      clearDomMarkers();
      broadcastChildExit(prev);
      emitFsEvents(prev, false, wasVid);
      try { window.scrollTo(rx, ry); } catch (_) {}
    }, 340);
  };

  window.__kwrokExitFullscreen = () => exitInWindowFullscreen(false);

  // Propagate child `<iframe>` fullscreen up AND host exit commands down cleanly!
  window.addEventListener('message', (ev) => {
    const d = ev && ev.data;
    if (!d || typeof d !== 'object') return;
    if (d.__kwrokHostExitFs === true) {
      exitInWindowFullscreen(false);
      return;
    }
    if (d.__kwrokIframeFs !== true) return;
    const frames = document.querySelectorAll('iframe');
    for (let i = 0; i < frames.length; i++) {
      if (frames[i].contentWindow === ev.source) {
        if (d.active) {
          enterInWindowFullscreen(frames[i], false);
        } else if (fsEl === frames[i]) {
          exitInWindowFullscreen(isTopFrame);
        }
        break;
      }
    }
  });

  window.addEventListener('mousemove', (ev) => {
    if (fsEl) {
      if (fsEl.tagName === 'VIDEO') showRawVideoExitPill();
      return;
    }
    const t = ev.target;
    if (t && t.tagName === 'VIDEO' && t.controls) {
      showRawVideoEnterPill(t);
    }
  }, { passive: true });

  // Double-clicking a native `<video controls>` toggles in-window fullscreen!
  window.addEventListener('dblclick', (ev) => {
    const t = ev.target;
    if (t && t.tagName === 'VIDEO' && t.controls && !ev.defaultPrevented) {
      ev.preventDefault();
      if (fsEl === t) {
        exitInWindowFullscreen(true);
      } else {
        enterInWindowFullscreen(t, true);
      }
    }
  }, false);

  window.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape' && fsEl) {
      ev.preventDefault();
      ev.stopPropagation();
      exitInWindowFullscreen(true);
    }
  }, true);

  window.addEventListener('pagehide', () => {
    if (fsEl && isTopFrame) notifyHostFullscreen(false);
  });

  const defGetter = (proto, prop, fn) => {
    if (!proto) return;
    try {
      Object.defineProperty(proto, prop, { get: fn, configurable: true, enumerable: true });
    } catch (_) {}
  };
  const defMethod = (proto, prop, fn) => {
    if (!proto) return;
    try {
      Object.defineProperty(proto, prop, { value: fn, configurable: true, writable: true, enumerable: true });
    } catch (_) {}
  };
  // CRITICAL for YouTube (`base.js` `dJa`), Polymer `ytd-app`, Video.js, Shaka, Bilibili, Vimeo:
  // When WebKit's native `elementFullscreenEnabled` is `false`, WebKit removes `onfullscreenchange` /
  // `onwebkitfullscreenchange` from prototypes so `'onfullscreenchange' in el` returns `false` and
  // players NEVER attach their `fullscreenchange` listeners! Defining real IDL handler properties
  // restores 100% W3C + WebKit spec compatibility on Document, Element, and Window.
  const defEventHandlerProp = (proto, propName, eventType) => {
    if (!proto) return;
    const store = new WeakMap();
    try {
      Object.defineProperty(proto, propName, {
        configurable: true,
        enumerable: true,
        get: function() {
          const entry = store.get(this);
          return entry ? entry.fn : null;
        },
        set: function(fn) {
          const prev = store.get(this);
          if (prev && typeof this.removeEventListener === 'function') {
            this.removeEventListener(eventType, prev.wrap);
            store.delete(this);
          }
          if (typeof fn === 'function' && typeof this.addEventListener === 'function') {
            const wrap = (ev) => fn.call(this, ev);
            store.set(this, { fn, wrap });
            this.addEventListener(eventType, wrap);
          }
        },
      });
    } catch (_) {}
  };

  // Support `window.matchMedia('(display-mode: fullscreen)')` dynamically
  if (typeof window.matchMedia === 'function') {
    const origMatchMedia = window.matchMedia.bind(window);
    window.matchMedia = function(query) {
      const q = String(query || '');
      if (/display-mode\s*:\s*fullscreen/i.test(q)) {
        const listeners = new Set();
        const mql = {
          media: q,
          get matches() { return !!fsEl; },
          onchange: null,
          addListener(fn) { if (typeof fn === 'function') listeners.add(fn); },
          removeListener(fn) { listeners.delete(fn); },
          addEventListener(type, fn) { if (type === 'change' && typeof fn === 'function') listeners.add(fn); },
          removeEventListener(type, fn) { if (type === 'change') listeners.delete(fn); },
          dispatchEvent() { return true; },
          __kwrokNotify(active) {
            const ev = { type: 'change', media: q, matches: !!active };
            if (typeof mql.onchange === 'function') {
              try { mql.onchange.call(mql, ev); } catch (_) {}
            }
            for (const fn of listeners) {
              try { fn.call(mql, ev); } catch (_) {}
            }
          },
        };
        fsMediaQueries.add(mql);
        return mql;
      }
      return origMatchMedia(q);
    };
  }

  const docProto = typeof Document !== 'undefined' ? Document.prototype : null;
  const elProto = typeof Element !== 'undefined' ? Element.prototype : null;
  const winProto = typeof Window !== 'undefined' ? Window.prototype : window;
  const srProto = typeof ShadowRoot !== 'undefined' ? ShadowRoot.prototype : null;
  const vidProto = typeof HTMLVideoElement !== 'undefined' ? HTMLVideoElement.prototype : null;

  for (const proto of [docProto, elProto, winProto]) {
    defEventHandlerProp(proto, 'onfullscreenchange', 'fullscreenchange');
    defEventHandlerProp(proto, 'onfullscreenerror', 'fullscreenerror');
    defEventHandlerProp(proto, 'onwebkitfullscreenchange', 'webkitfullscreenchange');
    defEventHandlerProp(proto, 'onwebkitfullscreenerror', 'webkitfullscreenerror');
  }

  defGetter(docProto, 'fullscreenEnabled', () => true);
  defGetter(docProto, 'webkitFullscreenEnabled', () => true);
  defGetter(docProto, 'webkitFullScreenEnabled', () => true);
  defGetter(docProto, 'fullscreen', () => !!fsEl);
  defGetter(docProto, 'webkitIsFullScreen', () => !!fsEl);
  defGetter(docProto, 'fullscreenElement', () => fsEl);
  defGetter(docProto, 'webkitFullscreenElement', () => fsEl);
  defGetter(docProto, 'webkitFullScreenElement', () => fsEl);
  defGetter(docProto, 'webkitCurrentFullScreenElement', () => fsEl);

  if (srProto) {
    const srFsGetter = function() {
      return (fsEl && fsEl.getRootNode && fsEl.getRootNode() === this) ? fsEl : null;
    };
    defGetter(srProto, 'fullscreenElement', srFsGetter);
    defGetter(srProto, 'webkitFullscreenElement', srFsGetter);
  }

  const reqFs = function() { return enterInWindowFullscreen(this, false); };
  defMethod(elProto, 'requestFullscreen', reqFs);
  defMethod(elProto, 'webkitRequestFullscreen', reqFs);
  defMethod(elProto, 'webkitRequestFullScreen', reqFs);

  const exitFs = function() { return exitInWindowFullscreen(true); };
  defMethod(docProto, 'exitFullscreen', exitFs);
  defMethod(docProto, 'webkitExitFullscreen', exitFs);
  defMethod(docProto, 'webkitCancelFullScreen', exitFs);

  if (vidProto) {
    defGetter(vidProto, 'webkitSupportsFullscreen', () => true);
    defGetter(vidProto, 'webkitDisplayingFullscreen', function() { return fsEl === this; });
    const vidEnter = function() { enterInWindowFullscreen(this, true); };
    const vidExit = function() { if (fsEl === this) exitInWindowFullscreen(true); };
    defMethod(vidProto, 'webkitEnterFullscreen', vidEnter);
    defMethod(vidProto, 'webkitEnterFullScreen', vidEnter);
    defMethod(vidProto, 'webkitExitFullscreen', vidExit);
    defMethod(vidProto, 'webkitExitFullScreen', vidExit);
  }
})();
"#;

/// Early-document script injected into every Kwork WebView tab:
/// 1. Intrinsics snapshot (immune to page prototype pollution / `JSON.stringify` overrides).
/// 2. Console (`log`/`info`/`warn`/`error`), uncaught errors, unhandled rejections & failed `fetch` telemetry.
/// 3. Coalesced SPA route, `pageshow` (bfcache) & title observer (`pushState`/`replaceState`/`popstate`/`MutationObserver`).
/// 4. Codex-style interactive DOM Element Picker (`window.__kwrokSetInspectMode(bool)`).
/// 5. Agent DOM snapshot (`window.__kwrokSnapshotDom`), resilient action executor (`window.__kwrokAct`),
///    and crash-proof arbitrary JS evaluator (`window.__kwrokEval`).
pub const BRIDGE_INIT_JS: &str = r#"
(function() {
  try {
    if (window.self !== window.top) return;
  } catch (_) {
    return;
  }
  if (window.__kwrokBridgeInstalled) return;
  const _defProp = Object.defineProperty;
  const _stringify = JSON.stringify;
  const _ArrayFrom = Array.from;
  const _cssEscape = (typeof CSS !== 'undefined' && typeof CSS.escape === 'function')
    ? CSS.escape.bind(CSS)
    : (s) => String(s).replace(/([^\w-])/g, '\\$1');
  const _webkitPost = (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.kwrokIpc && typeof window.webkit.messageHandlers.kwrokIpc.postMessage === 'function')
    ? window.webkit.messageHandlers.kwrokIpc.postMessage.bind(window.webkit.messageHandlers.kwrokIpc)
    : null;
  const _rawPost = _webkitPost || ((window.ipc && typeof window.ipc.postMessage === 'function')
    ? window.ipc.postMessage.bind(window.ipc)
    : null);

  try {
    _defProp(window, '__kwrokBridgeInstalled', { value: true, configurable: false, enumerable: false, writable: false });
  } catch (_) {
    window.__kwrokBridgeInstalled = true;
  }

  const safeWellFormed = (s) => {
    const str = String(s == null ? '' : s);
    return typeof str.toWellFormed === 'function' ? str.toWellFormed() : str;
  };

  const post = (payload) => {
    try {
      if (_rawPost) {
        _rawPost(_stringify(payload));
      } else if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(_stringify(payload));
      }
    } catch (_) {}
  };

  const clampStr = (s, maxLen) => {
    const str = safeWellFormed(s);
    return str.length > maxLen ? str.slice(0, maxLen) + '…' : str;
  };

  const safeSerializeValue = (val, maxDepth) => {
    const seen = new WeakSet();
    const walk = (v, depth) => {
      if (v === null || typeof v === 'boolean') return v;
      if (typeof v === 'undefined') return null;
      if (typeof v === 'number') {
        if (Number.isNaN(v)) return '[NaN]';
        if (!Number.isFinite(v)) return v > 0 ? '[Infinity]' : '[-Infinity]';
        return v;
      }
      if (typeof v === 'bigint') return v.toString() + 'n';
      if (typeof v === 'string') return safeWellFormed(v);
      if (typeof v === 'symbol') return String(v);
      if (typeof v === 'function') return `[Function: ${v.name || 'anonymous'}]`;
      if (v instanceof Error) {
        return { name: v.name, message: safeWellFormed(v.message), stack: clampStr(v.stack || '', 1200) };
      }
      if (v instanceof RegExp || v instanceof Date) return String(v);
      if (typeof Node !== 'undefined' && v instanceof Node) {
        if (v.nodeType === 1) {
          const id = v.id ? '#' + v.id : '';
          return `<${String(v.tagName || 'node').toLowerCase()}${id}>`;
        }
        return `[Node ${v.nodeName}]`;
      }
      if (typeof v === 'object') {
        if (seen.has(v)) return '[Circular]';
        if (depth >= maxDepth) return Object.prototype.toString.call(v);
        seen.add(v);
        if (Array.isArray(v)) {
          return v.slice(0, 200).map((item) => walk(item, depth + 1));
        }
        if (v instanceof Map) {
          const obj = {};
          let n = 0;
          for (const [k, mv] of v.entries()) {
            if (n++ >= 100) break;
            obj[String(k)] = walk(mv, depth + 1);
          }
          return obj;
        }
        if (v instanceof Set) {
          return _ArrayFrom(v).slice(0, 100).map((item) => walk(item, depth + 1));
        }
        const out = {};
        const keys = Object.keys(v).slice(0, 150);
        for (const k of keys) {
          try {
            out[safeWellFormed(k)] = walk(v[k], depth + 1);
          } catch (err) {
            out[safeWellFormed(k)] = `[Getter Error: ${err && err.message ? err.message : err}]`;
          }
        }
        return out;
      }
      return safeWellFormed(v);
    };
    return walk(val, 0);
  };

  const formatError = (err) => {
    if (!err) return 'Unknown error';
    if (typeof err !== 'object') return safeWellFormed(err);
    const header = (err.name || 'Error') + (err.message ? ': ' + err.message : '');
    const stack = err.stack ? String(err.stack) : '';
    if (!stack) return safeWellFormed(header);
    return safeWellFormed(stack.includes(header) ? stack : (header + '\n' + stack));
  };

  const formatArg = (arg) => {
    if (arg instanceof Error) {
      return formatError(arg);
    }
    if (typeof arg === 'object' && arg !== null) {
      try { return _stringify(safeSerializeValue(arg, 4)); } catch (_) { return Object.prototype.toString.call(arg); }
    }
    return safeWellFormed(arg);
  };

  // 1. Console + Runtime Error + Failed Fetch Telemetry (rate-limited)
  let windowStart = Date.now();
  let sentInWindow = 0;
  const emitConsole = (level, message, source) => {
    const now = Date.now();
    if (now - windowStart > 1000) {
      windowStart = now;
      sentInWindow = 0;
    }
    if (sentInWindow >= 50) return;
    sentInWindow += 1;
    post({
      kind: 'console',
      level,
      message: clampStr(message, 1200),
      source: clampStr(source || '', 240),
      timestamp_ms: now
    });
  };

  let lastBridgeCaughtAt = { ts: 0 };

  const formatFastArg = (arg) => {
    if (typeof arg === 'string') return safeWellFormed(arg);
    if (arg == null || typeof arg === 'number' || typeof arg === 'boolean') return String(arg);
    if (arg instanceof Error) return formatError(arg);
    return Object.prototype.toString.call(arg);
  };

  ['log', 'info', 'warn', 'error'].forEach((lvl) => {
    const orig = console[lvl];
    if (typeof orig === 'function') {
      const deep = (lvl === 'warn' || lvl === 'error');
      console[lvl] = function(...args) {
        try {
          const msg = args.map(deep ? formatArg : formatFastArg).join(' ');
          emitConsole(lvl, msg, 'console.' + lvl);
        } catch (_) {}
        return orig.apply(this, args);
      };
    }
  });

  window.addEventListener('error', (ev) => {
    if (!ev.error && ev.message === 'Script error.' && (Date.now() - lastBridgeCaughtAt.ts) < 25) {
      return;
    }
    const loc = ev.filename ? (ev.filename + ':' + (ev.lineno || 0) + ':' + (ev.colno || 0)) : 'window.onerror';
    const msg = ev.error ? formatError(ev.error) : (ev.message || 'Uncaught error');
    emitConsole('error', msg, loc);
  });

  window.addEventListener('unhandledrejection', (ev) => {
    const reason = formatArg(ev.reason);
    emitConsole('error', 'Unhandled Promise Rejection: ' + reason, 'Promise');
  });

  let telemetryVerbose = false;
  const isNoisyMediaStreamUrl = (u) => {
    if (telemetryVerbose || !u) return false;
    const s = String(u);
    return s.includes('googlevideo.com/videoplayback')
      || s.includes('/videoplayback?')
      || s.includes('/api/stats/')
      || s.includes('/youtubei/v1/log_event')
      || s.includes('/ptracking')
      || /\.(?:m4s|ts|mp4|webm|m3u8|mpd|aac)(?:[?#]|$)/i.test(s);
  };

  let netWindowStart = Date.now();
  let netSentInWindow = 0;
  const emitNetwork = (method, url, status, ok, durationMs, initiator, errorMsg) => {
    if (ok && status >= 200 && status < 400 && isNoisyMediaStreamUrl(url)) return;
    const now = Date.now();
    if (now - netWindowStart > 1000) {
      netWindowStart = now;
      netSentInWindow = 0;
    }
    if (netSentInWindow >= 60) return;
    netSentInWindow += 1;
    post({
      kind: 'network',
      method: clampStr((method || 'GET').toUpperCase(), 16),
      url: clampStr(url || '', 600),
      status: Number.isFinite(status) ? Math.max(0, Math.min(999, Math.round(status))) : 0,
      ok: !!ok,
      duration_ms: Number.isFinite(durationMs) ? Math.max(0, Math.round(durationMs)) : 0,
      initiator: initiator || 'fetch',
      error: clampStr(errorMsg || '', 360),
      timestamp_ms: now
    });
  };

  if (typeof window.fetch === 'function') {
    const origFetch = window.fetch;
    window.fetch = function(...args) {
      const first = args[0];
      const initObj = args[1];
      const reqUrl = typeof first === 'string'
        ? first
        : ((first && (first.url || (typeof URL !== 'undefined' && first instanceof URL && first.href))) || String(first || ''));
      const method = (initObj && initObj.method) || (first && first.method) || 'GET';
      const t0 = Date.now();
      let p;
      try {
        p = origFetch.apply(this, args);
      } catch (syncErr) {
        lastBridgeCaughtAt.ts = Date.now();
        const errTxt = formatError(syncErr);
        emitNetwork(method, reqUrl, 0, false, Date.now() - t0, 'fetch', errTxt);
        emitConsole('error', `Fetch error (${reqUrl}): ${errTxt}`, 'fetch');
        throw syncErr;
      }
      return p.then((res) => {
        const dt = Date.now() - t0;
        const st = res ? res.status : 0;
        emitNetwork(method, reqUrl, st, !!(res && res.ok), dt, 'fetch', '');
        if (res && st >= 400) {
          emitConsole(st >= 500 ? 'error' : 'warn', `HTTP ${st} ${res.statusText || ''} — ${reqUrl} (${dt}ms)`, 'fetch');
        }
        return res;
      }).catch((err) => {
        const dt = Date.now() - t0;
        const errTxt = formatArg(err);
        emitNetwork(method, reqUrl, 0, false, dt, 'fetch', errTxt);
        emitConsole('error', `Fetch failed (${reqUrl}): ${errTxt}`, 'fetch');
        throw err;
      });
    };
  }

  if (typeof XMLHttpRequest === 'function' && XMLHttpRequest.prototype) {
    const origOpen = XMLHttpRequest.prototype.open;
    const origSend = XMLHttpRequest.prototype.send;
    if (typeof origOpen === 'function' && typeof origSend === 'function') {
      XMLHttpRequest.prototype.open = function(method, url, ...rest) {
        try {
          this.__kwrokXhrMeta = { method: String(method || 'GET').toUpperCase(), url: String(url || '') };
        } catch (_) {}
        return origOpen.call(this, method, url, ...rest);
      };
      XMLHttpRequest.prototype.send = function(...args) {
        try {
          const meta = this.__kwrokXhrMeta || { method: 'GET', url: '' };
          const t0 = Date.now();
          this.addEventListener('loadend', () => {
            try {
              const dt = Date.now() - t0;
              const st = Number(this.status) || 0;
              const ok = st >= 200 && st < 400;
              emitNetwork(meta.method, meta.url, st, ok, dt, 'xhr', st === 0 ? 'Network / CORS error' : '');
              if (st >= 400 || st === 0) {
                emitConsole(st >= 500 || st === 0 ? 'error' : 'warn', `XHR ${meta.method} ${st || 'ERR'} — ${meta.url} (${dt}ms)`, 'xhr');
              }
            } catch (_) {}
          }, { once: true });
        } catch (_) {}
        return origSend.apply(this, args);
      };
    }
  }

  const origWinClose = typeof window.close === 'function' ? window.close.bind(window) : null;
  window.close = function() {
    post({ kind: 'close_requested' });
    if (origWinClose) {
      try { origWinClose(); } catch (_) {}
    }
  };

  // Forward Safari & workbench Command/Ctrl shortcuts when WKWebView holds firstResponder,
  // while leaving native editing chords (Cmd+C/V/X/A/Z) 100% untouched for WebKit.
  const isEditableTarget = (el) => {
    if (!el || el.nodeType !== 1) return false;
    const tag = String(el.tagName || '').toUpperCase();
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
    return !!el.isContentEditable;
  };
  window.addEventListener('keydown', (ev) => {
    const cmd = ev.metaKey || (!navigator.platform.includes('Mac') && ev.ctrlKey);
    if (!cmd || ev.isComposing) return;
    const rawKey = String(ev.key || '');
    const k = rawKey.toLowerCase();
    const shift = !!ev.shiftKey;
    const alt = !!ev.altKey;
    const editable = isEditableTarget(ev.target) || isEditableTarget(document.activeElement);
    const inFs = !!document.fullscreenElement;
    const isDigit = !shift && !alt && !inFs && k.length === 1 && k >= '1' && k <= '9';
    const isArrowNav = !shift && !alt && !editable && !inFs && (k === 'arrowleft' || k === 'arrowright');
    const intercept =
      isDigit
      || isArrowNav
      || (!alt && ['l', 'r', '[', ']', '=', '+', '-', '_', '0', 'f', 'g', 't', 'w', 'j', '.', '\\', 'k', ',', 'n'].includes(k))
      || (!alt && shift && ['b', '{', '}'].includes(k));
    if (!intercept) return;
    ev.preventDefault();
    ev.stopPropagation();
    const normalized = k === '_' ? '-' : (k === '{' ? '[' : (k === '}' ? ']' : k));
    post({ kind: 'shortcut', key: normalized, shift, alt });
  }, true);

  // Cross-platform Ctrl/Cmd + mouse wheel & WebView2 pinch-wheel zoom fallback
  // (mouse & trackpad zoom strictly within [100%, 250%] and never shrink below 1:1!).
  const isMacPlatform = !!(navigator.platform && navigator.platform.includes('Mac'));
  if (!isMacPlatform) {
    window.addEventListener('wheel', (ev) => {
      if (!ev.ctrlKey && !ev.metaKey) return;
      ev.preventDefault();
      ev.stopPropagation();
      const dy = Number(ev.deltaY) || 0;
      if (Math.abs(dy) < 0.01) return;
      const step = ev.deltaMode === 1 ? (dy > 0 ? 0.91 : 1.10) : Math.max(0.84, Math.min(1.18, 1 - dy * 0.0045));
      post({ kind: 'zoom_by', factor: step });
    }, { capture: true, passive: false });
  }

  // 2. Coalesced Page State, Idle Content-Width Probe (Device Emulation Only!), SPA Router & BFCache Observer
  let stateScheduled = false;
  let overflowTimer = 0;
  let overflowDueAt = 0;
  let overflowProbeEnabled = /iPhone|iPad|Mobile\//.test(navigator.userAgent || '');
  let cachedContentWidth = 0;
  let cachedOverflowWidth = 0;
  let cachedFaviconUrl = '';
  let cachedFaviconHref = '';
  let pageUnloading = false;
  window.addEventListener('beforeunload', () => { pageUnloading = true; });
  window.addEventListener('pagehide', () => { pageUnloading = true; });
  const hasResponsiveViewportMeta = () => {
    try {
      const metas = document.querySelectorAll('meta[name="viewport"], meta[name="Viewport"]');
      for (const m of metas) {
        const c = String(m.getAttribute('content') || '').toLowerCase();
        if (c.includes('width=device-width')) return true;
      }
    } catch (_) {}
    return false;
  };

  const measureDesktopOverflowWidth = () => {
    try {
      const iw = Math.round(window.innerWidth || 0);
      const de = document.documentElement;
      const body = document.body;
      let sw = Math.max(
        de ? (de.scrollWidth || 0) : 0,
        body ? (body.scrollWidth || 0) : 0
      );
      if (iw > 0) {
        const keyNodes = document.querySelectorAll('header, nav, h1, h2, main > section:first-child');
        let checked = 0;
        for (const el of keyNodes) {
          if (checked >= 12) break;
          checked += 1;
          if (!el || el.getAttribute('aria-hidden') === 'true') continue;
          const cs = window.getComputedStyle(el);
          if (cs.display === 'none' || cs.visibility === 'hidden' || cs.pointerEvents === 'none') continue;
          if (cs.overflowX === 'auto' || cs.overflowX === 'scroll') continue;
          const esw = Math.ceil(el.scrollWidth || 0);
          if (esw > sw && esw <= 1600) {
            sw = esw;
          }
        }
      }
      const overflowW = (iw > 0 && sw > iw + 6) ? Math.min(1920, Math.ceil(sw)) : 0;
      const contentW = !hasResponsiveViewportMeta()
        ? Math.min(1920, Math.max(1280, Math.ceil(sw)))
        : overflowW;
      return { contentW, overflowW };
    } catch (_) {
      return { contentW: 0, overflowW: 0 };
    }
  };

  const extractFaviconUrl = () => {
    const curHref = safeWellFormed(location.href || '');
    if (cachedFaviconHref === curHref && cachedFaviconUrl) {
      return cachedFaviconUrl;
    }
    try {
      const links = document.querySelectorAll(
        'link[rel~="icon"], link[rel="shortcut icon"], link[rel="apple-touch-icon"], link[rel="apple-touch-icon-precomposed"]'
      );
      let bestHref = '';
      let bestScore = -1;
      for (let i = 0; i < links.length; i++) {
        const el = links[i];
        const rawHref = (el.getAttribute('href') || '').trim();
        if (!rawHref || rawHref.startsWith('javascript:')) continue;
        const rel = (el.getAttribute('rel') || '').toLowerCase();
        const type = (el.getAttribute('type') || '').toLowerCase();
        const sizes = (el.getAttribute('sizes') || '').toLowerCase();
        const lowerHref = rawHref.toLowerCase();
        if (type.includes('svg') || lowerHref.endsWith('.svg') || lowerHref.startsWith('data:image/svg')) {
          continue;
        }
        let score = 10;
        if (type.includes('png') || lowerHref.includes('.png')) score += 30;
        else if (type.includes('webp') || lowerHref.includes('.webp')) score += 25;
        else if (type.includes('icon') || lowerHref.includes('.ico')) score += 20;
        if (rel.includes('apple-touch-icon')) score += 18;
        if (sizes.includes('64x64') || sizes.includes('48x48') || sizes.includes('32x32') || sizes.includes('180x180')) {
          score += 15;
        }
        if (score > bestScore) {
          try {
            bestHref = new URL(rawHref, location.href).href;
            bestScore = score;
          } catch (_) {}
        }
      }
      const out = bestHref ? clampStr(safeWellFormed(bestHref), 800) : '';
      if (out) {
        cachedFaviconHref = curHref;
        cachedFaviconUrl = out;
      }
      return out;
    } catch (_) {
      return '';
    }
  };

  const postStatePayload = (cw, ow) => {
    if (pageUnloading) return;
    const navApi = window.navigation;
    post({
      kind: 'state',
      url: safeWellFormed(location.href || ''),
      title: safeWellFormed(document.title || ''),
      ready_state: safeWellFormed(document.readyState || ''),
      can_go_back: !!(navApi && navApi.canGoBack),
      can_go_forward: !!(navApi && navApi.canGoForward),
      content_width: cw || 0,
      scroll_width: ow || 0,
      inner_width: Math.max(0, Math.round(window.innerWidth || 0)),
      favicon_url: extractFaviconUrl()
    });
  };

  // Zero-layout fast state report (never touches scrollWidth or getComputedStyle during page load!)
  const reportStateNow = () => {
    stateScheduled = false;
    postStatePayload(cachedContentWidth, cachedOverflowWidth);
  };
  const scheduleReportState = () => {
    if (stateScheduled) return;
    stateScheduled = true;
    setTimeout(reportStateNow, 32);
  };

  // Deferred layout-safe overflow measurement: ONLY runs when fixed-device emulation
  // (`Mobile`/`Tablet`/`Desktop1440`) is active, avoiding 100% of forced layout reflows
  // during resize, scrolling, and fullscreen video playback in default `Fluid 1:1` mode!
  const scheduleOverflowProbe = (delayMs) => {
    if (!overflowProbeEnabled) return;
    const d = delayMs || 56;
    const due = Date.now() + d;
    if (overflowTimer && overflowDueAt <= due) return;
    if (overflowTimer) clearTimeout(overflowTimer);
    overflowDueAt = due;
    overflowTimer = setTimeout(() => {
      overflowTimer = 0;
      overflowDueAt = 0;
      if (pageUnloading || !overflowProbeEnabled) return;
      const m = measureDesktopOverflowWidth();
      cachedContentWidth = m.contentW;
      cachedOverflowWidth = m.overflowW;
      postStatePayload(cachedContentWidth, cachedOverflowWidth);
    }, d);
  };
  const setOverflowProbeEnabled = (enabled) => {
    overflowProbeEnabled = !!enabled;
    if (overflowProbeEnabled) {
      scheduleOverflowProbe(24);
    } else if (overflowTimer) {
      clearTimeout(overflowTimer);
      overflowTimer = 0;
      overflowDueAt = 0;
    }
  };
  const reportStateOrProbe = () => {
    if (overflowProbeEnabled) scheduleOverflowProbe(24);
    else reportStateNow();
  };

  ['pushState', 'replaceState'].forEach((fn) => {
    const orig = history[fn];
    if (typeof orig === 'function') {
      history[fn] = function(...args) {
        try {
          const out = orig.apply(this, args);
          scheduleReportState();
          return out;
        } catch (err) {
          lastBridgeCaughtAt.ts = Date.now();
          emitConsole('error', formatError(err), 'history.' + fn);
          throw err;
        }
      };
    }
  });
  window.addEventListener('popstate', scheduleReportState);
  window.addEventListener('hashchange', scheduleReportState);
  window.addEventListener('resize', () => scheduleOverflowProbe(64));
  window.addEventListener('pageshow', () => {
    pageUnloading = false;
    reportStateNow();
    scheduleOverflowProbe(48);
  });
  // Detect corrupted mid-stream HTML responses (e.g. proxy/HTTP3 chunk desync dropping `<head>`
  // so YouTube/SPA inline `<script>` JSON renders as raw GBK mojibake body text with zero DOM tags).
  let corruptedReportedHref = '';
  const checkCorruptedHtmlStream = () => {
    try {
      const href = String(location.href || '');
      if (!/^https?:\/\//i.test(href) || corruptedReportedHref === href) return;
      const ct = String(document.contentType || '').toLowerCase();
      if (ct && !ct.includes('html')) return;
      if (!document.body) return;
      if (document.querySelector('script, style, link, div, main, header, section, article, nav, img, video, iframe, a, p, h1, h2, form, table, ul, ol')) {
        return;
      }
      const raw = (document.body.textContent || '').trim();
      if (raw.length < 180) return;
      const looksLikeMidJson =
        /^[A-Za-z0-9_]+":/.test(raw) ||
        raw.includes('"booleanFlagValue":') ||
        raw.includes('"experimentFlags":') ||
        (raw.includes('\uFFFD') && (raw.includes('":false,') || raw.includes('":true,')));
      if (looksLikeMidJson) {
        corruptedReportedHref = href;
        post({ kind: 'corrupted_stream', url: href });
      }
    } catch (_) {}
  };
  window.addEventListener('DOMContentLoaded', () => {
    reportStateNow();
    scheduleOverflowProbe(40);
    checkCorruptedHtmlStream();
    const titleEl = document.querySelector('title');
    if (titleEl && typeof MutationObserver === 'function') {
      new MutationObserver(scheduleReportState).observe(titleEl, { subtree: true, childList: true, characterData: true });
    }
  });
  window.addEventListener('load', () => {
    reportStateNow();
    scheduleOverflowProbe(56);
    checkCorruptedHtmlStream();
  });
  // Zero-overhead Safari Pull-to-Refresh top-of-page detector: only posts on `at_top` edge
  // transitions or throttled inner-container scrolls so normal scrolling emits 0 IPC traffic.
  let lastAtTop = (window.scrollY || 0) <= 1;
  let lastInnerNoticeMs = 0;
  const emitScrollTopState = (atTop, innerScrolled) => {
    post({ kind: 'scroll_top_state', at_top: !!atTop, inner_scrolled: !!innerScrolled });
  };
  emitScrollTopState(lastAtTop, false);
  window.addEventListener('scroll', () => {
    const nowAtTop = (window.scrollY || 0) <= 1;
    if (nowAtTop !== lastAtTop) {
      lastAtTop = nowAtTop;
      emitScrollTopState(nowAtTop, false);
    }
  }, { passive: true });
  document.addEventListener('scroll', (ev) => {
    const tgt = ev && ev.target;
    if (tgt && tgt !== document && tgt !== document.documentElement && tgt !== document.body) {
      const nowMs = Date.now();
      if (nowMs - lastInnerNoticeMs >= 160) {
        lastInnerNoticeMs = nowMs;
        emitScrollTopState(lastAtTop, true);
      }
    }
  }, { capture: true, passive: true });
  if (document.readyState === 'interactive' || document.readyState === 'complete') {
    scheduleReportState();
    scheduleOverflowProbe(48);
  }

  // Helper: Safe element class list (works for both HTMLElement and SVGElement)
  const safeClassesOf = (el) => {
    if (!el || !el.classList) return [];
    try {
      return _ArrayFrom(el.classList).filter((c) => c && c.length < 36 && !c.startsWith('__kwrok'));
    } catch (_) {
      return [];
    }
  };

  // Helper: Detect React Fiber / Vue 3 / data-component user component name for Codex-grade code mapping
  const componentNameFor = (el) => {
    if (!el || el.nodeType !== 1) return '';
    try {
      const explicit = el.getAttribute && (el.getAttribute('data-component') || el.getAttribute('data-sentry-component'));
      if (explicit) return clampStr(explicit, 64);
      const vueComp = el.__vueParentComponent;
      if (vueComp && vueComp.type) {
        const vn = vueComp.type.name || vueComp.type.__name;
        if (vn && typeof vn === 'string') return `Vue <${clampStr(vn, 56)}>`;
      }
      const keys = Object.keys(el);
      const fiberKey = keys.find((k) => k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$'));
      if (fiberKey) {
        let cur = el[fiberKey];
        let hops = 0;
        while (cur && hops < 14) {
          const t = cur.elementType || cur.type;
          const fnName = t && (t.displayName || t.name || (t.render && (t.render.displayName || t.render.name)));
          if (typeof fnName === 'string' && fnName.length > 1 && /^[A-Z]/.test(fnName) && !['Fragment', 'Suspense', 'StrictMode', 'Provider', 'Consumer'].includes(fnName)) {
            return `React <${clampStr(fnName, 56)}>`;
          }
          cur = cur.return;
          hops += 1;
        }
      }
    } catch (_) {}
    return '';
  };

  // Helper: Shortest reliable CSS selector for an element (exception-safe)
  const cssSelectorFor = (el) => {
    if (!el || el.nodeType !== 1) return 'body';
    const root = (typeof el.getRootNode === 'function' && el.getRootNode() instanceof ShadowRoot)
      ? el.getRootNode()
      : document;
    const rawId = typeof el.getAttribute === 'function' ? el.getAttribute('id') : '';
    if (rawId && /^[a-zA-Z][\w-]*$/.test(rawId)) {
      const idSel = '#' + _cssEscape(rawId);
      try {
        if (root.querySelectorAll(idSel).length === 1) return idSel;
      } catch (_) {}
    }
    const testId = el.getAttribute && (el.getAttribute('data-testid') || el.getAttribute('data-test'));
    if (testId) {
      const candidate = `${el.tagName.toLowerCase()}[data-testid="${_cssEscape(testId)}"]`;
      try {
        if (root.querySelectorAll(candidate).length === 1) return candidate;
      } catch (_) {}
    }
    const parts = [];
    let cur = el;
    let depth = 0;
    while (cur && cur.nodeType === 1 && cur !== document.documentElement && depth < 5) {
      let part = cur.tagName.toLowerCase();
      const cid = cur.getAttribute ? cur.getAttribute('id') : '';
      if (cid && /^[a-zA-Z][\w-]*$/.test(cid)) {
        parts.unshift('#' + _cssEscape(cid));
        break;
      }
      const classes = safeClassesOf(cur).slice(0, 2);
      if (classes.length > 0) {
        part += '.' + classes.map((c) => _cssEscape(c)).join('.');
      }
      const parent = cur.parentElement;
      if (parent) {
        const sameTag = _ArrayFrom(parent.children).filter((sib) => sib.tagName === cur.tagName);
        if (sameTag.length > 1) {
          const idx = sameTag.indexOf(cur) + 1;
          part += `:nth-of-type(${idx})`;
        }
      }
      parts.unshift(part);
      const joined = parts.join(' > ');
      try {
        if (root.querySelectorAll(joined).length === 1) break;
      } catch (_) {}
      cur = parent;
      depth += 1;
    }
    return parts.join(' > ') || el.tagName.toLowerCase();
  };

  // 3. Cursor + Grok Build-Parity Shadow-DOM Visual Annotate Engine
  // Animated dual-path SVG viewport frame ring, #3a96dd speech-pin cursor, smooth 45ms hover
  // glide + secondary hover preview, click radial ripple & selection border pulse, vivid/quiet
  // identity pills, drag marquee regions, Shift+Click multi-hue selection, ArrowUp/ArrowDown
  // parent/child & Tab/Shift+Tab sibling DOM walk, Hold Space to temporarily interact with page,
  // Double-Click inline live text editing, phase-aware sliding cross-fade HUD, floating dark-glass
  // Note Pill with Batch toggle, zero-jitter 22x22 teardrop pins, hover cards, offscreen pills,
  // X-Ray outlines, and 16px pixel rulers + cursor crosshairs.
  let hostZoom = 1.0;
  let inspectActive = false;
  let interactHeld = false;
  let batchMode = false;
  let xrayActive = false;
  let rulersActive = false;
  let overlayHost = null;
  let overlayRoot = null;
  let frameRingSvg = null;
  let framePathRight = null;
  let framePathLeft = null;
  let frameExitTimer = 0;
  let hoverBoxEl = null;
  let cursorPillEl = null;
  let marqueeEl = null;
  let marqueeSizeEl = null;
  let rippleLayerEl = null;
  let hudEl = null;
  let hudPinDotEl = null;
  let hudHintSlotEl = null;
  let currentHudPhase = '';
  let xrayBtnEl = null;
  let rulersBtnEl = null;
  let rulersLayerEl = null;
  let guideH = null;
  let guideV = null;
  let hoveredEl = null;
  let lastPointerX = -999;
  let lastPointerY = -999;
  let dragStart = null;
  let dragMoved = false;
  let dragRect = null;
  let lastPickAt = 0;
  let lastPointerPickAt = 0;
  let lastPickEl = null;
  let activeTextEdit = null;
  let pinsHost = null;
  let pinsRoot = null;
  let popoverEl = null;
  let activePopoverPin = null;
  let activeSelectedEl = null;
  let activePins = [];
  const seenPinSelectors = new Set();
  const pinHueMap = new Map();
  let nextHueIdx = 0;
  let pinsRaf = 0;
  let screenshotCleanMode = false;
  let xrayStyleEl = null;
  let cursorStyleEl = null;

  const ANNOTATE_BLUE_RGB = '58,150,221';
  const ANNOTATE_BLUE = '#3a96dd';
  const HUE_PALETTE = [
    { hex: '#3a96dd', rgb: '58,150,221' },
    { hex: '#10b981', rgb: '16,185,129' },
    { hex: '#f59e0b', rgb: '245,158,11' },
    { hex: '#a855f7', rgb: '168,85,247' },
    { hex: '#ec4899', rgb: '236,72,153' }
  ];
  const hueForSelector = (sel) => {
    if (!sel) return HUE_PALETTE[0];
    if (!pinHueMap.has(sel)) {
      pinHueMap.set(sel, nextHueIdx % HUE_PALETTE.length);
      nextHueIdx += 1;
    }
    return HUE_PALETTE[pinHueMap.get(sel)] || HUE_PALETTE[0];
  };
  const HUD_PHASE_TEXT = {
    'idle': '点选元素 · 拖拽框选 · 按住 Space 交互 · 双击改字',
    'element-selected': '↑↓ 父子 · Tab 兄弟 · Shift 多选 · Enter 发送',
    'region-drawing': '松开完成区域框选 · Esc 取消',
    'region-selected': '输入修改建议 · Enter 发送 · Esc 取消',
    'text-editing': '正在直接编辑文案 · Enter 保存 · Esc 还原',
    'interactive': '交互模式 — 松开 Space 返回批注'
  };
  const CURSOR_SVG_URL = 'url(\'data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%2722%27 height=%2722%27 viewBox=%270 0 22 22%27%3E%3Cpath transform=%27translate(3 19.5) scale(0.05333 -0.05333)%27 d=%27M155 293Q192 293 224 274.5Q256 256 274.5 224Q293 192 293 154.5Q293 117 274.5 85.5Q256 54 224 35Q192 16 155 16L28 16Q23 16 19.5 19.5Q16 23 16 28L16 155Q16 192 35 224Q54 256 85.5 274.5Q117 293 155 293Z%27 fill=%27none%27 stroke=%27rgba(0,0,0,0.22)%27 stroke-width=%2780%27 stroke-linejoin=%27round%27/%3E%3Cpath transform=%27translate(3 19) scale(0.05333 -0.05333)%27 d=%27M155 293Q192 293 224 274.5Q256 256 274.5 224Q293 192 293 154.5Q293 117 274.5 85.5Q256 54 224 35Q192 16 155 16L28 16Q23 16 19.5 19.5Q16 23 16 28L16 155Q16 192 35 224Q54 256 85.5 274.5Q117 293 155 293Z%27 fill=%27white%27 stroke=%27white%27 stroke-width=%2756%27 stroke-linejoin=%27round%27/%3E%3Cpath transform=%27translate(3 19) scale(0.05333 -0.05333)%27 d=%27M155 293Q192 293 224 274.5Q256 256 274.5 224Q293 192 293 154.5Q293 117 274.5 85.5Q256 54 224 35Q192 16 155 16L28 16Q23 16 19.5 19.5Q16 23 16 28L16 155Q16 192 35 224Q54 256 85.5 274.5Q117 293 155 293Z%27 fill=%27rgb(58,150,221)%27/%3E%3C/svg%3E\') 4 18, crosshair';
  const REGION_PREFIX = '__kwrok_region__:';

  const uiInverseScale = () => {
    const z = Number(hostZoom) || 1.0;
    return z < 0.98 ? Math.min(2.8, 1.0 / Math.max(0.25, z)) : 1.0;
  };

  const stopHostBubble = (el) => {
    for (const evt of ['mousedown', 'mouseup', 'click', 'dblclick', 'pointerdown', 'pointerup', 'pointermove', 'mousemove', 'keydown', 'keyup', 'keypress', 'input']) {
      el.addEventListener(evt, (e) => { e.stopPropagation(); }, false);
    }
  };

  const parseRegionSelector = (sel) => {
    if (typeof sel !== 'string' || !sel.startsWith(REGION_PREFIX)) return null;
    const nums = sel.slice(REGION_PREFIX.length).split(',').map(Number);
    if (nums.length !== 4 || nums.some((n) => !Number.isFinite(n))) return null;
    return { docX: nums[0], docY: nums[1], width: Math.max(4, nums[2]), height: Math.max(4, nums[3]) };
  };

  const rectForPin = (pin) => {
    const reg = parseRegionSelector(pin.selector);
    if (reg) {
      const left = reg.docX - (window.scrollX || 0);
      const top = reg.docY - (window.scrollY || 0);
      return { left, top, right: left + reg.width, bottom: top + reg.height, width: reg.width, height: reg.height, isRegion: true, el: null, docRect: reg };
    }
    let el = null;
    try { el = document.querySelector(pin.selector); } catch (_) {}
    if (!el) return null;
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) return null;
    return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height, isRegion: false, el, docRect: null };
  };

  const promoteSemanticTarget = (el) => {
    if (!el || el.nodeType !== 1) return el;
    const inlineTags = new Set(['SPAN', 'SVG', 'PATH', 'G', 'CIRCLE', 'RECT', 'LINE', 'POLYLINE', 'POLYGON', 'USE', 'B', 'I', 'EM', 'STRONG', 'SMALL', 'MARK', 'ICON']);
    const interactiveTags = new Set(['BUTTON', 'A', 'INPUT', 'SELECT', 'TEXTAREA', 'LABEL', 'SUMMARY']);
    let cur = el;
    for (let step = 0; step < 5 && cur && cur !== document.body && cur !== document.documentElement; step += 1) {
      if (interactiveTags.has(cur.tagName)) return cur;
      const role = cur.getAttribute ? cur.getAttribute('role') : null;
      if (role === 'button' || role === 'link' || role === 'tab' || role === 'menuitem') return cur;
      if (!inlineTags.has(cur.tagName)) return cur;
      cur = cur.parentElement;
    }
    return el;
  };

  const setXrayMode = (on) => {
    xrayActive = !!on;
    if (xrayActive) {
      if (!xrayStyleEl) {
        xrayStyleEl = document.createElement('style');
        xrayStyleEl.id = '__kwrok_xray_css__';
        xrayStyleEl.textContent = '* { outline: 1px solid rgb(58 150 221 / 0.72) !important; outline-offset: -1px !important; }';
        (document.head || document.documentElement).appendChild(xrayStyleEl);
      }
    } else if (xrayStyleEl && xrayStyleEl.parentNode) {
      xrayStyleEl.parentNode.removeChild(xrayStyleEl);
      xrayStyleEl = null;
    }
    if (xrayBtnEl) xrayBtnEl.classList.toggle('active', xrayActive);
  };

  const setRulersMode = (on) => {
    rulersActive = !!on;
    if (rulersLayerEl) {
      rulersLayerEl.style.display = rulersActive ? 'block' : 'none';
    }
    if (rulersBtnEl) rulersBtnEl.classList.toggle('active', rulersActive);
  };

  const setAnnotateCursorActive = (on) => {
    if (on) {
      if (!cursorStyleEl) {
        cursorStyleEl = document.createElement('style');
        cursorStyleEl.id = '__kwrok_annotate_cursor_css__';
        cursorStyleEl.textContent = `html.__kwrok_annotating__, html.__kwrok_annotating__ * { cursor: ${CURSOR_SVG_URL} !important; }`;
        (document.head || document.documentElement).appendChild(cursorStyleEl);
      }
      if (document.documentElement) document.documentElement.classList.add('__kwrok_annotating__');
    } else {
      if (document.documentElement) document.documentElement.classList.remove('__kwrok_annotating__');
      if (cursorStyleEl && cursorStyleEl.parentNode) {
        cursorStyleEl.parentNode.removeChild(cursorStyleEl);
        cursorStyleEl = null;
      }
    }
  };

  const renderPillSegments = (pillEl, target, rect) => {
    pillEl.textContent = '';
    const comp = componentNameFor(target);
    const tag = target.tagName.toLowerCase();
    const tid = target.getAttribute ? target.getAttribute('id') : '';
    const classes = safeClassesOf(target).slice(0, 2);
    const ident = (tid ? ('#' + tid) : '') + (classes.length ? ('.' + classes.join('.')) : '');

    const addSeg = (txt, opacity) => {
      if (!txt) return;
      const sp = document.createElement('span');
      sp.className = 'segment';
      sp.style.opacity = String(opacity);
      sp.textContent = txt;
      pillEl.appendChild(sp);
    };
    if (comp) {
      addSeg(comp, 1.0);
      addSeg('·', 0.55);
    }
    addSeg(tag, ident ? 0.75 : 1.0);
    if (ident) addSeg(ident, 1.0);
    if (rect) {
      addSeg(`${Math.round(rect.width)}×${Math.round(rect.height)}`, 0.72);
    }
  };

  const buildRulerNumbers = (container, horizontal) => {
    container.textContent = '';
    const span = horizontal ? (window.innerWidth || 1280) : (window.innerHeight || 800);
    const count = Math.floor(span / 100);
    for (let i = 1; i <= count; i += 1) {
      const pxVal = i * 100;
      const lbl = document.createElement('span');
      lbl.className = 'ruler-num';
      lbl.textContent = String(pxVal);
      if (horizontal) {
        lbl.style.left = `${pxVal + 3}px`;
        lbl.style.top = '1px';
      } else {
        lbl.style.top = `${pxVal + 3}px`;
        lbl.style.left = '2px';
      }
      container.appendChild(lbl);
    }
  };

  const prefersReducedMotion = () => {
    try { return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches); } catch (_) { return false; }
  };

  const animateSafe = (el, keyframes, opts) => {
    if (!el || typeof el.animate !== 'function' || prefersReducedMotion()) return null;
    try {
      const anim = el.animate(keyframes, opts);
      const dur = (opts && typeof opts.duration === 'number') ? opts.duration : 240;
      setTimeout(() => {
        try {
          if (anim && anim.playState !== 'finished' && anim.playState !== 'idle') {
            anim.finish();
          }
        } catch (_) {}
      }, dur + 120);
      return anim;
    } catch (_) {
      return null;
    }
  };

  const updateFrameRingGeometry = () => {
    if (!frameRingSvg || !framePathRight || !framePathLeft) return;
    const w = Math.max(1, window.innerWidth || 800);
    const h = Math.max(1, window.innerHeight || 600);
    const ins = 1.5;
    const mx = w / 2;
    frameRingSvg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    framePathRight.setAttribute('d', `M ${mx} ${ins} L ${w - ins} ${ins} L ${w - ins} ${h - ins} L ${mx} ${h - ins}`);
    framePathLeft.setAttribute('d', `M ${mx} ${ins} L ${ins} ${ins} L ${ins} ${h - ins} L ${mx} ${h - ins}`);
  };

  const setHudPhase = (phase) => {
    const next = HUD_PHASE_TEXT[phase] ? phase : 'idle';
    if (!hudHintSlotEl) {
      currentHudPhase = next;
      return;
    }
    if (hudPinDotEl) {
      hudPinDotEl.classList.toggle('interactive', next === 'interactive');
      hudPinDotEl.classList.toggle('editing', next === 'text-editing');
    }
    if (currentHudPhase === next && hudHintSlotEl.childElementCount > 0) return;
    const prevEl = hudHintSlotEl.querySelector('.hud-hint-cur');
    if (prevEl) {
      prevEl.className = 'hud-hint-prev';
      animateSafe(prevEl, [
        { opacity: 1, transform: 'translateY(0)' },
        { opacity: 0, transform: 'translateY(-7px)' }
      ], { duration: 150, easing: 'ease', fill: 'forwards' });
      setTimeout(() => { if (prevEl.parentNode) prevEl.parentNode.removeChild(prevEl); }, 170);
    }
    const curEl = document.createElement('span');
    curEl.className = 'hud-hint-cur';
    curEl.textContent = HUD_PHASE_TEXT[next];
    hudHintSlotEl.appendChild(curEl);
    if (currentHudPhase) {
      animateSafe(curEl, [
        { opacity: 0, transform: 'translateY(7px)' },
        { opacity: 1, transform: 'translateY(0)' }
      ], { duration: 180, easing: 'cubic-bezier(0.22,1,0.36,1)' });
    }
    currentHudPhase = next;
  };

  const spawnClickRipple = (x, y, hexColor) => {
    if (!rippleLayerEl || !Number.isFinite(x) || !Number.isFinite(y)) return;
    const dot = document.createElement('div');
    dot.className = 'click-ripple';
    dot.style.left = `${Math.round(x)}px`;
    dot.style.top = `${Math.round(y)}px`;
    if (hexColor) dot.style.borderColor = hexColor;
    rippleLayerEl.appendChild(dot);
    animateSafe(dot, [
      { opacity: 0.78, transform: 'scale(0.35)' },
      { opacity: 0, transform: 'scale(2.2)' }
    ], { duration: 380, easing: 'cubic-bezier(0.22,1,0.36,1)', fill: 'forwards' });
    setTimeout(() => { if (dot.parentNode) dot.parentNode.removeChild(dot); }, 410);
  };

  const ensureOverlay = () => {
    if (frameExitTimer) {
      clearTimeout(frameExitTimer);
      frameExitTimer = 0;
    }
    if (overlayHost && overlayHost.isConnected) {
      if (frameRingSvg) frameRingSvg.classList.remove('dimmed');
      return;
    }
    const mountRoot = document.body || document.documentElement;
    if (!mountRoot) return;
    overlayHost = document.createElement('div');
    overlayHost.id = '__kwrok_inspect_host__';
    overlayHost.style.cssText = 'position:fixed !important;inset:0 !important;width:100vw !important;height:100vh !important;pointer-events:none !important;z-index:2147483647 !important;display:block !important;visibility:visible !important;opacity:1 !important;';
    overlayRoot = overlayHost.attachShadow ? overlayHost.attachShadow({ mode: 'open' }) : overlayHost;

    const style = document.createElement('style');
    style.textContent = `
      :host { font-family: system-ui, -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif; font-size: 13px; line-height: 1.4; color: #fff; text-align: left; letter-spacing: normal; }
      .frame-ring {
        position: fixed; inset: 0; width: 100vw; height: 100vh; pointer-events: none;
        overflow: visible; filter: drop-shadow(0 0 6px rgba(${ANNOTATE_BLUE_RGB},0.52));
        transition: opacity 160ms ease;
      }
      .frame-ring.dimmed { opacity: 0.14; }
      .frame-ring path {
        fill: none; stroke: ${ANNOTATE_BLUE}; stroke-width: 2.5; stroke-linecap: round; stroke-linejoin: round;
        stroke-dasharray: 1; stroke-dashoffset: 0;
      }
      .box { position: fixed; box-sizing: border-box; pointer-events: none; border-radius: 3px; }
      .hover {
        border: 2px solid rgba(${ANNOTATE_BLUE_RGB},0.58);
        background: rgba(${ANNOTATE_BLUE_RGB},0.04);
        box-shadow: inset 0 0 0 1px rgba(255,255,255,0.12);
        display: none;
        transition: left 48ms cubic-bezier(.22,1,.36,1), top 48ms cubic-bezier(.22,1,.36,1), width 48ms cubic-bezier(.22,1,.36,1), height 48ms cubic-bezier(.22,1,.36,1), border-radius 90ms ease;
      }
      .hover.secondary {
        border-style: dashed;
        border-color: rgba(${ANNOTATE_BLUE_RGB},0.44);
        background: rgba(${ANNOTATE_BLUE_RGB},0.02);
      }
      .ripple-layer { position: fixed; inset: 0; pointer-events: none; overflow: hidden; }
      .click-ripple {
        position: fixed; width: 28px; height: 28px; margin-left: -14px; margin-top: -14px;
        border-radius: 999px; border: 2px solid ${ANNOTATE_BLUE};
        box-shadow: 0 0 0 2px rgba(${ANNOTATE_BLUE_RGB},0.18);
        pointer-events: none; opacity: 0;
      }
      .pill {
        position: fixed; display: none; box-sizing: border-box; pointer-events: none; color: #fff;
        white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 340px;
      }
      .pill.cursor {
        padding: 5px 11px; border-radius: 8px; font: 500 12.5px/17px system-ui, -apple-system, sans-serif;
        background: rgba(${ANNOTATE_BLUE_RGB},0.92); backdrop-filter: blur(10px) saturate(1.4);
        -webkit-backdrop-filter: blur(10px) saturate(1.4);
        box-shadow: 0 6px 16px rgba(0,0,0,0.22), 0 0 0 1px rgba(255,255,255,0.16);
      }
      .pill .segment + .segment { margin-left: 4px; }
      .marquee {
        position: fixed; display: none; box-sizing: border-box; border-radius: 4px;
        border: 2px dashed ${ANNOTATE_BLUE}; background: rgba(${ANNOTATE_BLUE_RGB},0.07);
        box-shadow: 0 0 0 1px rgba(255,255,255,0.18);
        pointer-events: none;
      }
      .marquee-size {
        position: fixed; display: none; padding: 2px 8px; border-radius: 6px;
        background: rgba(${ANNOTATE_BLUE_RGB},0.92); color: #fff;
        font: 500 11px/16px system-ui, -apple-system, sans-serif; font-variant-numeric: tabular-nums;
        box-shadow: 0 4px 12px rgba(0,0,0,0.22);
        pointer-events: none; white-space: nowrap;
      }
      .hud {
        position: fixed; top: 12px; left: 50%; transform: translateX(-50%);
        padding: 5px 8px 5px 11px; border-radius: 999px;
        background: rgba(20,20,23,0.92); backdrop-filter: blur(20px) saturate(1.4);
        -webkit-backdrop-filter: blur(20px) saturate(1.4);
        color: rgba(255,255,255,0.94); font: 500 12px/16px system-ui, -apple-system, "PingFang SC", sans-serif;
        display: flex; align-items: center; gap: 6px;
        box-shadow: 0 10px 28px rgba(0,0,0,0.34), 0 0 0 1px rgba(255,255,255,0.14);
        pointer-events: auto; white-space: nowrap; transform-origin: top center;
      }
      .hud-pin {
        width: 13px; height: 13px; border-radius: 7px 7px 7px 1.5px;
        background: ${ANNOTATE_BLUE}; flex: none; box-shadow: 0 0 0 1.5px rgba(255,255,255,0.85);
        transition: background 140ms ease, transform 160ms cubic-bezier(0.22,1,0.36,1);
      }
      .hud-pin.interactive { background: #10b981; transform: scale(1.12); }
      .hud-pin.editing { background: #f59e0b; transform: scale(1.12); }
      .hud-hint-slot {
        position: relative; display: inline-flex; align-items: center;
        overflow: hidden; height: 18px; min-width: 120px;
      }
      .hud-hint-cur { display: inline-block; }
      .hud-hint-prev { position: absolute; left: 0; top: 0; pointer-events: none; }
      .hud-sep { width: 1px; height: 13px; background: rgba(255,255,255,0.14); margin: 0 2px; }
      .hud-btn {
        all: unset; box-sizing: border-box; padding: 2px 7px; border-radius: 999px;
        font: 500 11px/16px system-ui, -apple-system, sans-serif;
        color: rgba(255,255,255,0.78); cursor: pointer; transition: background 110ms ease, color 110ms ease;
      }
      .hud-btn:hover { background: rgba(255,255,255,0.10); color: #fff; }
      .hud-btn.active { background: rgba(${ANNOTATE_BLUE_RGB},0.28); color: #93d0ff; box-shadow: inset 0 0 0 1px rgba(${ANNOTATE_BLUE_RGB},0.55); }
      .hud-kbd {
        padding: 1px 5px; border-radius: 4px; background: rgba(255,255,255,0.10);
        color: rgba(255,255,255,0.72); font: 500 11px/1.35 ui-monospace, SFMono-Regular, monospace;
      }
      .hud-close {
        all: unset; width: 20px; height: 20px; border-radius: 999px;
        display: flex; align-items: center; justify-content: center;
        color: rgba(255,255,255,0.72); font-size: 14px; cursor: pointer;
      }
      .hud-close:hover { background: rgba(255,255,255,0.12); color: #fff; }
      .rulers { position: fixed; inset: 0; pointer-events: none; display: none; }
      .ruler-top {
        position: fixed; top: 0; left: 16px; right: 0; height: 16px;
        background-color: rgba(20,20,23,0.78); backdrop-filter: blur(8px);
        background-image:
          repeating-linear-gradient(to right, rgba(255,255,255,0.22) 0 1px, transparent 1px 5px),
          repeating-linear-gradient(to right, rgba(255,255,255,0.45) 0 1px, transparent 1px 50px),
          repeating-linear-gradient(to right, rgba(255,255,255,0.75) 0 1px, transparent 1px 100px);
        background-size: 100% 4px, 100% 8px, 100% 16px;
        background-position: bottom; background-repeat: no-repeat;
        border-bottom: 1px solid rgba(255,255,255,0.12);
      }
      .ruler-left {
        position: fixed; top: 16px; left: 0; bottom: 0; width: 16px;
        background-color: rgba(20,20,23,0.78); backdrop-filter: blur(8px);
        background-image:
          repeating-linear-gradient(to bottom, rgba(255,255,255,0.22) 0 1px, transparent 1px 5px),
          repeating-linear-gradient(to bottom, rgba(255,255,255,0.45) 0 1px, transparent 1px 50px),
          repeating-linear-gradient(to bottom, rgba(255,255,255,0.75) 0 1px, transparent 1px 100px);
        background-size: 4px 100%, 8px 100%, 16px 100%;
        background-position: right; background-repeat: no-repeat;
        border-right: 1px solid rgba(255,255,255,0.12);
      }
      .ruler-corner {
        position: fixed; top: 0; left: 0; width: 16px; height: 16px;
        background: rgba(20,20,23,0.88); border-right: 1px solid rgba(255,255,255,0.12);
        border-bottom: 1px solid rgba(255,255,255,0.12);
      }
      .ruler-num {
        position: absolute; font: 500 9px/1 ui-monospace, SFMono-Regular, monospace;
        color: rgba(255,255,255,0.62); font-variant-numeric: tabular-nums;
      }
      .guide-h { position: fixed; left: 0; right: 0; height: 1px; background: rgba(${ANNOTATE_BLUE_RGB},0.55); display: none; }
      .guide-v { position: fixed; top: 0; bottom: 0; width: 1px; background: rgba(${ANNOTATE_BLUE_RGB},0.55); display: none; }
    `;
    overlayRoot.appendChild(style);

    const svgNS = 'http://www.w3.org/2000/svg';
    frameRingSvg = document.createElementNS(svgNS, 'svg');
    frameRingSvg.setAttribute('class', 'frame-ring');
    framePathRight = document.createElementNS(svgNS, 'path');
    framePathRight.setAttribute('pathLength', '1');
    framePathLeft = document.createElementNS(svgNS, 'path');
    framePathLeft.setAttribute('pathLength', '1');
    frameRingSvg.appendChild(framePathRight);
    frameRingSvg.appendChild(framePathLeft);
    updateFrameRingGeometry();

    hoverBoxEl = document.createElement('div');
    hoverBoxEl.className = 'box hover';

    cursorPillEl = document.createElement('div');
    cursorPillEl.className = 'pill cursor';

    marqueeEl = document.createElement('div');
    marqueeEl.className = 'marquee';

    marqueeSizeEl = document.createElement('div');
    marqueeSizeEl.className = 'marquee-size';

    rippleLayerEl = document.createElement('div');
    rippleLayerEl.className = 'ripple-layer';

    rulersLayerEl = document.createElement('div');
    rulersLayerEl.className = 'rulers';
    const rTop = document.createElement('div');
    rTop.className = 'ruler-top';
    const rLeft = document.createElement('div');
    rLeft.className = 'ruler-left';
    const rCorner = document.createElement('div');
    rCorner.className = 'ruler-corner';
    guideH = document.createElement('div');
    guideH.className = 'guide-h';
    guideV = document.createElement('div');
    guideV.className = 'guide-v';
    buildRulerNumbers(rTop, true);
    buildRulerNumbers(rLeft, false);
    rulersLayerEl.appendChild(rTop);
    rulersLayerEl.appendChild(rLeft);
    rulersLayerEl.appendChild(rCorner);
    rulersLayerEl.appendChild(guideH);
    rulersLayerEl.appendChild(guideV);
    rulersLayerEl.style.display = rulersActive ? 'block' : 'none';

    hudEl = document.createElement('div');
    hudEl.className = 'hud';
    stopHostBubble(hudEl);
    hudPinDotEl = document.createElement('span');
    hudPinDotEl.className = 'hud-pin';
    hudHintSlotEl = document.createElement('span');
    hudHintSlotEl.className = 'hud-hint-slot';
    currentHudPhase = '';
    setHudPhase('idle');
    const sep1 = document.createElement('span');
    sep1.className = 'hud-sep';

    xrayBtnEl = document.createElement('button');
    xrayBtnEl.type = 'button';
    xrayBtnEl.className = 'hud-btn' + (xrayActive ? ' active' : '');
    xrayBtnEl.textContent = 'X-Ray';
    xrayBtnEl.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      setXrayMode(!xrayActive);
    });

    rulersBtnEl = document.createElement('button');
    rulersBtnEl.type = 'button';
    rulersBtnEl.className = 'hud-btn' + (rulersActive ? ' active' : '');
    rulersBtnEl.textContent = '标尺';
    rulersBtnEl.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      setRulersMode(!rulersActive);
    });

    const sep2 = document.createElement('span');
    sep2.className = 'hud-sep';
    const escHint = document.createElement('span');
    escHint.className = 'hud-kbd';
    escHint.textContent = 'Esc';
    const closeBtn = document.createElement('button');
    closeBtn.type = 'button';
    closeBtn.className = 'hud-close';
    closeBtn.textContent = '×';
    closeBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      setInspectMode(false);
      post({ kind: 'inspect_cancelled' });
    });

    hudEl.appendChild(hudPinDotEl);
    hudEl.appendChild(hudHintSlotEl);
    hudEl.appendChild(sep1);
    hudEl.appendChild(xrayBtnEl);
    hudEl.appendChild(rulersBtnEl);
    hudEl.appendChild(sep2);
    hudEl.appendChild(escHint);
    hudEl.appendChild(closeBtn);

    overlayRoot.appendChild(frameRingSvg);
    overlayRoot.appendChild(rulersLayerEl);
    overlayRoot.appendChild(hoverBoxEl);
    overlayRoot.appendChild(marqueeEl);
    overlayRoot.appendChild(marqueeSizeEl);
    overlayRoot.appendChild(rippleLayerEl);
    overlayRoot.appendChild(cursorPillEl);
    overlayRoot.appendChild(hudEl);
    mountRoot.appendChild(overlayHost);

    // Native GPU WAAPI entrance (safe resting state is 100% visible!)
    animateSafe(framePathRight, [
      { strokeDashoffset: 1, opacity: 0.35 },
      { strokeDashoffset: 0, opacity: 1 }
    ], { duration: 420, easing: 'cubic-bezier(0.22,1,0.36,1)' });
    animateSafe(framePathLeft, [
      { strokeDashoffset: 1, opacity: 0.35 },
      { strokeDashoffset: 0, opacity: 1 }
    ], { duration: 420, easing: 'cubic-bezier(0.22,1,0.36,1)' });
    animateSafe(hudEl, [
      { opacity: 0, transform: 'translateX(-50%) translateY(-8px) scale(0.95)' },
      { opacity: 1, transform: 'translateX(-50%) translateY(0) scale(1)' }
    ], { duration: 200, easing: 'cubic-bezier(0.22,1,0.36,1)' });
  };

  const destroyOverlayImmediate = () => {
    if (frameExitTimer) {
      clearTimeout(frameExitTimer);
      frameExitTimer = 0;
    }
    if (overlayHost && overlayHost.parentNode) {
      overlayHost.parentNode.removeChild(overlayHost);
    }
    overlayHost = null;
    overlayRoot = null;
    frameRingSvg = null;
    framePathRight = null;
    framePathLeft = null;
    hoverBoxEl = null;
    cursorPillEl = null;
    marqueeEl = null;
    marqueeSizeEl = null;
    rippleLayerEl = null;
    hudEl = null;
    hudPinDotEl = null;
    hudHintSlotEl = null;
    currentHudPhase = '';
    xrayBtnEl = null;
    rulersBtnEl = null;
    rulersLayerEl = null;
    guideH = null;
    guideV = null;
  };

  const teardownOverlay = (animated) => {
    hoveredEl = null;
    dragStart = null;
    dragMoved = false;
    dragRect = null;
    interactHeld = false;
    setXrayMode(false);
    setRulersMode(false);
    setAnnotateCursorActive(false);
    if (hoverBoxEl) hoverBoxEl.style.display = 'none';
    if (cursorPillEl) cursorPillEl.style.display = 'none';
    if (marqueeEl) marqueeEl.style.display = 'none';
    if (marqueeSizeEl) marqueeSizeEl.style.display = 'none';
    if (animated && framePathRight && framePathLeft && overlayHost && overlayHost.isConnected) {
      animateSafe(framePathRight, [
        { strokeDashoffset: 0, opacity: 1 },
        { strokeDashoffset: 1, opacity: 0 }
      ], { duration: 210, easing: 'cubic-bezier(0.4,0,1,1)', fill: 'forwards' });
      animateSafe(framePathLeft, [
        { strokeDashoffset: 0, opacity: 1 },
        { strokeDashoffset: 1, opacity: 0 }
      ], { duration: 210, easing: 'cubic-bezier(0.4,0,1,1)', fill: 'forwards' });
      if (hudEl) {
        animateSafe(hudEl, [
          { opacity: 1, transform: 'translateX(-50%) translateY(0) scale(1)' },
          { opacity: 0, transform: 'translateX(-50%) translateY(-6px) scale(0.96)' }
        ], { duration: 160, easing: 'ease', fill: 'forwards' });
      }
      frameExitTimer = setTimeout(() => {
        if (!inspectActive) destroyOverlayImmediate();
      }, 220);
    } else {
      destroyOverlayImmediate();
    }
  };

  let pinsStyleEl = null;
  let pinsLayerEl = null;
  let hoverCardEl = null;

  const ensurePinsRoot = () => {
    const mountRoot = document.body || document.documentElement;
    if (!mountRoot) return null;
    if (!pinsHost || !pinsHost.isConnected) {
      pinsHost = document.createElement('div');
      pinsHost.id = '__kwrok_pins_host__';
      pinsHost.style.cssText = 'position:fixed !important;inset:0 !important;width:100vw !important;height:100vh !important;pointer-events:none !important;z-index:2147483646 !important;display:block !important;visibility:visible !important;opacity:1 !important;';
      pinsRoot = pinsHost.attachShadow ? pinsHost.attachShadow({ mode: 'open' }) : pinsHost;

      pinsStyleEl = document.createElement('style');
      pinsStyleEl.textContent = `
        :host { font-family: system-ui, -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif; font-size: 13px; line-height: 1.4; color: #fff; text-align: left; letter-spacing: normal; }
        .box {
          position: fixed; box-sizing: border-box;
          border: 1.5px solid rgba(${ANNOTATE_BLUE_RGB},0.50); border-radius: 3px;
          background: rgba(${ANNOTATE_BLUE_RGB},0.07); opacity: 0.82;
          pointer-events: none;
          transition: left 55ms cubic-bezier(0.22,1,0.36,1), top 55ms cubic-bezier(0.22,1,0.36,1), width 55ms cubic-bezier(0.22,1,0.36,1), height 55ms cubic-bezier(0.22,1,0.36,1);
        }
        .box.active-sel {
          border: 2px solid ${ANNOTATE_BLUE}; background: rgba(${ANNOTATE_BLUE_RGB},0.08);
          opacity: 1; border-radius: 3px;
        }
        .box.region { border-style: dashed; border-color: rgb(${ANNOTATE_BLUE_RGB}); }
        .pill-sel {
          position: fixed; box-sizing: border-box; pointer-events: none; color: #fff;
          padding: 2px 8px; border-radius: 6px;
          font: 500 11px/16px system-ui, -apple-system, sans-serif;
          background: rgba(${ANNOTATE_BLUE_RGB},0.82);
          backdrop-filter: blur(8px) saturate(1.4); -webkit-backdrop-filter: blur(8px) saturate(1.4);
          white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 300px;
        }
        .badge, .offscreen-pill {
          all: unset; box-sizing: border-box; display: flex; align-items: center; justify-content: center;
          background: rgb(${ANNOTATE_BLUE_RGB}); color: #fff;
          font-family: system-ui, -apple-system, sans-serif; font-weight: 600; line-height: 1;
          font-variant-numeric: tabular-nums;
          box-shadow: 0 0 0 2px #fff, 0 2px 6px rgba(0,0,0,0.24);
          cursor: pointer; pointer-events: auto; user-select: none;
        }
        .badge {
          position: fixed; width: 22px; height: 22px;
          border-radius: 11px 11px 11px 2px; font-size: 12px;
          transition: transform 110ms cubic-bezier(0.22,1,0.36,1), box-shadow 110ms ease;
        }
        .badge:hover { transform: scale(1.12); box-shadow: 0 0 0 2px #fff, 0 4px 10px rgba(0,0,0,0.32); }
        .badge:active, .offscreen-pill:active { transform: scale(0.94); }
        .card {
          position: fixed; box-sizing: border-box; width: 240px; display: none;
          flex-direction: column; gap: 3px; padding: 8px 10px; border-radius: 8px;
          border: 1px solid rgba(0,0,0,0.1); background: #fff; color: #242424;
          box-shadow: 0 8px 24px -6px rgba(0,0,0,0.16);
          font: 400 13px/18px system-ui, -apple-system, "PingFang SC", sans-serif;
          overflow-wrap: anywhere; pointer-events: none; z-index: 5;
        }
        .card .meta { color: rgba(0,0,0,0.5); font-size: 11px; line-height: 16px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
        .card .note-text { color: #1f2328; font-size: 12.5px; line-height: 17px; }
        .pill-anchor { position: fixed; display: flex; pointer-events: none; z-index: 4; }
        .offscreen-pill {
          gap: 3px; height: 20px; min-width: 40px; padding: 0 7px 0 5px;
          border-radius: 999px; font-size: 11px;
          transition: transform 120ms ease-out;
        }
        .note-pill {
          position: fixed; width: 326px; box-sizing: border-box;
          padding: 8px 9px 7px 11px; border-radius: 14px;
          background: rgba(24,24,27,0.94); backdrop-filter: blur(22px) saturate(1.45);
          -webkit-backdrop-filter: blur(22px) saturate(1.45);
          color: #f4f4f5; border: 1px solid rgba(255,255,255,0.15);
          box-shadow: 0 14px 36px rgba(0,0,0,0.42), 0 2px 8px rgba(0,0,0,0.24);
          pointer-events: auto; display: flex; flex-direction: column; gap: 6px;
          transform-origin: top left;
        }
        .note-pill.closing {
          animation: note-out 150ms cubic-bezier(0.4,0,1,1) forwards;
          pointer-events: none;
        }
        @keyframes note-in {
          from { opacity: 0; transform: scale(0.94) translateY(6px); }
          to { opacity: 1; transform: scale(1) translateY(0); }
        }
        @keyframes note-out {
          from { opacity: 1; transform: translateY(0) scale(1); }
          to { opacity: 0; transform: translateY(-10px) scale(0.96); }
        }
        .note-main { display: flex; align-items: flex-end; gap: 7px; }
        .note-ta {
          flex: 1; min-width: 0; min-height: 24px; max-height: 96px; resize: none;
          border: none; outline: none; background: transparent; color: #fafafa;
          font: 400 13px/18px system-ui, -apple-system, "PingFang SC", sans-serif;
          padding: 3px 0; margin: 0; box-sizing: border-box;
        }
        .note-ta::placeholder { color: rgba(255,255,255,0.44); }
        .note-submit {
          all: unset; flex: none; width: 26px; height: 26px; border-radius: 999px;
          background: ${ANNOTATE_BLUE}; color: #fff;
          display: flex; align-items: center; justify-content: center;
          cursor: pointer; transition: transform 90ms ease, filter 110ms ease;
          box-shadow: 0 2px 8px rgba(${ANNOTATE_BLUE_RGB},0.42);
        }
        .note-submit:hover { filter: brightness(1.08); }
        .note-submit:active { transform: scale(0.92); }
        .note-foot {
          display: flex; align-items: center; justify-content: space-between; gap: 8px;
          padding-top: 5px; border-top: 1px solid rgba(255,255,255,0.08);
          font: 500 11px/15px system-ui, -apple-system, "PingFang SC", sans-serif;
          color: rgba(255,255,255,0.56);
        }
        .batch-toggle {
          all: unset; display: inline-flex; align-items: center; gap: 6px;
          cursor: pointer; color: rgba(255,255,255,0.68); user-select: none;
        }
        .batch-toggle:hover { color: #fff; }
        .switch-track {
          width: 24px; height: 14px; border-radius: 999px; padding: 2px; box-sizing: border-box;
          background: rgba(255,255,255,0.18); display: flex; align-items: center;
          transition: background 140ms ease;
        }
        .switch-track.on { background: ${ANNOTATE_BLUE}; }
        .switch-thumb {
          width: 10px; height: 10px; border-radius: 999px; background: #fff;
          transition: transform 140ms cubic-bezier(0.22,1,0.36,1);
        }
        .switch-track.on .switch-thumb { transform: translateX(10px); }
        .note-right-acts { display: flex; align-items: center; gap: 6px; }
        .note-micro-btn {
          all: unset; padding: 1px 6px; border-radius: 5px; cursor: pointer;
          color: rgba(255,255,255,0.62); font-size: 11px;
        }
        .note-micro-btn:hover { background: rgba(255,255,255,0.10); color: #fff; }
        .batch-dock {
          position: fixed; right: 14px; bottom: 14px; padding: 5px 7px 5px 11px;
          border-radius: 999px; background: rgba(24,24,27,0.94);
          backdrop-filter: blur(18px) saturate(1.4); -webkit-backdrop-filter: blur(18px) saturate(1.4);
          color: #f4f4f5; font: 500 12px/1.3 system-ui, -apple-system, "PingFang SC", sans-serif;
          display: flex; align-items: center; gap: 6px;
          box-shadow: 0 10px 28px rgba(0,0,0,0.36), 0 0 0 1px rgba(255,255,255,0.15);
          pointer-events: auto; transform-origin: bottom right;
        }
        .dock-btn {
          all: unset; padding: 3px 9px; border-radius: 999px; cursor: pointer;
          font: 500 11.5px/16px system-ui, -apple-system, sans-serif;
          color: rgba(255,255,255,0.82); background: rgba(255,255,255,0.09);
        }
        .dock-btn:hover { background: rgba(255,255,255,0.16); color: #fff; }
        .dock-send {
          all: unset; padding: 3px 10px; border-radius: 999px; cursor: pointer;
          font: 600 11.5px/16px system-ui, -apple-system, sans-serif;
          background: ${ANNOTATE_BLUE}; color: #fff;
        }
        .dock-send:hover { filter: brightness(1.08); }
        .dock-clear {
          all: unset; width: 20px; height: 20px; border-radius: 999px; cursor: pointer;
          display: flex; align-items: center; justify-content: center;
          color: rgba(255,255,255,0.58); font-size: 14px;
        }
        .dock-clear:hover { background: rgba(255,255,255,0.12); color: #fff; }
        @media (prefers-reduced-motion: reduce) {
          .box, .badge, .offscreen-pill, .note-pill, .batch-dock { animation: none; }
        }
      `;
      pinsLayerEl = document.createElement('div');
      hoverCardEl = document.createElement('div');
      hoverCardEl.className = 'card';

      pinsRoot.appendChild(pinsStyleEl);
      pinsRoot.appendChild(pinsLayerEl);
      pinsRoot.appendChild(hoverCardEl);
      mountRoot.appendChild(pinsHost);
    }
    return pinsRoot;
  };

  const hideHoverCard = () => {
    if (hoverCardEl) hoverCardEl.style.display = 'none';
  };

  const showHoverCardForPin = (pin, badgeLeft, badgeTop) => {
    if (!hoverCardEl || popoverEl) return;
    hoverCardEl.textContent = '';
    const meta = document.createElement('div');
    meta.className = 'meta';
    const isReg = !!parseRegionSelector(pin.selector);
    meta.textContent = isReg
      ? `#${pin.index} · 框选区域 ${pin.tag || ''}`
      : `#${pin.index} · ${pin.component ? pin.component + ' · ' : ''}${pin.tag || pin.selector}`;
    const body = document.createElement('div');
    body.className = 'note-text';
    body.textContent = (pin.note && pin.note.trim()) ? pin.note.trim() : '点击气泡编辑批注…';
    hoverCardEl.appendChild(meta);
    hoverCardEl.appendChild(body);
    hoverCardEl.style.display = 'flex';
    const vw = window.innerWidth || 800;
    const vh = window.innerHeight || 600;
    const cardW = 240;
    const cardH = Math.max(54, hoverCardEl.offsetHeight || 64);
    let left = badgeLeft + 28;
    if (left + cardW > vw - 8) left = Math.max(8, badgeLeft - cardW - 8);
    let top = badgeTop;
    if (top + cardH > vh - 8) top = Math.max(8, vh - cardH - 8);
    hoverCardEl.style.left = `${Math.round(left)}px`;
    hoverCardEl.style.top = `${Math.round(top)}px`;
  };

  const closePopover = () => {
    activePopoverPin = null;
    activeSelectedEl = null;
    if (popoverEl && popoverEl.parentNode) {
      popoverEl.parentNode.removeChild(popoverEl);
    }
    popoverEl = null;
    syncPinListeners();
  };

  const positionPopoverNearRect = (card, r, inv) => {
    const cardW = 326;
    const cardH = Math.max(76, card.offsetHeight || 82);
    const vw = window.innerWidth || 800;
    const vh = window.innerHeight || 600;
    const effW = cardW * inv;
    const effH = cardH * inv;
    let top = r.bottom + 10 * inv;
    if (top + effH > vh - 10 && r.top - effH - 10 * inv >= 10) {
      top = r.top - effH - 10 * inv;
    } else if (top + effH > vh - 10) {
      top = Math.max(10, vh - effH - 10);
    }
    const left = Math.max(10, Math.min(vw - effW - 10, r.left));
    card.style.left = `${Math.round(left)}px`;
    card.style.top = `${Math.round(top)}px`;
    card.style.transform = inv !== 1.0 ? `scale(${inv})` : '';
  };

  const buildElementPayload = (el) => {
    const r = el.getBoundingClientRect();
    const cs = window.getComputedStyle(el);
    const stylePairs = [
      ['display', cs.display],
      ['position', cs.position],
      ['color', cs.color],
      ['background', cs.backgroundColor],
      ['font', `${cs.fontWeight} ${cs.fontSize}/${cs.lineHeight}`],
      ['padding', cs.padding],
      ['margin', cs.margin],
      ['radius', cs.borderRadius],
      ['gap', cs.gap]
    ].filter(([, v]) => v && v !== 'none' && v !== 'normal' && v !== '0px' && v !== 'rgba(0, 0, 0, 0)')
     .map(([k, v]) => `${k}: ${v}`)
     .join('; ');
    const rawText = el.innerText || el.textContent || el.value || (el.getAttribute && el.getAttribute('aria-label')) || '';
    const text = clampStr(String(rawText).replace(/\s+/g, ' ').trim(), 280);
    const clone = el.cloneNode(true);
    const html = clampStr(clone.outerHTML || '', 640);
    const tid = el.getAttribute ? el.getAttribute('id') : '';
    const classes = safeClassesOf(el).slice(0, 2);
    const tagLabel = el.tagName.toLowerCase()
      + (tid ? '#' + tid : '')
      + (classes.length ? '.' + classes.join('.') : '');
    const selector = cssSelectorFor(el);
    const compName = componentNameFor(el);
    return {
      selector,
      tag_name: tagLabel,
      component_name: compName,
      text_excerpt: text,
      html_snippet: html,
      bounds_summary: `x=${Math.round(r.left)}, y=${Math.round(r.top)}, w=${Math.round(r.width)}px, h=${Math.round(r.height)}px`,
      computed_styles: clampStr(stylePairs, 420)
    };
  };

  const openGrokNotePill = (pinInfo, targetEl) => {
    const root = ensurePinsRoot();
    if (!root || screenshotCleanMode) return;
    hideHoverCard();
    closePopover();
    activePopoverPin = pinInfo;
    activeSelectedEl = targetEl || null;
    const pinRect = rectForPin(pinInfo) || { left: 24, top: 64, right: 200, bottom: 96, width: 176, height: 32 };
    const inv = uiInverseScale();

    const pill = document.createElement('div');
    pill.className = 'note-pill';
    stopHostBubble(pill);

    const mainRow = document.createElement('div');
    mainRow.className = 'note-main';

    const ta = document.createElement('textarea');
    ta.className = 'note-ta';
    ta.rows = 1;
    ta.value = pinInfo.note || '';
    ta.placeholder = batchMode ? '输入批注，按 Enter 加入列表…' : '描述想修改的地方…';
    const autoGrow = () => {
      ta.style.height = 'auto';
      ta.style.height = `${Math.min(96, Math.max(24, ta.scrollHeight))}px`;
      const curR = rectForPin(pinInfo) || pinRect;
      positionPopoverNearRect(pill, curR, uiInverseScale());
    };

    const submitBtn = document.createElement('button');
    submitBtn.type = 'button';
    submitBtn.className = 'note-submit';
    const updateSubmitGlyph = () => {
      submitBtn.title = batchMode ? '添加并继续点选 (↵)' : '立即发送修改 (↵)';
      submitBtn.innerHTML = batchMode
        ? '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><path d="M8 3.2v9.6M3.2 8h9.6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>'
        : '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><path d="M8 12.5V3.5M4.2 7.2L8 3.4l3.8 3.8" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    };
    updateSubmitGlyph();

    mainRow.appendChild(ta);
    mainRow.appendChild(submitBtn);

    const foot = document.createElement('div');
    foot.className = 'note-foot';

    const batchBtn = document.createElement('button');
    batchBtn.type = 'button';
    batchBtn.className = 'batch-toggle';
    const track = document.createElement('span');
    track.className = 'switch-track' + (batchMode ? ' on' : '');
    const thumb = document.createElement('span');
    thumb.className = 'switch-thumb';
    track.appendChild(thumb);
    const batchLbl = document.createElement('span');
    batchLbl.textContent = '批量批注';
    batchBtn.appendChild(track);
    batchBtn.appendChild(batchLbl);

    const rightActs = document.createElement('div');
    rightActs.className = 'note-right-acts';
    if (activeSelectedEl) {
      const walkHint = document.createElement('span');
      walkHint.textContent = '↑↓ 层级';
      walkHint.style.opacity = '0.6';
      rightActs.appendChild(walkHint);
    }
    const delBtn = document.createElement('button');
    delBtn.type = 'button';
    delBtn.className = 'note-micro-btn';
    delBtn.textContent = '移除';
    rightActs.appendChild(delBtn);

    foot.appendChild(batchBtn);
    foot.appendChild(rightActs);

    const syncNote = () => {
      const val = ta.value || '';
      pinInfo.note = val;
      for (const p of activePins) {
        if (p.selector === pinInfo.selector) p.note = val;
      }
      post({ kind: 'annotation_note_updated', selector: pinInfo.selector, note: val });
    };

    const commitOrDispatch = () => {
      syncNote();
      if (batchMode) {
        pill.classList.add('closing');
        setTimeout(() => {
          closePopover();
          post({ kind: 'annotation_pick_more' });
          setInspectMode(true);
        }, 140);
        return;
      }
      const val = ta.value || '';
      pill.classList.add('closing');
      setTimeout(() => {
        screenshotCleanMode = true;
        closePopover();
        renderPinsNow();
        requestAnimationFrame(() => {
          post({
            kind: 'annotation_dispatch',
            submit_immediately: true,
            selector: pinInfo.selector,
            note: val
          });
          setTimeout(() => {
            screenshotCleanMode = false;
            renderPinsNow();
          }, 320);
        });
      }, 145);
    };

    const walkDomTarget = (mode) => {
      if (!activeSelectedEl || activeSelectedEl.nodeType !== 1) return;
      let next = null;
      const isVisibleEl = (el) => {
        if (!el || el.nodeType !== 1 || isInternalNode(el)) return false;
        const cr = el.getBoundingClientRect();
        return cr.width > 0 || cr.height > 0;
      };
      if (mode === 'parent') {
        if (activeSelectedEl.parentElement && activeSelectedEl.parentElement !== document.documentElement) {
          next = activeSelectedEl.parentElement;
        }
      } else if (mode === 'child') {
        for (const ch of activeSelectedEl.children) {
          if (isVisibleEl(ch)) { next = ch; break; }
        }
      } else if (mode === 'next-sibling') {
        let s = activeSelectedEl.nextElementSibling;
        while (s) {
          if (isVisibleEl(s)) { next = s; break; }
          s = s.nextElementSibling;
        }
      } else if (mode === 'prev-sibling') {
        let s = activeSelectedEl.previousElementSibling;
        while (s) {
          if (isVisibleEl(s)) { next = s; break; }
          s = s.previousElementSibling;
        }
      }
      if (!next) return;
      const oldSel = pinInfo.selector;
      const noteKeep = ta.value || '';
      const payload = buildElementPayload(next);
      activeSelectedEl = next;
      pinInfo.selector = payload.selector;
      pinInfo.tag = payload.tag_name;
      pinInfo.component = payload.component_name;
      post({ kind: 'annotation_removed', selector: oldSel });
      post({
        kind: 'element_picked',
        url: safeWellFormed(location.href || ''),
        title: safeWellFormed(document.title || ''),
        ...payload
      });
      if (noteKeep) {
        post({ kind: 'annotation_note_updated', selector: payload.selector, note: noteKeep });
      }
      renderPinsNow();
    };

    batchBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      batchMode = !batchMode;
      track.classList.toggle('on', batchMode);
      ta.placeholder = batchMode ? '输入批注，按 Enter 加入列表…' : '描述想修改的地方…';
      updateSubmitGlyph();
      ta.focus({ preventScroll: true });
    });

    ta.addEventListener('input', () => {
      autoGrow();
      syncNote();
    });
    ta.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.isComposing) return;
      if (e.key === 'Enter' && !e.shiftKey) {
        e.preventDefault();
        commitOrDispatch();
      } else if (e.key === 'Escape') {
        e.preventDefault();
        closePopover();
        if (inspectActive) setHudPhase('idle');
        renderPinsNow();
      } else if (e.key === 'Tab' && activeSelectedEl) {
        e.preventDefault();
        walkDomTarget(e.shiftKey ? 'prev-sibling' : 'next-sibling');
      } else if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && ta.value.length === 0 && activeSelectedEl) {
        e.preventDefault();
        walkDomTarget(e.key === 'ArrowUp' ? 'parent' : 'child');
      }
    });
    delBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      const sel = pinInfo.selector;
      closePopover();
      post({ kind: 'annotation_removed', selector: sel });
    });
    submitBtn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      commitOrDispatch();
    });

    pill.appendChild(mainRow);
    pill.appendChild(foot);
    popoverEl = pill;
    root.appendChild(pill);
    positionPopoverNearRect(pill, pinRect, inv);
    animateSafe(pill, [
      { opacity: 0, transform: 'scale(0.94) translateY(6px)' },
      { opacity: 1, transform: 'scale(1) translateY(0)' }
    ], { duration: 190, easing: 'cubic-bezier(0.22,1.15,0.36,1)' });
    syncPinListeners();
    renderPinsNow();
    requestAnimationFrame(() => {
      autoGrow();
      try {
        if (typeof document.hasFocus !== 'function' || document.hasFocus()) {
          ta.focus({ preventScroll: true });
          ta.setSelectionRange(ta.value.length, ta.value.length);
        }
      } catch (_) {}
    });
  };

  const renderPinsNow = () => {
    pinsRaf = 0;
    syncPinListeners();
    if (!activePins.length && !popoverEl) {
      if (pinsHost && pinsHost.parentNode) pinsHost.parentNode.removeChild(pinsHost);
      pinsHost = null;
      pinsRoot = null;
      pinsStyleEl = null;
      pinsLayerEl = null;
      hoverCardEl = null;
      return;
    }
    const root = ensurePinsRoot();
    if (!root || !pinsLayerEl) return;
    pinsLayerEl.textContent = '';
    const inv = uiInverseScale();
    const vw = window.innerWidth || 800;
    const vh = window.innerHeight || 600;
    const placedBadges = [];

    for (const pin of activePins) {
      const r = rectForPin(pin);
      if (!r) continue;
      const isEditingThis = !!(activePopoverPin && activePopoverPin.selector === pin.selector);

      // Offscreen detection
      let edge = null;
      if (r.bottom < 0) edge = 'top';
      else if (r.top > vh) edge = 'bottom';
      else if (r.right < 0) edge = 'left';
      else if (r.left > vw) edge = 'right';

      if (edge && !isEditingThis && !screenshotCleanMode) {
        const anchor = document.createElement('div');
        anchor.className = 'pill-anchor';
        const arrow = edge === 'top' ? '↑' : edge === 'bottom' ? '↓' : edge === 'left' ? '←' : '→';
        if (edge === 'top') {
          anchor.style.left = `${Math.max(36, Math.min(vw - 36, r.left + r.width / 2))}px`;
          anchor.style.top = '8px';
          anchor.style.transform = 'translate(-50%, 0)';
        } else if (edge === 'bottom') {
          anchor.style.left = `${Math.max(36, Math.min(vw - 36, r.left + r.width / 2))}px`;
          anchor.style.top = `${vh - 8}px`;
          anchor.style.transform = 'translate(-50%, -100%)';
        } else if (edge === 'left') {
          anchor.style.left = '8px';
          anchor.style.top = `${Math.max(28, Math.min(vh - 28, r.top + r.height / 2))}px`;
          anchor.style.transform = 'translate(0, -50%)';
        } else {
          anchor.style.left = `${vw - 8}px`;
          anchor.style.top = `${Math.max(28, Math.min(vh - 28, r.top + r.height / 2))}px`;
          anchor.style.transform = 'translate(-100%, -50%)';
        }
        const offPill = document.createElement('button');
        offPill.type = 'button';
        offPill.className = 'offscreen-pill';
        offPill.textContent = `${arrow} ${pin.index}`;
        stopHostBubble(offPill);
        offPill.addEventListener('click', (e) => {
          e.preventDefault();
          e.stopPropagation();
          if (r.el && typeof r.el.scrollIntoView === 'function') {
            r.el.scrollIntoView({ behavior: 'smooth', block: 'center', inline: 'nearest' });
          } else if (r.docRect) {
            window.scrollTo({
              left: Math.max(0, r.docRect.docX - vw / 3),
              top: Math.max(0, r.docRect.docY - vh / 3),
              behavior: 'smooth'
            });
          }
        });
        anchor.appendChild(offPill);
        pinsLayerEl.appendChild(anchor);
        continue;
      }

      const hue = hueForSelector(pin.selector);
      const isNewPin = !seenPinSelectors.has(pin.selector);
      if (isNewPin) seenPinSelectors.add(pin.selector);

      const ring = document.createElement('div');
      ring.className = 'box' + (r.isRegion ? ' region' : '') + (isEditingThis ? ' active-sel' : '');
      ring.style.left = `${r.left}px`;
      ring.style.top = `${r.top}px`;
      ring.style.width = `${Math.max(r.width, 4)}px`;
      ring.style.height = `${Math.max(r.height, 4)}px`;
      ring.style.borderColor = isEditingThis ? hue.hex : `rgba(${hue.rgb},0.55)`;
      ring.style.background = `rgba(${hue.rgb},${isEditingThis ? '0.08' : '0.06'})`;
      pinsLayerEl.appendChild(ring);
      if (isNewPin || isEditingThis) {
        animateSafe(ring, [
          { boxShadow: `0 0 0 0 rgba(${hue.rgb},0.52)` },
          { boxShadow: `0 0 0 7px rgba(${hue.rgb},0)` }
        ], { duration: 360, easing: 'cubic-bezier(0.22,1,0.36,1)' });
      }

      if (isEditingThis) {
        const selPill = document.createElement('div');
        selPill.className = 'pill-sel';
        selPill.style.background = `rgba(${hue.rgb},0.84)`;
        selPill.textContent = r.isRegion
          ? `region · ${Math.round(r.width)}×${Math.round(r.height)}`
          : (pin.component ? `${pin.component} · ${pin.tag || 'el'}` : (pin.tag || 'element'));
        const pillTop = r.top >= 24 ? (r.top - 22) : Math.max(4, r.top + 4);
        const pillLeft = Math.max(4, Math.min(vw - 140, r.left));
        selPill.style.left = `${pillLeft}px`;
        selPill.style.top = `${pillTop}px`;
        pinsLayerEl.appendChild(selPill);
        if (isNewPin) {
          animateSafe(selPill, [
            { opacity: 0, transform: 'translateY(4px)' },
            { opacity: 1, transform: 'translateY(0)' }
          ], { duration: 150, easing: 'cubic-bezier(0.22,1,0.36,1)' });
        }
      } else {
        // Exact Grok Build 22x22 teardrop badge placed top-right (r.right + 4, r.top) with collision clearance
        const size = 22;
        let bLeft = r.right + 4;
        if (bLeft + size > vw - 6) bLeft = Math.max(6, r.left - size - 4);
        let bTop = Math.max(6, Math.min(vh - size - 6, r.top));
        for (const prev of placedBadges) {
          if (Math.abs(prev.left - bLeft) < size + 4 && Math.abs(prev.top - bTop) < size + 4) {
            bTop = Math.min(vh - size - 6, prev.top + size + 4);
          }
        }
        placedBadges.push({ left: bLeft, top: bTop });

        const badge = document.createElement('button');
        badge.type = 'button';
        badge.className = 'badge';
        badge.style.background = hue.hex;
        badge.textContent = String(pin.index);
        badge.style.left = `${Math.round(bLeft)}px`;
        badge.style.top = `${Math.round(bTop)}px`;
        stopHostBubble(badge);
        badge.addEventListener('mouseenter', () => showHoverCardForPin(pin, bLeft, bTop));
        badge.addEventListener('mouseleave', hideHoverCard);
        badge.addEventListener('click', (e) => {
          e.preventDefault();
          e.stopPropagation();
          hideHoverCard();
          openGrokNotePill({
            index: pin.index,
            selector: pin.selector,
            tag: pin.tag || 'element',
            component: pin.component || '',
            note: pin.note || ''
          }, r.el);
        });
        pinsLayerEl.appendChild(badge);
        if (isNewPin) {
          animateSafe(badge, [
            { opacity: 0, transform: 'scale(0.45)' },
            { opacity: 1, transform: 'scale(1.16)', offset: 0.68 },
            { opacity: 1, transform: 'scale(1)' }
          ], { duration: 230, easing: 'cubic-bezier(0.22,1,0.36,1)' });
        }
      }
    }

    if (popoverEl && activePopoverPin) {
      const anchorRect = rectForPin(activePopoverPin);
      if (anchorRect) {
        positionPopoverNearRect(popoverEl, anchorRect, inv);
      }
    } else if (activePins.length > 0 && !screenshotCleanMode) {
      const dock = document.createElement('div');
      dock.className = 'batch-dock';
      if (inv !== 1.0) dock.style.transform = `scale(${inv})`;
      stopHostBubble(dock);
      const lbl = document.createElement('span');
      lbl.textContent = `${activePins.length} 条批注`;
      lbl.style.fontWeight = '600';
      const addMore = document.createElement('button');
      addMore.type = 'button';
      addMore.className = 'dock-btn';
      addMore.textContent = inspectActive ? '完成点选' : '+ 继续点选';
      addMore.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        if (inspectActive) {
          setInspectMode(false);
          post({ kind: 'inspect_cancelled' });
        } else {
          post({ kind: 'annotation_pick_more' });
          setInspectMode(true);
        }
      });
      const sendAll = document.createElement('button');
      sendAll.type = 'button';
      sendAll.className = 'dock-send';
      sendAll.textContent = '发送 ↑';
      sendAll.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        screenshotCleanMode = true;
        renderPinsNow();
        requestAnimationFrame(() => {
          post({ kind: 'annotation_dispatch', submit_immediately: true, selector: '', note: '' });
          setTimeout(() => {
            screenshotCleanMode = false;
            renderPinsNow();
          }, 320);
        });
      });
      const clr = document.createElement('button');
      clr.type = 'button';
      clr.className = 'dock-clear';
      clr.textContent = '×';
      clr.title = '清空全部批注';
      clr.addEventListener('click', (e) => {
        e.preventDefault();
        e.stopPropagation();
        closePopover();
        activePins = [];
        seenPinSelectors.clear();
        pinHueMap.clear();
        nextHueIdx = 0;
        renderPinsNow();
        post({ kind: 'annotation_clear_all' });
      });
      dock.appendChild(lbl);
      dock.appendChild(addMore);
      dock.appendChild(sendAll);
      dock.appendChild(clr);
      pinsLayerEl.appendChild(dock);
    }
  };

  let pinListenersBound = false;
  function schedulePinsRepaint() {
    if ((!activePins.length && !popoverEl) || pinsRaf) return;
    pinsRaf = requestAnimationFrame(renderPinsNow);
  }
  function syncPinListeners() {
    const need = activePins.length > 0 || !!popoverEl;
    if (need && !pinListenersBound) {
      window.addEventListener('scroll', schedulePinsRepaint, { passive: true, capture: true });
      window.addEventListener('resize', schedulePinsRepaint, { passive: true });
      pinListenersBound = true;
    } else if (!need && pinListenersBound) {
      window.removeEventListener('scroll', schedulePinsRepaint, true);
      window.removeEventListener('resize', schedulePinsRepaint);
      pinListenersBound = false;
    }
  }

  const syncPins = function(pinsList) {
    activePins = Array.isArray(pinsList) ? pinsList : [];
    if (!activePins.length) {
      seenPinSelectors.clear();
      pinHueMap.clear();
      nextHueIdx = 0;
      closePopover();
    } else {
      const liveSet = new Set(activePins.map((p) => p.selector));
      for (const k of Array.from(seenPinSelectors)) {
        if (!liveSet.has(k)) seenPinSelectors.delete(k);
      }
      if (activePopoverPin) {
        const matched = activePins.find((p) => p.selector === activePopoverPin.selector);
        if (matched) {
          activePopoverPin.index = matched.index;
        }
      }
    }
    syncPinListeners();
    renderPinsNow();
    return activePins.length;
  };

  const setHostZoom = function(z) {
    const n = Number(z);
    if (Number.isFinite(n) && n > 0.1) {
      hostZoom = n;
      updateFrameRingGeometry();
      if (hoveredEl && inspectActive && !interactHeld) updateHover(hoveredEl, lastPointerX, lastPointerY);
      if (hudEl) {
        const inv = uiInverseScale();
        hudEl.style.transform = `translateX(-50%) scale(${inv})`;
      }
      if (activePins.length || popoverEl) renderPinsNow();
    }
  };

  const isInternalNode = (node) => {
    if (!node) return false;
    return node === overlayHost
      || (overlayHost && overlayHost.contains(node))
      || node === pinsHost
      || (pinsHost && pinsHost.contains(node));
  };

  const updateHover = (target, pxX, pxY) => {
    if (!inspectActive || interactHeld || activeTextEdit || !target || target.nodeType !== 1 || isInternalNode(target)) return;
    hoveredEl = target;
    ensureOverlay();
    if (!hoverBoxEl || !cursorPillEl) return;
    if (activeSelectedEl && target === activeSelectedEl && popoverEl) {
      hoverBoxEl.style.display = 'none';
      cursorPillEl.style.display = 'none';
      return;
    }
    const inv = uiInverseScale();
    if (hudEl) {
      hudEl.style.transform = `translateX(-50%) scale(${inv})`;
    }
    const r = target.getBoundingClientRect();
    let rad = '3px';
    try {
      const cr = window.getComputedStyle(target).borderRadius;
      if (cr && cr !== '0px') rad = cr;
    } catch (_) {}
    hoverBoxEl.classList.toggle('secondary', !!popoverEl);
    hoverBoxEl.style.display = 'block';
    hoverBoxEl.style.borderRadius = rad;
    hoverBoxEl.style.left = `${r.left}px`;
    hoverBoxEl.style.top = `${r.top}px`;
    hoverBoxEl.style.width = `${Math.max(r.width, 2)}px`;
    hoverBoxEl.style.height = `${Math.max(r.height, 2)}px`;

    renderPillSegments(cursorPillEl, target, r);
    cursorPillEl.style.display = 'block';
    const vw = window.innerWidth || 800;
    const vh = window.innerHeight || 600;
    const pillW = Math.min(340, cursorPillEl.offsetWidth || 160);
    const useX = Number.isFinite(pxX) && pxX >= 0 ? pxX : r.left;
    const useY = Number.isFinite(pxY) && pxY >= 0 ? pxY : r.top;
    if (useX + 12 + pillW > vw - 4) {
      cursorPillEl.style.left = 'auto';
      cursorPillEl.style.right = '4px';
    } else {
      cursorPillEl.style.right = 'auto';
      cursorPillEl.style.left = `${Math.round(useX + 12)}px`;
    }
    cursorPillEl.style.top = `${Math.round(Math.min(useY + 20, vh - 32))}px`;
  };

  const resolveDeepTarget = (ev) => {
    if (typeof ev.composedPath === 'function') {
      const path = ev.composedPath();
      for (const n of path) {
        if (n === overlayHost || n === pinsHost) return null;
      }
      for (const n of path) {
        if (n && n.nodeType === 1 && !isInternalNode(n)) {
          return ev.altKey ? n : promoteSemanticTarget(n);
        }
      }
    }
    const raw = document.elementFromPoint(ev.clientX, ev.clientY);
    return ev.altKey ? raw : promoteSemanticTarget(raw);
  };

  const isInlineTextEditable = (el) => {
    if (!el || el.nodeType !== 1 || isInternalNode(el)) return false;
    const tag = el.tagName;
    if (['INPUT', 'TEXTAREA', 'SELECT', 'IMG', 'VIDEO', 'CANVAS', 'SVG', 'IFRAME', 'HTML', 'BODY'].includes(tag)) return false;
    const txt = (el.innerText || el.textContent || '').trim();
    return txt.length > 0 && txt.length <= 260 && el.children.length <= 3;
  };

  const finishInlineTextEdit = (commit) => {
    if (!activeTextEdit) return;
    const { el, origText, origCe, origOutline, origBg, onKey, onBlur } = activeTextEdit;
    activeTextEdit = null;
    el.removeEventListener('keydown', onKey, true);
    el.removeEventListener('blur', onBlur, true);
    if (origCe === null) el.removeAttribute('contenteditable');
    else el.setAttribute('contenteditable', origCe);
    el.style.outline = origOutline;
    el.style.backgroundColor = origBg;
    const nextText = (el.innerText || el.textContent || '').trim();
    if (!commit) {
      el.textContent = origText;
      if (inspectActive) setHudPhase('idle');
      return;
    }
    if (nextText && nextText !== origText) {
      const payload = buildElementPayload(el);
      const diffNote = `将 <${payload.tag_name}> 文案从「${clampStr(origText, 80)}」改为「${clampStr(nextText, 80)}」`;
      post({
        kind: 'element_picked',
        url: safeWellFormed(location.href || ''),
        title: safeWellFormed(document.title || ''),
        ...payload
      });
      post({
        kind: 'annotation_note_updated',
        selector: payload.selector,
        note: diffNote
      });
      openGrokNotePill({
        index: activePins.length + 1,
        selector: payload.selector,
        tag: payload.tag_name,
        component: payload.component_name,
        note: diffNote
      }, el);
      if (inspectActive) setHudPhase('element-selected');
    } else if (inspectActive) {
      setHudPhase('idle');
    }
  };

  const startInlineTextEdit = (el) => {
    if (!isInlineTextEditable(el)) return false;
    closePopover();
    if (hoverBoxEl) hoverBoxEl.style.display = 'none';
    if (cursorPillEl) cursorPillEl.style.display = 'none';
    const origText = (el.innerText || el.textContent || '').trim();
    const origCe = el.getAttribute('contenteditable');
    const origOutline = el.style.outline;
    const origBg = el.style.backgroundColor;
    try { el.contentEditable = 'plaintext-only'; } catch (_) { el.contentEditable = 'true'; }
    el.style.outline = `2px solid ${ANNOTATE_BLUE}`;
    el.style.backgroundColor = `rgba(${ANNOTATE_BLUE_RGB},0.06)`;
    const onKey = (ev) => {
      ev.stopPropagation();
      if (ev.isComposing) return;
      if (ev.key === 'Enter' && !ev.shiftKey) {
        ev.preventDefault();
        finishInlineTextEdit(true);
      } else if (ev.key === 'Escape') {
        ev.preventDefault();
        finishInlineTextEdit(false);
      }
    };
    const onBlur = () => {
      finishInlineTextEdit(true);
    };
    activeTextEdit = { el, origText, origCe, origOutline, origBg, onKey, onBlur };
    el.addEventListener('keydown', onKey, true);
    el.addEventListener('blur', onBlur, true);
    setHudPhase('text-editing');
    el.focus();
    try {
      const range = document.createRange();
      range.selectNodeContents(el);
      const sel = window.getSelection();
      if (sel) { sel.removeAllRanges(); sel.addRange(range); }
    } catch (_) {}
    return true;
  };

  const setInteractHeld = (held) => {
    const next = !!held;
    if (interactHeld === next) return;
    interactHeld = next;
    setAnnotateCursorActive(inspectActive && !interactHeld);
    if (frameRingSvg) frameRingSvg.classList.toggle('dimmed', interactHeld);
    if (interactHeld) {
      cancelPendingMove();
      if (hoverBoxEl) hoverBoxEl.style.display = 'none';
      if (cursorPillEl) cursorPillEl.style.display = 'none';
      setHudPhase('interactive');
    } else if (inspectActive) {
      setHudPhase(popoverEl ? (activeSelectedEl ? 'element-selected' : 'region-selected') : 'idle');
    }
  };

  const onPointerDown = (ev) => {
    if (!inspectActive || interactHeld || ev.button !== 0) return;
    if (typeof ev.composedPath === 'function') {
      const path = ev.composedPath();
      if (path.includes(overlayHost) || path.includes(pinsHost)) return;
      if (activeTextEdit && path.includes(activeTextEdit.el)) return;
    }
    if (activeTextEdit) {
      finishInlineTextEdit(true);
    }
    ev.preventDefault();
    ev.stopPropagation();
    dragStart = { x: ev.clientX, y: ev.clientY, shiftKey: !!ev.shiftKey };
    dragMoved = false;
    dragRect = null;
  };

  let moveRaf = 0;
  let pendingMove = null;
  const cancelPendingMove = () => {
    if (moveRaf) {
      cancelAnimationFrame(moveRaf);
      moveRaf = 0;
    }
    pendingMove = null;
  };

  const flushPendingMove = () => {
    moveRaf = 0;
    const ev = pendingMove;
    pendingMove = null;
    if (!ev || !inspectActive || interactHeld) return;
    if (rulersActive && guideH && guideV) {
      guideH.style.display = 'block';
      guideH.style.top = `${Math.round(ev.clientY)}px`;
      guideV.style.display = 'block';
      guideV.style.left = `${Math.round(ev.clientX)}px`;
    }
    if (dragStart) {
      const dx = ev.clientX - dragStart.x;
      const dy = ev.clientY - dragStart.y;
      if (!dragMoved && Math.hypot(dx, dy) >= 8) {
        dragMoved = true;
        if (hoverBoxEl) hoverBoxEl.style.display = 'none';
        if (cursorPillEl) cursorPillEl.style.display = 'none';
        setHudPhase('region-drawing');
      }
      if (dragMoved && marqueeEl && marqueeSizeEl) {
        const left = Math.min(dragStart.x, ev.clientX);
        const top = Math.min(dragStart.y, ev.clientY);
        const width = Math.max(4, Math.abs(dx));
        const height = Math.max(4, Math.abs(dy));
        dragRect = { left, top, width, height };
        marqueeEl.style.display = 'block';
        marqueeEl.style.left = `${left}px`;
        marqueeEl.style.top = `${top}px`;
        marqueeEl.style.width = `${width}px`;
        marqueeEl.style.height = `${height}px`;
        marqueeSizeEl.style.display = 'block';
        marqueeSizeEl.textContent = `${Math.round(width)}×${Math.round(height)}`;
        marqueeSizeEl.style.left = `${Math.min((window.innerWidth || 800) - 80, left + width + 6)}px`;
        marqueeSizeEl.style.top = `${Math.max(6, top)}px`;
      }
      return;
    }
    const el = resolveDeepTarget(ev);
    if (el) updateHover(el, ev.clientX, ev.clientY);
  };

  const onMove = (ev) => {
    if (!inspectActive || interactHeld) return;
    lastPointerX = ev.clientX;
    lastPointerY = ev.clientY;
    const path = typeof ev.composedPath === 'function' ? ev.composedPath() : null;
    pendingMove = {
      clientX: ev.clientX,
      clientY: ev.clientY,
      target: ev.target,
      composedPath: path ? () => path : undefined,
    };
    if (!moveRaf) {
      moveRaf = requestAnimationFrame(flushPendingMove);
    }
  };

  const finalizeRegionPick = (rect) => {
    const docX = Math.round(rect.left + (window.scrollX || 0));
    const docY = Math.round(rect.top + (window.scrollY || 0));
    const w = Math.round(rect.width);
    const h = Math.round(rect.height);
    const selector = `${REGION_PREFIX}${docX},${docY},${w},${h}`;
    const nextIdx = activePins.length + 1;
    const hue = hueForSelector(selector);
    spawnClickRipple(rect.left + w / 2, rect.top + h / 2, hue.hex);
    post({
      kind: 'element_picked',
      url: safeWellFormed(location.href || ''),
      title: safeWellFormed(document.title || ''),
      selector,
      tag_name: `region ${w}×${h}`,
      component_name: '',
      text_excerpt: `页面框选区域 (${w}×${h}px @ ${docX},${docY})`,
      html_snippet: '',
      bounds_summary: `x=${Math.round(rect.left)}, y=${Math.round(rect.top)}, w=${w}px, h=${h}px (page ${docX},${docY})`,
      computed_styles: 'selection: marquee-region'
    });
    const pinObj = {
      index: nextIdx,
      selector,
      tag: `region ${w}×${h}`,
      component: '',
      note: ''
    };
    activePins.push(pinObj);
    openGrokNotePill(pinObj, null);
    setHudPhase('region-selected');
  };

  const finalizeElementPick = (el, clientX, clientY, shiftKey) => {
    if (!el || el.nodeType !== 1) return;
    const now = Date.now();
    if (!shiftKey && lastPickEl === el && (now - lastPickAt) < 360 && isInlineTextEditable(el)) {
      lastPickAt = 0;
      lastPickEl = null;
      if (startInlineTextEdit(el)) return;
    }
    lastPickAt = now;
    lastPickEl = el;
    const payload = buildElementPayload(el);
    const hue = hueForSelector(payload.selector);
    spawnClickRipple(clientX, clientY, hue.hex);
    const existingPin = activePins.find((p) => p.selector === payload.selector);
    const nextIdx = existingPin ? existingPin.index : (activePins.length + 1);
    if (shiftKey) {
      batchMode = true;
    }
    if (!existingPin) {
      activePins.push({
        index: nextIdx,
        selector: payload.selector,
        tag: payload.tag_name,
        component: payload.component_name,
        note: ''
      });
    }
    post({
      kind: 'element_picked',
      url: safeWellFormed(location.href || ''),
      title: safeWellFormed(document.title || ''),
      ...payload
    });
    if (shiftKey) {
      // Multi-select mode: pin immediately with badge pop & keep picking smoothly!
      closePopover();
      renderPinsNow();
      setHudPhase('idle');
    } else {
      if (hoverBoxEl) hoverBoxEl.style.display = 'none';
      if (cursorPillEl) cursorPillEl.style.display = 'none';
      openGrokNotePill({
        index: nextIdx,
        selector: payload.selector,
        tag: payload.tag_name,
        component: payload.component_name,
        note: existingPin ? (existingPin.note || '') : ''
      }, el);
      setHudPhase('element-selected');
    }
  };

  const onPointerUp = (ev) => {
    if (!inspectActive || interactHeld || !dragStart) return;
    if (pendingMove) {
      if (moveRaf) {
        cancelAnimationFrame(moveRaf);
        moveRaf = 0;
      }
      flushPendingMove();
    }
    ev.preventDefault();
    ev.stopPropagation();
    ev.stopImmediatePropagation();
    const dxEnd = ev.clientX - dragStart.x;
    const dyEnd = ev.clientY - dragStart.y;
    if (!dragMoved && Math.hypot(dxEnd, dyEnd) >= 8) {
      dragMoved = true;
      dragRect = {
        left: Math.min(dragStart.x, ev.clientX),
        top: Math.min(dragStart.y, ev.clientY),
        width: Math.max(4, Math.abs(dxEnd)),
        height: Math.max(4, Math.abs(dyEnd)),
      };
    }
    const wasDrag = dragMoved && dragRect && dragRect.width >= 8 && dragRect.height >= 8;
    const pickedRegion = dragRect;
    const shiftKey = !!dragStart.shiftKey || !!ev.shiftKey;
    dragStart = null;
    dragMoved = false;
    dragRect = null;
    if (marqueeEl) marqueeEl.style.display = 'none';
    if (marqueeSizeEl) marqueeSizeEl.style.display = 'none';
    lastPointerPickAt = Date.now();
    if (wasDrag && pickedRegion) {
      finalizeRegionPick(pickedRegion);
    } else {
      const el = hoveredEl || resolveDeepTarget(ev) || ev.target;
      finalizeElementPick(el, ev.clientX, ev.clientY, shiftKey);
    }
  };

  const onMouseSuppress = (ev) => {
    if (!inspectActive || interactHeld) return;
    if (typeof ev.composedPath === 'function') {
      const path = ev.composedPath();
      if (path.includes(overlayHost) || path.includes(pinsHost)) return;
      if (activeTextEdit && path.includes(activeTextEdit.el)) return;
    }
    ev.preventDefault();
    ev.stopPropagation();
    ev.stopImmediatePropagation();
    // Support accessibility / VoiceOver / synthetic `click` events dispatched without a preceding `pointerdown`->`pointerup`.
    if (ev.type === 'click' && (Date.now() - lastPointerPickAt) > 120) {
      const el = resolveDeepTarget(ev) || ev.target;
      if (el && el.nodeType === 1) {
        const r = el.getBoundingClientRect ? el.getBoundingClientRect() : null;
        const cx = ev.clientX || (r ? r.left + r.width / 2 : 0);
        const cy = ev.clientY || (r ? r.top + r.height / 2 : 0);
        finalizeElementPick(el, cx, cy, !!ev.shiftKey);
      }
    }
  };

  const onKeyDown = (ev) => {
    if (!inspectActive) return;
    if (activeTextEdit) return;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      ev.stopPropagation();
      if (dragStart) {
        dragStart = null;
        dragMoved = false;
        dragRect = null;
        if (marqueeEl) marqueeEl.style.display = 'none';
        if (marqueeSizeEl) marqueeSizeEl.style.display = 'none';
        setHudPhase('idle');
        return;
      }
      if (popoverEl) {
        closePopover();
        setHudPhase('idle');
        renderPinsNow();
        return;
      }
      setInspectMode(false);
      post({ kind: 'inspect_cancelled' });
      return;
    }
    if ((ev.code === 'Space' || ev.key === ' ') && !popoverEl && !ev.repeat) {
      const ae = document.activeElement;
      const inInput = ae && (ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA' || ae.isContentEditable);
      if (!inInput) {
        ev.preventDefault();
        setInteractHeld(true);
      }
    }
  };

  const onKeyUp = (ev) => {
    if (!inspectActive) return;
    if (interactHeld && (ev.code === 'Space' || ev.key === ' ')) {
      ev.preventDefault();
      setInteractHeld(false);
    }
  };

  const onWindowBlur = () => {
    if (interactHeld) setInteractHeld(false);
  };

  const onOverlayResize = () => {
    updateFrameRingGeometry();
    if (rulersActive && overlayRoot) {
      const rTop = overlayRoot.querySelector('.ruler-top');
      const rLeft = overlayRoot.querySelector('.ruler-left');
      if (rTop) buildRulerNumbers(rTop, true);
      if (rLeft) buildRulerNumbers(rLeft, false);
    }
  };

  const setInspectMode = function(active) {
    inspectActive = !!active;
    if (inspectActive) {
      finishInlineTextEdit(false);
      closePopover();
      hideHoverCard();
      interactHeld = false;
      ensureOverlay();
      setHudPhase('idle');
      if (hudEl) {
        const inv = uiInverseScale();
        hudEl.style.transform = `translateX(-50%) scale(${inv})`;
      }
      setAnnotateCursorActive(true);
      window.addEventListener('pointerdown', onPointerDown, true);
      window.addEventListener('pointermove', onMove, true);
      window.addEventListener('pointerup', onPointerUp, true);
      window.addEventListener('mousedown', onMouseSuppress, true);
      window.addEventListener('mouseup', onMouseSuppress, true);
      window.addEventListener('click', onMouseSuppress, true);
      window.addEventListener('keydown', onKeyDown, true);
      window.addEventListener('keyup', onKeyUp, true);
      window.addEventListener('blur', onWindowBlur, true);
      window.addEventListener('resize', onOverlayResize, { passive: true });
      renderPinsNow();
    } else {
      cancelPendingMove();
      finishInlineTextEdit(false);
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('pointermove', onMove, true);
      window.removeEventListener('pointerup', onPointerUp, true);
      window.removeEventListener('mousedown', onMouseSuppress, true);
      window.removeEventListener('mouseup', onMouseSuppress, true);
      window.removeEventListener('click', onMouseSuppress, true);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('keyup', onKeyUp, true);
      window.removeEventListener('blur', onWindowBlur, true);
      window.removeEventListener('resize', onOverlayResize);
      teardownOverlay(true);
      renderPinsNow();
    }
    return inspectActive;
  };

  // 3b. Zero-DOM-Mutation In-Page Find (`CSS.highlights` API)
  let findQuery = '';
  let findRanges = [];
  let findIndex = -1;
  const ensureFindStyle = () => {
    if (document.getElementById('__kwrok_find_css__')) return;
    const st = document.createElement('style');
    st.id = '__kwrok_find_css__';
    st.textContent = '::highlight(__kwrok-find-all){background-color:rgba(250,204,21,0.42);color:inherit;}::highlight(__kwrok-find-active){background-color:#f97316;color:#ffffff;}';
    (document.head || document.documentElement).appendChild(st);
  };

  const clearFindHighlights = () => {
    findQuery = '';
    findRanges = [];
    findIndex = -1;
    try {
      if (typeof CSS !== 'undefined' && CSS.highlights) {
        CSS.highlights.delete('__kwrok-find-all');
        CSS.highlights.delete('__kwrok-find-active');
      }
    } catch (_) {}
  };

  const findInPage = function(rawQuery, backwards, reset) {
    const q = String(rawQuery || '').trim();
    if (!q) {
      clearFindHighlights();
      post({ kind: 'find_result', query: '', current: 0, total: 0 });
      return { current: 0, total: 0 };
    }
    const lowerQ = q.toLowerCase();
    if (reset || lowerQ !== findQuery) {
      findQuery = lowerQ;
      findRanges = [];
      findIndex = -1;
      const root = document.body || document.documentElement;
      if (root && typeof document.createTreeWalker === 'function') {
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
          acceptNode(node) {
            const p = node.parentElement;
            if (!p || isInternalNode(p)) return NodeFilter.FILTER_REJECT;
            const tag = p.tagName;
            if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'TEMPLATE') {
              return NodeFilter.FILTER_REJECT;
            }
            const cs = window.getComputedStyle(p);
            if (cs.display === 'none' || cs.visibility === 'hidden') return NodeFilter.FILTER_REJECT;
            return NodeFilter.FILTER_ACCEPT;
          }
        });
        let textNode;
        while ((textNode = walker.nextNode()) && findRanges.length < 1000) {
          const val = String(textNode.nodeValue || '').toLowerCase();
          let start = 0;
          let pos;
          while ((pos = val.indexOf(lowerQ, start)) !== -1 && findRanges.length < 1000) {
            const range = document.createRange();
            range.setStart(textNode, pos);
            range.setEnd(textNode, pos + lowerQ.length);
            findRanges.push(range);
            start = pos + Math.max(1, lowerQ.length);
          }
        }
      }
    }
    const total = findRanges.length;
    if (total === 0) {
      try {
        if (typeof CSS !== 'undefined' && CSS.highlights) {
          CSS.highlights.delete('__kwrok-find-all');
          CSS.highlights.delete('__kwrok-find-active');
        }
      } catch (_) {}
      post({ kind: 'find_result', query: q, current: 0, total: 0 });
      return { current: 0, total: 0 };
    }
    if (findIndex < 0) {
      findIndex = backwards ? total - 1 : 0;
    } else {
      findIndex = backwards ? (findIndex - 1 + total) % total : (findIndex + 1) % total;
    }
    const activeRange = findRanges[findIndex];
    try {
      ensureFindStyle();
      if (typeof CSS !== 'undefined' && CSS.highlights && typeof Highlight === 'function') {
        CSS.highlights.set('__kwrok-find-all', new Highlight(...findRanges));
        CSS.highlights.set('__kwrok-find-active', new Highlight(activeRange));
      }
      const anchor = activeRange.startContainer && activeRange.startContainer.parentElement;
      if (anchor && typeof anchor.scrollIntoView === 'function') {
        anchor.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'smooth' });
      }
    } catch (_) {}
    const current = findIndex + 1;
    post({ kind: 'find_result', query: q, current, total });
    return { current, total };
  };

  // 4. Agent DOM Snapshot, Resilient Action Executor & Safe JS Evaluator
  const snapshotDom = function(maxItems) {
    const limit = typeof maxItems === 'number' && maxItems > 0 ? Math.min(maxItems, 250) : 80;
    const nodes = document.querySelectorAll('a[href], button, input, textarea, select, summary, [role="button"], [role="link"], [role="tab"], [role="menuitem"], [contenteditable="true"]');
    const interactive = [];
    for (const el of nodes) {
      if (interactive.length >= limit) break;
      if (isInternalNode(el)) continue;
      const r = el.getBoundingClientRect();
      const cs = window.getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || (r.width === 0 && r.height === 0)) continue;
      const rawTxt = el.innerText || el.textContent || el.getAttribute('aria-label') || el.getAttribute('title') || '';
      interactive.push({
        index: interactive.length,
        tag: el.tagName.toLowerCase(),
        type: el.getAttribute('type') || undefined,
        role: el.getAttribute('role') || undefined,
        component: componentNameFor(el) || undefined,
        selector: cssSelectorFor(el),
        text: clampStr(String(rawTxt).replace(/\s+/g, ' ').trim(), 120),
        placeholder: el.getAttribute('placeholder') || undefined,
        value: ('value' in el && el.type !== 'password') ? clampStr(el.value, 120) : undefined,
        checked: (el.type === 'checkbox' || el.type === 'radio') ? !!el.checked : undefined,
        href: el.getAttribute('href') || undefined,
        disabled: !!el.disabled,
        rect: { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) }
      });
    }
    const headings = _ArrayFrom(document.querySelectorAll('h1, h2, h3'))
      .slice(0, 25)
      .map((h) => ({ level: h.tagName.toLowerCase(), text: clampStr((h.innerText || h.textContent || '').trim(), 140) }))
      .filter((h) => h.text.length > 0);
    const bodyText = clampStr((document.body ? (document.body.innerText || document.body.textContent || '') : '').replace(/\n{3,}/g, '\n\n').trim(), 3200);
    return {
      url: safeWellFormed(location.href || ''),
      title: safeWellFormed(document.title || ''),
      readyState: safeWellFormed(document.readyState || ''),
      viewport: { width: window.innerWidth, height: window.innerHeight, scrollX: Math.round(window.scrollX), scrollY: Math.round(window.scrollY) },
      headings,
      interactive,
      bodyText
    };
  };

  const setNativeValue = (el, val) => {
    const proto = el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : (el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype);
    const desc = Object.getOwnPropertyDescriptor(proto, 'value');
    if (desc && typeof desc.set === 'function') {
      desc.set.call(el, val);
    } else {
      el.value = val;
    }
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };

  const actOnDom = function(cmd) {
    try {
      const action = cmd && cmd.action;
      if (action === 'scroll') {
        const dx = Number.isFinite(Number(cmd.dx)) ? Number(cmd.dx) : 0;
        const dy = Number.isFinite(Number(cmd.dy)) ? Number(cmd.dy) : 400;
        window.scrollBy({ left: dx, top: dy, behavior: 'instant' });
        return { ok: true, scrollX: Math.round(window.scrollX), scrollY: Math.round(window.scrollY) };
      }
      if (action === 'back') {
        history.back();
        return { ok: true, action: 'back' };
      }
      if (action === 'forward') {
        history.forward();
        return { ok: true, action: 'forward' };
      }
      let el = null;
      let selectorErr = null;
      if (cmd && cmd.selector) {
        try {
          el = document.querySelector(cmd.selector);
        } catch (err) {
          selectorErr = err && err.message ? err.message : String(err);
        }
      }
      if (!el && cmd && cmd.text) {
        const needle = String(cmd.text).toLowerCase();
        const candidates = document.querySelectorAll('button, a, [role="button"], [role="link"], [role="tab"], [role="menuitem"], label, summary, input[type="submit"], input[type="button"]');
        for (const c of candidates) {
          const label = (c.innerText || c.textContent || c.value || c.getAttribute('aria-label') || '').toLowerCase();
          if (label.includes(needle)) {
            el = c;
            break;
          }
        }
      }
      if (!el) {
        return {
          ok: false,
          error: selectorErr
            ? `Invalid CSS selector (${selectorErr}) and no text match found`
            : 'Target element not found for selector/text'
        };
      }
      if (el.disabled) {
        return { ok: false, error: 'Target element is disabled', selector: cssSelectorFor(el) };
      }
      try {
        el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
      } catch (_) {}
      if (action === 'click') {
        if (typeof el.focus === 'function') el.focus();
        if (typeof el.click === 'function') {
          el.click();
        } else {
          el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, view: window }));
        }
        return { ok: true, selector: cssSelectorFor(el), url: safeWellFormed(location.href), title: safeWellFormed(document.title) };
      }
      if (action === 'fill') {
        if (typeof el.focus === 'function') el.focus();
        const strVal = String(cmd.value == null ? '' : cmd.value);
        if (el.isContentEditable) {
          el.textContent = strVal;
          el.dispatchEvent(new InputEvent('input', { bubbles: true, data: strVal }));
        } else if (el.tagName === 'SELECT') {
          let matched = strVal;
          const opts = _ArrayFrom(el.options || []);
          const byVal = opts.find((o) => o.value === strVal);
          const byTxt = !byVal && opts.find((o) => (o.text || '').trim().toLowerCase() === strVal.trim().toLowerCase());
          if (byTxt) matched = byTxt.value;
          setNativeValue(el, matched);
        } else if (el.type === 'checkbox' || el.type === 'radio') {
          const want = !['false', '0', 'off', 'no'].includes(strVal.trim().toLowerCase());
          if (el.checked !== want) el.click();
        } else {
          setNativeValue(el, strVal);
        }
        return { ok: true, selector: cssSelectorFor(el) };
      }
      if (action === 'select') {
        const strVal = String(cmd.value == null ? '' : cmd.value);
        let matched = strVal;
        if (el.tagName === 'SELECT') {
          const opts = _ArrayFrom(el.options || []);
          const byVal = opts.find((o) => o.value === strVal);
          const byTxt = !byVal && opts.find((o) => (o.text || '').trim().toLowerCase() === strVal.trim().toLowerCase());
          if (byTxt) matched = byTxt.value;
        }
        setNativeValue(el, matched);
        return { ok: true, selector: cssSelectorFor(el) };
      }
      if (action === 'press') {
        const key = String(cmd.key || 'Enter');
        if (typeof el.focus === 'function') el.focus();
        el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        if (key === 'Enter' && el.form && typeof el.form.requestSubmit === 'function') {
          try { el.form.requestSubmit(); } catch (_) {}
        }
        el.dispatchEvent(new KeyboardEvent('keyup', { key, bubbles: true, cancelable: true }));
        return { ok: true, selector: cssSelectorFor(el), key };
      }
      if (action === 'hover') {
        el.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));
        el.dispatchEvent(new MouseEvent('mouseenter', { bubbles: false }));
        return { ok: true, selector: cssSelectorFor(el) };
      }
      return { ok: false, error: 'Unsupported action: ' + action };
    } catch (err) {
      return { ok: false, error: formatError(err) };
    }
  };

  const safeEval = function(source) {
    try {
      const code = String(source == null ? '' : source);
      let out;
      try {
        out = (0, eval)('(\n' + code + '\n)');
      } catch (synErr) {
        if (synErr instanceof SyntaxError) {
          out = (0, eval)(code);
        } else {
          throw synErr;
        }
      }
      return _stringify({
        ok: true,
        result: safeSerializeValue(out, 6),
        url: safeWellFormed(location.href || ''),
        title: safeWellFormed(document.title || '')
      });
    } catch (err) {
      return _stringify({
        ok: false,
        error: formatError(err),
        url: safeWellFormed(location.href || ''),
        title: safeWellFormed(document.title || '')
      });
    }
  };

  for (const [name, fn] of [
    ['__kwrokSetInspectMode', setInspectMode],
    ['__kwrokSetHostZoom', setHostZoom],
    ['__kwrokSyncPins', syncPins],
    ['__kwrokSetOverflowProbeEnabled', setOverflowProbeEnabled],
    ['__kwrokSetTelemetryVerbose', (v) => { telemetryVerbose = !!v; }],
    ['__kwrokReportState', reportStateOrProbe],
    ['__kwrokFind', findInPage],
    ['__kwrokClearFind', clearFindHighlights],
    ['__kwrokSnapshotDom', snapshotDom],
    ['__kwrokSnapshotDomJson', (maxItems) => _stringify(snapshotDom(maxItems))],
    ['__kwrokAct', actOnDom],
    ['__kwrokActJson', (cmd) => _stringify(actOnDom(cmd))],
    ['__kwrokEval', safeEval],
  ]) {
    try {
      _defProp(window, name, { value: fn, configurable: false, enumerable: false, writable: false });
    } catch (_) {
      window[name] = fn;
    }
  }
})();
"#;

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native {
    use super::*;
    use wry::{
        BackgroundThrottlingPolicy, PageLoadEvent, Rect, WebView, WebViewBuilder,
        dpi::{LogicalPosition, LogicalSize},
    };

    const SAFARI_DESKTOP_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15";
    const SAFARI_IPHONE_USER_AGENT: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1";
    const SAFARI_IPAD_USER_AGENT: &str = "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1";

    fn user_agent_for_emulation(mode: WebDeviceEmulation) -> &'static str {
        match mode {
            WebDeviceEmulation::Desktop => SAFARI_DESKTOP_USER_AGENT,
            WebDeviceEmulation::Mobile => SAFARI_IPHONE_USER_AGENT,
            WebDeviceEmulation::Tablet => SAFARI_IPAD_USER_AGENT,
        }
    }

    pub struct BrowserWebView {
        inner: WebView,
        #[cfg(target_os = "macos")]
        _nav_proxy: objc2::rc::Retained<macos_delegates::KwrokNavDelegateProxy>,
        #[cfg(target_os = "macos")]
        _ui_proxy: objc2::rc::Retained<macos_delegates::KwrokUIDelegateProxy>,
        #[cfg(target_os = "macos")]
        _ipc_proxy: objc2::rc::Retained<macos_delegates::KwrokScriptMessageHandler>,
        #[cfg(target_os = "macos")]
        progress_observer: objc2::rc::Retained<macos_delegates::KwrokProgressObserver>,
        #[cfg(target_os = "macos")]
        edge_passthrough: objc2::rc::Retained<macos_delegates::KwrokEdgePassthroughView>,
        #[cfg(target_os = "macos")]
        pull_refresh: std::rc::Rc<std::cell::RefCell<macos_delegates::PullRefreshState>>,
        #[cfg(target_os = "macos")]
        zoom_monitor: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
        #[cfg(target_os = "macos")]
        is_in_fullscreen: std::rc::Rc<std::cell::Cell<bool>>,
        #[cfg(target_os = "macos")]
        pending_fs_exit_animate: std::cell::Cell<bool>,
        #[cfg(target_os = "macos")]
        base_fit_scale: std::rc::Rc<std::cell::Cell<f64>>,
        #[cfg(target_os = "macos")]
        last_backing_scale: std::cell::Cell<f64>,
        #[cfg(target_os = "macos")]
        slide_mask_layer: std::cell::RefCell<Option<objc2::rc::Retained<objc2::runtime::AnyObject>>>,
        #[cfg(target_os = "macos")]
        in_flight_fast_backing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    pub(crate) fn sanitize_url_for_load(raw: &str) -> Result<String, String> {
        let cleaned = strip_ascii_controls(raw);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return Err("网址不能为空".into());
        }
        if is_dangerous_script_scheme(trimmed) {
            return Err("出于安全保护，已拦截脚本协议地址".into());
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("about:") || lower.starts_with("data:") || lower.starts_with("blob:") {
            return Ok(encode_rfc3986_uri_preserving_escapes(trimmed));
        }
        let parsed = url::Url::parse(trimmed)
            .map_err(|e| format!("无效的网址格式 ({trimmed})：{e}"))?;
        match parsed.scheme() {
            "http" | "https" => {
                if parsed.host_str().is_none_or(str::is_empty) {
                    return Err(format!("无效的服务器域名 ({trimmed})"));
                }
                Ok(parsed.into())
            }
            "file" => Ok(parsed.into()),
            other => Err(format!("不支持的网址协议：{other}:")),
        }
    }

    pub(crate) fn default_downloads_dir() -> PathBuf {
        let override_dir = super::DOWNLOAD_DIR_OVERRIDE
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let base = override_dir
            .or_else(|| std::env::var_os("KWORK_DOWNLOAD_DIR").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|h| h.join("Downloads"))
                    .filter(|d| d.is_dir())
            })
            .unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::create_dir_all(&base);
        base.canonicalize().unwrap_or(base)
    }

    impl BrowserWebView {
        pub fn build(window: &impl HasWindowHandle, init: WebViewInit) -> Result<Self, String> {
            #[cfg(target_os = "macos")]
            let Some(mtm) = objc2_foundation::MainThreadMarker::new() else {
                return Err("必须在主线程初始化系统浏览器组件".into());
            };
            let cb_nav = init.on_event.clone();
            let cb_ui = init.on_event.clone();
            #[cfg(target_os = "macos")]
            let cb_progress = init.on_event.clone();
            #[cfg(target_os = "macos")]
            let cb_zoom = init.on_event.clone();
            let cb_title = init.on_event.clone();
            let cb_load = init.on_event.clone();
            let cb_new_win = init.on_event.clone();
            let cb_dl_start = init.on_event.clone();
            let cb_dl_done = init.on_event.clone();
            let cb_ipc = init.on_event;

            let rect = to_wry_rect(init.bounds);
            let initial_ua = user_agent_for_emulation(init.device_emulation);
            #[cfg_attr(target_os = "macos", allow(unused_mut))]
            let mut builder = WebViewBuilder::new()
                .with_bounds(rect)
                .with_visible(init.visible)
                .with_user_agent(initial_ua)
                .with_autoplay(true)
                .with_background_throttling(BackgroundThrottlingPolicy::Throttle)
                .with_devtools(true)
                .with_hotkeys_zoom(false)
                .with_clipboard(true)
                .with_accept_first_mouse(true)
                .with_back_forward_navigation_gestures(true)
                .with_initialization_script_for_main_only(IN_WINDOW_FULLSCREEN_JS, false)
                .with_initialization_script(BRIDGE_INIT_JS)
                .with_document_title_changed_handler(move |title| {
                    cb_title(WebViewEvent::TitleChanged(title));
                })
                .with_on_page_load_handler(move |event, url| match event {
                    PageLoadEvent::Started => cb_load(WebViewEvent::LoadStarted(url)),
                    PageLoadEvent::Finished => cb_load(WebViewEvent::LoadFinished(url)),
                })
                .with_new_window_req_handler(move |url, _features| {
                    if !url.is_empty()
                        && !url.starts_with("about:blank")
                        && !is_dangerous_script_scheme(&url)
                    {
                        cb_new_win(WebViewEvent::NewWindowRequested(url));
                    }
                    wry::NewWindowResponse::Deny
                })
                .with_download_started_handler(move |url, dest| {
                    let dl_dir = default_downloads_dir();
                    let _ = std::fs::create_dir_all(&dl_dir);
                    let suggested = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("download.bin");
                    let target = unique_download_destination(&dl_dir, suggested);
                    let file_name = target
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("download.bin")
                        .to_owned();
                    *dest = target;
                    cb_dl_start(WebViewEvent::DownloadStarted { url, file_name });
                    true
                })
                .with_download_completed_handler(move |url, path, success| {
                    cb_dl_done(WebViewEvent::DownloadCompleted { url, path, success });
                });

            #[cfg(not(target_os = "macos"))]
            {
                let cb_win_nav = cb_nav.clone();
                builder = builder
                    .with_ipc_handler(move |req| {
                        if let Ok(parsed) = serde_json::from_str::<BrowserIpcEvent>(req.body()) {
                            cb_ipc(WebViewEvent::Ipc(parsed));
                        }
                    })
                    .with_navigation_handler(move |url| {
                        if is_dangerous_script_scheme(&url) {
                            return false;
                        }
                        cb_win_nav(WebViewEvent::Navigated(url));
                        true
                    });
            }

            let pending_initial_html = init.initial_html;
            let pending_initial_url = if pending_initial_html.is_some() {
                None
            } else {
                init.initial_url
            };

            let inner = builder
                .build_as_child(window)
                .map_err(|err| format!("初始化系统浏览器组件失败：{err}"))?;

            #[cfg(target_os = "macos")]
            let pull_refresh = macos_delegates::install_pull_refresh(mtm, &inner);
            #[cfg(target_os = "macos")]
            let nav_proxy = macos_delegates::install_navigation_proxy(mtm, &inner, cb_nav);
            #[cfg(target_os = "macos")]
            let ui_proxy = macos_delegates::install_ui_proxy(mtm, &inner, cb_ui);
            #[cfg(target_os = "macos")]
            let ipc_proxy =
                macos_delegates::install_ipc_handler(mtm, &inner, pull_refresh.clone(), cb_ipc);
            #[cfg(target_os = "macos")]
            let progress_observer =
                macos_delegates::install_progress_observer(mtm, &inner, cb_progress);
            #[cfg(target_os = "macos")]
            let edge_passthrough =
                macos_delegates::install_edge_passthrough(mtm, &inner, init.bounds, init.visible);
            #[cfg(target_os = "macos")]
            let is_in_fullscreen = std::rc::Rc::new(std::cell::Cell::new(false));
            #[cfg(target_os = "macos")]
            let base_fit_scale = std::rc::Rc::new(std::cell::Cell::new(1.0));
            #[cfg(target_os = "macos")]
            let zoom_monitor = macos_delegates::install_zoom_gesture_monitor(
                &inner,
                is_in_fullscreen.clone(),
                base_fit_scale.clone(),
                pull_refresh.clone(),
                cb_zoom,
            );
            #[cfg(target_os = "macos")]
            let initial_scale = macos_delegates::read_backing_scale(&inner);
            #[cfg(target_os = "macos")]
            macos_delegates::safe_set_device_emulation(&inner, init.device_emulation, initial_ua);

            let view = Self {
                inner,
                #[cfg(target_os = "macos")]
                _nav_proxy: nav_proxy,
                #[cfg(target_os = "macos")]
                _ui_proxy: ui_proxy,
                #[cfg(target_os = "macos")]
                _ipc_proxy: ipc_proxy,
                #[cfg(target_os = "macos")]
                progress_observer,
                #[cfg(target_os = "macos")]
                edge_passthrough,
                #[cfg(target_os = "macos")]
                pull_refresh,
                #[cfg(target_os = "macos")]
                zoom_monitor,
                #[cfg(target_os = "macos")]
                is_in_fullscreen,
                #[cfg(target_os = "macos")]
                pending_fs_exit_animate: std::cell::Cell::new(false),
                #[cfg(target_os = "macos")]
                base_fit_scale,
                #[cfg(target_os = "macos")]
                last_backing_scale: std::cell::Cell::new(initial_scale),
                #[cfg(target_os = "macos")]
                slide_mask_layer: std::cell::RefCell::new(None),
                #[cfg(target_os = "macos")]
                in_flight_fast_backing: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    false,
                )),
            };

            if let Some(html) = pending_initial_html {
                view.load_html(&html)?;
            } else if let Some(url) = pending_initial_url {
                view.load_url(&url)?;
            }

            Ok(view)
        }

        pub fn load_url(&self, url: &str) -> Result<(), String> {
            let valid = sanitize_url_for_load(url)?;
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_load_url(&self.inner, &valid)
            }
            #[cfg(not(target_os = "macos"))]
            {
                self.inner.load_url(&valid).map_err(|e| e.to_string())
            }
        }

        pub fn load_html(&self, html: &str) -> Result<(), String> {
            self.inner.load_html(html).map_err(|e| e.to_string())
        }

        pub fn reload(&self) -> Result<(), String> {
            self.inner.reload().map_err(|e| e.to_string())
        }

        pub fn reload_bypassing_cache(&self) -> Result<(), String> {
            #[cfg(target_os = "macos")]
            {
                use wry::WebViewExtMacOS;
                unsafe {
                    self.inner.webview().reloadFromOrigin();
                }
                Ok(())
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.eval_fire_and_forget("location.reload();");
                Ok(())
            }
        }

        pub fn stop_loading(&self) {
            #[cfg(target_os = "macos")]
            {
                use wry::WebViewExtMacOS;
                unsafe {
                    self.inner.webview().stopLoading();
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.eval_fire_and_forget("window.stop && window.stop();");
            }
        }

        pub fn go_back(&self) -> Result<(), String> {
            self.inner.go_back().map_err(|e| e.to_string())
        }

        pub fn go_forward(&self) -> Result<(), String> {
            self.inner.go_forward().map_err(|e| e.to_string())
        }

        pub fn can_go_back(&self) -> bool {
            self.inner.can_go_back().unwrap_or(false)
        }

        pub fn can_go_forward(&self) -> bool {
            self.inner.can_go_forward().unwrap_or(false)
        }

        pub fn is_loading(&self) -> bool {
            #[cfg(target_os = "macos")]
            {
                use wry::WebViewExtMacOS;
                unsafe { self.inner.webview().isLoading() }
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }

        pub fn current_url(&self) -> Option<String> {
            self.inner.url().ok().filter(|s| !s.is_empty())
        }

        pub fn set_bounds(&self, rect: LogicalRect) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_bounds(&self.inner, &self.edge_passthrough, rect);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.set_bounds(to_wry_rect(rect));
            }
        }

        pub fn set_visible(&self, visible: bool) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_visible(&self.inner, &self.edge_passthrough, visible);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.set_visible(visible);
            }
        }

        pub fn is_visible(&self) -> bool {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::is_webview_visible(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }

        pub fn native_bounds(&self) -> Option<LogicalRect> {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::read_native_bounds(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                None
            }
        }

        /// Returns `true` when AppKit's real `-[NSView hitTest:]` on the parent view routes `(x, y)`
        /// (in top-left logical window coordinates) to GPUI's host view rather than `WKWebView`.
        pub fn parent_handles_hit_at(&self, x: f32, y: f32) -> bool {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::parent_handles_hit_at(&self.inner, x, y)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (x, y);
                true
            }
        }

        /// Self-healing single-pass geometry & visibility sync against live AppKit `WKWebView` state.
        pub fn sync_bounds_and_visibility(&self, rect: LogicalRect, visible: bool) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::sync_bounds_and_visibility(
                    &self.inner,
                    &self.edge_passthrough,
                    &self.last_backing_scale,
                    &self.slide_mask_layer,
                    &self.pull_refresh,
                    rect,
                    visible,
                    None,
                    false,
                    self.is_in_fullscreen.get(),
                    false,
                    None,
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.set_bounds(to_wry_rect(rect));
                let _ = self.inner.set_visible(visible);
            }
        }

        /// Atomic single-pass reconciler for bounds, visibility, in-window fullscreen, AND `pageZoom`
        /// (leaving GPU `magnification` untouched for native 120fps Safari pinch/smart-zoom).
        ///
        /// When `slide_layout_width` is `Some(w)` (during live 120fps `全宽浏览 <-> 恢复分栏` slide),
        /// `WKWebView` keeps a constant layout width `>= w` so WebKit performs zero mid-flight CSS
        /// reflows while sliding smoothly into place without hiding live video playback.
        pub fn sync_viewport(
            &self,
            rect: LogicalRect,
            visible: bool,
            fit_scale: f64,
            page_zoom: f64,
            sync_js_zoom: bool,
            in_fullscreen: bool,
            slide_layout_width: Option<f32>,
        ) {
            let base_page_zoom = if in_fullscreen {
                1.0
            } else {
                (fit_scale * page_zoom).clamp(0.15, 3.5)
            };
            #[cfg(target_os = "macos")]
            {
                let was_fs = self.is_in_fullscreen.replace(in_fullscreen);
                let exited_fullscreen =
                    !in_fullscreen && (self.pending_fs_exit_animate.replace(false) || was_fs);
                self.base_fit_scale.set(fit_scale.clamp(0.15, 3.5));
                macos_delegates::sync_bounds_and_visibility(
                    &self.inner,
                    &self.edge_passthrough,
                    &self.last_backing_scale,
                    &self.slide_mask_layer,
                    &self.pull_refresh,
                    rect,
                    visible,
                    Some(base_page_zoom),
                    sync_js_zoom,
                    in_fullscreen,
                    exited_fullscreen,
                    slide_layout_width,
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (sync_js_zoom, slide_layout_width);
                let _ = self.inner.set_bounds(to_wry_rect(rect));
                let _ = self.inner.set_visible(visible);
                let _ = self.inner.zoom(base_page_zoom);
            }
        }

        /// Immediately expand/release WKWebView fullscreen geometry synchronously on the main thread
        /// (< 0.05ms) the moment `VideoFullscreen` IPC arrives, without waiting for the next VSync.
        pub fn set_fullscreen_immediate(&self, active: bool) {
            self.set_fullscreen_immediate_with_origin(active, None);
        }

        /// Same as [`Self::set_fullscreen_immediate`], additionally accepting the video element's
        /// pre-fullscreen viewport rect so Core Animation smoothly expands out of the player box
        /// into the full Kwork window at 120Hz GPU.
        pub fn set_fullscreen_immediate_with_origin(
            &self,
            active: bool,
            origin_rect: Option<LogicalRect>,
        ) {
            self.set_fullscreen_immediate_with_origin_and_inset(active, origin_rect, 0.0);
        }

        /// Expands or exits in-window video fullscreen while preserving a `left_inset` band
        /// (e.g. `72pt` Mini Icon Rail) uncovered on the leading edge of the window.
        pub fn set_fullscreen_immediate_with_origin_and_inset(
            &self,
            active: bool,
            origin_rect: Option<LogicalRect>,
            left_inset: f32,
        ) {
            #[cfg(target_os = "macos")]
            {
                let was_fs = self.is_in_fullscreen.replace(active);
                if active {
                    self.pending_fs_exit_animate.set(false);
                } else if was_fs {
                    self.pending_fs_exit_animate.set(true);
                }
                macos_delegates::apply_fullscreen_immediate(
                    &self.inner,
                    &self.edge_passthrough,
                    &self.slide_mask_layer,
                    &self.pull_refresh,
                    active,
                    was_fs,
                    origin_rect,
                    f64::from(left_inset),
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (active, origin_rect, left_inset);
            }
        }

        /// Smoothly springs `WKWebView` back to rest and hides the Safari pull-to-refresh spinner
        /// once the reload finishes (or hits the safety timeout).
        pub fn finish_pull_to_refresh(&self) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::finish_pull_to_refresh(&self.inner, &self.pull_refresh, false);
            }
        }

        pub fn set_overflow_probe_enabled(&self, enabled: bool) {
            let js = format!(
                "if (window.__kwrokSetOverflowProbeEnabled) {{ window.__kwrokSetOverflowProbeEnabled({}); }}",
                if enabled { "true" } else { "false" }
            );
            let _ = self.eval_fire_and_forget(&js);
        }

        pub fn set_telemetry_verbose(&self, verbose: bool) {
            let js = format!(
                "if (window.__kwrokSetTelemetryVerbose) {{ window.__kwrokSetTelemetryVerbose({}); }}",
                if verbose { "true" } else { "false" }
            );
            let _ = self.eval_fire_and_forget(&js);
        }

        pub fn exit_fullscreen(&self) {
            self.set_fullscreen_immediate_with_origin(false, None);
            let _ = self.eval_fire_and_forget(
                "if (window.__kwrokExitFullscreen) { window.__kwrokExitFullscreen(); }",
            );
        }

        pub fn effective_zoom(&self) -> f64 {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::read_effective_zoom(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                1.0
            }
        }

        pub fn current_magnification(&self) -> f64 {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::read_magnification(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                1.0
            }
        }

        pub fn allows_back_forward_gestures(&self) -> bool {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::read_allows_back_forward_gestures(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }

        /// Reconcile native WebKit `magnification` after a trackpad pinch or smart-zoom animation
        /// settles: strictly enforces `[1.0, 2.5]` floor/ceiling, toggles horizontal back/forward
        /// swipe gestures (`off` while magnified for zero-stutter horizontal panning, `on` at 1:1),
        /// and returns the settled magnification factor.
        pub fn reconcile_magnification_after_settle(&self) -> f64 {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::reconcile_magnification_after_settle(
                    &self.inner,
                    self.is_in_fullscreen.get(),
                )
            }
            #[cfg(not(target_os = "macos"))]
            {
                1.0
            }
        }

        /// Set optical GPU magnification (`>= 1.0`) directly, syncing back/forward swipe gesture
        /// suppression so horizontal panning while zoomed in never stutters.
        pub fn set_magnification(&self, mag: f64) {
            let clamped = mag.clamp(1.0, 2.5);
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_magnification(
                    &self.inner,
                    clamped,
                    self.is_in_fullscreen.get(),
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = clamped;
            }
        }

        pub fn set_user_zoom(&self, fit_scale: f64, user_zoom: f64) {
            let clamped_user = user_zoom.clamp(0.4, 2.5);
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_user_zoom(
                    &self.inner,
                    fit_scale.clamp(0.15, 3.5),
                    clamped_user,
                    self.is_in_fullscreen.get(),
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.zoom((fit_scale * clamped_user).clamp(0.15, 3.5));
            }
        }

        pub fn set_zoom(&self, factor: f64) {
            let clamped = factor.clamp(0.15, 3.5);
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_zoom(&self.inner, clamped);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.zoom(clamped);
            }
        }

        pub fn set_canvas_dark(&self, dark: bool) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::sync_under_page_bg(&self.inner, &self.pull_refresh, dark);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = dark;
            }
        }

        pub fn set_device_emulation(&self, mode: WebDeviceEmulation) {
            let ua = user_agent_for_emulation(mode);
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_set_device_emulation(&self.inner, mode, ua);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (mode, ua);
            }
        }

        pub fn is_focused(&self) -> bool {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::is_webview_focused(&self.inner)
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }

        pub fn focus(&self) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_focus(&self.inner);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = self.inner.focus();
            }
        }

        pub fn focus_parent(&self) {
            let _ = self.inner.focus_parent();
        }

        pub fn open_devtools(&self) {
            self.inner.open_devtools();
        }

        pub fn close_devtools(&self) {
            self.inner.close_devtools();
        }

        pub fn is_devtools_open(&self) -> bool {
            self.inner.is_devtools_open()
        }

        pub fn clear_browsing_data(&self) -> Result<(), String> {
            self.inner
                .clear_all_browsing_data()
                .map_err(|e| e.to_string())
        }

        pub fn eval<F>(&self, js: &str, callback: F) -> Result<(), String>
        where
            F: FnOnce(String) + Send + 'static,
        {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_eval_with_callback(&self.inner, js, callback);
                Ok(())
            }
            #[cfg(not(target_os = "macos"))]
            {
                let slot = std::sync::Mutex::new(Some(callback));
                self.inner
                    .evaluate_script_with_callback(js, move |reply| {
                        if let Ok(mut guard) = slot.lock()
                            && let Some(cb) = guard.take()
                        {
                            cb(reply);
                        }
                    })
                    .map_err(|e| e.to_string())
            }
        }

        pub fn eval_fire_and_forget(&self, js: &str) -> Result<(), String> {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::safe_eval_fire_and_forget(&self.inner, js);
                Ok(())
            }
            #[cfg(not(target_os = "macos"))]
            {
                self.inner.evaluate_script(js).map_err(|e| e.to_string())
            }
        }

        pub fn set_inspect_mode(&self, active: bool) {
            let script = format!(
                "if (window.__kwrokSetInspectMode) {{ window.__kwrokSetInspectMode({}); }}",
                if active { "true" } else { "false" }
            );
            let _ = self.eval_fire_and_forget(&script);
        }

        pub fn sync_pins(&self, pins_json: &str) {
            let script = format!(
                "if (window.__kwrokSyncPins) {{ window.__kwrokSyncPins({pins_json}); }}"
            );
            let _ = self.eval_fire_and_forget(&script);
        }

        pub fn find_in_page(&self, query: &str, backwards: bool, reset: bool) {
            let q_json = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
            let script = format!(
                "if (window.__kwrokFind) {{ window.__kwrokFind({q_json}, {}, {}); }}",
                if backwards { "true" } else { "false" },
                if reset { "true" } else { "false" },
            );
            let _ = self.eval_fire_and_forget(&script);
        }

        pub fn clear_find(&self) {
            let _ = self.eval_fire_and_forget("if (window.__kwrokClearFind) { window.__kwrokClearFind(); }");
        }

        pub fn capture_snapshot_png<F>(&self, callback: F)
        where
            F: FnOnce(Result<CapturedSnapshot, String>) + Send + 'static,
        {
            #[cfg(target_os = "macos")]
            {
                capture_macos_wkwebview_png(&self.inner, None, true, false, callback);
            }
            #[cfg(not(target_os = "macos"))]
            {
                callback(Err(
                    "Native WebView snapshot capture is currently supported on macOS".into(),
                ));
            }
        }

        /// Zero-compression `<0.1ms` main-thread BGRA8 compositor snapshot for 120fps GPUI backing
        /// (`afterScreenUpdates = false`), coalescing overlapping fast-backing captures per WebView.
        pub fn capture_snapshot_png_fast_backing<F>(&self, callback: F)
        where
            F: FnOnce(Result<CapturedSnapshot, String>) + Send + 'static,
        {
            #[cfg(target_os = "macos")]
            {
                use std::sync::atomic::Ordering;
                use wry::WebViewExtMacOS;

                if self.in_flight_fast_backing.swap(true, Ordering::AcqRel) {
                    return;
                }
                struct InFlightReset(std::sync::Arc<std::sync::atomic::AtomicBool>);
                impl Drop for InFlightReset {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let guard = InFlightReset(self.in_flight_fast_backing.clone());
                // Cap backing texture at 640pt (~1280px Retina -> ~3.5MB instead of 10-15MB),
                // slashing GPUI MetalAtlas & Malloc Large footprint by ~2.5x while staying sharp
                // underneath transient overlays (AI attachments still use full Retina snapshots).
                let logical_w = self.inner.webview().bounds().size.width.clamp(120.0, 640.0);
                capture_macos_wkwebview_png(&self.inner, Some(logical_w), false, true, move |res| {
                    drop(guard);
                    callback(res);
                });
            }
            #[cfg(not(target_os = "macos"))]
            {
                callback(Err(
                    "Native WebView snapshot capture is currently supported on macOS".into(),
                ));
            }
        }
    }

    impl Drop for BrowserWebView {
        fn drop(&mut self) {
            #[cfg(target_os = "macos")]
            {
                macos_delegates::teardown_before_drop(
                    &self.inner,
                    &self.edge_passthrough,
                    &self.progress_observer,
                    self.zoom_monitor.take(),
                    self.is_in_fullscreen.replace(false),
                    &self.slide_mask_layer,
                    &self.pull_refresh,
                );
            }
        }
    }

    fn to_wry_rect(rect: LogicalRect) -> Rect {
        Rect {
            position: LogicalPosition::new(f64::from(rect.x), f64::from(rect.y)).into(),
            size: LogicalSize::new(
                f64::from(rect.width.max(1.0)),
                f64::from(rect.height.max(1.0)),
            )
            .into(),
        }
    }

    #[cfg(target_os = "macos")]
    mod macos_delegates {
        use std::cell::{Cell, RefCell};
        use std::collections::HashMap;
        use std::path::PathBuf;
        use std::ptr::NonNull;
        use std::time::{Instant, SystemTime, UNIX_EPOCH};

        use super::{
            BrowserIpcEvent, ConsoleLevel, LogicalRect, WebViewEvent, WebViewEventCallback,
            default_downloads_dir, unique_download_destination,
        };
        use block2::RcBlock;
        use objc2::{
            AnyThread, DeclaredClass, Encode, Encoding, MainThreadOnly, RefEncode, define_class,
            msg_send,
            rc::Retained,
            runtime::{AnyClass, AnyObject, Bool, NSObject, ProtocolObject},
            sel,
        };
        use objc2_app_kit::{
            NSApplication, NSAutoresizingMaskOptions, NSColor, NSEvent, NSEventMask,
            NSEventModifierFlags, NSEventPhase, NSEventType, NSView, NSWindow, NSWindowButton,
        };
        use objc2_foundation::{
            MainThreadMarker, NSArray, NSData, NSError, NSHTTPURLResponse, NSJSONSerialization,
            NSJSONWritingOptions, NSNumber, NSObjectNSKeyValueCoding, NSObjectProtocol, NSPoint,
            NSRect, NSSize, NSString, NSURL, NSURLRequest, NSURLResponse, NSUTF8StringEncoding,
            ns_string,
        };
        use objc2_web_kit::{
            WKDownload, WKDownloadDelegate, WKDownloadPlaceholderPolicy, WKFrameInfo,
            WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
            WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy,
            WKOpenPanelParameters, WKPermissionDecision, WKScriptMessage, WKScriptMessageHandler,
            WKSecurityOrigin, WKUIDelegate, WKUserContentController, WKWebView,
            WKWebViewConfiguration, WKWindowFeatures,
        };
        use wry::{WebView, WebViewExtMacOS};

        pub struct KwrokScriptMessageIvars {
            on_event: WebViewEventCallback,
            pull_refresh: Option<std::rc::Rc<RefCell<PullRefreshState>>>,
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[ivars = KwrokScriptMessageIvars]
            pub struct KwrokScriptMessageHandler;

            unsafe impl NSObjectProtocol for KwrokScriptMessageHandler {}

            unsafe impl WKScriptMessageHandler for KwrokScriptMessageHandler {
                #[unsafe(method(userContentController:didReceiveScriptMessage:))]
                fn did_receive(
                    &self,
                    _controller: Option<&WKUserContentController>,
                    msg: Option<&WKScriptMessage>,
                ) {
                    let Some(msg) = msg else {
                        return;
                    };
                    // Null-safe & scheme-agnostic (`http://`, `https://`, `file:///`, `data:`, `about:blank`):
                    // never calls `msg.frameInfo().request().URL().unwrap()` or `http::Uri::try_from`.
                    let body_opt: Option<Retained<AnyObject>> = unsafe { msg_send![msg, body] };
                    let Some(body) = body_opt else {
                        return;
                    };
                    let Some(ns_str) = body.downcast_ref::<NSString>() else {
                        return;
                    };
                    let raw = ns_str.to_string();
                    if let Ok(parsed) = serde_json::from_str::<BrowserIpcEvent>(&raw) {
                        if let BrowserIpcEvent::ScrollTopState {
                            at_top,
                            inner_scrolled,
                        } = parsed
                        {
                            if let Some(ref pr) = self.ivars().pull_refresh {
                                let mut st = pr.borrow_mut();
                                st.at_top = at_top;
                                if inner_scrolled {
                                    st.inner_scrolled_until =
                                        Some(Instant::now() + std::time::Duration::from_millis(380));
                                }
                            }
                            return;
                        }
                        (self.ivars().on_event)(WebViewEvent::Ipc(parsed));
                    }
                }
            }
        );

        pub struct KwrokProgressObserverIvars {
            on_event: WebViewEventCallback,
            last_progress: Cell<f64>,
            registered: Cell<bool>,
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[ivars = KwrokProgressObserverIvars]
            pub struct KwrokProgressObserver;

            impl KwrokProgressObserver {
                #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
                fn observe_value(
                    &self,
                    key_path: Option<&NSString>,
                    object: Option<&AnyObject>,
                    _change: Option<&AnyObject>,
                    _context: *mut std::ffi::c_void,
                ) {
                    let Some(kp) = key_path else {
                        return;
                    };
                    if kp.to_string() != "estimatedProgress" {
                        return;
                    }
                    let Some(obj) = object else {
                        return;
                    };
                    let Some(wk) = obj.downcast_ref::<WKWebView>() else {
                        return;
                    };
                    let p = unsafe { wk.estimatedProgress() }.clamp(0.0, 1.0);
                    let prev = self.ivars().last_progress.get();
                    if (p - prev).abs() >= 0.02 || p >= 0.999 || (p <= 0.001 && prev > 0.001) {
                        self.ivars().last_progress.set(p);
                        (self.ivars().on_event)(WebViewEvent::LoadProgress(p as f32));
                    }
                }
            }
        );

        pub struct KwrokDownloadDelegateIvars {
            on_event: WebViewEventCallback,
            active_paths: RefCell<HashMap<usize, PathBuf>>,
        }

        pub struct KwrokNavDelegateIvars {
            orig: Option<Retained<ProtocolObject<dyn WKNavigationDelegate>>>,
            download_delegate: Retained<KwrokDownloadDelegate>,
            on_event: WebViewEventCallback,
            last_ats_upgraded_url: RefCell<Option<String>>,
            last_crash_reload: Cell<Option<Instant>>,
        }

        pub struct KwrokUIDelegateIvars {
            orig: Option<Retained<ProtocolObject<dyn WKUIDelegate>>>,
            on_event: WebViewEventCallback,
            popup_window_start: Cell<Option<Instant>>,
            popups_in_window: Cell<u32>,
        }

        pub(crate) fn is_supported_web_scheme(url: &str) -> bool {
            let lower = url.trim_start().to_ascii_lowercase();
            lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("file://")
                || lower.starts_with("about:")
                || lower.starts_with("data:")
                || lower.starts_with("blob:")
        }

        fn emit_history_state(webview: &WKWebView, on_event: &WebViewEventCallback) {
            let url = unsafe {
                webview
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            };
            let can_go_back = unsafe { webview.canGoBack() };
            let can_go_forward = unsafe { webview.canGoForward() };
            on_event(WebViewEvent::HistoryStateChanged {
                url,
                can_go_back,
                can_go_forward,
            });
        }

        fn extract_failing_url(webview: &WKWebView, error: &NSError) -> String {
            let info_opt: Option<Retained<objc2_foundation::NSDictionary>> =
                unsafe { msg_send![error, userInfo] };
            if let Some(info) = info_opt
                && let Some(val) = info.objectForKey(ns_string!("NSErrorFailingURLStringKey"))
                && let Ok(ns_str) = val.downcast::<NSString>()
            {
                let s = ns_str.to_string();
                if !s.is_empty() {
                    return s;
                }
            }
            unsafe {
                webview
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            }
        }

        fn is_local_cleartext_url(url: &str) -> bool {
            url.starts_with("http://localhost")
                || url.starts_with("http://127.0.0.1")
                || url.starts_with("http://[::1]")
        }

        fn handle_navigation_failure(
            ivars: &KwrokNavDelegateIvars,
            webview: &WKWebView,
            error: &NSError,
        ) {
            let code = error.code() as i64;
            let url = extract_failing_url(webview, error);

            // Never fail the main tab when a portal probes a native app deep-link scheme (`bilibili://`, `baiduboxapp://`)
            // or when WebKit cancels an obsolete/superseded/downloaded navigation (`-999`, `102`, `204`, `101` on external schemes).
            if (!url.is_empty() && !is_supported_web_scheme(&url))
                || matches!(code, -999 | 102 | 204)
                || (code == 101 && !is_supported_web_scheme(&url))
            {
                let still_loading = unsafe { webview.isLoading() };
                if !still_loading {
                    let cur_url = unsafe {
                        webview
                            .URL()
                            .and_then(|u| u.absoluteString())
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                    };
                    (ivars.on_event)(WebViewEvent::LoadFinished(cur_url));
                    emit_history_state(webview, &ivars.on_event);
                }
                return;
            }

            // Safari-style automatic HTTPS upgrade when App Transport Security (`-1022`) blocks a
            // cleartext `http://` link (e.g. `http://news.baidu.com/`).
            if code == -1022 && url.starts_with("http://") && !is_local_cleartext_url(&url) {
                let https_url = format!("https://{}", &url["http://".len()..]);
                let already_tried = ivars
                    .last_ats_upgraded_url
                    .borrow()
                    .as_deref()
                    .is_some_and(|prev| prev == https_url);
                if !already_tried {
                    *ivars.last_ats_upgraded_url.borrow_mut() = Some(https_url.clone());
                    let ns_str = NSString::from_str(&https_url);
                    if let Some(ns_url) = NSURL::URLWithString(&ns_str) {
                        (ivars.on_event)(WebViewEvent::Navigated(https_url));
                        let req = NSURLRequest::requestWithURL(&ns_url);
                        unsafe {
                            webview.loadRequest(&req);
                        }
                        return;
                    }
                }
            }

            let desc_opt: Option<Retained<NSString>> =
                unsafe { msg_send![error, localizedDescription] };
            let message = desc_opt.map_or_else(String::new, |s| s.to_string());
            (ivars.on_event)(WebViewEvent::LoadFailed { url, code, message });
        }

        fn is_attachment_response(response: &NSURLResponse) -> bool {
            let Some(http_resp) = response.downcast_ref::<NSHTTPURLResponse>() else {
                return false;
            };
            let disp_opt: Option<Retained<NSString>> = unsafe {
                msg_send![
                    http_resp,
                    valueForHTTPHeaderField: ns_string!("Content-Disposition")
                ]
            };
            disp_opt.is_some_and(|disp| {
                disp.to_string()
                    .split(';')
                    .next()
                    .is_some_and(|k| k.trim().eq_ignore_ascii_case("attachment"))
            })
        }

        fn download_request_url(download: &WKDownload) -> String {
            unsafe {
                download
                    .originalRequest()
                    .and_then(|r| r.URL())
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            }
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[ivars = KwrokDownloadDelegateIvars]
            pub struct KwrokDownloadDelegate;

            unsafe impl NSObjectProtocol for KwrokDownloadDelegate {}

            unsafe impl WKDownloadDelegate for KwrokDownloadDelegate {
                #[unsafe(method(download:decidePlaceholderPolicy:))]
                fn decide_placeholder_policy(
                    &self,
                    _download: Option<&WKDownload>,
                    completion_handler: &block2::DynBlock<
                        dyn Fn(WKDownloadPlaceholderPolicy, *mut NSURL),
                    >,
                ) {
                    completion_handler
                        .call((WKDownloadPlaceholderPolicy::Disable, std::ptr::null_mut()));
                }

                #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
                fn decide_destination(
                    &self,
                    download: Option<&WKDownload>,
                    _response: Option<&NSURLResponse>,
                    suggested_filename: Option<&NSString>,
                    completion_handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
                ) {
                    let url = download.map_or_else(String::new, download_request_url);
                    let dl_dir = default_downloads_dir();
                    let raw_suggested = suggested_filename
                        .map_or_else(|| "download.bin".to_owned(), |s| s.to_string());
                    let target = unique_download_destination(&dl_dir, &raw_suggested);
                    let file_name = target
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("download.bin")
                        .to_owned();
                    if let Some(dl) = download {
                        let key = (dl as *const WKDownload) as usize;
                        self.ivars()
                            .active_paths
                            .borrow_mut()
                            .insert(key, target.clone());
                    }
                    (self.ivars().on_event)(WebViewEvent::DownloadStarted { url, file_name });
                    let path_ns = NSString::from_str(&target.to_string_lossy());
                    let ns_url = NSURL::fileURLWithPath_isDirectory(&path_ns, false);
                    completion_handler.call((Retained::as_ptr(&ns_url).cast_mut(),));
                    drop(ns_url);
                }

                #[unsafe(method(downloadDidFinish:))]
                fn did_finish(&self, download: Option<&WKDownload>) {
                    let url = download.map_or_else(String::new, download_request_url);
                    let path = download.and_then(|dl| {
                        let key = (dl as *const WKDownload) as usize;
                        self.ivars().active_paths.borrow_mut().remove(&key)
                    });
                    (self.ivars().on_event)(WebViewEvent::DownloadCompleted {
                        url,
                        path,
                        success: true,
                    });
                }

                #[unsafe(method(download:didFailWithError:resumeData:))]
                fn did_fail(
                    &self,
                    download: Option<&WKDownload>,
                    _error: Option<&NSError>,
                    _resume_data: Option<&NSData>,
                ) {
                    let url = download.map_or_else(String::new, download_request_url);
                    let path = download.and_then(|dl| {
                        let key = (dl as *const WKDownload) as usize;
                        self.ivars().active_paths.borrow_mut().remove(&key)
                    });
                    (self.ivars().on_event)(WebViewEvent::DownloadCompleted {
                        url,
                        path,
                        success: false,
                    });
                }
            }
        );

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[ivars = KwrokNavDelegateIvars]
            pub struct KwrokNavDelegateProxy;

            unsafe impl NSObjectProtocol for KwrokNavDelegateProxy {}

            unsafe impl WKNavigationDelegate for KwrokNavDelegateProxy {
                #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
                fn decide_action(
                    &self,
                    webview: Option<&WKWebView>,
                    action: Option<&WKNavigationAction>,
                    handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
                ) {
                    let Some(action) = action else {
                        handler.call((WKNavigationActionPolicy::Cancel,));
                        return;
                    };
                    let req_opt: Option<Retained<NSURLRequest>> =
                        unsafe { msg_send![action, request] };
                    let url = req_opt.and_then(|req| {
                        req.URL()
                            .and_then(|u| u.absoluteString())
                            .map(|s| s.to_string())
                    });
                    let Some(url_str) = url else {
                        handler.call((WKNavigationActionPolicy::Cancel,));
                        return;
                    };

                    let lower = url_str.trim_start().to_ascii_lowercase();
                    if !is_supported_web_scheme(&lower) && !lower.starts_with("javascript:") {
                        handler.call((WKNavigationActionPolicy::Cancel,));
                        return;
                    }

                    let should_download = unsafe {
                        action.respondsToSelector(sel!(shouldPerformDownload))
                            && action.shouldPerformDownload()
                    };
                    if should_download {
                        handler.call((WKNavigationActionPolicy::Download,));
                        return;
                    }

                    let is_main_frame = unsafe { action.targetFrame() }
                        .is_some_and(|frame| unsafe { frame.isMainFrame() });
                    if is_main_frame
                        && !url_str.starts_with("about:blank")
                        && !lower.starts_with("javascript:")
                    {
                        (self.ivars().on_event)(WebViewEvent::Navigated(url_str));
                    }

                    if let (Some(orig), Some(wv)) = (self.ivars().orig.as_ref(), webview) {
                        unsafe {
                            orig.webView_decidePolicyForNavigationAction_decisionHandler(
                                wv, action, handler,
                            );
                        }
                    } else {
                        handler.call((WKNavigationActionPolicy::Allow,));
                    }
                }

                #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
                fn decide_response(
                    &self,
                    _webview: Option<&WKWebView>,
                    response: Option<&WKNavigationResponse>,
                    handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
                ) {
                    let Some(response) = response else {
                        handler.call((WKNavigationResponsePolicy::Allow,));
                        return;
                    };
                    // CRITICAL: `-[WKNavigationResponse response]` CAN return `nil` at runtime even
                    // though Apple's header marks it `nonnull`! Always query as `Option<Retained<NSURLResponse>>`
                    // so `objc2` never aborts with `unexpected NULL returned from -[WKNavigationResponse response]`.
                    let can_show = unsafe { response.canShowMIMEType() };
                    let is_main_frame: bool = unsafe { msg_send![response, isForMainFrame] };
                    let ns_resp: Option<Retained<NSURLResponse>> =
                        unsafe { msg_send![response, response] };
                    let is_attachment = ns_resp.as_deref().is_some_and(is_attachment_response);
                    if is_attachment || (!can_show && is_main_frame && ns_resp.is_some()) {
                        handler.call((WKNavigationResponsePolicy::Download,));
                        return;
                    }
                    handler.call((WKNavigationResponsePolicy::Allow,));
                }

                #[unsafe(method(webView:didCommitNavigation:))]
                fn did_commit(
                    &self,
                    webview: Option<&WKWebView>,
                    navigation: Option<&WKNavigation>,
                ) {
                    let Some(webview) = webview else {
                        return;
                    };
                    let url_str = unsafe {
                        webview
                            .URL()
                            .and_then(|u| u.absoluteString())
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                    };
                    if !url_str.starts_with("about:blank") {
                        unsafe {
                            let yes = NSNumber::numberWithBool(true);
                            webview.setValue_forKey(Some(&yes), ns_string!("drawsBackground"));
                        }
                    }
                    if let Some(ref orig) = self.ivars().orig {
                        unsafe {
                            let saved_zoom = webview.pageZoom();
                            orig.webView_didCommitNavigation(webview, navigation);
                            if (webview.pageZoom() - saved_zoom).abs() > 0.001 {
                                webview.setPageZoom(saved_zoom);
                            }
                        }
                    }
                    emit_history_state(webview, &self.ivars().on_event);
                }

                #[unsafe(method(webView:didFinishNavigation:))]
                fn did_finish(
                    &self,
                    webview: Option<&WKWebView>,
                    navigation: Option<&WKNavigation>,
                ) {
                    let Some(webview) = webview else {
                        return;
                    };
                    if let Some(ref orig) = self.ivars().orig {
                        unsafe {
                            // CRITICAL: `wry`'s `WryNavigationDelegate::did_finish_navigation`
                            // calls `webview.setPageZoom(1.0)` on every navigation finish, which
                            // clobbers Kwork's Mobile/Tablet/AutoFit `pageZoom`! Preserve and
                            // immediately restore `saved_zoom` across `orig`.
                            let saved_zoom = webview.pageZoom();
                            orig.webView_didFinishNavigation(webview, navigation);
                            if (webview.pageZoom() - saved_zoom).abs() > 0.001 {
                                webview.setPageZoom(saved_zoom);
                            }
                        }
                    }
                    emit_history_state(webview, &self.ivars().on_event);
                }

                #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
                fn did_fail_provisional(
                    &self,
                    webview: Option<&WKWebView>,
                    _navigation: Option<&WKNavigation>,
                    error: Option<&NSError>,
                ) {
                    if let (Some(wv), Some(err)) = (webview, error) {
                        handle_navigation_failure(self.ivars(), wv, err);
                    }
                }

                #[unsafe(method(webView:didFailNavigation:withError:))]
                fn did_fail_navigation(
                    &self,
                    webview: Option<&WKWebView>,
                    _navigation: Option<&WKNavigation>,
                    error: Option<&NSError>,
                ) {
                    if let (Some(wv), Some(err)) = (webview, error) {
                        handle_navigation_failure(self.ivars(), wv, err);
                    }
                }

                #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
                fn action_download(
                    &self,
                    webview: Option<&WKWebView>,
                    _action: Option<&WKNavigationAction>,
                    download: Option<&WKDownload>,
                ) {
                    if let Some(dl) = download {
                        unsafe {
                            dl.setDelegate(Some(ProtocolObject::from_ref(
                                &*self.ivars().download_delegate,
                            )));
                        }
                    }
                    if let Some(wv) = webview {
                        emit_history_state(wv, &self.ivars().on_event);
                    }
                }

                #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
                fn response_download(
                    &self,
                    webview: Option<&WKWebView>,
                    _response: Option<&WKNavigationResponse>,
                    download: Option<&WKDownload>,
                ) {
                    if let Some(dl) = download {
                        unsafe {
                            dl.setDelegate(Some(ProtocolObject::from_ref(
                                &*self.ivars().download_delegate,
                            )));
                        }
                    }
                    if let Some(wv) = webview {
                        emit_history_state(wv, &self.ivars().on_event);
                    }
                }

                #[unsafe(method(webViewWebContentProcessDidTerminate:))]
                fn process_terminated(&self, webview: Option<&WKWebView>) {
                    let Some(webview) = webview else {
                        return;
                    };
                    if let Some(ref orig) = self.ivars().orig {
                        unsafe {
                            orig.webViewWebContentProcessDidTerminate(webview);
                        }
                    }
                    let url = unsafe {
                        webview
                            .URL()
                            .and_then(|u| u.absoluteString())
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                    };
                    // Safari-grade auto-recovery: silently reload once if WebContent crashes;
                    // only show an error card if it crashes again within 10 seconds!
                    let now = Instant::now();
                    let recently_reloaded = self
                        .ivars()
                        .last_crash_reload
                        .get()
                        .is_some_and(|t| now.saturating_duration_since(t).as_secs() < 10);
                    if !recently_reloaded && !url.is_empty() && !url.starts_with("about:blank") {
                        self.ivars().last_crash_reload.set(Some(now));
                        unsafe {
                            let _ = webview.reload();
                        }
                        return;
                    }
                    (self.ivars().on_event)(WebViewEvent::LoadFailed {
                        url,
                        code: -1,
                        message: "网页渲染进程意外退出，请点击刷新重试".into(),
                    });
                }
            }
        );

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            #[ivars = KwrokUIDelegateIvars]
            pub struct KwrokUIDelegateProxy;

            unsafe impl NSObjectProtocol for KwrokUIDelegateProxy {}

            unsafe impl WKUIDelegate for KwrokUIDelegateProxy {
                #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
                fn create_webview(
                    &self,
                    _webview: Option<&WKWebView>,
                    _configuration: Option<&WKWebViewConfiguration>,
                    action: Option<&WKNavigationAction>,
                    _window_features: Option<&WKWindowFeatures>,
                ) -> Option<Retained<WKWebView>> {
                    if let Some(action) = action {
                        // Safely extract target URL with nullable `request` (`Option<Retained<NSURLRequest>>`).
                        let req_opt: Option<Retained<NSURLRequest>> =
                            unsafe { msg_send![action, request] };
                        let url = req_opt.and_then(|req| {
                            req.URL()
                                .and_then(|u| u.absoluteString())
                                .map(|s| s.to_string())
                        });
                        if let Some(url_str) = url
                            && !url_str.is_empty()
                            && !url_str.starts_with("about:blank")
                            && is_supported_web_scheme(&url_str)
                        {
                            let now = Instant::now();
                            let reset = self
                                .ivars()
                                .popup_window_start
                                .get()
                                .is_none_or(|t| now.duration_since(t).as_secs_f32() > 2.0);
                            if reset {
                                self.ivars().popup_window_start.set(Some(now));
                                self.ivars().popups_in_window.set(0);
                            }
                            let count = self.ivars().popups_in_window.get();
                            if count < 4 {
                                self.ivars().popups_in_window.set(count + 1);
                                (self.ivars().on_event)(WebViewEvent::NewWindowRequested(url_str));
                            }
                        }
                    }
                    None
                }

                #[unsafe(method(webViewDidClose:))]
                fn did_close(&self, _webview: Option<&WKWebView>) {
                    (self.ivars().on_event)(WebViewEvent::CloseRequested);
                }

                #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
                fn run_alert(
                    &self,
                    _webview: Option<&WKWebView>,
                    message: Option<&NSString>,
                    _frame: Option<&WKFrameInfo>,
                    completion_handler: &block2::DynBlock<dyn Fn()>,
                ) {
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    let msg_text = message.map_or_else(String::new, |m| m.to_string());
                    (self.ivars().on_event)(WebViewEvent::Ipc(BrowserIpcEvent::Console {
                        level: ConsoleLevel::Info,
                        message: format!("[alert] {msg_text}"),
                        source: "window.alert".into(),
                        timestamp_ms: ts,
                    }));
                    completion_handler.call(());
                }

                #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
                fn run_confirm(
                    &self,
                    _webview: Option<&WKWebView>,
                    message: Option<&NSString>,
                    _frame: Option<&WKFrameInfo>,
                    completion_handler: &block2::DynBlock<dyn Fn(Bool)>,
                ) {
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    let msg_text = message.map_or_else(String::new, |m| m.to_string());
                    (self.ivars().on_event)(WebViewEvent::Ipc(BrowserIpcEvent::Console {
                        level: ConsoleLevel::Info,
                        message: format!("[confirm → true] {msg_text}"),
                        source: "window.confirm".into(),
                        timestamp_ms: ts,
                    }));
                    completion_handler.call((Bool::YES,));
                }

                #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
                fn run_prompt(
                    &self,
                    _webview: Option<&WKWebView>,
                    prompt: Option<&NSString>,
                    default_text: Option<&NSString>,
                    _frame: Option<&WKFrameInfo>,
                    completion_handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
                ) {
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    let prompt_text = prompt.map_or_else(String::new, |p| p.to_string());
                    (self.ivars().on_event)(WebViewEvent::Ipc(BrowserIpcEvent::Console {
                        level: ConsoleLevel::Info,
                        message: format!("[prompt] {prompt_text}"),
                        source: "window.prompt".into(),
                        timestamp_ms: ts,
                    }));
                    let ptr = default_text.map_or(std::ptr::null_mut(), |s| {
                        (s as *const NSString).cast_mut()
                    });
                    completion_handler.call((ptr,));
                }

                #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
                fn request_media_permission(
                    &self,
                    webview: Option<&WKWebView>,
                    origin: Option<&WKSecurityOrigin>,
                    frame: Option<&WKFrameInfo>,
                    capture_type: WKMediaCaptureType,
                    decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
                ) {
                    if let (Some(orig), Some(wv), Some(org), Some(fr)) =
                        (self.ivars().orig.as_ref(), webview, origin, frame)
                    {
                        unsafe {
                            orig.webView_requestMediaCapturePermissionForOrigin_initiatedByFrame_type_decisionHandler(
                                wv, org, fr, capture_type, decision_handler,
                            );
                        }
                    } else {
                        decision_handler.call((WKPermissionDecision::Prompt,));
                    }
                }

                #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
                fn run_open_panel(
                    &self,
                    webview: Option<&WKWebView>,
                    parameters: Option<&WKOpenPanelParameters>,
                    frame: Option<&WKFrameInfo>,
                    completion_handler: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
                ) {
                    if let (Some(orig), Some(wv), Some(params), Some(fr)) =
                        (self.ivars().orig.as_ref(), webview, parameters, frame)
                    {
                        unsafe {
                            orig.webView_runOpenPanelWithParameters_initiatedByFrame_completionHandler(
                                wv, params, fr, completion_handler,
                            );
                        }
                    } else {
                        completion_handler.call((std::ptr::null_mut(),));
                    }
                }
            }
        );

        /// Transparent `7pt` left-edge hit-test passthrough view ordered `NSWindowAbove` `WKWebView`.
        ///
        /// Why this exists: GPUI's split divider (`kar-split-divider`, `13pt` hit width) straddles
        /// `[divider_x - 6.5, divider_x + 6.5]`, while `WKWebView` starts flush at `divider_x + 0.5`.
        /// Without this view, AppKit's `-[NSView hitTest:]` tests subviews before `GPUIView`, routing
        /// `[divider_x + 0.5 .. divider_x + 6.5]` to `WKWebView` so users cannot grab the split handle
        /// while a page is loading or mounted. Returning `self.superview()` (`GPUIView`) from `hitTest:`
        /// routes pointer hover, resize cursor, and drag events in that `7pt` strip directly to GPUI
        /// while keeping `WKWebView` 100% flush edge-to-edge with zero visual seam!
        const SPLIT_EDGE_PASSTHROUGH_WIDTH: f64 = 7.0;
        const WINDOW_LEFT_EDGE_PASSTHROUGH_WIDTH: f64 = 14.0;

        fn edge_passthrough_width_for_x(origin_x: f64) -> f64 {
            if origin_x < 1.0 {
                WINDOW_LEFT_EDGE_PASSTHROUGH_WIDTH
            } else {
                SPLIT_EDGE_PASSTHROUGH_WIDTH
            }
        }

        define_class!(
            #[unsafe(super(NSView))]
            #[thread_kind = MainThreadOnly]
            pub struct KwrokEdgePassthroughView;

            impl KwrokEdgePassthroughView {
                #[unsafe(method(hitTest:))]
                fn hit_test(&self, point: NSPoint) -> *mut NSView {
                    if self.isHidden() {
                        return std::ptr::null_mut();
                    }
                    let f = self.frame();
                    let inside = point.x >= f.origin.x
                        && point.x <= f.origin.x + f.size.width
                        && point.y >= f.origin.y
                        && point.y <= f.origin.y + f.size.height;
                    if inside {
                        unsafe { self.superview() }
                            .map_or(std::ptr::null_mut(), |p| Retained::as_ptr(&p).cast_mut())
                    } else {
                        std::ptr::null_mut()
                    }
                }
            }
        );

        fn edge_ns_rect(target: NSRect) -> NSRect {
            let strip_w = edge_passthrough_width_for_x(target.origin.x);
            NSRect::new(
                target.origin,
                NSSize::new(target.size.width.min(strip_w), target.size.height),
            )
        }

        pub fn install_edge_passthrough(
            mtm: MainThreadMarker,
            webview: &WebView,
            rect: LogicalRect,
            visible: bool,
        ) -> Retained<KwrokEdgePassthroughView> {
            let wk = webview.webview();
            let alloc = mtm.alloc::<KwrokEdgePassthroughView>().set_ivars(());
            let edge: Retained<KwrokEdgePassthroughView> = unsafe {
                msg_send![super(alloc), initWithFrame: NSRect::ZERO]
            };
            edge.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
            edge.setHidden(!visible);
            if let Some(parent) = unsafe { wk.superview() } {
                let target = target_ns_rect(&parent, rect);
                edge.setFrame(edge_ns_rect(target));
                // 1isize == NSWindowAbove: place `edge` immediately above `wk` in `parent.subviews`
                // so `parent`'s reverse-order `hitTest:` consults `edge` before `wk`.
                let wk_view: &NSView = &wk;
                let _: () = unsafe {
                    msg_send![
                        &*parent,
                        addSubview: &*edge,
                        positioned: 1isize,
                        relativeTo: wk_view
                    ]
                };
            }
            edge
        }

        fn set_window_traffic_lights_hidden(window: &NSWindow, hidden: bool) {
            for btn_kind in [
                NSWindowButton::CloseButton,
                NSWindowButton::MiniaturizeButton,
                NSWindowButton::ZoomButton,
            ] {
                if let Some(btn) = window.standardWindowButton(btn_kind) {
                    btn.setHidden(hidden);
                }
            }
        }

        fn sync_back_forward_gesture_for_mag(wk: &WKWebView, in_fullscreen: bool) {
            let cur_mag = unsafe { wk.magnification() };
            let want_bf = !in_fullscreen && cur_mag <= 1.005;
            unsafe {
                if wk.allowsBackForwardNavigationGestures() != want_bf {
                    wk.setAllowsBackForwardNavigationGestures(want_bf);
                }
            }
        }

        const PULL_BAND_HEIGHT: f64 = 96.0;
        const PULL_MAX_OFFSET: f64 = 80.0;
        const PULL_RESISTANCE_K: f64 = 96.0;
        const PULL_TRIGGER_Y: f64 = 50.0;
        const PULL_HOLD_Y: f64 = 44.0;
        const PULL_SPOKE_COUNT: usize = 12;

        pub(super) fn pull_rubber_band(raw_pull: f64) -> f64 {
            if !raw_pull.is_finite() || raw_pull <= 0.0 {
                return 0.0;
            }
            PULL_MAX_OFFSET * (1.0 - (-raw_pull / PULL_RESISTANCE_K).exp())
        }

        define_class!(
            #[unsafe(super(NSView))]
            #[thread_kind = MainThreadOnly]
            pub struct KwrokPullRefreshView;

            impl KwrokPullRefreshView {
                #[unsafe(method(hitTest:))]
                fn hit_test(&self, _point: NSPoint) -> *mut NSView {
                    std::ptr::null_mut()
                }
            }
        );

        pub struct PullRefreshState {
            pub at_top: bool,
            pub inner_scrolled_until: Option<Instant>,
            pub gesture_can_pull: bool,
            pub pull_raw: f64,
            pub visual_y: f64,
            pub haptic_fired: bool,
            pub refreshing: bool,
            pub dark: bool,
            pub pull_view: Retained<KwrokPullRefreshView>,
            pub spinner_layer: Option<Retained<AnyObject>>,
            pub spokes: Vec<Retained<AnyObject>>,
        }

        impl PullRefreshState {
            fn is_engaged(&self) -> bool {
                self.pull_raw > 0.01 || self.visual_y > 0.5 || self.refreshing
            }

            fn inner_scrolled_recently(&self, now: Instant) -> bool {
                self.inner_scrolled_until.is_some_and(|until| now < until)
            }
        }

        fn pull_band_ns_rect(parent: &NSView, wk_frame: NSRect) -> NSRect {
            let h = PULL_BAND_HEIGHT.min(wk_frame.size.height.max(1.0));
            let y = if parent.isFlipped() {
                wk_frame.origin.y
            } else {
                wk_frame.origin.y + wk_frame.size.height - h
            };
            NSRect::new(
                NSPoint::new(wk_frame.origin.x, y),
                NSSize::new(wk_frame.size.width.max(1.0), h),
            )
        }

        fn pull_bg_color(dark: bool) -> Retained<NSColor> {
            if dark {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.055, 0.058, 0.068, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.965, 0.968, 0.975, 1.0)
            }
        }

        fn pull_spoke_color(dark: bool) -> Retained<NSColor> {
            if dark {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.92, 0.93, 0.96, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.22, 0.24, 0.28, 1.0)
            }
        }

        fn apply_pull_theme_colors(state: &PullRefreshState) {
            let view_layer: *mut AnyObject = unsafe { msg_send![&*state.pull_view, layer] };
            if !view_layer.is_null() {
                let bg = pull_bg_color(state.dark);
                let bg_cg: *mut std::ffi::c_void = unsafe { msg_send![&*bg, CGColor] };
                if !bg_cg.is_null() {
                    with_ca_actions_disabled(|| unsafe {
                        let _: () = msg_send![view_layer, setBackgroundColor: bg_cg];
                    });
                }
            }
            let fg = pull_spoke_color(state.dark);
            let fg_cg: *mut std::ffi::c_void = unsafe { msg_send![&*fg, CGColor] };
            if !fg_cg.is_null() {
                with_ca_actions_disabled(|| unsafe {
                    for spoke in &state.spokes {
                        let _: () = msg_send![&**spoke, setBackgroundColor: fg_cg];
                    }
                });
            }
        }

        pub fn install_pull_refresh(
            mtm: MainThreadMarker,
            webview: &WebView,
        ) -> std::rc::Rc<RefCell<PullRefreshState>> {
            let wk = webview.webview();
            let alloc = mtm.alloc::<KwrokPullRefreshView>().set_ivars(());
            let pull_view: Retained<KwrokPullRefreshView> =
                unsafe { msg_send![super(alloc), initWithFrame: NSRect::ZERO] };
            pull_view.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
            pull_view.setWantsLayer(true);
            pull_view.setHidden(true);

            let mut spinner_layer: Option<Retained<AnyObject>> = None;
            let mut spokes: Vec<Retained<AnyObject>> = Vec::with_capacity(PULL_SPOKE_COUNT);
            let root_layer: *mut AnyObject = unsafe { msg_send![&*pull_view, layer] };
            if !root_layer.is_null()
                && let Some(layer_cls) = AnyClass::get(c"CALayer")
            {
                let created: Option<Retained<AnyObject>> = unsafe { msg_send![layer_cls, new] };
                if let Some(spin) = created {
                    let spin_bounds = NSRect::new(NSPoint::ZERO, NSSize::new(24.0, 24.0));
                    with_ca_actions_disabled(|| unsafe {
                        let _: () = msg_send![&*spin, setBounds: spin_bounds];
                        let _: () = msg_send![&*spin, setOpacity: 0.0f32];
                        let _: () = msg_send![root_layer, addSublayer: &*spin];
                    });
                    let radius = 7.4f64;
                    let spoke_bounds = NSRect::new(NSPoint::ZERO, NSSize::new(1.85, 5.2));
                    for i in 0..PULL_SPOKE_COUNT {
                        let spoke_opt: Option<Retained<AnyObject>> =
                            unsafe { msg_send![layer_cls, new] };
                        if let Some(spoke) = spoke_opt {
                            let angle =
                                (i as f64) * std::f64::consts::TAU / (PULL_SPOKE_COUNT as f64);
                            let px = 12.0 + radius * angle.sin();
                            let py = 12.0 + radius * angle.cos();
                            let rot = CaTransform3D::rotation_z(-angle);
                            with_ca_actions_disabled(|| unsafe {
                                let _: () = msg_send![&*spoke, setBounds: spoke_bounds];
                                let _: () = msg_send![&*spoke, setCornerRadius: 0.925f64];
                                let _: () =
                                    msg_send![&*spoke, setPosition: NSPoint::new(px, py)];
                                let _: () = msg_send![&*spoke, setTransform: rot];
                                let _: () = msg_send![&*spoke, setOpacity: 0.0f32];
                                let _: () = msg_send![&*spin, addSublayer: &*spoke];
                            });
                            spokes.push(spoke);
                        }
                    }
                    spinner_layer = Some(spin);
                }
            }

            if let Some(parent) = unsafe { wk.superview() } {
                pull_view.setFrame(pull_band_ns_rect(&parent, wk.frame()));
                let wk_view: &NSView = &wk;
                // -1isize == NSWindowBelow: place directly underneath `wk` so sliding `wk`
                // downward uncovers the Safari overscroll band and 12-spoke Apple spinner seamlessly!
                let _: () = unsafe {
                    msg_send![
                        &*parent,
                        addSubview: &*pull_view,
                        positioned: -1isize,
                        relativeTo: wk_view
                    ]
                };
            }

            let state = PullRefreshState {
                at_top: true,
                inner_scrolled_until: None,
                gesture_can_pull: false,
                pull_raw: 0.0,
                visual_y: 0.0,
                haptic_fired: false,
                refreshing: false,
                dark: true,
                pull_view,
                spinner_layer,
                spokes,
            };
            apply_pull_theme_colors(&state);
            std::rc::Rc::new(RefCell::new(state))
        }

        fn fire_taptic_alignment_haptic() {
            let Some(mgr_cls) = AnyClass::get(c"NSHapticFeedbackManager") else {
                return;
            };
            let performer: *mut AnyObject = unsafe { msg_send![mgr_cls, defaultPerformer] };
            if !performer.is_null() {
                unsafe {
                    let _: () = msg_send![
                        performer,
                        performFeedbackPattern: 1isize,
                        performanceTime: 0usize
                    ];
                }
            }
        }

        fn wk_pull_sign(wk: &WKWebView) -> f64 {
            if let Some(parent) = unsafe { wk.superview() }
                && parent.isFlipped()
            {
                1.0
            } else {
                -1.0
            }
        }

        fn animate_wk_pull_transform_spring(
            wk: &WKWebView,
            from_y: f64,
            to_y: f64,
            hide_on_complete: Option<std::rc::Rc<RefCell<PullRefreshState>>>,
        ) {
            if !wk.wantsLayer() {
                wk.setWantsLayer(true);
            }
            let layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            if layer.is_null() {
                return;
            }
            let sign = wk_pull_sign(wk);
            let from_xform = CaTransform3D::translation(0.0, sign * from_y);
            let to_xform = CaTransform3D::translation(0.0, sign * to_y);

            let can_box = AnyClass::get(c"NSValue").is_some_and(|cls| unsafe {
                msg_send![cls, respondsToSelector: sel!(valueWithCATransform3D:)]
            });
            let anim_opt: Option<Retained<AnyObject>> = if can_box {
                let ns_val_cls = AnyClass::get(c"NSValue");
                let from_val: Option<Retained<AnyObject>> = ns_val_cls
                    .and_then(|cls| unsafe { msg_send![cls, valueWithCATransform3D: from_xform] });
                let to_val: Option<Retained<AnyObject>> = ns_val_cls
                    .and_then(|cls| unsafe { msg_send![cls, valueWithCATransform3D: to_xform] });
                if let (Some(fv), Some(tv)) = (from_val, to_val) {
                    if let Some(spring_cls) = AnyClass::get(c"CASpringAnimation") {
                        let a: Option<Retained<AnyObject>> = unsafe {
                            msg_send![spring_cls, animationWithKeyPath: ns_string!("transform")]
                        };
                        if let Some(ref anim) = a {
                            unsafe {
                                let _: () = msg_send![&**anim, setMass: 1.0f64];
                                let _: () = msg_send![&**anim, setStiffness: 290.0f64];
                                let _: () = msg_send![&**anim, setDamping: 26.0f64];
                                let _: () = msg_send![&**anim, setInitialVelocity: 0.0f64];
                                let _: () = msg_send![&**anim, setFromValue: &*fv];
                                let _: () = msg_send![&**anim, setToValue: &*tv];
                                let settling: f64 = msg_send![&**anim, settlingDuration];
                                let _: () =
                                    msg_send![&**anim, setDuration: settling.clamp(0.24, 0.52)];
                                let _: () = msg_send![&**anim, setRemovedOnCompletion: true];
                            }
                        }
                        a
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(catx) = AnyClass::get(c"CATransaction") {
                unsafe {
                    let _: () = msg_send![catx, begin];
                    let _: () = msg_send![catx, setDisableActions: true];
                    if let Some(pr_rc) = hide_on_complete {
                        let block = RcBlock::new(move || {
                            let st = pr_rc.borrow();
                            if !st.is_engaged() {
                                st.pull_view.setHidden(true);
                            }
                        });
                        let _: () = msg_send![catx, setCompletionBlock: &*block];
                    }
                    let _: () =
                        msg_send![layer, removeAnimationForKey: ns_string!("kwrokPullTransform")];
                    let _: () = msg_send![layer, setTransform: to_xform];
                    if let Some(ref anim) = anim_opt {
                        let _: () = msg_send![
                            layer,
                            addAnimation: &**anim,
                            forKey: ns_string!("kwrokPullTransform")
                        ];
                    }
                    let _: () = msg_send![catx, commit];
                }
            } else {
                unsafe {
                    let _: () = msg_send![layer, setTransform: to_xform];
                }
                if let Some(pr_rc) = hide_on_complete {
                    let st = pr_rc.borrow();
                    if !st.is_engaged() {
                        st.pull_view.setHidden(true);
                    }
                }
            }
        }

        fn update_pull_visuals(wk: &WKWebView, state: &mut PullRefreshState) {
            let visual_y = pull_rubber_band(state.pull_raw);
            state.visual_y = visual_y;
            let Some(parent) = (unsafe { wk.superview() }) else {
                return;
            };
            let wk_frame = wk.frame();
            let band = pull_band_ns_rect(&parent, wk_frame);
            state.pull_view.setFrame(band);
            if visual_y > 0.5 && state.pull_view.isHidden() {
                state.pull_view.setHidden(false);
            }

            if !wk.wantsLayer() {
                wk.setWantsLayer(true);
            }
            let wk_layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            let sign = wk_pull_sign(wk);
            let xform = CaTransform3D::translation(0.0, sign * visual_y);

            let progress = ((visual_y - 10.0) / (PULL_TRIGGER_Y - 10.0)).clamp(0.0, 1.0);
            let crossed_threshold = progress >= 1.0 && !state.haptic_fired;
            if crossed_threshold {
                state.haptic_fired = true;
                fire_taptic_alignment_haptic();
            } else if progress < 0.85 {
                state.haptic_fired = false;
            }

            with_ca_actions_disabled(|| unsafe {
                if !wk_layer.is_null() {
                    let _: () = msg_send![
                        wk_layer,
                        removeAnimationForKey: ns_string!("kwrokPullTransform")
                    ];
                    let _: () = msg_send![wk_layer, setTransform: xform];
                }
                if let Some(ref spin) = state.spinner_layer {
                    let _: () =
                        msg_send![&**spin, removeAnimationForKey: ns_string!("kwrokPullSpin")];
                    let band_h = band.size.height;
                    let cy = (band_h - visual_y * 0.5).clamp(14.0, band_h - 12.0);
                    let _: () = msg_send![
                        &**spin,
                        setPosition: NSPoint::new(band.size.width * 0.5, cy)
                    ];
                    let spin_alpha = ((visual_y - 8.0) / 14.0).clamp(0.0, 1.0) as f32;
                    let _: () = msg_send![&**spin, setOpacity: spin_alpha];
                    let rot = CaTransform3D::rotation_z(-progress * 0.85);
                    let _: () = msg_send![&**spin, setTransform: rot];

                    for (i, spoke) in state.spokes.iter().enumerate() {
                        let spoke_op =
                            ((progress * (PULL_SPOKE_COUNT as f64) - (i as f64)).clamp(0.0, 1.0)
                                * 0.90) as f32;
                        let _: () = msg_send![&**spoke, setOpacity: spoke_op];
                    }

                    if crossed_threshold
                        && let Some(anim_cls) = AnyClass::get(c"CABasicAnimation")
                    {
                        let pop_opt: Option<Retained<AnyObject>> = msg_send![
                            anim_cls,
                            animationWithKeyPath: ns_string!("transform.scale")
                        ];
                        if let Some(pop) = pop_opt {
                            let from_s = NSNumber::numberWithDouble(1.22);
                            let to_s = NSNumber::numberWithDouble(1.0);
                            let _: () = msg_send![&*pop, setFromValue: &*from_s];
                            let _: () = msg_send![&*pop, setToValue: &*to_s];
                            let _: () = msg_send![&*pop, setDuration: 0.18f64];
                            let _: () = msg_send![&*pop, setRemovedOnCompletion: true];
                            let _: () = msg_send![
                                &**spin,
                                addAnimation: &*pop,
                                forKey: ns_string!("kwrokPullPop")
                            ];
                        }
                    }
                }
            });
        }

        fn trigger_pull_refresh(wk: &WKWebView, state: &mut PullRefreshState) {
            let from_y = state.visual_y;
            state.refreshing = true;
            state.pull_raw = 0.0;
            state.gesture_can_pull = false;
            state.visual_y = PULL_HOLD_Y;

            if let Some(parent) = unsafe { wk.superview() } {
                let band = pull_band_ns_rect(&parent, wk.frame());
                state.pull_view.setFrame(band);
                state.pull_view.setHidden(false);
                if let Some(ref spin) = state.spinner_layer {
                    let cy = (band.size.height - PULL_HOLD_Y * 0.5)
                        .clamp(14.0, band.size.height - 12.0);
                    with_ca_actions_disabled(|| unsafe {
                        let _: () = msg_send![
                            &**spin,
                            setPosition: NSPoint::new(band.size.width * 0.5, cy)
                        ];
                        let _: () = msg_send![&**spin, setOpacity: 1.0f32];
                        let _: () = msg_send![&**spin, setTransform: CaTransform3D::IDENTITY];
                        for (i, spoke) in state.spokes.iter().enumerate() {
                            let t = ((PULL_SPOKE_COUNT - 1 - i) as f32)
                                / ((PULL_SPOKE_COUNT - 1) as f32);
                            let _: () = msg_send![&**spoke, setOpacity: 0.18f32 + 0.82f32 * t];
                        }
                    });
                    if let Some(anim_cls) = AnyClass::get(c"CABasicAnimation") {
                        let rot_opt: Option<Retained<AnyObject>> = unsafe {
                            msg_send![
                                anim_cls,
                                animationWithKeyPath: ns_string!("transform.rotation.z")
                            ]
                        };
                        if let Some(rot_anim) = rot_opt {
                            let from_a = NSNumber::numberWithDouble(0.0);
                            let to_a = NSNumber::numberWithDouble(-std::f64::consts::TAU);
                            unsafe {
                                let _: () = msg_send![&*rot_anim, setFromValue: &*from_a];
                                let _: () = msg_send![&*rot_anim, setToValue: &*to_a];
                                let _: () = msg_send![&*rot_anim, setDuration: 0.82f64];
                                let _: () = msg_send![&*rot_anim, setRepeatCount: f32::INFINITY];
                                let _: () = msg_send![&*rot_anim, setRemovedOnCompletion: false];
                                let _: () = msg_send![
                                    &**spin,
                                    addAnimation: &*rot_anim,
                                    forKey: ns_string!("kwrokPullSpin")
                                ];
                            }
                        }
                    }
                }
            }
            animate_wk_pull_transform_spring(wk, from_y, PULL_HOLD_Y, None);
            unsafe {
                wk.reload();
            }
        }

        pub fn finish_pull_to_refresh(
            webview: &WebView,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
            immediate: bool,
        ) {
            if MainThreadMarker::new().is_none() {
                return;
            }
            let wk = webview.webview();
            finish_pull_to_refresh_wk(&wk, pull_refresh, immediate);
        }

        fn finish_pull_to_refresh_wk(
            wk: &WKWebView,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
            immediate: bool,
        ) {
            let prev_y = {
                let mut st = pull_refresh.borrow_mut();
                let had = st.is_engaged() || !st.pull_view.isHidden();
                let y = st.visual_y;
                st.pull_raw = 0.0;
                st.visual_y = 0.0;
                st.gesture_can_pull = false;
                st.haptic_fired = false;
                st.refreshing = false;
                if !had {
                    return;
                }
                if immediate {
                    with_ca_actions_disabled(|| unsafe {
                        if let Some(ref spin) = st.spinner_layer {
                            let _: () = msg_send![
                                &**spin,
                                removeAnimationForKey: ns_string!("kwrokPullSpin")
                            ];
                            let _: () = msg_send![&**spin, setOpacity: 0.0f32];
                        }
                    });
                    st.pull_view.setHidden(true);
                } else if let Some(ref spin) = st.spinner_layer {
                    with_ca_actions_disabled(|| unsafe {
                        let _: () = msg_send![
                            &**spin,
                            removeAnimationForKey: ns_string!("kwrokPullSpin")
                        ];
                        let _: () = msg_send![&**spin, setOpacity: 0.0f32];
                    });
                    if let Some(anim_cls) = AnyClass::get(c"CABasicAnimation") {
                        let fade_opt: Option<Retained<AnyObject>> = unsafe {
                            msg_send![anim_cls, animationWithKeyPath: ns_string!("opacity")]
                        };
                        if let Some(fade) = fade_opt {
                            let from_o = NSNumber::numberWithDouble(1.0);
                            let to_o = NSNumber::numberWithDouble(0.0);
                            unsafe {
                                let _: () = msg_send![&*fade, setFromValue: &*from_o];
                                let _: () = msg_send![&*fade, setToValue: &*to_o];
                                let _: () = msg_send![&*fade, setDuration: 0.18f64];
                                let _: () = msg_send![&*fade, setRemovedOnCompletion: true];
                                let _: () = msg_send![
                                    &**spin,
                                    addAnimation: &*fade,
                                    forKey: ns_string!("kwrokPullFade")
                                ];
                            }
                        }
                    }
                }
                y
            };
            if immediate || prev_y < 1.0 {
                let wk_layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
                if !wk_layer.is_null() {
                    with_ca_actions_disabled(|| unsafe {
                        let _: () = msg_send![
                            wk_layer,
                            removeAnimationForKey: ns_string!("kwrokPullTransform")
                        ];
                        let _: () = msg_send![wk_layer, setTransform: CaTransform3D::IDENTITY];
                    });
                }
                pull_refresh.borrow().pull_view.setHidden(true);
            } else {
                animate_wk_pull_transform_spring(wk, prev_y, 0.0, Some(pull_refresh.clone()));
            }
        }

        /// Install a fast-path AppKit `NSEvent` local monitor providing:
        /// 1. Native Safari 120fps trackpad pinch (`NSEventType::Magnify`) & two-finger double-tap
        ///    smart zoom (`NSEventType::SmartMagnify`) delegated directly to WebKit's UIProcess
        ///    `ViewGestureController` (NO imperative 120Hz `setMagnification:` IPC flood and NO
        ///    accidental sub-millimeter pinch jitter interrupting horizontal two-finger panning!),
        ///    while enforcing the strict `100%` floor and automatically disabling horizontal
        ///    back/forward swipe gestures while magnified (`magnification > 1.005`) so horizontal
        ///    panning stays 100% butter-smooth.
        /// 2. `⌘` / `⌃` + mouse scroll wheel zoom strictly floored at `100%` (`[100%, 250%]`),
        ///    with a ~2ns fast-path exit for normal scrolling (zero ObjC calls on horizontal/vertical pan!).
        /// 3. Native Safari 120Hz trackpad pull-to-refresh overscroll at top of page (`scrollY <= 1`)
        ///    with progressive 12-spoke Apple spinner, Force Touch haptic bump & `CASpringAnimation`.
        /// 4. Native macOS Edit chords (`⌘C`/`⌘V`/`⌘X`/`⌘A`/`⌘Z`/`⌘⇧Z`) dispatched cleanly into
        ///    focused `WKWebView` (since child `WryWebView::performKeyEquivalent:` returns `NO`).
        pub fn install_zoom_gesture_monitor(
            webview: &WebView,
            is_in_fullscreen: std::rc::Rc<Cell<bool>>,
            base_fit_scale: std::rc::Rc<Cell<f64>>,
            pull_refresh: std::rc::Rc<RefCell<PullRefreshState>>,
            on_event: WebViewEventCallback,
        ) -> Option<Retained<AnyObject>> {
            let wk = webview.webview();
            let weak_wk = objc2::rc::Weak::from_retained(&wk);
            let last_ui_sync: Cell<Option<Instant>> = Cell::new(None);
            let swallowing_inward_pinch: Cell<bool> = Cell::new(false);
            let mask = NSEventMask::Magnify
                | NSEventMask::SmartMagnify
                | NSEventMask::ScrollWheel
                | NSEventMask::KeyDown;
            let handler = RcBlock::new(move |ev_nn: NonNull<NSEvent>| -> *mut NSEvent {
                let ev_ptr = ev_nn.as_ptr();
                let ev = unsafe { &*ev_ptr };
                let ev_type = ev.r#type();

                // ULTRA-FAST PATH (~2ns): normal scrolling without modifiers exits immediately
                // unless we are at the top of the page on a live trackpad pull-to-refresh gesture!
                let mut is_pull_scroll = false;
                if ev_type == NSEventType::ScrollWheel {
                    let mods = ev.modifierFlags();
                    if !mods.contains(NSEventModifierFlags::Command)
                        && !mods.contains(NSEventModifierFlags::Control)
                    {
                        if !ev.hasPreciseScrollingDeltas() || !ev.momentumPhase().is_empty() {
                            return ev_ptr;
                        }
                        let st = pull_refresh.borrow();
                        let phase = ev.phase();
                        let active_or_can_start = st.pull_raw > 0.01
                            || st.gesture_can_pull
                            || (st.at_top
                                && !st.refreshing
                                && (phase.contains(NSEventPhase::Began)
                                    || phase.contains(NSEventPhase::MayBegin)));
                        if !active_or_can_start {
                            return ev_ptr;
                        }
                        is_pull_scroll = true;
                    }
                } else if ev_type == NSEventType::KeyDown {
                    let mods = ev.modifierFlags();
                    if !mods.contains(NSEventModifierFlags::Command)
                        || mods.contains(NSEventModifierFlags::Control)
                        || mods.contains(NSEventModifierFlags::Option)
                    {
                        return ev_ptr;
                    }
                }

                let Some(wk) = weak_wk.load() else {
                    return ev_ptr;
                };
                if wk.isHidden() {
                    return ev_ptr;
                }
                let Some(wk_win) = wk.window() else {
                    return ev_ptr;
                };
                if ev.windowNumber() != wk_win.windowNumber() {
                    return ev_ptr;
                }

                // Native macOS Edit actions (`⌘C`/`⌘V`/`⌘X`/`⌘A`/`⌘Z`/`⌘⇧Z`) inside focused WKWebView!
                if ev_type == NSEventType::KeyDown {
                    let Some(resp) = wk_win.firstResponder() else {
                        return ev_ptr;
                    };
                    let wk_view: &NSView = &wk;
                    let resp_ptr: *const objc2_app_kit::NSResponder = &*resp;
                    let wk_ptr: *const NSView = wk_view;
                    let wk_focused = resp_ptr.cast::<()>() == wk_ptr.cast::<()>()
                        || resp
                            .downcast_ref::<NSView>()
                            .is_some_and(|rv| rv.isDescendantOf(wk_view));
                    if !wk_focused {
                        return ev_ptr;
                    }
                    let Some(chars) = ev.charactersIgnoringModifiers() else {
                        return ev_ptr;
                    };
                    let key = chars.to_string().to_ascii_lowercase();
                    let shift = ev.modifierFlags().contains(NSEventModifierFlags::Shift);
                    let action_sel = match (key.as_str(), shift) {
                        ("c", false) => Some(sel!(copy:)),
                        ("v", false) => Some(sel!(paste:)),
                        ("x", false) => Some(sel!(cut:)),
                        ("a", false) => Some(sel!(selectAll:)),
                        ("z", false) => Some(sel!(undo:)),
                        ("z", true) => Some(sel!(redo:)),
                        _ => None,
                    };
                    if let Some(sel_cmd) = action_sel {
                        if let Some(mtm) = MainThreadMarker::new() {
                            let app = NSApplication::sharedApplication(mtm);
                            let sent: bool = unsafe {
                                msg_send![
                                    &*app,
                                    sendAction: sel_cmd,
                                    to: std::ptr::null::<AnyObject>(),
                                    from: wk_view
                                ]
                            };
                            if sent {
                                return std::ptr::null_mut();
                            }
                        }
                    }
                    return ev_ptr;
                }

                if is_in_fullscreen.get() {
                    return if matches!(
                        ev_type,
                        NSEventType::Magnify | NSEventType::SmartMagnify | NSEventType::ScrollWheel
                    ) {
                        std::ptr::null_mut()
                    } else {
                        ev_ptr
                    };
                }

                let loc_in_win = ev.locationInWindow();
                let loc_in_wk = wk.convertPoint_fromView(loc_in_win, None);
                let b = wk.bounds();
                let edge_w = edge_passthrough_width_for_x(wk.frame().origin.x);
                let inside = loc_in_wk.x >= b.origin.x + edge_w
                    && loc_in_wk.x <= b.origin.x + b.size.width
                    && loc_in_wk.y >= b.origin.y
                    && loc_in_wk.y <= b.origin.y + b.size.height;
                let active_pull_gesture = is_pull_scroll && pull_refresh.borrow().pull_raw > 0.01;
                if !inside && !active_pull_gesture {
                    return ev_ptr;
                }

                let fit = base_fit_scale.get().clamp(0.15, 3.5);
                let now = Instant::now();
                match ev_type {
                    NSEventType::Magnify => {
                        let mag_delta = ev.magnification();
                        let phase = ev.phase();
                        let began = phase.contains(NSEventPhase::Began);
                        let ended = phase.contains(NSEventPhase::Ended)
                            || phase.contains(NSEventPhase::Cancelled);
                        let cur_mag = unsafe { wk.magnification() };

                        if began {
                            swallowing_inward_pinch.set(false);
                        }
                        if swallowing_inward_pinch.get() {
                            if ended {
                                swallowing_inward_pinch.set(false);
                            }
                            return std::ptr::null_mut();
                        }
                        // Strict 100% floor for trackpad pinch: never shrink or rubber-band below 1:1!
                        if began && cur_mag <= 1.002 && mag_delta < -0.0005 {
                            swallowing_inward_pinch.set(true);
                            return std::ptr::null_mut();
                        }
                        // Disable horizontal back/forward swipe gestures while magnified so
                        // two-finger left/right panning runs 100% in WebKit's GPU scrolling tree!
                        if cur_mag > 1.005 || mag_delta > 0.001 {
                            unsafe {
                                if wk.allowsBackForwardNavigationGestures() {
                                    wk.setAllowsBackForwardNavigationGestures(false);
                                }
                            }
                        }
                        if ended {
                            on_event(WebViewEvent::MagnificationSettleRequested);
                        }
                        // Pass intact to Apple WebKit's native UIProcess ViewGestureController!
                        ev_ptr
                    }
                    NSEventType::SmartMagnify => {
                        let cur_mag = unsafe { wk.magnification() };
                        if cur_mag <= 1.005 {
                            unsafe {
                                wk.setAllowsBackForwardNavigationGestures(false);
                            }
                        }
                        on_event(WebViewEvent::MagnificationSettleRequested);
                        // Pass intact to Apple WebKit's native smart-column zoom!
                        ev_ptr
                    }
                    NSEventType::ScrollWheel if is_pull_scroll => {
                        let cur_mag = unsafe { wk.magnification() };
                        if cur_mag > 1.005 {
                            return ev_ptr;
                        }
                        let phase = ev.phase();
                        let dy = ev.scrollingDeltaY();
                        let dx = ev.scrollingDeltaX();
                        let ended = phase.contains(NSEventPhase::Ended)
                            || phase.contains(NSEventPhase::Cancelled);

                        if phase.contains(NSEventPhase::Began)
                            || phase.contains(NSEventPhase::MayBegin)
                        {
                            let mut st = pull_refresh.borrow_mut();
                            st.gesture_can_pull = st.at_top
                                && !st.refreshing
                                && !st.inner_scrolled_recently(now);
                            if !st.gesture_can_pull {
                                return ev_ptr;
                            }
                        }

                        if ended {
                            let (was_pulling, armed) = {
                                let mut st = pull_refresh.borrow_mut();
                                st.gesture_can_pull = false;
                                let pulling = st.pull_raw > 0.01 || st.visual_y > 0.5;
                                let ok = pulling
                                    && !phase.contains(NSEventPhase::Cancelled)
                                    && st.visual_y >= PULL_TRIGGER_Y;
                                (pulling, ok)
                            };
                            if was_pulling {
                                if armed {
                                    {
                                        let mut st = pull_refresh.borrow_mut();
                                        trigger_pull_refresh(&wk, &mut st);
                                    }
                                    on_event(WebViewEvent::PullToRefreshTriggered);
                                } else {
                                    finish_pull_to_refresh_wk(&wk, &pull_refresh, false);
                                }
                                return std::ptr::null_mut();
                            }
                            return ev_ptr;
                        }

                        let mut st = pull_refresh.borrow_mut();
                        if st.refreshing || st.inner_scrolled_recently(now) {
                            st.gesture_can_pull = false;
                            return ev_ptr;
                        }
                        if st.pull_raw <= 0.01 {
                            if !st.gesture_can_pull || !st.at_top {
                                return ev_ptr;
                            }
                            // Horizontal swipe back/forward or scrolling down into the page: pass straight through!
                            if dy <= 0.05 || dy.abs() < dx.abs() * 1.25 {
                                if dy < -0.5 || dx.abs() > 4.0 {
                                    st.gesture_can_pull = false;
                                }
                                return ev_ptr;
                            }
                        }
                        let next_raw = (st.pull_raw + dy).max(0.0);
                        st.pull_raw = next_raw;
                        if next_raw <= 0.01 {
                            drop(st);
                            finish_pull_to_refresh_wk(&wk, &pull_refresh, true);
                            return ev_ptr;
                        }
                        update_pull_visuals(&wk, &mut st);
                        std::ptr::null_mut()
                    }
                    NSEventType::ScrollWheel => {
                        if !ev.momentumPhase().is_empty() {
                            return std::ptr::null_mut();
                        }
                        let precise = ev.hasPreciseScrollingDeltas();
                        let raw_dy = if precise {
                            ev.scrollingDeltaY()
                        } else {
                            let d = ev.deltaY();
                            if d.abs() > 0.0001 {
                                d
                            } else {
                                ev.scrollingDeltaY()
                            }
                        };
                        let physical_up = if ev.isDirectionInvertedFromDevice() {
                            -raw_dy
                        } else {
                            raw_dy
                        };
                        if physical_up.is_finite() && physical_up.abs() > 0.0005 {
                            let factor = if precise {
                                (1.0 + physical_up * 0.0055).clamp(0.84, 1.18)
                            } else {
                                (1.0 + physical_up.signum()
                                    * (physical_up.abs().clamp(0.7, 2.5) * 0.09))
                                    .clamp(0.80, 1.25)
                            };
                            let cur_pz = unsafe { wk.pageZoom() };
                            let cur_mag = unsafe { wk.magnification() };
                            let cur_user = ((cur_pz * cur_mag) / fit).clamp(0.4, 2.5);
                            let next_mag_opt = if factor < 1.0 {
                                // Mouse & trackpad NEVER shrink below 100% (`1.0`)!
                                if cur_mag <= 1.001 {
                                    None
                                } else {
                                    let next_mag = (cur_mag * factor).clamp(1.0, 2.5);
                                    unsafe {
                                        wk.setMagnification_centeredAtPoint(next_mag, loc_in_wk);
                                    }
                                    Some(next_mag)
                                }
                            } else if cur_user < 0.999 {
                                let next_user = (cur_user * factor).clamp(cur_user, 1.0);
                                unsafe {
                                    wk.setPageZoom((fit * next_user).clamp(0.15, 3.5));
                                }
                                Some(1.0)
                            } else {
                                let next_mag = (cur_mag * factor).clamp(1.0, 2.5);
                                unsafe {
                                    wk.setMagnification_centeredAtPoint(next_mag, loc_in_wk);
                                }
                                Some(next_mag)
                            };
                            if let Some(next_mag) = next_mag_opt {
                                sync_back_forward_gesture_for_mag(&wk, false);
                                let should_sync = last_ui_sync.get().is_none_or(|t| {
                                    now.saturating_duration_since(t).as_millis() >= 140
                                });
                                if should_sync || (next_mag - 1.0).abs() < 0.002 {
                                    last_ui_sync.set(Some(now));
                                    on_event(WebViewEvent::MagnificationSynced(next_mag));
                                }
                            }
                        }
                        std::ptr::null_mut()
                    }
                    _ => ev_ptr,
                }
            });
            unsafe {
                msg_send![
                    objc2::class!(NSEvent),
                    addLocalMonitorForEventsMatchingMask: mask,
                    handler: &*handler
                ]
            }
        }

        pub fn install_progress_observer(
            mtm: MainThreadMarker,
            webview: &WebView,
            on_event: WebViewEventCallback,
        ) -> Retained<KwrokProgressObserver> {
            let wk = webview.webview();
            let alloc = mtm
                .alloc::<KwrokProgressObserver>()
                .set_ivars(KwrokProgressObserverIvars {
                    on_event,
                    last_progress: Cell::new(0.0),
                    registered: Cell::new(false),
                });
            let observer: Retained<KwrokProgressObserver> =
                unsafe { msg_send![super(alloc), init] };
            unsafe {
                let _: () = msg_send![
                    &*wk,
                    addObserver: &*observer,
                    forKeyPath: ns_string!("estimatedProgress"),
                    options: 0usize,
                    context: std::ptr::null_mut::<std::ffi::c_void>()
                ];
            }
            observer.ivars().registered.set(true);
            observer
        }

        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub(super) struct CaTransform3D {
            pub m11: f64,
            pub m12: f64,
            pub m13: f64,
            pub m14: f64,
            pub m21: f64,
            pub m22: f64,
            pub m23: f64,
            pub m24: f64,
            pub m31: f64,
            pub m32: f64,
            pub m33: f64,
            pub m34: f64,
            pub m41: f64,
            pub m42: f64,
            pub m43: f64,
            pub m44: f64,
        }

        impl CaTransform3D {
            pub const IDENTITY: Self = Self {
                m11: 1.0,
                m12: 0.0,
                m13: 0.0,
                m14: 0.0,
                m21: 0.0,
                m22: 1.0,
                m23: 0.0,
                m24: 0.0,
                m31: 0.0,
                m32: 0.0,
                m33: 1.0,
                m34: 0.0,
                m41: 0.0,
                m42: 0.0,
                m43: 0.0,
                m44: 1.0,
            };

            pub fn translation(tx: f64, ty: f64) -> Self {
                Self {
                    m41: tx,
                    m42: ty,
                    ..Self::IDENTITY
                }
            }

            pub fn rotation_z(radians: f64) -> Self {
                let c = radians.cos();
                let s = radians.sin();
                Self {
                    m11: c,
                    m12: s,
                    m21: -s,
                    m22: c,
                    ..Self::IDENTITY
                }
            }
        }

        unsafe impl Encode for CaTransform3D {
            const ENCODING: Encoding = Encoding::Struct("CATransform3D", &[f64::ENCODING; 16]);
        }

        unsafe impl RefEncode for CaTransform3D {
            const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
        }

        pub(super) fn compute_rect_transition_transform(
            from: NSRect,
            to: NSRect,
            anchor: NSPoint,
        ) -> CaTransform3D {
            let sx = (from.size.width / to.size.width.max(1.0)).clamp(0.08, 12.0);
            let sy = (from.size.height / to.size.height.max(1.0)).clamp(0.08, 12.0);
            let tx = (from.origin.x - to.origin.x) + anchor.x * (from.size.width - to.size.width);
            let ty =
                (from.origin.y - to.origin.y) + anchor.y * (from.size.height - to.size.height);
            CaTransform3D {
                m11: sx,
                m12: 0.0,
                m13: 0.0,
                m14: 0.0,
                m21: 0.0,
                m22: sy,
                m23: 0.0,
                m24: 0.0,
                m31: 0.0,
                m32: 0.0,
                m33: 1.0,
                m34: 0.0,
                m41: tx,
                m42: ty,
                m43: 0.0,
                m44: 1.0,
            }
        }

        fn with_ca_actions_disabled<R>(f: impl FnOnce() -> R) -> R {
            if let Some(catx) = AnyClass::get(c"CATransaction") {
                unsafe {
                    let _: () = msg_send![catx, begin];
                    let _: () = msg_send![catx, setDisableActions: true];
                }
                let res = f();
                unsafe {
                    let _: () = msg_send![catx, commit];
                }
                res
            } else {
                f()
            }
        }

        fn read_wk_layer_frame(wk: &WKWebView, prefer_presentation: bool) -> NSRect {
            let fallback = wk.frame();
            let layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            if layer.is_null() {
                return fallback;
            }
            if prefer_presentation {
                let active_anim: *mut AnyObject = unsafe {
                    msg_send![layer, animationForKey: ns_string!("kwrokFsTransform")]
                };
                if !active_anim.is_null() {
                    let pres: *mut AnyObject = unsafe { msg_send![layer, presentationLayer] };
                    if !pres.is_null() {
                        let pf: NSRect = unsafe { msg_send![pres, frame] };
                        if pf.size.width >= 16.0 && pf.size.height >= 16.0 {
                            return pf;
                        }
                    }
                }
            }
            let lf: NSRect = unsafe { msg_send![layer, frame] };
            if lf.size.width >= 1.0 && lf.size.height >= 1.0 {
                lf
            } else {
                fallback
            }
        }

        fn compute_fullscreen_origin_frame(
            parent: &NSView,
            dock_frame: NSRect,
            target_frame: NSRect,
            origin_rect: Option<LogicalRect>,
            page_zoom: f64,
        ) -> NSRect {
            let Some(orig) = origin_rect else {
                return dock_frame;
            };
            if !orig.x.is_finite()
                || !orig.y.is_finite()
                || !orig.width.is_finite()
                || !orig.height.is_finite()
            {
                return dock_frame;
            }
            let z = if page_zoom.is_finite() {
                page_zoom.clamp(0.25, 3.0)
            } else {
                1.0
            };
            let mut vw = f64::from(orig.width) * z;
            let mut vh = f64::from(orig.height) * z;
            if vw < 96.0 || vh < 54.0 {
                return dock_frame;
            }
            let mut vx = dock_frame.origin.x + f64::from(orig.x) * z;
            let mut vy = if parent.isFlipped() {
                dock_frame.origin.y + f64::from(orig.y) * z
            } else {
                dock_frame.origin.y + dock_frame.size.height - f64::from(orig.y) * z - vh
            };
            let dock_right = dock_frame.origin.x + dock_frame.size.width;
            let dock_top = dock_frame.origin.y + dock_frame.size.height;
            if vx + vw < dock_frame.origin.x + 24.0
                || vx > dock_right - 24.0
                || vy + vh < dock_frame.origin.y + 24.0
                || vy > dock_top - 24.0
            {
                return dock_frame;
            }
            // Gently soften extreme aspect mismatch so portrait/ultra-wide boxes expand without squish.
            let target_w = target_frame.size.width.max(1.0);
            let target_h = target_frame.size.height.max(1.0);
            let sx = vw / target_w;
            let sy = vh / target_h;
            let max_ratio = 1.38;
            if sy > 0.001 && sx / sy > max_ratio {
                let desired_h = (vw / (target_w / target_h)) / max_ratio;
                let dh = desired_h - vh;
                vy -= dh * 0.5;
                vh = desired_h;
            } else if sx > 0.001 && sy / sx > max_ratio {
                let desired_w = (vh * (target_w / target_h)) / max_ratio;
                let dw = desired_w - vw;
                vx -= dw * 0.5;
                vw = desired_w;
            }
            NSRect::new(NSPoint::new(vx, vy), NSSize::new(vw, vh))
        }

        fn cancel_wk_layer_rect_transition(wk: &WKWebView) {
            let layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            if layer.is_null() {
                return;
            }
            unsafe {
                let _: () = msg_send![layer, removeAnimationForKey: ns_string!("kwrokFsTransform")];
                let _: () = msg_send![layer, removeAnimationForKey: ns_string!("kwrokFsRadius")];
            }
        }

        /// Runs a 120Hz WindowServer GPU Core Animation spring + corner-radius glide on
        /// `WKWebView`'s layer so entering/exiting video fullscreen expands out of the player box
        /// into the full Kwork window and shrinks smoothly back into the docked pane with 0.0ms CPU
        /// overhead, `kCAFillModeBackwards` zero-flash Frame 0, and an optional completion callback.
        fn animate_wk_layer_rect_transition(
            wk: &WKWebView,
            from_frame: NSRect,
            to_frame: NSRect,
            entering: bool,
            on_complete: Option<Box<dyn Fn() + 'static>>,
        ) {
            if from_frame.size.width < 16.0
                || from_frame.size.height < 16.0
                || to_frame.size.width < 16.0
                || to_frame.size.height < 16.0
            {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            }
            let delta = (from_frame.origin.x - to_frame.origin.x).abs()
                + (from_frame.origin.y - to_frame.origin.y).abs()
                + (from_frame.size.width - to_frame.size.width).abs()
                + (from_frame.size.height - to_frame.size.height).abs();
            if delta < 4.0 {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            }
            if !wk.wantsLayer() {
                wk.setWantsLayer(true);
            }
            let layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            if layer.is_null() {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            }
            let (Some(basic_cls), Some(ns_val_cls)) =
                (AnyClass::get(c"CABasicAnimation"), AnyClass::get(c"NSValue"))
            else {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            };
            let has_xform_val: bool = unsafe {
                msg_send![ns_val_cls, respondsToSelector: sel!(valueWithCATransform3D:)]
            };
            if !has_xform_val {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            }
            let anchor: NSPoint = unsafe { msg_send![layer, anchorPoint] };
            let from_xform = compute_rect_transition_transform(from_frame, to_frame, anchor);
            let from_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![ns_val_cls, valueWithCATransform3D: from_xform] };
            let to_val: Option<Retained<AnyObject>> = unsafe {
                msg_send![ns_val_cls, valueWithCATransform3D: CaTransform3D::IDENTITY]
            };
            let (Some(from_val), Some(to_val)) = (from_val, to_val) else {
                if let Some(cb) = on_complete {
                    cb();
                }
                return;
            };
            let timing: Option<Retained<AnyObject>> =
                AnyClass::get(c"CAMediaTimingFunction").and_then(|tf_cls| unsafe {
                    let sel = objc2::runtime::Sel::register(c"functionWithControlPoints::::");
                    let raw: *mut AnyObject = objc2::runtime::MessageReceiver::send_message(
                        tf_cls,
                        sel,
                        (0.22f32, 1.0f32, 0.36f32, 1.0f32),
                    );
                    Retained::retain(raw)
                });
            let fallback_dur: f64 = if entering { 0.30 } else { 0.25 };

            let xform_anim: Option<(Retained<AnyObject>, f64)> =
                if let Some(spring_cls) = AnyClass::get(c"CASpringAnimation") {
                    let a: Option<Retained<AnyObject>> = unsafe {
                        msg_send![spring_cls, animationWithKeyPath: ns_string!("transform")]
                    };
                    a.map(|anim| {
                        let dur = unsafe {
                            let _: () = msg_send![&*anim, setMass: 1.0f64];
                            let _: () = msg_send![
                                &*anim,
                                setStiffness: if entering { 260.0f64 } else { 310.0f64 }
                            ];
                            let _: () = msg_send![
                                &*anim,
                                setDamping: if entering { 29.0f64 } else { 32.0f64 }
                            ];
                            let _: () = msg_send![&*anim, setInitialVelocity: 0.0f64];
                            let _: () = msg_send![&*anim, setFromValue: &*from_val];
                            let _: () = msg_send![&*anim, setToValue: &*to_val];
                            let _: () =
                                msg_send![&*anim, setFillMode: ns_string!("backwards")];
                            let settling: f64 = msg_send![&*anim, settlingDuration];
                            let d = settling.clamp(0.22, 0.36);
                            let _: () = msg_send![&*anim, setDuration: d];
                            let _: () = msg_send![&*anim, setRemovedOnCompletion: true];
                            d
                        };
                        (anim, dur)
                    })
                } else {
                    let a: Option<Retained<AnyObject>> = unsafe {
                        msg_send![basic_cls, animationWithKeyPath: ns_string!("transform")]
                    };
                    a.map(|anim| {
                        unsafe {
                            let _: () = msg_send![&*anim, setFromValue: &*from_val];
                            let _: () = msg_send![&*anim, setToValue: &*to_val];
                            let _: () = msg_send![&*anim, setDuration: fallback_dur];
                            let _: () =
                                msg_send![&*anim, setFillMode: ns_string!("backwards")];
                            if let Some(ref tf) = timing {
                                let _: () = msg_send![&*anim, setTimingFunction: &**tf];
                            }
                            let _: () = msg_send![&*anim, setRemovedOnCompletion: true];
                        }
                        (anim, fallback_dur)
                    })
                };

            let radius_dur = xform_anim.as_ref().map_or(fallback_dur, |(_, d)| *d);
            if let Some(catx) = AnyClass::get(c"CATransaction") {
                unsafe {
                    let _: () = msg_send![catx, begin];
                    let _: () = msg_send![catx, setDisableActions: true];
                    if let Some(cb) = on_complete {
                        let block = RcBlock::new(move || {
                            cb();
                        });
                        let _: () = msg_send![catx, setCompletionBlock: &*block];
                    }
                    let _: () =
                        msg_send![layer, removeAnimationForKey: ns_string!("kwrokFsTransform")];
                    let _: () =
                        msg_send![layer, removeAnimationForKey: ns_string!("kwrokFsRadius")];
                    let _: () = msg_send![layer, setTransform: CaTransform3D::IDENTITY];
                    if let Some((ref anim, _)) = xform_anim {
                        let _: () = msg_send![
                            layer,
                            addAnimation: &**anim,
                            forKey: ns_string!("kwrokFsTransform")
                        ];
                    }
                    let radius_anim: Option<Retained<AnyObject>> = msg_send![
                        basic_cls,
                        animationWithKeyPath: ns_string!("cornerRadius")
                    ];
                    if let Some(r_anim) = radius_anim {
                        let from_r = NSNumber::numberWithDouble(if entering { 12.0 } else { 8.0 });
                        let to_r = NSNumber::numberWithDouble(0.0);
                        let _: () = msg_send![&*r_anim, setFromValue: &*from_r];
                        let _: () = msg_send![&*r_anim, setToValue: &*to_r];
                        let _: () = msg_send![&*r_anim, setDuration: radius_dur];
                        let _: () = msg_send![&*r_anim, setFillMode: ns_string!("backwards")];
                        if let Some(ref tf) = timing {
                            let _: () = msg_send![&*r_anim, setTimingFunction: &**tf];
                        }
                        let _: () = msg_send![&*r_anim, setRemovedOnCompletion: true];
                        let _: () = msg_send![
                            layer,
                            addAnimation: &*r_anim,
                            forKey: ns_string!("kwrokFsRadius")
                        ];
                    }
                    let _: () = msg_send![catx, commit];
                }
            } else if let Some(cb) = on_complete {
                cb();
            }
        }

        fn sync_slide_clip_mask(
            wk: &WKWebView,
            mask_slot: &RefCell<Option<Retained<AnyObject>>>,
            clip_rect: Option<(f64, f64)>,
        ) {
            let layer: *mut AnyObject = unsafe { msg_send![wk, layer] };
            if layer.is_null() {
                return;
            }
            let Some((clip_w, clip_h)) = clip_rect else {
                if mask_slot.borrow().is_some() {
                    with_ca_actions_disabled(|| unsafe {
                        let nil: *mut AnyObject = std::ptr::null_mut();
                        let _: () = msg_send![layer, setMask: nil];
                    });
                    *mask_slot.borrow_mut() = None;
                }
                return;
            };
            let mut slot = mask_slot.borrow_mut();
            let mask = if let Some(ref existing) = *slot {
                existing.clone()
            } else {
                let Some(layer_cls) = AnyClass::get(c"CALayer") else {
                    return;
                };
                let created: Option<Retained<AnyObject>> = unsafe { msg_send![layer_cls, new] };
                let Some(created) = created else {
                    return;
                };
                let black = NSColor::blackColor();
                let cg_color: *mut std::ffi::c_void = unsafe { msg_send![&*black, CGColor] };
                if !cg_color.is_null() {
                    unsafe {
                        let _: () = msg_send![&*created, setBackgroundColor: cg_color];
                    }
                }
                *slot = Some(created.clone());
                created
            };
            let frame = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(clip_w.max(1.0), clip_h.max(1.0)),
            );
            with_ca_actions_disabled(|| unsafe {
                let _: () = msg_send![&*mask, setFrame: frame];
                let cur_mask: *mut AnyObject = msg_send![layer, mask];
                let desired_ptr = Retained::as_ptr(&mask).cast_mut();
                if cur_mask != desired_ptr {
                    let _: () = msg_send![layer, setMask: desired_ptr];
                }
            });
        }

        pub(crate) fn compute_fullscreen_target_ns_rect(
            parent_bounds: NSRect,
            left_inset: f64,
        ) -> NSRect {
            let inset = if left_inset.is_finite() {
                left_inset.clamp(0.0, (parent_bounds.size.width - 1.0).max(0.0))
            } else {
                0.0
            };
            NSRect::new(
                NSPoint::new(parent_bounds.origin.x + inset, parent_bounds.origin.y),
                NSSize::new(
                    (parent_bounds.size.width - inset).max(1.0),
                    parent_bounds.size.height.max(1.0),
                ),
            )
        }

        pub fn apply_fullscreen_immediate(
            webview: &WebView,
            edge: &KwrokEdgePassthroughView,
            slide_mask_layer: &RefCell<Option<Retained<AnyObject>>>,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
            active: bool,
            was_fullscreen: bool,
            origin_rect: Option<LogicalRect>,
            left_inset: f64,
        ) {
            if MainThreadMarker::new().is_none() {
                return;
            }
            let wk = webview.webview();
            let desired_mask = if active {
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable
            } else {
                NSAutoresizingMaskOptions::ViewNotSizable
            };
            if wk.autoresizingMask() != desired_mask {
                wk.setAutoresizingMask(desired_mask);
            }
            let safe_inset = if left_inset.is_finite() {
                left_inset.max(0.0)
            } else {
                0.0
            };
            if let Some(win) = wk.window() {
                set_window_traffic_lights_hidden(&win, active && safe_inset < 1.0);
            }
            if active {
                finish_pull_to_refresh_wk(&wk, pull_refresh, true);
                sync_slide_clip_mask(&wk, slide_mask_layer, None);
                let cur_page_zoom = unsafe { wk.pageZoom() };
                unsafe {
                    if wk.magnification() > 1.002 {
                        wk.setMagnification(1.0);
                    }
                    if (cur_page_zoom - 1.0).abs() > 0.002 {
                        wk.setPageZoom(1.0);
                    }
                    if wk.allowsBackForwardNavigationGestures() {
                        wk.setAllowsBackForwardNavigationGestures(false);
                    }
                }
                if let Some(parent) = unsafe { wk.superview() } {
                    let should_animate = !was_fullscreen && !wk.isHidden();
                    let dock_frame = if should_animate {
                        read_wk_layer_frame(&wk, true)
                    } else {
                        wk.frame()
                    };
                    let target = compute_fullscreen_target_ns_rect(parent.bounds(), safe_inset);
                    with_ca_actions_disabled(|| {
                        wk.setFrame(target);
                    });
                    if should_animate {
                        let to_frame = read_wk_layer_frame(&wk, false);
                        let from_frame = compute_fullscreen_origin_frame(
                            &parent,
                            dock_frame,
                            to_frame,
                            origin_rect,
                            cur_page_zoom,
                        );
                        animate_wk_layer_rect_transition(&wk, from_frame, to_frame, true, None);
                    }
                }
                edge.setHidden(true);
                safe_eval_fire_and_forget(
                    webview,
                    "if (window.__kwrokOnHostFullscreenApplied) { window.__kwrokOnHostFullscreenApplied(true); }",
                );
            } else {
                sync_back_forward_gesture_for_mag(&wk, false);
            }
        }

        pub fn install_navigation_proxy(
            mtm: MainThreadMarker,
            webview: &WebView,
            on_event: WebViewEventCallback,
        ) -> Retained<KwrokNavDelegateProxy> {
            let wk = webview.webview();
            // Disable AppKit automatic subview resizing (`ViewMinYMargin` set by `wry`) so GPUI owns
            // 100% deterministic pixel-exact positioning across live window stretching & zoom.
            wk.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
            unsafe {
                // Enable Safari-grade 120fps CoreAnimation GPU compositor magnification, panning & link previews!
                wk.setAllowsMagnification(true);
                wk.setAllowsLinkPreview(true);
                // Keep `about:blank` transparent while initial provisional navigation connects so
                // Dark Mode never flashes blinding `#FFFFFF` white; `did_commit` enables `drawsBackground`
                // as soon as real document bytes arrive.
                let no = NSNumber::numberWithBool(false);
                wk.setValue_forKey(Some(&no), ns_string!("drawsBackground"));
                // Allow local `file://` bundles (e.g. `dist/index.html` with `<script type="module">` or
                // `fetch('./data.json')`) to read sibling assets inside the directory granted to
                // `loadFileURL_allowingReadAccessToURL`.
                let prefs = wk.configuration().preferences();
                let yes = NSNumber::numberWithBool(true);
                prefs.setValue_forKey(Some(&yes), ns_string!("allowFileAccessFromFileURLs"));
                prefs.setJavaScriptCanOpenWindowsAutomatically(true);
                // Disable WebKit's OS-Space `WKFullScreenWindowController` (`wry` sets it to true)
                // so video fullscreen stays 100% inside Kwork's window (`IN_WINDOW_FULLSCREEN_JS`)!
                prefs.setElementFullscreenEnabled(false);
                prefs.setValue_forKey(Some(&no), ns_string!("fullScreenEnabled"));
            }
            let dl_alloc = mtm
                .alloc::<KwrokDownloadDelegate>()
                .set_ivars(KwrokDownloadDelegateIvars {
                    on_event: on_event.clone(),
                    active_paths: RefCell::new(HashMap::new()),
                });
            let download_delegate: Retained<KwrokDownloadDelegate> =
                unsafe { msg_send![super(dl_alloc), init] };
            let orig = unsafe { wk.navigationDelegate() };
            let alloc = mtm
                .alloc::<KwrokNavDelegateProxy>()
                .set_ivars(KwrokNavDelegateIvars {
                    orig,
                    download_delegate,
                    on_event,
                    last_ats_upgraded_url: RefCell::new(None),
                    last_crash_reload: Cell::new(None),
                });
            let proxy: Retained<KwrokNavDelegateProxy> = unsafe { msg_send![super(alloc), init] };
            unsafe {
                wk.setNavigationDelegate(Some(ProtocolObject::from_ref(&*proxy)));
            }
            proxy
        }

        pub fn install_ui_proxy(
            mtm: MainThreadMarker,
            webview: &WebView,
            on_event: WebViewEventCallback,
        ) -> Retained<KwrokUIDelegateProxy> {
            let wk = webview.webview();
            let orig = unsafe { wk.UIDelegate() };
            let alloc = mtm
                .alloc::<KwrokUIDelegateProxy>()
                .set_ivars(KwrokUIDelegateIvars {
                    orig,
                    on_event,
                    popup_window_start: Cell::new(None),
                    popups_in_window: Cell::new(0),
                });
            let proxy: Retained<KwrokUIDelegateProxy> = unsafe { msg_send![super(alloc), init] };
            unsafe {
                wk.setUIDelegate(Some(ProtocolObject::from_ref(&*proxy)));
            }
            proxy
        }

        pub fn install_ipc_handler(
            mtm: MainThreadMarker,
            webview: &WebView,
            pull_refresh: std::rc::Rc<RefCell<PullRefreshState>>,
            on_event: WebViewEventCallback,
        ) -> Retained<KwrokScriptMessageHandler> {
            let wk = webview.webview();
            let alloc = mtm
                .alloc::<KwrokScriptMessageHandler>()
                .set_ivars(KwrokScriptMessageIvars {
                    on_event,
                    pull_refresh: Some(pull_refresh),
                });
            let handler: Retained<KwrokScriptMessageHandler> =
                unsafe { msg_send![super(alloc), init] };
            unsafe {
                let ucc = wk.configuration().userContentController();
                ucc.removeScriptMessageHandlerForName(ns_string!("kwrokIpc"));
                ucc.addScriptMessageHandler_name(
                    ProtocolObject::from_ref(&*handler),
                    ns_string!("kwrokIpc"),
                );
            }
            handler
        }

        pub fn safe_set_device_emulation(
            webview: &WebView,
            _mode: super::WebDeviceEmulation,
            user_agent: &str,
        ) {
            if MainThreadMarker::new().is_none() {
                return;
            }
            let wk = webview.webview();
            let ua_ns = NSString::from_str(user_agent);
            unsafe {
                wk.setCustomUserAgent(Some(&ua_ns));
            }
        }

        pub fn sync_under_page_bg(
            webview: &WebView,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
            dark: bool,
        ) {
            {
                let mut st = pull_refresh.borrow_mut();
                if st.dark != dark {
                    st.dark = dark;
                    apply_pull_theme_colors(&st);
                }
            }
            let wk = webview.webview();
            unsafe {
                if let Some(app_cls) = AnyClass::get(c"NSAppearance") {
                    let name = if dark {
                        ns_string!("NSAppearanceNameDarkAqua")
                    } else {
                        ns_string!("NSAppearanceNameAqua")
                    };
                    let appearance: Option<Retained<AnyObject>> =
                        msg_send![app_cls, appearanceNamed: name];
                    if let Some(app) = appearance {
                        let _: () = msg_send![&*wk, setAppearance: &*app];
                    }
                }
                if wk.respondsToSelector(sel!(setUnderPageBackgroundColor:)) {
                    let color = if dark {
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.078, 0.086, 0.102, 1.0)
                    } else {
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.980, 0.982, 0.988, 1.0)
                    };
                    wk.setUnderPageBackgroundColor(Some(&color));
                }
            }
        }

        pub fn safe_load_url(webview: &WebView, url: &str) -> Result<(), String> {
            let wk = webview.webview();
            if url.starts_with("file://")
                && let Ok(parsed) = url::Url::parse(url)
                && let Ok(file_path) = parsed.to_file_path()
            {
                let file_str = file_path.to_string_lossy();
                let read_dir = file_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("/"))
                    .to_string_lossy();
                let file_ns = NSURL::fileURLWithPath(&NSString::from_str(&file_str));
                let dir_ns = NSURL::fileURLWithPath(&NSString::from_str(&read_dir));
                unsafe {
                    wk.loadFileURL_allowingReadAccessToURL(&file_ns, &dir_ns);
                }
                return Ok(());
            }
            let ns_str = NSString::from_str(url);
            let Some(ns_url) = NSURL::URLWithString(&ns_str) else {
                return Err(format!("系统无法解析该网址：{url}"));
            };
            let req = NSURLRequest::requestWithURL(&ns_url);
            unsafe {
                wk.loadRequest(&req);
            }
            Ok(())
        }

        fn target_ns_rect(parent: &NSView, rect: LogicalRect) -> NSRect {
            let x = f64::from(rect.x);
            let y = f64::from(rect.y);
            let w = f64::from(rect.width.max(1.0));
            let h = f64::from(rect.height.max(1.0));
            let origin_y = if parent.isFlipped() {
                y
            } else {
                parent.bounds().size.height - y - h
            };
            NSRect::new(NSPoint::new(x, origin_y), NSSize::new(w, h))
        }

        pub fn safe_set_bounds(
            webview: &WebView,
            edge: &KwrokEdgePassthroughView,
            rect: LogicalRect,
        ) {
            let wk = webview.webview();
            let Some(parent) = (unsafe { wk.superview() }) else {
                return;
            };
            let target = target_ns_rect(&parent, rect);
            wk.setFrame(target);
            edge.setFrame(edge_ns_rect(target));
        }

        pub fn safe_set_visible(
            webview: &WebView,
            edge: &KwrokEdgePassthroughView,
            visible: bool,
        ) {
            let wk = webview.webview();
            if !visible && is_webview_focused(webview) {
                let _ = webview.focus_parent();
            }
            wk.setHidden(!visible);
            edge.setHidden(!visible);
        }

        pub fn is_webview_visible(webview: &WebView) -> bool {
            !webview.webview().isHidden()
        }

        pub fn read_native_bounds(webview: &WebView) -> Option<LogicalRect> {
            let wk = webview.webview();
            let parent = unsafe { wk.superview() }?;
            let f = wk.frame();
            let y = if parent.isFlipped() {
                f.origin.y
            } else {
                parent.bounds().size.height - f.origin.y - f.size.height
            };
            Some(LogicalRect {
                x: f.origin.x as f32,
                y: y as f32,
                width: f.size.width as f32,
                height: f.size.height as f32,
            })
        }

        pub fn parent_handles_hit_at(webview: &WebView, x: f32, y: f32) -> bool {
            let wk = webview.webview();
            let Some(parent) = (unsafe { wk.superview() }) else {
                return true;
            };
            let pt_y = if parent.isFlipped() {
                f64::from(y)
            } else {
                parent.bounds().size.height - f64::from(y)
            };
            let pt_in_parent = NSPoint::new(f64::from(x), pt_y);
            let pt_for_parent = if let Some(super_p) = unsafe { parent.superview() } {
                parent.convertPoint_toView(pt_in_parent, Some(&super_p))
            } else {
                pt_in_parent
            };
            let hit: *mut NSView = unsafe { msg_send![&*parent, hitTest: pt_for_parent] };
            let parent_ptr: *const NSView = &*parent;
            !hit.is_null() && std::ptr::eq(hit.cast_const(), parent_ptr)
        }

        pub fn read_backing_scale(webview: &WebView) -> f64 {
            if MainThreadMarker::new().is_none() {
                return 0.0;
            }
            webview
                .webview()
                .window()
                .map_or(0.0, |w| w.backingScaleFactor())
        }

        pub fn sync_bounds_and_visibility(
            webview: &WebView,
            edge: &KwrokEdgePassthroughView,
            last_backing_scale: &Cell<f64>,
            slide_mask_layer: &RefCell<Option<Retained<AnyObject>>>,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
            rect: LogicalRect,
            visible: bool,
            target_zoom: Option<f64>,
            sync_js_zoom: bool,
            in_fullscreen: bool,
            exited_fullscreen: bool,
            slide_layout_width: Option<f32>,
        ) {
            if MainThreadMarker::new().is_none() {
                debug_assert!(
                    false,
                    "sync_bounds_and_visibility must only mutate AppKit views on the main thread"
                );
                return;
            }
            let wk = webview.webview();
            let Some(parent) = (unsafe { wk.superview() }) else {
                if !visible {
                    wk.setHidden(true);
                    edge.setHidden(true);
                }
                return;
            };
            let parent_bounds = parent.bounds();
            let clip_target = if in_fullscreen {
                if rect.width > 1.0 && rect.height > 1.0 {
                    target_ns_rect(&parent, rect)
                } else {
                    parent_bounds
                }
            } else {
                target_ns_rect(&parent, rect)
            };
            let effective_slide_w = if visible && !in_fullscreen && !exited_fullscreen {
                slide_layout_width
                    .filter(|w| w.is_finite() && *w > rect.width + 1.0)
                    .map(f64::from)
            } else {
                None
            };
            let target = if let Some(layout_w) = effective_slide_w {
                NSRect::new(
                    clip_target.origin,
                    NSSize::new(layout_w.max(clip_target.size.width), clip_target.size.height),
                )
            } else {
                clip_target
            };
            let need_clip_mask = effective_slide_w.is_some()
                && (clip_target.origin.x + clip_target.size.width)
                    < (parent_bounds.size.width - 1.0);
            let desired_mask = if in_fullscreen {
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable
            } else {
                NSAutoresizingMaskOptions::ViewNotSizable
            };
            if wk.autoresizingMask() != desired_mask {
                wk.setAutoresizingMask(desired_mask);
            }
            if let Some(win) = wk.window()
                && (in_fullscreen || exited_fullscreen)
            {
                let covers_traffic_lights = in_fullscreen && visible && f64::from(rect.x) < 1.0;
                set_window_traffic_lights_hidden(&win, covers_traffic_lights);
            }
            let edge_target = edge_ns_rect(clip_target);
            let was_hidden = wk.isHidden();
            let cur = wk.frame();
            let frame_changed = (cur.origin.x - target.origin.x).abs() > 0.05
                || (cur.origin.y - target.origin.y).abs() > 0.05
                || (cur.size.width - target.size.width).abs() > 0.05
                || (cur.size.height - target.size.height).abs() > 0.05;
            let cur_scale = wk.window().map_or(0.0, |w| w.backingScaleFactor());
            let prev_scale = last_backing_scale.get();
            let scale_changed =
                cur_scale > 0.0 && prev_scale > 0.0 && (cur_scale - prev_scale).abs() > 0.01;
            if cur_scale > 0.0 {
                last_backing_scale.set(cur_scale);
            }

            if in_fullscreen {
                let cur_mag = unsafe { wk.magnification() };
                if cur_mag > 1.002 {
                    unsafe {
                        wk.setMagnification(1.0);
                    }
                }
            }
            sync_back_forward_gesture_for_mag(&wk, in_fullscreen);

            let mut zoom_changed = false;
            if let Some(z) = target_zoom {
                let cur_z = unsafe { wk.pageZoom() };
                if (cur_z - z).abs() > 0.002 {
                    zoom_changed = true;
                    unsafe {
                        wk.setPageZoom(z);
                    }
                    if sync_js_zoom {
                        let js = format!(
                            "if (window.__kwrokSetHostZoom) {{ window.__kwrokSetHostZoom({z:.4}); }}"
                        );
                        safe_eval_fire_and_forget(webview, &js);
                    }
                }
            }

            if !visible {
                finish_pull_to_refresh_wk(&wk, pull_refresh, true);
                cancel_wk_layer_rect_transition(&wk);
                sync_slide_clip_mask(&wk, slide_mask_layer, None);
                if frame_changed || scale_changed {
                    wk.setFrame(target);
                    edge.setFrame(edge_target);
                }
                if !was_hidden {
                    if is_webview_focused(webview) {
                        let _ = webview.focus_parent();
                    }
                    wk.setHidden(true);
                }
                if !edge.isHidden() {
                    edge.setHidden(true);
                }
                return;
            }

            sync_slide_clip_mask(
                &wk,
                slide_mask_layer,
                need_clip_mask.then_some((clip_target.size.width, clip_target.size.height)),
            );

            if was_hidden {
                cancel_wk_layer_rect_transition(&wk);
                if frame_changed || scale_changed || zoom_changed {
                    wk.setFrame(target);
                    wk.layoutSubtreeIfNeeded();
                }
                wk.setHidden(false);
                if in_fullscreen {
                    edge.setHidden(true);
                } else {
                    edge.setFrame(edge_target);
                    edge.setHidden(false);
                }
            } else {
                if frame_changed && pull_refresh.borrow().is_engaged() {
                    finish_pull_to_refresh_wk(&wk, pull_refresh, true);
                }
                let mut exit_notified_via_anim = false;
                if frame_changed || scale_changed {
                    if exited_fullscreen && frame_changed {
                        let from_frame = read_wk_layer_frame(&wk, true);
                        with_ca_actions_disabled(|| {
                            wk.setFrame(target);
                            edge.setFrame(edge_target);
                        });
                        let to_frame = read_wk_layer_frame(&wk, false);
                        let weak_wk = objc2::rc::Weak::from_retained(&wk);
                        exit_notified_via_anim = true;
                        animate_wk_layer_rect_transition(
                            &wk,
                            from_frame,
                            to_frame,
                            false,
                            Some(Box::new(move || {
                                if let Some(wk_live) = weak_wk.load() {
                                    let js_ns = NSString::from_str(
                                        "if (window.__kwrokOnHostFullscreenApplied) { window.__kwrokOnHostFullscreenApplied(false); }",
                                    );
                                    unsafe {
                                        let nil: *mut AnyObject = std::ptr::null_mut();
                                        let _: () = msg_send![
                                            &*wk_live,
                                            evaluateJavaScript: &*js_ns,
                                            completionHandler: nil
                                        ];
                                    }
                                }
                            })),
                        );
                    } else {
                        if in_fullscreen && frame_changed {
                            // Window resized while video is fullscreen: drop any in-flight expand transform.
                            cancel_wk_layer_rect_transition(&wk);
                        }
                        if effective_slide_w.is_some() {
                            with_ca_actions_disabled(|| {
                                wk.setFrame(target);
                                edge.setFrame(edge_target);
                            });
                        } else {
                            wk.setFrame(target);
                            if !in_fullscreen {
                                edge.setFrame(edge_target);
                            }
                            if scale_changed {
                                wk.layoutSubtreeIfNeeded();
                            }
                        }
                    }
                }
                if in_fullscreen {
                    if !edge.isHidden() {
                        edge.setHidden(true);
                    }
                } else if edge.isHidden() {
                    edge.setFrame(edge_target);
                    edge.setHidden(false);
                }
                if exited_fullscreen && !exit_notified_via_anim {
                    safe_eval_fire_and_forget(
                        webview,
                        "if (window.__kwrokOnHostFullscreenApplied) { window.__kwrokOnHostFullscreenApplied(false); }",
                    );
                }
                return;
            }
            if exited_fullscreen {
                safe_eval_fire_and_forget(
                    webview,
                    "if (window.__kwrokOnHostFullscreenApplied) { window.__kwrokOnHostFullscreenApplied(false); }",
                );
            }
        }

        pub fn read_effective_zoom(webview: &WebView) -> f64 {
            let wk = webview.webview();
            unsafe { wk.pageZoom() * wk.magnification() }
        }

        pub fn read_magnification(webview: &WebView) -> f64 {
            let wk = webview.webview();
            unsafe { wk.magnification() }
        }

        pub fn read_allows_back_forward_gestures(webview: &WebView) -> bool {
            let wk = webview.webview();
            unsafe { wk.allowsBackForwardNavigationGestures() }
        }

        pub fn reconcile_magnification_after_settle(
            webview: &WebView,
            in_fullscreen: bool,
        ) -> f64 {
            let wk = webview.webview();
            let mut mag = unsafe { wk.magnification() };
            if !mag.is_finite() || mag < 1.0 {
                mag = 1.0;
                unsafe {
                    wk.setMagnification(1.0);
                }
            } else if mag > 2.5 {
                mag = 2.5;
                unsafe {
                    wk.setMagnification(2.5);
                }
            }
            sync_back_forward_gesture_for_mag(&wk, in_fullscreen);
            mag
        }

        pub fn safe_set_magnification(webview: &WebView, mag: f64, in_fullscreen: bool) {
            let wk = webview.webview();
            let target = mag.clamp(1.0, 2.5);
            unsafe {
                if (wk.magnification() - target).abs() > 0.002 {
                    wk.setMagnification(target);
                }
            }
            sync_back_forward_gesture_for_mag(&wk, in_fullscreen);
        }

        /// Safari-authentic `⌘+` / `⌘-` / `⌘0` / Menu zoom: scales `pageZoom` so the webpage
        /// reflows cleanly without unwanted horizontal scrollbars, and resets optical `magnification`
        /// to `1.0` while restoring back/forward swipe gestures!
        pub fn safe_set_user_zoom(
            webview: &WebView,
            fit_scale: f64,
            user_zoom: f64,
            in_fullscreen: bool,
        ) {
            let wk = webview.webview();
            let target_page_z = (fit_scale * user_zoom).clamp(0.15, 3.5);
            unsafe {
                let cur_pz = wk.pageZoom();
                if (cur_pz - target_page_z).abs() > 0.002 {
                    wk.setPageZoom(target_page_z);
                }
                let cur_mag = wk.magnification();
                if (cur_mag - 1.0).abs() > 0.002 {
                    wk.setMagnification(1.0);
                }
            }
            sync_back_forward_gesture_for_mag(&wk, in_fullscreen);
            let js = format!(
                "if (window.__kwrokSetHostZoom) {{ window.__kwrokSetHostZoom({target_page_z:.4}); }}"
            );
            safe_eval_fire_and_forget(webview, &js);
        }

        pub fn safe_set_zoom(webview: &WebView, factor: f64) {
            let wk = webview.webview();
            unsafe {
                wk.setPageZoom(factor);
                wk.setMagnification(1.0);
            }
            sync_back_forward_gesture_for_mag(&wk, false);
            let js = format!("if (window.__kwrokSetHostZoom) {{ window.__kwrokSetHostZoom({factor:.4}); }}");
            safe_eval_fire_and_forget(webview, &js);
        }

        pub fn is_webview_focused(webview: &WebView) -> bool {
            let wk = webview.webview();
            let Some(window) = wk.window() else {
                return false;
            };
            let Some(resp) = window.firstResponder() else {
                return false;
            };
            let wk_view: &NSView = &wk;
            let resp_ptr: *const objc2_app_kit::NSResponder = &*resp;
            let wk_ptr: *const NSView = wk_view;
            if resp_ptr.cast::<()>() == wk_ptr.cast::<()>() {
                return true;
            }
            if let Some(resp_view) = resp.downcast_ref::<NSView>() {
                return resp_view.isDescendantOf(wk_view);
            }
            false
        }

        pub fn safe_focus(webview: &WebView) {
            let wk = webview.webview();
            if let Some(window) = wk.window() {
                window.makeFirstResponder(Some(&wk));
            }
        }

        /// Evaluate JavaScript directly on `WKWebView`, bypassing `wry`'s `pending_scripts` callback drop
        /// and `NSJSONSerialization::dataWithJSONObject(...).unwrap()` crash on `NaN`/`Infinity`/`Date`.
        pub fn safe_eval_with_callback<F>(webview: &WebView, js: &str, callback: F)
        where
            F: FnOnce(String) + Send + 'static,
        {
            let wk = webview.webview();
            let slot = std::sync::Mutex::new(Some(callback));
            let handler = RcBlock::new(move |val: *mut AnyObject, err: *mut NSError| {
                let Some(done) = slot.lock().ok().and_then(|mut g| g.take()) else {
                    return;
                };
                if !err.is_null() {
                    let desc_opt: Option<Retained<NSString>> =
                        unsafe { msg_send![err, localizedDescription] };
                    let msg = desc_opt.map_or_else(
                        || "JavaScript evaluation error".to_owned(),
                        |s| s.to_string(),
                    );
                    let err_json = serde_json::json!({
                        "ok": false,
                        "error": msg,
                    })
                    .to_string();
                    done(err_json);
                    return;
                }
                if val.is_null() {
                    done("null".into());
                    return;
                }
                let serialized = unsafe { serialize_objc_js_result(&*val) };
                done(serialized);
            });
            unsafe {
                wk.evaluateJavaScript_completionHandler(&NSString::from_str(js), Some(&handler));
            }
        }

        pub unsafe fn serialize_objc_js_result(obj: &AnyObject) -> String {
            let is_nsnull: bool = unsafe { msg_send![obj, isKindOfClass: objc2::class!(NSNull)] };
            if is_nsnull {
                "null".to_owned()
            } else if let Some(ns_str) = obj.downcast_ref::<NSString>() {
                serde_json::to_string(&ns_str.to_string()).unwrap_or_else(|_| "null".into())
            } else if let Some(ns_num) = obj.downcast_ref::<NSNumber>() {
                // Guard against NaN / Infinity (which cause `NSJSONSerialization` to throw `NSInvalidArgumentException`!)
                let enc_byte = unsafe { *ns_num.objCType().as_ptr().cast::<u8>() };
                let is_bool = matches!(enc_byte, b'B' | b'c');
                if is_bool {
                    if ns_num.boolValue() {
                        "true".to_owned()
                    } else {
                        "false".to_owned()
                    }
                } else {
                    let f = ns_num.doubleValue();
                    if !f.is_finite() {
                        "null".to_owned()
                    } else if f.fract() == 0.0 && f >= (i64::MIN as f64) && f <= (i64::MAX as f64)
                    {
                        (f as i64).to_string()
                    } else {
                        serde_json::to_string(&f).unwrap_or_else(|_| "null".into())
                    }
                }
            } else if unsafe { NSJSONSerialization::isValidJSONObject(obj) }
                && let Ok(data) = unsafe {
                    NSJSONSerialization::dataWithJSONObject_options_error(
                        obj,
                        NSJSONWritingOptions::FragmentsAllowed,
                    )
                }
                && let Some(json_ns) =
                    NSString::initWithData_encoding(NSString::alloc(), &data, NSUTF8StringEncoding)
            {
                json_ns.to_string()
            } else {
                let desc_opt: Option<Retained<NSString>> = unsafe { msg_send![obj, description] };
                let desc = desc_opt.map_or_else(String::new, |s| s.to_string());
                serde_json::to_string(&desc).unwrap_or_else(|_| "null".into())
            }
        }

        pub fn safe_eval_fire_and_forget(webview: &WebView, js: &str) {
            let wk = webview.webview();
            unsafe {
                wk.evaluateJavaScript_completionHandler(&NSString::from_str(js), None);
            }
        }

        pub fn teardown_before_drop(
            webview: &WebView,
            edge: &KwrokEdgePassthroughView,
            progress_observer: &KwrokProgressObserver,
            zoom_monitor: Option<Retained<AnyObject>>,
            was_fullscreen: bool,
            slide_mask_layer: &RefCell<Option<Retained<AnyObject>>>,
            pull_refresh: &std::rc::Rc<RefCell<PullRefreshState>>,
        ) {
            if let Some(monitor) = zoom_monitor {
                unsafe {
                    NSEvent::removeMonitor(&monitor);
                }
            }
            if is_webview_focused(webview) {
                let _ = webview.focus_parent();
            }
            edge.setHidden(true);
            edge.removeFromSuperview();
            let wk = webview.webview();
            finish_pull_to_refresh_wk(&wk, pull_refresh, true);
            pull_refresh.borrow().pull_view.removeFromSuperview();
            cancel_wk_layer_rect_transition(&wk);
            sync_slide_clip_mask(&wk, slide_mask_layer, None);
            if was_fullscreen && let Some(win) = wk.window() {
                set_window_traffic_lights_hidden(&win, false);
            }
            if progress_observer.ivars().registered.replace(false) {
                let _: () = unsafe {
                    msg_send![
                        &*wk,
                        removeObserver: progress_observer,
                        forKeyPath: ns_string!("estimatedProgress")
                    ]
                };
            }
            wk.setHidden(true);
            unsafe {
                wk.stopLoading();
                wk.configuration()
                    .userContentController()
                    .removeScriptMessageHandlerForName(ns_string!("kwrokIpc"));
                wk.setNavigationDelegate(None);
                wk.setUIDelegate(None);
                wk.loadHTMLString_baseURL(ns_string!(""), None);
            }
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = MainThreadOnly]
            pub struct KwrokMockNilWebKitObject;

            impl KwrokMockNilWebKitObject {
                #[unsafe(method(canShowMIMEType))]
                fn can_show_mime_type(&self) -> bool {
                    true
                }

                #[unsafe(method(response))]
                fn response(&self) -> *mut NSURLResponse {
                    std::ptr::null_mut()
                }

                #[unsafe(method(isForMainFrame))]
                fn is_for_main_frame(&self) -> bool {
                    true
                }

                #[unsafe(method(request))]
                fn request(&self) -> *mut NSURLRequest {
                    std::ptr::null_mut()
                }

                #[unsafe(method(targetFrame))]
                fn target_frame(&self) -> *mut WKFrameInfo {
                    std::ptr::null_mut()
                }

                #[unsafe(method(body))]
                fn body(&self) -> *mut AnyObject {
                    std::ptr::null_mut()
                }
            }
        );

        #[cfg(test)]
        pub(super) fn verify_fullscreen_transform_math_and_abi() -> Result<(), String> {
            let from = NSRect::new(NSPoint::new(620.0, 40.0), NSSize::new(720.0, 480.0));
            let to = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0));
            for anchor in [NSPoint::new(0.0, 0.0), NSPoint::new(0.5, 0.5)] {
                let m = compute_rect_transition_transform(from, to, anchor);
                let pos_x = to.origin.x + anchor.x * to.size.width;
                let pos_y = to.origin.y + anchor.y * to.size.height;
                for (u, v, exp_x, exp_y) in [
                    (0.0, 0.0, from.origin.x, from.origin.y),
                    (
                        to.size.width,
                        to.size.height,
                        from.origin.x + from.size.width,
                        from.origin.y + from.size.height,
                    ),
                ] {
                    let dx = u - anchor.x * to.size.width;
                    let dy = v - anchor.y * to.size.height;
                    let wx = pos_x + dx * m.m11 + m.m41;
                    let wy = pos_y + dy * m.m22 + m.m42;
                    if (wx - exp_x).abs() > 0.01 || (wy - exp_y).abs() > 0.01 {
                        return Err(format!(
                            "corner mismatch for anchor ({}, {}): got ({wx}, {wy}), expected ({exp_x}, {exp_y})",
                            anchor.x, anchor.y
                        ));
                    }
                }
                if let Some(ns_val_cls) = AnyClass::get(c"NSValue") {
                    let ok: bool = unsafe {
                        msg_send![ns_val_cls, respondsToSelector: sel!(valueWithCATransform3D:)]
                    };
                    if ok {
                        let boxed: Option<Retained<AnyObject>> =
                            unsafe { msg_send![ns_val_cls, valueWithCATransform3D: m] };
                        let Some(boxed) = boxed else {
                            return Err("valueWithCATransform3D returned nil".into());
                        };
                        let roundtrip: CaTransform3D =
                            unsafe { msg_send![&*boxed, CATransform3DValue] };
                        if (roundtrip.m11 - m.m11).abs() > 1e-9
                            || (roundtrip.m22 - m.m22).abs() > 1e-9
                            || (roundtrip.m41 - m.m41).abs() > 1e-9
                            || (roundtrip.m42 - m.m42).abs() > 1e-9
                            || (roundtrip.m44 - 1.0).abs() > 1e-9
                        {
                            return Err(format!("CATransform3D ABI roundtrip mismatch: {roundtrip:?}"));
                        }
                    }
                }
            }
            Ok(())
        }

        pub fn verify_delegate_and_json_null_safety() -> Result<(), String> {
            let Some(mtm) = MainThreadMarker::new() else {
                return Err("verify_delegate_and_json_null_safety must run on OS main thread".into());
            };
            let noop_cb: WebViewEventCallback = std::sync::Arc::new(|_| {});
            let dl_alloc = mtm
                .alloc::<KwrokDownloadDelegate>()
                .set_ivars(KwrokDownloadDelegateIvars {
                    on_event: noop_cb.clone(),
                    active_paths: RefCell::new(HashMap::new()),
                });
            let download_delegate: Retained<KwrokDownloadDelegate> =
                unsafe { msg_send![super(dl_alloc), init] };

            let nav_alloc = mtm
                .alloc::<KwrokNavDelegateProxy>()
                .set_ivars(KwrokNavDelegateIvars {
                    orig: None,
                    download_delegate,
                    on_event: noop_cb.clone(),
                    last_ats_upgraded_url: RefCell::new(None),
                    last_crash_reload: Cell::new(None),
                });
            let nav_proxy: Retained<KwrokNavDelegateProxy> =
                unsafe { msg_send![super(nav_alloc), init] };

            let ui_alloc = mtm
                .alloc::<KwrokUIDelegateProxy>()
                .set_ivars(KwrokUIDelegateIvars {
                    orig: None,
                    on_event: noop_cb,
                    popup_window_start: Cell::new(None),
                    popups_in_window: Cell::new(0),
                });
            let ui_proxy: Retained<KwrokUIDelegateProxy> =
                unsafe { msg_send![super(ui_alloc), init] };

            let mock_alloc = mtm.alloc::<KwrokMockNilWebKitObject>().set_ivars(());
            let mock_nil_obj: Retained<KwrokMockNilWebKitObject> =
                unsafe { msg_send![super(mock_alloc), init] };
            let mock_ptr: *const KwrokMockNilWebKitObject = &*mock_nil_obj;

            // 1. Exact crash reproduction from `Kwork-2026-11-29-234757.ips`:
            //    `WKNavigationResponse` where `-[WKNavigationResponse response]` returns `nil` (`NULL`),
            //    AND `decidePolicyForNavigationResponse:` where `navigationResponse` itself is `nil`.
            let resp_decisions = std::rc::Rc::new(Cell::new(0usize));
            let rd1 = resp_decisions.clone();
            let resp_block = RcBlock::new(move |policy: WKNavigationResponsePolicy| {
                if policy == WKNavigationResponsePolicy::Allow {
                    rd1.set(rd1.get() + 1);
                }
            });
            let null_wk: Option<&WKWebView> = None;
            let null_resp: Option<&WKNavigationResponse> = None;
            unsafe {
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    decidePolicyForNavigationResponse: null_resp,
                    decisionHandler: &*resp_block
                ];
                let inner_ns: Option<Retained<NSURLResponse>> = msg_send![&*mock_nil_obj, response];
                if inner_ns.is_some() {
                    return Err("Expected mock WKNavigationResponse.response to be nil".into());
                }
                let mock_resp_ref: &WKNavigationResponse = &*mock_ptr.cast::<WKNavigationResponse>();
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    decidePolicyForNavigationResponse: Some(mock_resp_ref),
                    decisionHandler: &*resp_block
                ];
            }
            if resp_decisions.get() < 2 {
                return Err(format!(
                    "Null WKNavigationResponse decisionHandler not invoked cleanly (count={})",
                    resp_decisions.get()
                ));
            }

            // 2. Null & nil-request `WKNavigationAction` (`-[WKNavigationAction request]` == `nil`)
            //    across both `KwrokNavDelegateProxy` and `KwrokUIDelegateProxy`.
            let act_decisions = std::rc::Rc::new(Cell::new(0usize));
            let ad1 = act_decisions.clone();
            let act_block = RcBlock::new(move |policy: WKNavigationActionPolicy| {
                if policy == WKNavigationActionPolicy::Cancel {
                    ad1.set(ad1.get() + 1);
                }
            });
            let null_act: Option<&WKNavigationAction> = None;
            let mock_act_ref: &WKNavigationAction = unsafe { &*mock_ptr.cast::<WKNavigationAction>() };
            unsafe {
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    decidePolicyForNavigationAction: null_act,
                    decisionHandler: &*act_block
                ];
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    decidePolicyForNavigationAction: Some(mock_act_ref),
                    decisionHandler: &*act_block
                ];
            }
            if act_decisions.get() < 2 {
                return Err(format!(
                    "Null WKNavigationAction decisionHandler not invoked cleanly (count={})",
                    act_decisions.get()
                ));
            }

            let null_cfg: Option<&WKWebViewConfiguration> = None;
            let null_feat: Option<&WKWindowFeatures> = None;
            let created: Option<Retained<WKWebView>> = unsafe {
                msg_send![
                    &*ui_proxy,
                    webView: null_wk,
                    createWebViewWithConfiguration: null_cfg,
                    forNavigationAction: Some(mock_act_ref),
                    windowFeatures: null_feat
                ]
            };
            if created.is_some() {
                return Err("createWebViewWithConfiguration should return None".into());
            }

            let null_nav: Option<&WKNavigation> = None;
            let null_err: Option<&NSError> = None;
            unsafe {
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    didFailProvisionalNavigation: null_nav,
                    withError: null_err
                ];
                let _: () = msg_send![
                    &*nav_proxy,
                    webView: null_wk,
                    didFailNavigation: null_nav,
                    withError: null_err
                ];
            }

            // 2b. Null & nil-body `WKScriptMessage` (`KwrokScriptMessageHandler`)
            let ipc_alloc = mtm
                .alloc::<KwrokScriptMessageHandler>()
                .set_ivars(KwrokScriptMessageIvars {
                    on_event: std::sync::Arc::new(|_| {}),
                    pull_refresh: None,
                });
            let ipc_proxy: Retained<KwrokScriptMessageHandler> =
                unsafe { msg_send![super(ipc_alloc), init] };
            let null_ucc: Option<&WKUserContentController> = None;
            let null_msg: Option<&WKScriptMessage> = None;
            let mock_msg_ref: &WKScriptMessage = unsafe { &*mock_ptr.cast::<WKScriptMessage>() };
            unsafe {
                let _: () = msg_send![
                    &*ipc_proxy,
                    userContentController: null_ucc,
                    didReceiveScriptMessage: null_msg
                ];
                let _: () = msg_send![
                    &*ipc_proxy,
                    userContentController: null_ucc,
                    didReceiveScriptMessage: Some(mock_msg_ref)
                ];
            }

            // 3. `serialize_objc_js_result` must never throw `NSInvalidArgumentException` on
            //    `NaN`, `Infinity`, `NSNull`, booleans, or non-JSON Cocoa objects (`NSURL`).
            let nan_num = NSNumber::numberWithDouble(f64::NAN);
            let inf_num = NSNumber::numberWithDouble(f64::INFINITY);
            let bool_num = NSNumber::numberWithBool(true);
            let int_num = NSNumber::numberWithInt(42);
            let ns_null: Retained<AnyObject> = unsafe { msg_send![objc2::class!(NSNull), null] };
            if unsafe { serialize_objc_js_result((&*nan_num).as_ref()) } != "null" {
                return Err("NaN NSNumber should serialize to JSON null".into());
            }
            if unsafe { serialize_objc_js_result((&*inf_num).as_ref()) } != "null" {
                return Err("Infinity NSNumber should serialize to JSON null".into());
            }
            if unsafe { serialize_objc_js_result(&ns_null) } != "null" {
                return Err("NSNull should serialize to JSON null".into());
            }
            if unsafe { serialize_objc_js_result((&*bool_num).as_ref()) } != "true" {
                return Err("Bool NSNumber should serialize to JSON true".into());
            }
            if unsafe { serialize_objc_js_result((&*int_num).as_ref()) } != "42" {
                return Err("Int NSNumber should serialize to JSON 42".into());
            }
            if let Some(sample_url) = NSURL::URLWithString(ns_string!("https://example.com/ok")) {
                let raw = unsafe { serialize_objc_js_result((&*sample_url).as_ref()) };
                if raw != "\"https://example.com/ok\"" {
                    return Err(format!("Non-JSON NSURL fallback failed: {raw}"));
                }
            }

            Ok(())
        }
    }

    #[cfg(target_os = "macos")]
    type SnapshotCallback = Box<dyn FnOnce(Result<CapturedSnapshot, String>) + Send + 'static>;

    #[cfg(target_os = "macos")]
    struct SnapshotDecodeJob {
        cg_image: objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>,
        raw_bgra_only: bool,
        done: SnapshotCallback,
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn extract_cgimage_to_snapshot(
        cg_img: &objc2_core_graphics::CGImage,
        raw_bgra_only: bool,
    ) -> Result<CapturedSnapshot, String> {
        use image::{ColorType, ImageEncoder as _, codecs::png::PngEncoder};
        use objc2_core_foundation::{CGPoint, CGRect, CGSize};
        use objc2_core_graphics::{
            CGBitmapContextCreate, CGColorSpace, CGColorSpaceModel, CGContext, CGImage,
            CGImageAlphaInfo, CGImageByteOrderInfo,
        };

        objc2::rc::autoreleasepool(|_| {
            let w_px = CGImage::width(Some(cg_img)).max(1);
            let h_px = CGImage::height(Some(cg_img)).max(1);
            let width = w_px as u32;
            let height = h_px as u32;
            let stride = w_px
                .checked_mul(4)
                .ok_or_else(|| "Snapshot width overflow".to_owned())?;
            let total_bytes = stride
                .checked_mul(h_px)
                .ok_or_else(|| "Snapshot buffer size overflow".to_owned())?;

            let color_space = CGImage::color_space(Some(cg_img))
                .filter(|cs| CGColorSpace::model(Some(cs)) == CGColorSpaceModel::RGB)
                .or_else(CGColorSpace::new_device_rgb)
                .ok_or_else(|| "Failed to create RGB CGColorSpace".to_owned())?;

            let mut bgra = vec![0u8; total_bytes];
            let bitmap_info =
                CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
            let ctx = unsafe {
                CGBitmapContextCreate(
                    bgra.as_mut_ptr().cast(),
                    w_px,
                    h_px,
                    8,
                    stride,
                    Some(&color_space),
                    bitmap_info,
                )
            }
            .ok_or_else(|| "Failed to create BGRA8 CGBitmapContext".to_owned())?;

            let draw_rect = CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(w_px as f64, h_px as f64),
            );
            CGContext::draw_image(Some(&ctx), draw_rect, Some(cg_img));
            drop(ctx);

            if raw_bgra_only {
                return Ok(CapturedSnapshot {
                    png_bytes: Vec::new(),
                    bgra_bytes: Some(bgra),
                    width,
                    height,
                });
            }

            let mut rgba = bgra.clone();
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let mut png_bytes = Vec::with_capacity((total_bytes / 6).max(4096));
            PngEncoder::new(&mut png_bytes)
                .write_image(&rgba, width, height, ColorType::Rgba8.into())
                .map_err(|err| format!("Failed to encode WKWebView snapshot as PNG: {err}"))?;
            drop(rgba);

            Ok(CapturedSnapshot {
                png_bytes,
                bgra_bytes: Some(bgra),
                width,
                height,
            })
        })
    }

    #[cfg(target_os = "macos")]
    fn dispatch_snapshot_decode(job: SnapshotDecodeJob) {
        use std::sync::{OnceLock, mpsc};

        static WORKER: OnceLock<mpsc::SyncSender<SnapshotDecodeJob>> = OnceLock::new();
        let tx = WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<SnapshotDecodeJob>(8);
            let _ = std::thread::Builder::new()
                .name("kwrok-webview-snapshot".into())
                .spawn(move || {
                    for task in rx {
                        let res = extract_cgimage_to_snapshot(&task.cg_image, task.raw_bgra_only);
                        drop(task.cg_image);
                        (task.done)(res);
                    }
                });
            tx
        });

        if let Err(mpsc::TrySendError::Full(task) | mpsc::TrySendError::Disconnected(task)) =
            tx.try_send(job)
        {
            if task.raw_bgra_only {
                (task.done)(Err("Fast backing snapshot queue busy".into()));
            } else {
                let _ = std::thread::Builder::new()
                    .name("kwrok-webview-snapshot-overflow".into())
                    .spawn(move || {
                        let res = extract_cgimage_to_snapshot(&task.cg_image, task.raw_bgra_only);
                        drop(task.cg_image);
                        (task.done)(res);
                    });
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn capture_macos_wkwebview_png<F>(
        webview: &WebView,
        max_width_pts: Option<f64>,
        after_updates: bool,
        raw_bgra_only: bool,
        callback: F,
    ) where
        F: FnOnce(Result<CapturedSnapshot, String>) + Send + 'static,
    {
        use block2::RcBlock;
        use objc2_app_kit::NSImage;
        use objc2_foundation::{MainThreadMarker, NSError, NSNumber};
        use objc2_web_kit::WKSnapshotConfiguration;
        use wry::WebViewExtMacOS;

        let wk = webview.webview();
        let cfg = MainThreadMarker::new().map(|mtm| unsafe {
            let c = WKSnapshotConfiguration::new(mtm);
            c.setAfterScreenUpdates(after_updates);
            if let Some(w) = max_width_pts {
                let num = NSNumber::numberWithDouble(w);
                c.setSnapshotWidth(Some(&num));
            }
            c
        });
        let slot = std::sync::Mutex::new(Some(callback));
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            objc2::rc::autoreleasepool(|_| {
                let Some(done) = slot.lock().ok().and_then(|mut g| g.take()) else {
                    return;
                };
                if !error.is_null() {
                    let desc_opt: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
                        unsafe { objc2::msg_send![error, localizedDescription] };
                    let msg = desc_opt.map_or_else(|| "snapshot error".into(), |s| s.to_string());
                    done(Err(format!("WKWebView snapshot failed: {msg}")));
                    return;
                }
                if image.is_null() {
                    done(Err("WKWebView returned an empty snapshot image".into()));
                    return;
                }
                let cg_opt = unsafe {
                    (&*image).CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)
                };
                let Some(cg_image) = cg_opt else {
                    done(Err("Failed to extract CGImage from WKWebView snapshot".into()));
                    return;
                };
                dispatch_snapshot_decode(SnapshotDecodeJob {
                    cg_image: cg_image.into(),
                    raw_bgra_only,
                    done: Box::new(done),
                });
            });
        });

        unsafe {
            wk.takeSnapshotWithConfiguration_completionHandler(cfg.as_deref(), &block);
        }
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn verify_fullscreen_transform_math_and_abi() -> Result<(), String> {
        macos_delegates::verify_fullscreen_transform_math_and_abi()
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn verify_fullscreen_inset_rect(
        parent_bounds: objc2_foundation::NSRect,
        left_inset: f64,
    ) -> objc2_foundation::NSRect {
        macos_delegates::compute_fullscreen_target_ns_rect(parent_bounds, left_inset)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn verify_pull_rubber_band_curve() -> Result<(), String> {
        let y0 = macos_delegates::pull_rubber_band(0.0);
        let y_neg = macos_delegates::pull_rubber_band(-25.0);
        let y1 = macos_delegates::pull_rubber_band(30.0);
        let y2 = macos_delegates::pull_rubber_band(100.0);
        let y3 = macos_delegates::pull_rubber_band(600.0);
        if y0 != 0.0 || y_neg != 0.0 {
            return Err(format!("non-zero at rest: y0={y0}, y_neg={y_neg}"));
        }
        if !(y1 > 0.0 && y2 > y1 && y3 > y2 && y3 < 80.5) {
            return Err(format!("invalid curve: y1={y1}, y2={y2}, y3={y3}"));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn verify_macos_delegate_null_safety() -> Result<(), String> {
        macos_delegates::verify_delegate_and_json_null_safety()
    }

    #[cfg(not(target_os = "macos"))]
    pub fn verify_macos_delegate_null_safety() -> Result<(), String> {
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub struct FloatingPopupGuard {
        parent_win: objc2::rc::Weak<objc2_app_kit::NSWindow>,
        popup_win: objc2::rc::Weak<objc2_app_kit::NSWindow>,
        event_monitor: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
        notif_tokens: Vec<objc2::rc::Retained<objc2::runtime::AnyObject>>,
    }

    #[cfg(target_os = "macos")]
    impl Drop for FloatingPopupGuard {
        fn drop(&mut self) {
            use objc2::msg_send;
            use objc2_app_kit::NSEvent;
            use objc2_foundation::NSNotificationCenter;

            if let Some(monitor) = self.event_monitor.take() {
                unsafe {
                    NSEvent::removeMonitor(&monitor);
                }
            }
            if !self.notif_tokens.is_empty() {
                let center = NSNotificationCenter::defaultCenter();
                for tok in self.notif_tokens.drain(..) {
                    let _: () = unsafe { msg_send![&*center, removeObserver: &*tok] };
                }
            }
            if let Some(popup) = self.popup_win.load() {
                if let Some(parent) = self.parent_win.load() {
                    parent.removeChildWindow(&popup);
                }
                popup.orderOut(None);
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub struct FloatingPopupGuard;

    #[cfg(target_os = "macos")]
    pub struct FloatingPopupTarget {
        parent_view: objc2::rc::Retained<objc2_app_kit::NSView>,
        parent_win: objc2::rc::Retained<objc2_app_kit::NSWindow>,
        popup_win: objc2::rc::Retained<objc2_app_kit::NSWindow>,
    }

    #[cfg(not(target_os = "macos"))]
    pub struct FloatingPopupTarget;

    #[cfg(target_os = "macos")]
    impl FloatingPopupTarget {
        /// Capture and retain AppKit window/view handles without performing any AppKit layout,
        /// resize, or display calls (100% safe to call while GPUI's `AppCell` is borrowed).
        pub fn new(
            popup_window: &impl HasWindowHandle,
            parent_window: &impl HasWindowHandle,
        ) -> Result<Self, String> {
            use objc2::{Message as _, rc::Retained};
            use objc2_app_kit::{NSView, NSWindow};
            use objc2_foundation::MainThreadMarker;
            use raw_window_handle::RawWindowHandle;

            if MainThreadMarker::new().is_none() {
                return Err("FloatingPopupTarget::new must run on macOS main thread".into());
            }

            let extract = |wh: &dyn HasWindowHandle| -> Result<(Retained<NSView>, Retained<NSWindow>), String> {
                let raw = wh.window_handle().map_err(|e| e.to_string())?.as_raw();
                let RawWindowHandle::AppKit(h) = raw else {
                    return Err("Expected AppKit window handle".into());
                };
                let view_ptr = h.ns_view.as_ptr().cast::<NSView>();
                if view_ptr.is_null() {
                    return Err("Null NSView in AppKit window handle".into());
                }
                let view: &NSView = unsafe { &*view_ptr };
                let view_ret = view.retain();
                let win = view
                    .window()
                    .ok_or_else(|| "NSView has no attached NSWindow".to_owned())?;
                Ok((view_ret, win))
            };

            let (_popup_view, popup_win) = extract(popup_window)?;
            let (parent_view, parent_win) = extract(parent_window)?;
            Ok(Self {
                parent_view,
                parent_win,
                popup_win,
            })
        }

        /// Position, display, and attach the transparent borderless `NSPanel` above `parent_win`
        /// (and above any live playing `WKWebView`!). Call on the macOS main thread OUTSIDE any
        /// GPUI `AppCell` borrow so synchronous AppKit `setFrameSize:` / `displayLayer:` callbacks
        /// render the Metal popup frame cleanly with zero re-entrancy!
        pub fn attach(
            self,
            anchor_in_parent: LogicalRect,
            align_end: bool,
            popup_size: (f32, f32),
            shadow_pad: f32,
            on_dismiss: Arc<dyn Fn() + Send + Sync + 'static>,
        ) -> Result<FloatingPopupGuard, String> {
            use std::ptr::NonNull;

            use block2::RcBlock;
            use objc2::{msg_send, rc::Retained, runtime::AnyObject};
            use objc2_app_kit::{
                NSColor, NSEvent, NSEventMask, NSEventType, NSWindowCollectionBehavior,
                NSWindowOrderingMode, NSWindowStyleMask,
            };
            use objc2_foundation::{
                MainThreadMarker, NSNotification, NSNotificationCenter, NSPoint, NSRect, NSSize,
                ns_string,
            };

            if MainThreadMarker::new().is_none() {
                return Err("FloatingPopupTarget::attach must run on macOS main thread".into());
            }

            let parent_view = self.parent_view;
            let parent_win = self.parent_win;
            let popup_win = self.popup_win;

            // Strip titled window border & OS drop-shadow so ONLY Kwork's own GPUI `frosted_panel`
            // + `popover_shadow` renders cleanly with 100% alpha transparency above live WKWebView!
            let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
            if popup_win.styleMask() != style {
                popup_win.setStyleMask(style);
            }
            popup_win.setOpaque(false);
            popup_win.setHasShadow(false);
            popup_win.setBackgroundColor(Some(&NSColor::clearColor()));
            popup_win.setIgnoresMouseEvents(false);
            // NSPopUpMenuWindowLevel = 101
            popup_win.setLevel(101);
            popup_win.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );

            // Convert anchor rect from GPUI top-left coordinates in `parent_view` to macOS screen rect.
            let ax = f64::from(anchor_in_parent.x);
            let ay = f64::from(anchor_in_parent.y);
            let aw = f64::from(anchor_in_parent.width.max(1.0));
            let ah = f64::from(anchor_in_parent.height.max(1.0));
            let parent_bounds = parent_view.bounds();
            let anchor_y_in_view = if parent_view.isFlipped() {
                ay
            } else {
                parent_bounds.size.height - ay - ah
            };
            let anchor_in_view = NSRect::new(NSPoint::new(ax, anchor_y_in_view), NSSize::new(aw, ah));
            let anchor_in_win = parent_view.convertRect_toView(anchor_in_view, None);
            let anchor_screen = parent_win.convertRectToScreen(anchor_in_win);

            let pw = f64::from(popup_size.0.max(120.0));
            let ph = f64::from(popup_size.1.max(48.0));
            let pad = f64::from(shadow_pad.max(0.0));

            let mut menu_left = if align_end {
                anchor_screen.origin.x + anchor_screen.size.width - pw
            } else {
                anchor_screen.origin.x
            };
            let gap = 6.0;
            let mut menu_bottom = anchor_screen.origin.y - gap - ph;

            if let Some(screen) = parent_win.screen() {
                let vis = screen.visibleFrame();
                if menu_bottom < vis.origin.y + 8.0 {
                    let above_bottom = anchor_screen.origin.y + anchor_screen.size.height + gap;
                    if above_bottom + ph <= vis.origin.y + vis.size.height - 8.0 {
                        menu_bottom = above_bottom;
                    } else {
                        menu_bottom = vis.origin.y + 8.0;
                    }
                }
                let min_left = vis.origin.x + 8.0;
                let max_left = (vis.origin.x + vis.size.width - pw - 8.0).max(min_left);
                menu_left = menu_left.clamp(min_left, max_left);
            }

            let target_frame = NSRect::new(
                NSPoint::new(menu_left - pad, menu_bottom - pad),
                NSSize::new(pw + pad * 2.0, ph + pad * 2.0),
            );
            popup_win.setFrame_display(target_frame, true);

            let already_child = parent_win
                .childWindows()
                .is_some_and(|kids| kids.iter().any(|k| std::ptr::eq(&*k, &*popup_win)));
            if !already_child {
                unsafe {
                    parent_win.addChildWindow_ordered(&popup_win, NSWindowOrderingMode::Above);
                }
            }
            popup_win.orderFront(None);

            let popup_win_num = popup_win.windowNumber();
            let parent_win_num = parent_win.windowNumber();
            let weak_parent_view = objc2::rc::Weak::from_retained(&parent_view);
            let dismiss_ev = on_dismiss.clone();
            let ev_mask = NSEventMask::LeftMouseDown
                | NSEventMask::RightMouseDown
                | NSEventMask::OtherMouseDown
                | NSEventMask::KeyDown;
            let ev_block = RcBlock::new(move |ev_nn: NonNull<NSEvent>| -> *mut NSEvent {
                let ev_ptr = ev_nn.as_ptr();
                let ev = unsafe { &*ev_ptr };
                match ev.r#type() {
                    NSEventType::KeyDown => {
                        // macOS virtual keyCode 53 == Escape
                        if ev.keyCode() == 53 {
                            dismiss_ev();
                            return std::ptr::null_mut();
                        }
                        ev_ptr
                    }
                    NSEventType::LeftMouseDown
                    | NSEventType::RightMouseDown
                    | NSEventType::OtherMouseDown => {
                        if ev.windowNumber() == popup_win_num {
                            return ev_ptr;
                        }
                        let clicked_anchor = ev.windowNumber() == parent_win_num
                            && weak_parent_view.load().is_some_and(|pv| {
                                let pt = pv.convertPoint_fromView(ev.locationInWindow(), None);
                                let py = if pv.isFlipped() {
                                    pt.y
                                } else {
                                    pv.bounds().size.height - pt.y
                                };
                                pt.x >= ax && pt.x <= ax + aw && py >= ay && py <= ay + ah
                            });
                        dismiss_ev();
                        if clicked_anchor {
                            std::ptr::null_mut()
                        } else {
                            ev_ptr
                        }
                    }
                    _ => ev_ptr,
                }
            });
            let event_monitor: Option<Retained<AnyObject>> = unsafe {
                msg_send![
                    objc2::class!(NSEvent),
                    addLocalMonitorForEventsMatchingMask: ev_mask,
                    handler: &*ev_block
                ]
            };

            let center = NSNotificationCenter::defaultCenter();
            let parent_obj: &AnyObject = &parent_win;
            let mut notif_tokens: Vec<Retained<AnyObject>> = Vec::with_capacity(5);
            for notif_name in [
                ns_string!("NSWindowDidResignKeyNotification"),
                ns_string!("NSWindowWillMoveNotification"),
                ns_string!("NSWindowWillStartLiveResizeNotification"),
                ns_string!("NSWindowWillMiniaturizeNotification"),
                ns_string!("NSWindowWillCloseNotification"),
            ] {
                let dismiss_n = on_dismiss.clone();
                let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
                    dismiss_n();
                });
                let tok: Option<Retained<AnyObject>> = unsafe {
                    msg_send![
                        &*center,
                        addObserverForName: Some(notif_name),
                        object: Some(parent_obj),
                        queue: std::ptr::null::<AnyObject>(),
                        usingBlock: &*block
                    ]
                };
                if let Some(t) = tok {
                    notif_tokens.push(t);
                }
            }

            Ok(FloatingPopupGuard {
                parent_win: objc2::rc::Weak::from_retained(&parent_win),
                popup_win: objc2::rc::Weak::from_retained(&popup_win),
                event_monitor,
                notif_tokens,
            })
        }
    }

    #[cfg(not(target_os = "macos"))]
    impl FloatingPopupTarget {
        pub fn new(
            _popup_window: &impl HasWindowHandle,
            _parent_window: &impl HasWindowHandle,
        ) -> Result<Self, String> {
            Err("Floating native popup panels are currently supported on macOS".into())
        }

        pub fn attach(
            self,
            _anchor_in_parent: LogicalRect,
            _align_end: bool,
            _popup_size: (f32, f32),
            _shadow_pad: f32,
            _on_dismiss: Arc<dyn Fn() + Send + Sync + 'static>,
        ) -> Result<FloatingPopupGuard, String> {
            Err("Floating native popup panels are currently supported on macOS".into())
        }
    }

    /// Convenience wrapper around [`FloatingPopupTarget::new`] + [`FloatingPopupTarget::attach`].
    pub fn attach_floating_popup(
        popup_window: &impl HasWindowHandle,
        parent_window: &impl HasWindowHandle,
        anchor_in_parent: LogicalRect,
        align_end: bool,
        popup_size: (f32, f32),
        shadow_pad: f32,
        on_dismiss: Arc<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<FloatingPopupGuard, String> {
        FloatingPopupTarget::new(popup_window, parent_window)?.attach(
            anchor_in_parent,
            align_end,
            popup_size,
            shadow_pad,
            on_dismiss,
        )
    }

    #[cfg(target_os = "macos")]
    pub fn is_floating_popup_visible(popup_window: &impl HasWindowHandle) -> bool {
        use objc2_app_kit::NSView;
        use objc2_foundation::MainThreadMarker;
        use raw_window_handle::RawWindowHandle;

        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Ok(h) = popup_window.window_handle() else {
            return false;
        };
        let RawWindowHandle::AppKit(ah) = h.as_raw() else {
            return false;
        };
        let ptr = ah.ns_view.as_ptr().cast::<NSView>();
        if ptr.is_null() {
            return false;
        }
        let view: &NSView = unsafe { &*ptr };
        view.window().is_some_and(|w| w.isVisible())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn is_floating_popup_visible(_popup_window: &impl HasWindowHandle) -> bool {
        false
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod native {
    use super::*;

    pub(crate) fn sanitize_url_for_load(raw: &str) -> Result<String, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_dangerous_script_scheme(trimmed) {
            return Err("无效的网址".into());
        }
        Ok(trimmed.to_owned())
    }

    pub struct BrowserWebView {
        url: std::sync::Mutex<Option<String>>,
    }

    impl BrowserWebView {
        pub fn build(_window: &impl HasWindowHandle, init: WebViewInit) -> Result<Self, String> {
            Ok(Self {
                url: std::sync::Mutex::new(init.initial_url),
            })
        }

        pub fn load_url(&self, url: &str) -> Result<(), String> {
            let valid = sanitize_url_for_load(url)?;
            if let Ok(mut g) = self.url.lock() {
                *g = Some(valid);
            }
            Ok(())
        }

        pub fn load_html(&self, _html: &str) -> Result<(), String> {
            Ok(())
        }

        pub fn reload(&self) -> Result<(), String> {
            Ok(())
        }

        pub fn reload_bypassing_cache(&self) -> Result<(), String> {
            Ok(())
        }

        pub fn stop_loading(&self) {}

        pub fn go_back(&self) -> Result<(), String> {
            Ok(())
        }

        pub fn go_forward(&self) -> Result<(), String> {
            Ok(())
        }

        pub fn can_go_back(&self) -> bool {
            false
        }

        pub fn can_go_forward(&self) -> bool {
            false
        }

        pub fn is_loading(&self) -> bool {
            false
        }

        pub fn current_url(&self) -> Option<String> {
            self.url.lock().ok().and_then(|g| g.clone())
        }

        pub fn set_bounds(&self, _rect: LogicalRect) {}
        pub fn set_visible(&self, _visible: bool) {}
        pub fn is_visible(&self) -> bool {
            false
        }
        pub fn native_bounds(&self) -> Option<LogicalRect> {
            None
        }
        pub fn parent_handles_hit_at(&self, _x: f32, _y: f32) -> bool {
            true
        }
        pub fn sync_bounds_and_visibility(&self, _rect: LogicalRect, _visible: bool) {}
        pub fn sync_viewport(
            &self,
            _rect: LogicalRect,
            _visible: bool,
            _fit_scale: f64,
            _user_zoom: f64,
            _sync_js_zoom: bool,
            _in_fullscreen: bool,
            _slide_layout_width: Option<f32>,
        ) {
        }
        pub fn set_fullscreen_immediate(&self, _active: bool) {}
        pub fn set_fullscreen_immediate_with_origin(
            &self,
            _active: bool,
            _origin_rect: Option<LogicalRect>,
        ) {
        }
        pub fn set_fullscreen_immediate_with_origin_and_inset(
            &self,
            _active: bool,
            _origin_rect: Option<LogicalRect>,
            _left_inset: f32,
        ) {
        }
        pub fn finish_pull_to_refresh(&self) {}
        pub fn set_overflow_probe_enabled(&self, _enabled: bool) {}
        pub fn set_telemetry_verbose(&self, _verbose: bool) {}
        pub fn exit_fullscreen(&self) {}
        pub fn effective_zoom(&self) -> f64 {
            1.0
        }
        pub fn current_magnification(&self) -> f64 {
            1.0
        }
        pub fn allows_back_forward_gestures(&self) -> bool {
            false
        }
        pub fn reconcile_magnification_after_settle(&self) -> f64 {
            1.0
        }
        pub fn set_magnification(&self, _mag: f64) {}
        pub fn set_user_zoom(&self, _fit_scale: f64, _user_zoom: f64) {}
        pub fn set_zoom(&self, _factor: f64) {}
        pub fn set_canvas_dark(&self, _dark: bool) {}
        pub fn set_device_emulation(&self, _mode: WebDeviceEmulation) {}
        pub fn is_focused(&self) -> bool {
            false
        }
        pub fn focus(&self) {}
        pub fn focus_parent(&self) {}
        pub fn open_devtools(&self) {}
        pub fn close_devtools(&self) {}
        pub fn is_devtools_open(&self) -> bool {
            false
        }
        pub fn clear_browsing_data(&self) -> Result<(), String> {
            Ok(())
        }
        pub fn eval<F>(&self, _js: &str, callback: F) -> Result<(), String>
        where
            F: FnOnce(String) + Send + 'static,
        {
            callback("null".into());
            Ok(())
        }
        pub fn eval_fire_and_forget(&self, _js: &str) -> Result<(), String> {
            Ok(())
        }
        pub fn set_inspect_mode(&self, _active: bool) {}
        pub fn sync_pins(&self, _pins_json: &str) {}
        pub fn find_in_page(&self, _query: &str, _backwards: bool, _reset: bool) {}
        pub fn clear_find(&self) {}
        pub fn capture_snapshot_png<F>(&self, callback: F)
        where
            F: FnOnce(Result<CapturedSnapshot, String>) + Send + 'static,
        {
            callback(Err(
                "System WebView snapshot is unavailable on this platform".into(),
            ));
        }
        pub fn capture_snapshot_png_fast_backing<F>(&self, callback: F)
        where
            F: FnOnce(Result<CapturedSnapshot, String>) + Send + 'static,
        {
            callback(Err(
                "System WebView snapshot is unavailable on this platform".into(),
            ));
        }
    }
    pub fn verify_macos_delegate_null_safety() -> Result<(), String> {
        Ok(())
    }

    pub struct FloatingPopupGuard;
    pub struct FloatingPopupTarget;

    impl FloatingPopupTarget {
        pub fn new(
            _popup_window: &impl HasWindowHandle,
            _parent_window: &impl HasWindowHandle,
        ) -> Result<Self, String> {
            Err("Floating native popup panels are unavailable on this platform".into())
        }

        pub fn attach(
            self,
            _anchor_in_parent: LogicalRect,
            _align_end: bool,
            _popup_size: (f32, f32),
            _shadow_pad: f32,
            _on_dismiss: Arc<dyn Fn() + Send + Sync + 'static>,
        ) -> Result<FloatingPopupGuard, String> {
            Err("Floating native popup panels are unavailable on this platform".into())
        }
    }

    pub fn attach_floating_popup(
        _popup_window: &impl HasWindowHandle,
        _parent_window: &impl HasWindowHandle,
        _anchor_in_parent: LogicalRect,
        _align_end: bool,
        _popup_size: (f32, f32),
        _shadow_pad: f32,
        _on_dismiss: Arc<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<FloatingPopupGuard, String> {
        Err("Floating native popup panels are unavailable on this platform".into())
    }

    pub fn is_floating_popup_visible(_popup_window: &impl HasWindowHandle) -> bool {
        false
    }
}

pub use native::{
    BrowserWebView, FloatingPopupGuard, FloatingPopupTarget, attach_floating_popup,
    is_floating_popup_visible, verify_macos_delegate_null_safety,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omnibox_normalizes_ports_localhost_domains_ime_unicode_and_bing_search() {
        assert_eq!(
            normalize_omnibox_input(":5173", None).as_deref(),
            Some("http://localhost:5173/")
        );
        assert_eq!(
            normalize_omnibox_input("：3000", None).as_deref(),
            Some("http://localhost:3000/")
        );
        assert_eq!(
            normalize_omnibox_input(":3000/login?next=1", None).as_deref(),
            Some("http://localhost:3000/login?next=1")
        );
        assert_eq!(
            normalize_omnibox_input("localhost:8080/api", None).as_deref(),
            Some("http://localhost:8080/api")
        );
        assert_eq!(
            normalize_omnibox_input("localhost：5173/看板？tab=1", None).as_deref(),
            Some("http://localhost:5173/%E7%9C%8B%E6%9D%BF?tab=1")
        );
        assert_eq!(
            normalize_omnibox_input("0.0.0.0:4173", None).as_deref(),
            Some("http://localhost:4173/")
        );
        assert_eq!(
            normalize_omnibox_input("http://0.0.0.0:4173/app", None).as_deref(),
            Some("http://localhost:4173/app")
        );
        assert_eq!(
            normalize_omnibox_input("127.0.0.1:9000", None).as_deref(),
            Some("http://127.0.0.1:9000/")
        );
        assert_eq!(
            normalize_omnibox_input("[::1]:8080/health", None).as_deref(),
            Some("http://[::1]:8080/health")
        );
        assert_eq!(
            normalize_omnibox_input("192.168.1.42:8000", None).as_deref(),
            Some("http://192.168.1.42:8000/")
        );
        assert_eq!(
            normalize_omnibox_input("openai.com/codex", None).as_deref(),
            Some("https://openai.com/codex")
        );
        assert_eq!(
            normalize_omnibox_input("www。baidu。com", None).as_deref(),
            Some("https://www.baidu.com/")
        );
        assert_eq!(
            normalize_omnibox_input("baike。baidu。com/item/人工智能", None).as_deref(),
            Some("https://baike.baidu.com/item/%E4%BA%BA%E5%B7%A5%E6%99%BA%E8%83%BD")
        );
        assert_eq!(
            normalize_omnibox_input("https://baike.baidu.com/item/人工智能", None).as_deref(),
            Some("https://baike.baidu.com/item/%E4%BA%BA%E5%B7%A5%E6%99%BA%E8%83%BD")
        );
        assert_eq!(
            normalize_omnibox_input("gpui rust layout guide", None).as_deref(),
            Some("https://cn.bing.com/search?q=gpui+rust+layout+guide")
        );
        // Natural Chinese sentences with `。` or `：` must NOT be mangled as hostnames!
        assert_eq!(
            normalize_omnibox_input("你好。今天天气怎么样？", None).as_deref(),
            Some("https://cn.bing.com/search?q=%E4%BD%A0%E5%A5%BD%E3%80%82%E4%BB%8A%E5%A4%A9%E5%A4%A9%E6%B0%94%E6%80%8E%E4%B9%88%E6%A0%B7%EF%BC%9F")
        );
        assert_eq!(
            normalize_omnibox_input("百度热搜", None).as_deref(),
            Some("https://cn.bing.com/search?q=%E7%99%BE%E5%BA%A6%E7%83%AD%E6%90%9C")
        );
        assert!(normalize_omnibox_input("   ", None).is_none());

        let tmp = std::env::temp_dir().join("kwrok_omnibox_test.html");
        std::fs::write(&tmp, "<!doctype html><title>ok</title>").unwrap();
        let file_url = normalize_omnibox_input("kwrok_omnibox_test.html", tmp.parent()).unwrap();
        assert!(file_url.starts_with("file:///"), "{file_url}");
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn adversarial_omnibox_and_url_sanitizer_fuzz_matrix() {
        // 1. Script execution schemes (including embedded control-char bypasses) MUST be blocked!
        for dangerous in [
            "javascript:alert(1)",
            "  JaVaScRiPt:alert(document.cookie) ",
            "java\nscript:alert(1)",
            "java\tscript:fetch('https://evil.test')",
            "javascript：alert(1)",
            "vbscript:msgbox(1)",
            "VBSCRIPT:exec()",
        ] {
            assert_eq!(
                normalize_omnibox_input(dangerous, None),
                None,
                "must reject dangerous input: {dangerous:?}"
            );
            assert!(
                native::sanitize_url_for_load(dangerous).is_err(),
                "sanitizer must reject: {dangerous:?}"
            );
        }

        // 2. Malformed scheme URLs must NOT slip through as broken NSURLs
        for malformed in [
            "http://",
            "https://",
            "http://[invalid-ipv6",
            "https://exa mple.com",
            ":0",
            ":99999",
            "about:",
            "about: blank",
        ] {
            assert_eq!(
                normalize_omnibox_input(malformed, None),
                None,
                "malformed URL should return None: {malformed:?}"
            );
        }

        // 3. `data:` URLs with `<`, `>`, spaces, `%`, and Chinese UTF-8 must encode cleanly for NSURL
        let raw_data = "data:text/html;charset=utf-8,<h1>你好 世界 100%</h1>";
        let encoded = normalize_omnibox_input(raw_data, None).expect("data URL should normalize");
        assert!(encoded.starts_with("data:text/html;charset=utf-8,"));
        assert!(!encoded.contains(' ') && !encoded.contains('<') && !encoded.contains('>'));
        assert!(encoded.contains("%25")); // bare `%` encoded safely as `%25`
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSString, NSURL};
            let ns = NSURL::URLWithString(&NSString::from_str(&encoded));
            assert!(ns.is_some(), "Foundation NSURL must accept encoded data URL: {encoded}");
        }

        // 4. Huge 50KB paste into omnibox must clamp safely on UTF-8 boundary without panicking
        let huge = "测试🔥".repeat(12_000);
        let search_url = normalize_omnibox_input(&huge, None).expect("clamped search URL");
        assert!(search_url.starts_with("https://cn.bing.com/search?q="));
        assert!(search_url.len() < 16_384);

        // 5. Download filename path-traversal & dotfile sanitization
        assert_eq!(
            sanitize_download_filename("../../.ssh/authorized_keys"),
            "authorized_keys"
        );
        assert_eq!(
            sanitize_download_filename("..\\..\\Windows\\System32\\cmd.exe"),
            "cmd.exe"
        );
        assert_eq!(sanitize_download_filename(".zshrc"), "zshrc");
        assert_eq!(sanitize_download_filename("   \0\n  "), "download.bin");
        assert_eq!(
            sanitize_download_filename("季度报告 2026.docx"),
            "季度报告 2026.docx"
        );
        assert_eq!(
            normalize_omnibox_input("256.256.256.256", None).as_deref(),
            Some("https://cn.bing.com/search?q=256.256.256.256")
        );
    }

    #[test]
    fn ipc_events_deserialize_state_console_and_picked_elements() {
        let state: BrowserIpcEvent = serde_json::from_str(
            r#"{"kind":"state","url":"http://localhost:5173/","title":"App","ready_state":"complete","can_go_back":true,"can_go_forward":false,"favicon_url":"https://www.baidu.com/favicon.ico"}"#,
        )
        .unwrap();
        assert!(matches!(
            state,
            BrowserIpcEvent::State {
                can_go_back: true,
                ref favicon_url,
                ..
            } if favicon_url == "https://www.baidu.com/favicon.ico"
        ));

        let err: BrowserIpcEvent = serde_json::from_str(
            r#"{"kind":"console","level":"error","message":"ReferenceError: foo is not defined","source":"app.tsx:14","timestamp_ms":100}"#,
        )
        .unwrap();
        assert!(matches!(
            err,
            BrowserIpcEvent::Console {
                level: ConsoleLevel::Error,
                ..
            }
        ));

        let picked: BrowserIpcEvent = serde_json::from_str(
            r##"{"kind":"element_picked","url":"http://localhost:5173","title":"Demo","selector":"#hero > button.cta","tag_name":"button.cta","text_excerpt":"Start","html_snippet":"<button class=\"cta\">Start</button>","bounds_summary":"x=10, y=20, w=120px, h=40px","computed_styles":"display: flex"}"##,
        )
        .unwrap();
        assert!(matches!(picked, BrowserIpcEvent::ElementPicked { .. }));

        let fs_legacy: BrowserIpcEvent =
            serde_json::from_str(r#"{"kind":"video_fullscreen","active":true}"#).unwrap();
        assert!(matches!(
            fs_legacy,
            BrowserIpcEvent::VideoFullscreen {
                active: true,
                origin_rect: None
            }
        ));

        let fs_origin: BrowserIpcEvent = serde_json::from_str(
            r#"{"kind":"video_fullscreen","active":true,"origin_rect":{"x":40.0,"y":60.0,"width":640.0,"height":360.0}}"#,
        )
        .unwrap();
        assert!(matches!(
            fs_origin,
            BrowserIpcEvent::VideoFullscreen {
                active: true,
                origin_rect: Some(LogicalRect {
                    x,
                    y,
                    width,
                    height
                })
            } if (x - 40.0).abs() < 0.01
                && (y - 60.0).abs() < 0.01
                && (width - 640.0).abs() < 0.01
                && (height - 360.0).abs() < 0.01
        ));

        let top_ev: BrowserIpcEvent = serde_json::from_str(
            r#"{"kind":"scroll_top_state","at_top":true,"inner_scrolled":false}"#,
        )
        .unwrap();
        assert!(matches!(
            top_ev,
            BrowserIpcEvent::ScrollTopState {
                at_top: true,
                inner_scrolled: false
            }
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pull_to_refresh_rubber_band_is_monotonic_and_bounded() {
        assert_eq!(super::native::verify_pull_rubber_band_curve(), Ok(()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fullscreen_ca_transform_maps_all_corners_and_nsvalue_abi_matches() {
        super::native::verify_fullscreen_transform_math_and_abi().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fullscreen_left_inset_preserves_mini_rail_bounds() {
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        let parent = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0));
        let full = super::native::verify_fullscreen_inset_rect(parent, 0.0);
        assert_eq!(full.origin.x, 0.0);
        assert_eq!(full.size.width, 1440.0);
        assert_eq!(full.size.height, 900.0);

        let rail = super::native::verify_fullscreen_inset_rect(parent, 72.0);
        assert_eq!(rail.origin.x, 72.0);
        assert_eq!(rail.size.width, 1368.0);
        assert_eq!(rail.size.height, 900.0);

        let clamped = super::native::verify_fullscreen_inset_rect(parent, 5000.0);
        assert_eq!(clamped.size.width, 1.0);
        let nan_safe = super::native::verify_fullscreen_inset_rect(parent, f64::NAN);
        assert_eq!(nan_safe.origin.x, 0.0);
        assert_eq!(nan_safe.size.width, 1440.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cgimage_snapshot_extraction_preserves_upright_bgra_and_png_pixels() {
        use objc2_core_graphics::{
            CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo,
            CGImageByteOrderInfo,
        };

        // 2x2 RGBA top-to-bottom: (0,0)=Red, (1,0)=Green, (0,1)=Blue, (1,1)=White
        let mut src_rgba: [u8; 16] = [
            255, 0, 0, 255, // top-left: Red
            0, 255, 0, 255, // top-right: Green
            0, 0, 255, 255, // bottom-left: Blue
            255, 255, 255, 255, // bottom-right: White
        ];
        let cs = CGColorSpace::new_device_rgb().unwrap();
        let src_info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
        let src_ctx = unsafe {
            CGBitmapContextCreate(
                src_rgba.as_mut_ptr().cast(),
                2,
                2,
                8,
                8,
                Some(&cs),
                src_info,
            )
        }
        .unwrap();
        let cg_img = CGBitmapContextCreateImage(Some(&src_ctx)).unwrap();

        let fast = super::native::extract_cgimage_to_snapshot(&cg_img, true).unwrap();
        assert_eq!((fast.width, fast.height), (2, 2));
        assert!(fast.png_bytes.is_empty());
        let expected_bgra: &[u8] = &[
            0, 0, 255, 255, // top-left: Red in BGRA
            0, 255, 0, 255, // top-right: Green in BGRA
            255, 0, 0, 255, // bottom-left: Blue in BGRA
            255, 255, 255, 255, // bottom-right: White in BGRA
        ];
        assert_eq!(fast.bgra_bytes.as_deref(), Some(expected_bgra));

        let full = super::native::extract_cgimage_to_snapshot(&cg_img, false).unwrap();
        assert_eq!(full.bgra_bytes.as_deref(), Some(expected_bgra));
        let decoded_png = image::load_from_memory(&full.png_bytes).unwrap().to_rgba8();
        assert_eq!(decoded_png.dimensions(), (2, 2));
        assert_eq!(decoded_png.as_raw().as_slice(), &src_rgba);
    }

    #[test]
    fn corrupted_stream_ipc_deserializes_cleanly() {
        let ev: BrowserIpcEvent = serde_json::from_str(
            r#"{"kind":"corrupted_stream","url":"https://www.youtube.com/"}"#,
        )
        .unwrap();
        assert!(matches!(
            ev,
            BrowserIpcEvent::CorruptedStream { ref url } if url == "https://www.youtube.com/"
        ));
    }
}
