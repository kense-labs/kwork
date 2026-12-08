//! Native in-workbench System WebView Browser (`WKWebView` / `WebView2`) with:
//! - Smart 100% Full-Content Adaptive Scaling (`AutoFit`) + Proportional Device Emulation
//! - Codex-class Multi-Element Visual Annotation & One-Click "Ask for Changes"
//! - React Fiber / Vue VNode Component Name Detection
//! - Live Console + Fetch/XHR Network Inspector with One-Click Agent Diagnosis
//! - Zero-DOM-Mutation In-Page Find (`⌘F`) & Focused-WebView Shortcut Bridge
//! - Sub-4ms Retina Snapshot Compositing for Zero Z-Order Bleed under GPUI Overlays

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use kui::{
    components::pro_chrome::{
        pro_fold, pro_mix_color, pro_spring_f32, pro_view_transition_fill,
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        pro_icons::{ProIcon, pro_icon, pro_symbol},
    },
};
use kwrok_webview::{
    BrowserIpcEvent, BrowserWebView, CapturedSnapshot, ConsoleLevel, FloatingPopupGuard,
    FloatingPopupTarget, LogicalRect, WebDeviceEmulation, WebViewEvent, WebViewInit,
    is_floating_popup_visible, normalize_omnibox_input,
};

use crate::{
    types::{OfficeKind, SelectionLocator, SelectionTarget},
    ui_motion::{
        MenuPlacement, Tactile, close_button, icon_button_sm, isolated_spinner, menu_caption,
        menu_check, menu_divider, menu_hint, menu_host, menu_icon_item, menu_item,
        primary_button_sm,
        selection::{Group, Item, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_H, CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, FS_UI, ICON_SM,
        R_CARD, R_CTRL, R_PILL, R_SM, StudioPalette, UiLocale, card_box, mono_font, tnum_features,
    },
    workbench::{KarWorkbench, MainStageView, Menu, RightPaneSurface, WorkspaceLayoutMode},
};

pub(crate) const DEVTOOLS_MIN_H: f32 = 136.0;
pub(crate) const DEVTOOLS_MAX_H: f32 = 460.0;

const MAX_CONSOLE_ITEMS: usize = 200;
const MAX_NETWORK_ITEMS: usize = 200;
const MAX_RECENT_URLS: usize = 12;
const MAX_RECENT_TITLES: usize = 128;
const MAX_FAVICON_CACHE: usize = 96;
const MAX_RESIDENT_TAB_BACKINGS: usize = 2;
/// Safari-style live WebContent process cap: beyond 5 tabs, oldest idle background tabs
/// cleanly hibernate (releasing `com.apple.WebKit.WebContent` RAM + `WebKit LayerBacking`
/// IOSurfaces) and seamlessly revive on click without losing URL, title, favicon, or zoom.
pub const MAX_LIVE_WEBVIEWS: usize = 5;
pub(crate) const IDLE_TAB_HIBERNATE_SECS: u64 = 600;
const MAX_ANNOTATIONS_PER_TAB: usize = 12;
pub const MAX_BROWSER_TABS: usize = 24;

const SVG_CROSSHAIR_PICKER: &str = r#"<circle cx="12" cy="12" r="7.5" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="12" r="2.2" fill="currentColor"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3" stroke="currentColor" stroke-linecap="round" stroke-width="1.8"/>"#;
const SVG_CAMERA_SHOT: &str = r#"<path d="M4 8.5A2.5 2.5 0 0 1 6.5 6h1.38a1.5 1.5 0 0 0 1.25-.67l.74-1.11A1.5 1.5 0 0 1 11.12 3.5h1.76a1.5 1.5 0 0 1 1.25.67l.74 1.11a1.5 1.5 0 0 0 1.25.67h1.38A2.5 2.5 0 0 1 20 8.5v8A2.5 2.5 0 0 1 17.5 19h-11A2.5 2.5 0 0 1 4 16.5v-8Z" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="12.2" r="3.2" stroke="currentColor" stroke-width="1.8"/>"#;
const SVG_DEVICE_MOBILE: &str = r#"<rect x="6.5" y="2.5" width="11" height="19" rx="2.4" stroke="currentColor" stroke-width="1.8"/><path d="M10.5 18.5h3" stroke="currentColor" stroke-linecap="round" stroke-width="1.8"/>"#;
const SVG_DEVICE_TABLET: &str = r#"<rect x="4.5" y="2.5" width="15" height="19" rx="2.4" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="18.5" r="0.9" fill="currentColor"/>"#;
const SVG_DEVICE_DESKTOP: &str = r#"<rect x="2.5" y="3.5" width="19" height="13" rx="2" stroke="currentColor" stroke-width="1.75"/><path d="M8.5 20.5h7M12 16.5v4" stroke="currentColor" stroke-linecap="round" stroke-width="1.75"/>"#;
const SVG_DEVICE_FLUID: &str = r#"<rect x="2.5" y="4" width="15.5" height="11.5" rx="1.8" stroke="currentColor" stroke-width="1.7"/><path d="M7.5 19h5.5M10.25 15.5V19" stroke="currentColor" stroke-linecap="round" stroke-width="1.7"/><rect x="15.5" y="9" width="6" height="10.5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.6"/>"#;
const SVG_ROTATE_DEVICE: &str = r#"<path d="M16.5 4.5h3v3M19.2 4.8A8.5 8.5 0 1 0 20.5 12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>"#;
const SVG_TAB_START_PAGE: &str = r#"<circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="1.65"/><path d="M14.9 9.1l-1.7 4.1-4.1 1.7 1.7-4.1 4.1-1.7Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>"#;
const SVG_BRAND_BAIDU: &str = r#"<circle cx="7.4" cy="8.2" r="1.85" fill="currentColor"/><circle cx="10.5" cy="5.7" r="1.85" fill="currentColor"/><circle cx="14.2" cy="5.9" r="1.85" fill="currentColor"/><circle cx="16.9" cy="8.7" r="1.85" fill="currentColor"/><path d="M12.1 10.2c-2.6 0-5.1 2.2-5.1 4.8 0 2 1.4 3.4 3.4 3.4 1.1 0 1.8-.4 2.5-.4.7 0 1.3.4 2.3.4 1.9 0 3.2-1.3 3.2-3.2 0-2.7-3.4-5-6.3-5Z" fill="currentColor"/>"#;
const SVG_BRAND_BING: &str = r#"<path d="M6.5 3.8l4.1 1.45v9.8l5.15-2.95-2.55-1.2 1.6-3.55 5.2 2.45v4.35L10.6 19.8 6.5 17.5V3.8Z" fill="currentColor"/>"#;
const SVG_BRAND_GITHUB: &str = r#"<path fill-rule="evenodd" clip-rule="evenodd" d="M12 2.2a9.8 9.8 0 0 0-3.1 19.1c.5.09.68-.21.68-.48v-1.7c-2.78.6-3.37-1.18-3.37-1.18-.45-1.15-1.11-1.46-1.11-1.46-.91-.62.07-.6.07-.6 1 .07 1.53 1.03 1.53 1.03.9 1.52 2.34 1.08 2.91.83.09-.65.35-1.09.63-1.34-2.22-.25-4.55-1.11-4.55-4.94 0-1.09.39-1.98 1.03-2.68-.1-.25-.45-1.27.1-2.64 0 0 .84-.27 2.75 1.02a9.58 9.58 0 0 1 5 0c1.91-1.29 2.75-1.02 2.75-1.02.55 1.37.2 2.39.1 2.64.64.7 1.03 1.59 1.03 2.68 0 3.84-2.34 4.68-4.57 4.93.36.31.68.92.68 1.85v2.75c0 .27.18.58.69.48A9.8 9.8 0 0 0 12 2.2Z" fill="currentColor"/>"#;
const SVG_BRAND_MDN: &str = r#"<path d="M3.2 16.5L6.1 7.5h2.2l-2.9 9H3.2Zm5.1 0V7.5h2.1l2.4 5.6 2.4-5.6h2.1v9h-1.9v-5.7l-2 4.6h-1.2l-2-4.6v5.7H8.3Zm10.8 1h2.7v-1.6h-2.7v1.6Z" fill="currentColor"/>"#;
const SVG_BRAND_APPLE: &str = r#"<path d="M16.36 12.68c.02 2.18 1.91 2.9 1.93 2.91-.02.05-.3 1.03-.99 2.04-.6.88-1.22 1.75-2.2 1.77-.96.02-1.27-.57-2.37-.57-1.1 0-1.45.55-2.36.59-.95.04-1.67-.95-2.27-1.82-1.24-1.79-2.19-5.06-.91-7.28.63-1.1 1.77-1.8 3-1.82.94-.02 1.82.63 2.39.63.57 0 1.64-.78 2.77-.67.47.02 1.8.19 2.65 1.44-.07.04-1.58.92-1.64 2.78ZM14.55 6.8c.5-.61.84-1.45.75-2.3-.72.03-1.6.48-2.12 1.09-.46.53-.87 1.4-.76 2.22.81.06 1.63-.41 2.13-1.01Z" fill="currentColor"/>"#;
const SVG_BRAND_YOUTUBE: &str = r#"<path d="M9.8 8.2l6.2 3.8-6.2 3.8V8.2Z" fill="currentColor"/>"#;
const SVG_BRAND_GOOGLE: &str = r#"<path d="M19.6 12.2c0-.6-.05-1.18-.16-1.74H12v3.3h4.28a3.66 3.66 0 0 1-1.59 2.4v2h2.57c1.5-1.38 2.34-3.42 2.34-5.96Z" fill="currentColor"/><path d="M12 20c2.14 0 3.94-.7 5.25-1.92l-2.57-2c-.71.48-1.62.76-2.68.76-2.06 0-3.8-1.39-4.43-3.26H4.92v2.05A8 8 0 0 0 12 20Z" fill="currentColor" opacity="0.82"/><path d="M7.57 13.58a4.8 4.8 0 0 1 0-3.16V8.37H4.92a8 8 0 0 0 0 7.26l2.65-2.05Z" fill="currentColor" opacity="0.65"/><path d="M12 7.16c1.16 0 2.21.4 3.03 1.18l2.27-2.27A7.96 7.96 0 0 0 12 4a8 8 0 0 0-7.08 4.37l2.65 2.05c.63-1.87 2.37-3.26 4.43-3.26Z" fill="currentColor" opacity="0.9"/>"#;
const SVG_BRAND_BILIBILI: &str = r#"<path d="M8.2 4.2l2.1 2.3h3.4l2.1-2.3M5.5 6.5h13A2.3 2.3 0 0 1 20.8 8.8v7.6a2.3 2.3 0 0 1-2.3 2.3h-13a2.3 2.3 0 0 1-2.3-2.3V8.8a2.3 2.3 0 0 1 2.3-2.3Zm3.3 4.3v2.4m6.4-2.4v2.4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.85" fill="none"/>"#;
const SVG_DUPLICATE_TAB: &str = r#"<rect x="8" y="8" width="11.5" height="11.5" rx="2.2" stroke="currentColor" stroke-width="1.75"/><path d="M5.5 15.5H5a2 2 0 0 1-2-2V5.5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v.5" stroke="currentColor" stroke-linecap="round" stroke-width="1.75"/>"#;

/// Pre-rasterize Browser & Start-Page vector icons AND Retina CJK/symbol glyph bitmaps into
/// GPUI's GPU `sprite_atlas` on Window Startup Frame 1 (`opacity: 0.0`) so clicking `浏览器`
/// (`⌘⇧B`) for the very first time has `0` `usvg` or CoreGraphics `CTFontDrawGlyphs` misses
/// and stays well below the `8.33ms` 120fps single-frame budget even on cold first open!
pub(crate) fn render_browser_svg_atlas_prewarm(s: &StudioPalette, cx: &App) -> AnyElement {
    let c = gpui::transparent_black();
    let warm_chars = "浏览器输入网址、localhost端口，或直接搜索网页…必应百度GitHubMDN文档最近访问全宽恢复分栏点选批注流式响应新标签页Apple中国大陆官方网站Microsoft变更文件终端保存关闭100%1:1⌘⇧BLT↵/";
    div()
        .absolute()
        .left_0()
        .top_0()
        .opacity(0.)
        .flex()
        .items_center()
        .child(pro_symbol("0 0 24 24", SVG_TAB_START_PAGE, 14., c))
        .child(pro_symbol("0 0 24 24", SVG_CROSSHAIR_PICKER, 14., c))
        .child(pro_symbol("0 0 24 24", SVG_CAMERA_SHOT, 14., c))
        .child(pro_symbol("0 0 24 24", SVG_DEVICE_FLUID, 13.5, c))
        .child(pro_symbol("0 0 24 24", SVG_DEVICE_MOBILE, 13.5, c))
        .child(pro_symbol(
            "0 0 24 24",
            r#"<path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>"#,
            12.5,
            c,
        ))
        .child(pro_symbol(
            "0 0 24 24",
            r#"<path d="M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>"#,
            12.5,
            c,
        ))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BING, 28. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BING, 16. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BING, 14. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BAIDU, 28. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BAIDU, 16. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_BAIDU, 14. * 0.76, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_GITHUB, 28. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_GITHUB, 16. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_GITHUB, 14. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_MDN, 28. * 0.80, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_APPLE, 16. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_APPLE, 14. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_YOUTUBE, 16. * 0.78, c))
        .child(pro_symbol("0 0 24 24", SVG_BRAND_YOUTUBE, 14. * 0.78, c))
        .child(pro_icon(ProIcon::ArrowLeft, ICON_SM, c))
        .child(pro_icon(ProIcon::ArrowRight, ICON_SM, c))
        .child(pro_icon(ProIcon::Refresh, ICON_SM, c))
        .child(pro_icon(ProIcon::Home, ICON_SM, c))
        .child(pro_icon(ProIcon::Plus, ICON_SM, c))
        .child(pro_icon(ProIcon::MoreHorizontal, ICON_SM, c))
        .child(pro_icon(ProIcon::Close, ICON_SM, c))
        .child(pro_icon(ProIcon::Search, 12.5, c))
        .child(pro_icon(ProIcon::Search, 14.5, c))
        .child(pro_icon(ProIcon::ChevronRight, 12., c))
        .child(
            div()
                .text_size(s.font_size(FS_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c)
                .child("浏览器"),
        )
        .child(
            div()
                .text_size(s.font_size(FS_UI))
                .text_color(c)
                .child(warm_chars),
        )
        .child(
            div()
                .text_size(s.font_size(FS_CONTROL))
                .text_color(c)
                .child(warm_chars),
        )
        .child(
            div()
                .text_size(s.font_size(FS_META))
                .text_color(c)
                .child(warm_chars),
        )
        .child(
            div()
                .text_size(s.font_size(FS_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c)
                .child(warm_chars),
        )
        .child(
            div()
                .text_size(s.font_size(FS_META))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c)
                .child("必应搜索百度GitHubMDN文档最近访问浏览器"),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .font_features(tnum_features())
                .text_color(c)
                .child("流式 1:1 100% 手机 390"),
        )
        .child(
            div()
                .font_family(mono_font(cx))
                .text_size(px(FS_TAG))
                .text_color(c)
                .child("⌘⇧B ⌘L ⌘T ↵ cn.bing.com baidu.com github.com developer.mozilla.org apple.com.cn youtube.com"),
        )
        .child(
            div()
                .font_family(mono_font(cx))
                .text_size(px(10.))
                .text_color(c)
                .child("cn.bing.com baidu.com github.com developer.mozilla.org www.apple.com.cn www.youtube.com"),
        )
        .child(
            div()
                .font_family(mono_font(cx))
                .text_size(px(10.5))
                .text_color(c)
                .child("apple.com.cn baidu.com github.com youtube.com"),
        )
        .into_any_element()
}

#[derive(Clone)]
pub enum FaviconSlot {
    Loading,
    Ready {
        image: Arc<RenderImage>,
        dark_on_transparent: bool,
    },
    Failed(Instant),
}

#[derive(Clone, Debug)]
pub struct BrowserTabDrag {
    pub tab_id: u64,
    pub press_mouse_x: f32,
    pub current_mouse_x: f32,
    pub origin_slot_x: f32,
    pub tab_stride: f32,
    pub max_x: f32,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserViewportPreset {
    /// Native 1:1 CSS pixel viewport (`window.innerWidth == pane_width`), default mode.
    #[default]
    Fluid,
    /// Proportional 1440×900 widescreen desktop frame scaled to fit 100% inside the stage.
    Desktop1440,
    /// Proportional 820×1180 iPad frame (supports portrait/landscape rotation) scaled to fit 100%.
    Tablet,
    /// Proportional 390×844 iPhone frame (supports portrait/landscape rotation) scaled to fit 100%.
    Mobile,
}

impl BrowserViewportPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Fluid => Self::Desktop1440,
            Self::Desktop1440 => Self::Tablet,
            Self::Tablet => Self::Mobile,
            Self::Mobile => Self::Fluid,
        }
    }

    pub fn base_device_size(self) -> Option<(f32, f32)> {
        match self {
            Self::Fluid => None,
            Self::Desktop1440 => Some((1440., 900.)),
            Self::Tablet => Some((820., 1180.)),
            Self::Mobile => Some((390., 844.)),
        }
    }

    pub fn device_dimensions(self, landscape: bool) -> Option<(f32, f32)> {
        let (w, h) = self.base_device_size()?;
        if landscape && matches!(self, Self::Mobile | Self::Tablet) {
            Some((h, w))
        } else {
            Some((w, h))
        }
    }

    pub fn device_emulation(self) -> WebDeviceEmulation {
        match self {
            Self::Mobile => WebDeviceEmulation::Mobile,
            Self::Tablet => WebDeviceEmulation::Tablet,
            Self::Fluid | Self::Desktop1440 => WebDeviceEmulation::Desktop,
        }
    }

    /// Compute `(optional_device_frame_size_pts, fit_scale)` so 100% of the target viewport
    /// fits cleanly inside `(stage_w, stage_h)` without clipping on any screen or split size.
    pub fn compute_fit_layout(
        self,
        stage_w: f32,
        stage_h: f32,
        detected_content_w: Option<f32>,
        landscape: bool,
    ) -> (Option<(f32, f32)>, f64) {
        match self.device_dimensions(landscape) {
            Some((dev_w, dev_h)) => {
                let avail_w = (stage_w - 32.).max(80.);
                let avail_h = (stage_h - 62.).max(80.);
                let fit = (avail_w / dev_w).min(avail_h / dev_h).min(1.0);
                let fw = (dev_w * fit).round().max(64.);
                let fh = (dev_h * fit).round().max(64.);
                // iOS Mobile Safari shrink-to-fit: when a fixed-width desktop page (e.g. 1120px PC
                // layout with no mobile stylesheet) is wider than `dev_w`, proportionally scale
                // `pageZoom` so 100% of the page width fits cleanly inside `(fw, fh)` without clipping!
                let content_scale = match detected_content_w {
                    Some(cw) if cw > dev_w + 8.0 => dev_w / cw.clamp(dev_w, 1920.0),
                    _ => 1.0,
                };
                (Some((fw, fh)), f64::from(fit * content_scale))
            }
            None => (None, 1.0),
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Fluid => "流式响应 1:1",
            Self::Desktop1440 => "桌面画框 1440×900",
            Self::Tablet => "平板 iPad 820×1180",
            Self::Mobile => "手机 iPhone 390×844",
        }
    }

    pub fn short_zh(self) -> &'static str {
        match self {
            Self::Fluid => "流式 1:1",
            Self::Desktop1440 => "桌面 1440",
            Self::Tablet => "平板 820",
            Self::Mobile => "手机 390",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Fluid => "Fluid 1:1",
            Self::Desktop1440 => "Desktop 1440×900",
            Self::Tablet => "Tablet 820×1180",
            Self::Mobile => "Mobile 390×844",
        }
    }

    pub fn short_en(self) -> &'static str {
        match self {
            Self::Fluid => "Fluid 1:1",
            Self::Desktop1440 => "1440px",
            Self::Tablet => "820px",
            Self::Mobile => "390px",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserDevToolsTab {
    #[default]
    Console,
    Network,
}

#[derive(Clone, Debug)]
pub struct BrowserConsoleItem {
    pub level: ConsoleLevel,
    pub message: String,
    pub source: String,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug)]
pub struct BrowserNetworkItem {
    pub method: String,
    pub url: String,
    pub status: u16,
    pub ok: bool,
    pub duration_ms: u32,
    pub initiator: String,
    pub error: String,
    pub timestamp_ms: u64,
}

/// Codex-style visual DOM annotation pinned onto a live page element.
#[derive(Clone, Debug)]
pub struct BrowserAnnotation {
    pub index: usize,
    pub url: String,
    pub page_title: String,
    pub selector: String,
    pub tag_name: String,
    pub component_name: String,
    pub text_excerpt: String,
    pub html_snippet: String,
    pub bounds_summary: String,
    pub computed_styles: String,
    pub note: String,
}

pub struct BrowserTab {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub favicon_url: String,
    pub loading: bool,
    pub load_progress: f32,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Layout `pageZoom` factor (`⌘+` / `⌘-` / menu zoom, default `1.0`).
    pub zoom: f64,
    /// Optical GPU `magnification` mirror from native Safari trackpad pinch / smart zoom (`>= 1.0`).
    pub magnification: f64,
    pub last_fit_scale: f64,
    pub detected_content_width: Option<f32>,
    pub detected_overflow_width: Option<f32>,
    pub stage_size: Option<(f32, f32)>,
    pub viewport: BrowserViewportPreset,
    pub device_landscape: bool,
    pub in_window_fullscreen: bool,
    pub inspect_mode: bool,
    pub annotations: Vec<BrowserAnnotation>,
    pub selected_annotation_idx: Option<usize>,
    pub console: VecDeque<BrowserConsoleItem>,
    pub error_count: usize,
    pub warn_count: usize,
    pub network: VecDeque<BrowserNetworkItem>,
    pub failed_network_count: usize,
    pub webview: Option<Rc<BrowserWebView>>,
    pub pending_html: Option<String>,
    pub pending_navigation_url: Option<String>,
    pub last_bounds: LogicalRect,
    pub last_visible: bool,
    pub last_dark_canvas: Option<bool>,
    pub backing_image: Option<Arc<RenderImage>>,
    pub backing_dirty: bool,
    pub backing_touch_seq: u64,
    pub last_backing_refresh_at: Option<Instant>,
    pub snapshot_dims: Option<(u32, u32)>,
    pub resize_snap_seq: u64,
    pub last_error_banner: Option<String>,
    pub page_load_failed: bool,
    pub nav_seq: u64,
    pub wv_epoch: u64,
    pub custom_title_pinned: bool,
    pub opened_by_script: bool,
    pub created_at: Instant,
    pub last_active_at: Instant,
    pub pull_refresh_started_at: Option<Instant>,
    pub last_corrupted_heal: Option<(String, Instant)>,
}

impl BrowserTab {
    fn new(id: u64) -> Self {
        Self {
            id,
            url: String::new(),
            title: String::new(),
            favicon_url: String::new(),
            loading: false,
            load_progress: 0.0,
            can_go_back: false,
            can_go_forward: false,
            zoom: 1.0,
            magnification: 1.0,
            last_fit_scale: 1.0,
            detected_content_width: None,
            detected_overflow_width: None,
            stage_size: None,
            viewport: BrowserViewportPreset::Fluid,
            device_landscape: false,
            in_window_fullscreen: false,
            inspect_mode: false,
            annotations: Vec::new(),
            selected_annotation_idx: None,
            console: VecDeque::new(),
            error_count: 0,
            warn_count: 0,
            network: VecDeque::new(),
            failed_network_count: 0,
            webview: None,
            pending_html: None,
            pending_navigation_url: None,
            last_bounds: LogicalRect::default(),
            last_visible: false,
            last_dark_canvas: None,
            backing_image: None,
            backing_dirty: true,
            backing_touch_seq: 0,
            last_backing_refresh_at: None,
            snapshot_dims: None,
            resize_snap_seq: 0,
            last_error_banner: None,
            page_load_failed: false,
            nav_seq: 0,
            wv_epoch: 0,
            custom_title_pinned: false,
            opened_by_script: false,
            created_at: Instant::now(),
            last_active_at: Instant::now(),
            pull_refresh_started_at: None,
            last_corrupted_heal: None,
        }
    }

    pub(crate) fn clear_backing_into(&mut self, retired: &mut Vec<Arc<RenderImage>>) {
        if let Some(old) = self.backing_image.take() {
            retired.push(old);
        }
        self.snapshot_dims = None;
        self.backing_dirty = true;
    }

    pub fn effective_user_zoom(&self) -> f64 {
        (self.zoom * self.magnification).clamp(0.4, 2.5)
    }

    pub(crate) fn replace_backing_into(
        &mut self,
        next: Arc<RenderImage>,
        dims: (u32, u32),
        touch_seq: u64,
        retired: &mut Vec<Arc<RenderImage>>,
    ) {
        if let Some(old) = self.backing_image.replace(next) {
            retired.push(old);
        }
        self.snapshot_dims = Some(dims);
        self.backing_dirty = false;
        self.backing_touch_seq = touch_seq;
    }

    pub fn display_title(&self, zh: bool) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
        if !self.url.is_empty() {
            return compact_url_display(&self.url);
        }
        if zh {
            "新标签页".into()
        } else {
            "New Tab".into()
        }
    }

    pub fn effective_zoom(&self) -> f64 {
        (self.last_fit_scale * self.zoom).clamp(0.18, 3.5)
    }

    pub fn effective_detected_width(&self) -> Option<f32> {
        if self.viewport.base_device_size().is_some() {
            self.detected_overflow_width
        } else {
            self.detected_content_width
        }
    }

    pub fn clear_detected_widths(&mut self) {
        self.detected_content_width = None;
        self.detected_overflow_width = None;
    }

    pub fn flip_device_orientation(&mut self) {
        self.device_landscape = !self.device_landscape;
        if let Some((dev_w, _)) = self.viewport.device_dimensions(self.device_landscape)
            && self.detected_overflow_width.is_some_and(|ow| ow <= dev_w + 8.0)
        {
            self.detected_overflow_width = None;
        }
        let (sw, sh) = self.stage_size.unwrap_or((
            self.last_bounds.width.max(360.0),
            self.last_bounds.height.max(480.0),
        ));
        let (_, fit) = self.viewport.compute_fit_layout(
            sw,
            sh,
            self.effective_detected_width(),
            self.device_landscape,
        );
        self.last_fit_scale = fit;
        let uz = self.zoom;
        if let Some(ref wv) = self.webview {
            wv.set_user_zoom(fit, uz);
            if let Err(err) = wv.eval_fire_and_forget(
                "if (window.__kwrokReportState) { setTimeout(window.__kwrokReportState, 80); setTimeout(window.__kwrokReportState, 220); }",
            ) {
                log::debug!("report state after orientation flip skipped: {err}");
            }
        }
    }

    fn push_console(&mut self, item: BrowserConsoleItem) {
        match item.level {
            ConsoleLevel::Error => self.error_count = self.error_count.saturating_add(1),
            ConsoleLevel::Warn => self.warn_count = self.warn_count.saturating_add(1),
            _ => {}
        }
        if self.console.len() >= MAX_CONSOLE_ITEMS
            && let Some(removed) = self.console.pop_front()
        {
            match removed.level {
                ConsoleLevel::Error => self.error_count = self.error_count.saturating_sub(1),
                ConsoleLevel::Warn => self.warn_count = self.warn_count.saturating_sub(1),
                _ => {}
            }
        }
        self.console.push_back(item);
    }

    pub fn clear_console(&mut self) {
        self.console.clear();
        self.error_count = 0;
        self.warn_count = 0;
    }

    fn push_network(&mut self, item: BrowserNetworkItem) {
        let is_fail = !item.ok || item.status >= 400 || item.status == 0;
        if is_fail {
            self.failed_network_count = self.failed_network_count.saturating_add(1);
        }
        if self.network.len() >= MAX_NETWORK_ITEMS
            && let Some(removed) = self.network.pop_front()
            && (!removed.ok || removed.status >= 400 || removed.status == 0)
        {
            self.failed_network_count = self.failed_network_count.saturating_sub(1);
        }
        self.network.push_back(item);
    }

    pub fn clear_network(&mut self) {
        self.network.clear();
        self.failed_network_count = 0;
    }

    fn reindex_annotations(&mut self) {
        for (i, ann) in self.annotations.iter_mut().enumerate() {
            ann.index = i + 1;
        }
        if self.annotations.is_empty() {
            self.selected_annotation_idx = None;
        } else if let Some(sel) = self.selected_annotation_idx
            && sel >= self.annotations.len()
        {
            self.selected_annotation_idx = Some(self.annotations.len() - 1);
        }
    }

    pub fn sync_pins_to_webview(&self) {
        let Some(ref wv) = self.webview else {
            return;
        };
        let pins: Vec<serde_json::Value> = self
            .annotations
            .iter()
            .map(|a| {
                serde_json::json!({
                    "index": a.index,
                    "selector": a.selector,
                    "tag": a.tag_name,
                    "component": a.component_name,
                    "note": a.note,
                    "bounds": a.bounds_summary,
                })
            })
            .collect();
        let json_str = serde_json::to_string(&pins).unwrap_or_else(|_| "[]".into());
        wv.sync_pins(&json_str);
    }

    pub fn clear_annotations(&mut self) {
        self.annotations.clear();
        self.selected_annotation_idx = None;
        self.sync_pins_to_webview();
    }

    /// Build a unified `SelectionTarget` representing all pinned visual annotations on this tab.
    pub fn compose_annotations_target(&self) -> Option<SelectionTarget> {
        let first = self.annotations.first()?;
        let host_label = compact_url_display(&self.url);
        let doc_name = if !host_label.is_empty() {
            host_label
        } else if !first.page_title.is_empty() {
            first.page_title.clone()
        } else {
            "Web Page".into()
        };

        if self.annotations.len() == 1 {
            let tag_display = if first.component_name.is_empty() {
                first.tag_name.clone()
            } else {
                format!("{} · {}", first.component_name, first.tag_name)
            };
            let excerpt = if !first.note.trim().is_empty() {
                format!("批注：{}" , first.note.trim())
            } else if !first.text_excerpt.is_empty() {
                first.text_excerpt.clone()
            } else {
                first.selector.clone()
            };
            let mut snippet = first.html_snippet.clone();
            if !first.note.trim().is_empty() {
                snippet = format!("<!-- 用户元素批注: {} -->\n{}", first.note.trim(), snippet);
            }
            return Some(SelectionTarget {
                tab_id: self.id,
                file_path: None,
                doc_name,
                kind: OfficeKind::Word,
                base_revision: None,
                locator: SelectionLocator::WebElement {
                    url: first.url.clone(),
                    page_title: first.page_title.clone(),
                    selector: first.selector.clone(),
                    tag_name: tag_display,
                    bounds_summary: first.bounds_summary.clone(),
                    computed_styles: first.computed_styles.clone(),
                    html_snippet: snippet,
                },
                excerpt,
            });
        }

        let mut combined_html = String::new();
        let mut combined_styles = String::new();
        for ann in &self.annotations {
            if !combined_html.is_empty() {
                combined_html.push_str("\n\n");
            }
            let comp = if ann.component_name.is_empty() {
                String::new()
            } else {
                format!(" [{}]", ann.component_name)
            };
            let note_line = if ann.note.trim().is_empty() {
                "(待补充修改说明)".to_owned()
            } else {
                ann.note.trim().to_owned()
            };
            combined_html.push_str(&format!(
                "<!-- 标注 #{} · <{}>{} ({}) | 尺寸: {} | 批注: {} -->\n{}",
                ann.index,
                ann.tag_name,
                comp,
                ann.selector,
                ann.bounds_summary,
                note_line,
                ann.html_snippet
            ));
            if !ann.computed_styles.is_empty() {
                if !combined_styles.is_empty() {
                    combined_styles.push_str(" | ");
                }
                combined_styles.push_str(&format!("#{}: {}", ann.index, ann.computed_styles));
            }
        }
        let notes_excerpt: Vec<String> = self
            .annotations
            .iter()
            .map(|a| {
                if a.note.trim().is_empty() {
                    format!("#{} <{}>", a.index, a.tag_name)
                } else {
                    format!("#{} <{}>: {}", a.index, a.tag_name, a.note.trim())
                }
            })
            .collect();

        Some(SelectionTarget {
            tab_id: self.id,
            file_path: None,
            doc_name,
            kind: OfficeKind::Word,
            base_revision: None,
            locator: SelectionLocator::WebElement {
                url: first.url.clone(),
                page_title: first.page_title.clone(),
                selector: first.selector.clone(),
                tag_name: format!("{} 处网页标注", self.annotations.len()),
                bounds_summary: format!("共标注 {} 个 DOM 节点", self.annotations.len()),
                computed_styles: combined_styles,
                html_snippet: combined_html,
            },
            excerpt: notes_excerpt.join("；"),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotPurpose {
    CacheOnly,
    AttachToChat,
    AttachAndSubmitAnnotations,
}

pub(crate) struct WorkspaceHtmlCache {
    pub(crate) workspace: PathBuf,
    pub(crate) files: Arc<[PathBuf]>,
    pub(crate) updated_at: Option<Instant>,
    pub(crate) refreshing: bool,
}

/// macOS Safari adaptive tab-bar geometry solver:
/// - Single tab: spacious consistent pill (`single_w`, avoiding single-tab collapse).
/// - Comfortable multi-tab (`avail_w / tab_count >= min_comfortable_w`): uniform readable pills.
/// - Crowded Safari mode (`avail_w / tab_count < min_comfortable_w`): active tab stays expanded
///   as a readable centered capsule (`132..active_crowded_max`) while inactive tabs gracefully
///   compress into crisp centered favicon-only tiles (`38..73px`) separated by thin hairlines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SafariTabLayout {
    pub active_w: f32,
    pub inactive_w: f32,
    pub compact_inactive: bool,
    pub total_w: f32,
}

impl SafariTabLayout {
    pub(crate) fn compute(
        avail_w: f32,
        tab_count: usize,
        single_w: f32,
        min_comfortable_w: f32,
        max_w: f32,
        active_crowded_max: f32,
    ) -> Self {
        if tab_count == 0 {
            return Self {
                active_w: 0.0,
                inactive_w: 0.0,
                compact_inactive: false,
                total_w: 0.0,
            };
        }
        if tab_count == 1 {
            let w = single_w.min(avail_w).max(112.0).floor();
            return Self {
                active_w: w,
                inactive_w: w,
                compact_inactive: false,
                total_w: w,
            };
        }
        let uniform = (avail_w / (tab_count as f32)).floor();
        if uniform >= min_comfortable_w {
            let w = uniform.clamp(min_comfortable_w, max_w).floor();
            return Self {
                active_w: w,
                inactive_w: w,
                compact_inactive: false,
                total_w: w * (tab_count as f32),
            };
        }
        let inactive_count = (tab_count - 1) as f32;
        let max_active_fit = (avail_w - inactive_count * 38.0).max(124.0);
        let active_w = (avail_w * 0.34)
            .clamp(132.0, active_crowded_max)
            .min(max_active_fit)
            .max(124.0)
            .floor();
        let inactive_w = ((avail_w - active_w) / inactive_count)
            .clamp(38.0, (min_comfortable_w - 2.0).max(38.0))
            .floor();
        let compact_inactive = inactive_w < 74.0;
        let total_w = active_w + inactive_w * inactive_count;
        Self {
            active_w,
            inactive_w,
            compact_inactive,
            total_w,
        }
    }

    pub(crate) fn slot_x(&self, idx: usize, active_idx: usize) -> f32 {
        if idx <= active_idx {
            (idx as f32) * self.inactive_w
        } else {
            self.active_w + ((idx - 1) as f32) * self.inactive_w
        }
    }

    pub(crate) fn slot_w(&self, idx: usize, active_idx: usize) -> f32 {
        if idx == active_idx {
            self.active_w
        } else {
            self.inactive_w
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClosedBrowserTab {
    pub url: String,
    pub title: String,
    pub viewport: BrowserViewportPreset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OmniboxSuggestionKind {
    History,
    LocalDev,
    Domain,
    DirectUrl,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmniboxSuggestion {
    pub kind: OmniboxSuggestionKind,
    pub title: String,
    pub subtitle: String,
    pub target_url: String,
    /// Inline ghost completion suffix when `query` is a case-insensitive prefix of `domain`.
    pub inline_completion: Option<String>,
}

const POPULAR_OMNIBOX_DOMAINS: &[(&str, &str)] = &[
    ("youtube.com", "YouTube"),
    ("github.com", "GitHub"),
    ("google.com", "Google"),
    ("bilibili.com", "哔哩哔哩 Bilibili"),
    ("cn.bing.com", "必应 Bing"),
    ("baidu.com", "百度 Baidu"),
    ("docs.rs", "Docs.rs"),
    ("developer.mozilla.org", "MDN Web Docs"),
    ("vercel.com", "Vercel"),
    ("figma.com", "Figma"),
    ("linear.app", "Linear"),
    ("npmjs.com", "npm"),
    ("stackoverflow.com", "Stack Overflow"),
    ("zhihu.com", "知乎 Zhihu"),
    ("x.com", "X"),
    ("claude.ai", "Claude"),
    ("chatgpt.com", "ChatGPT"),
    ("localhost:3000", "Local Dev :3000"),
    ("localhost:5173", "Vite Dev :5173"),
    ("localhost:8080", "Local Server :8080"),
];

pub fn compute_omnibox_suggestions(
    raw_query: &str,
    recent_urls: &[String],
    recent_titles: &HashMap<String, String>,
    loc: UiLocale,
) -> Vec<OmniboxSuggestion> {
    let q = raw_query.trim();
    let ql = q.to_ascii_lowercase();
    let mut out: Vec<OmniboxSuggestion> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();

    let mut push_unique = |item: OmniboxSuggestion| {
        if out.len() >= 6 {
            return;
        }
        let key = item.target_url.to_ascii_lowercase();
        if seen_urls.insert(key) {
            out.push(item);
        }
    };

    if ql.is_empty() {
        for u in recent_urls.iter().take(4) {
            let pretty = pretty_url_display(u);
            let title = recent_titles
                .get(u)
                .filter(|t| !t.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| pretty.clone());
            push_unique(OmniboxSuggestion {
                kind: OmniboxSuggestionKind::History,
                title,
                subtitle: pretty,
                target_url: u.clone(),
                inline_completion: None,
            });
        }
        for &(dom, name) in &[
            ("localhost:3000", "Local Dev :3000"),
            ("localhost:5173", "Vite Dev :5173"),
            ("github.com", "GitHub"),
            ("youtube.com", "YouTube"),
        ] {
            let target = if dom.starts_with("localhost") {
                format!("http://{dom}")
            } else {
                format!("https://{dom}")
            };
            push_unique(OmniboxSuggestion {
                kind: if dom.starts_with("localhost") {
                    OmniboxSuggestionKind::LocalDev
                } else {
                    OmniboxSuggestionKind::Domain
                },
                title: name.to_owned(),
                subtitle: dom.to_owned(),
                target_url: target,
                inline_completion: None,
            });
        }
        return out;
    }

    // 1. Bare numeric port shortcut (e.g. "3000" or ":5173" -> http://localhost:3000)
    let stripped_port = ql.trim_start_matches(':');
    if !stripped_port.is_empty()
        && stripped_port.len() <= 5
        && stripped_port.chars().all(|c| c.is_ascii_digit())
        && let Ok(port) = stripped_port.parse::<u16>()
        && port > 0
    {
        push_unique(OmniboxSuggestion {
            kind: OmniboxSuggestionKind::LocalDev,
            title: format!("localhost:{port}"),
            subtitle: format!("http://localhost:{port}"),
            target_url: format!("http://localhost:{port}"),
            inline_completion: None,
        });
    }

    // 2. Direct URL/domain match if input already looks like a host/URL
    let looks_like_url = !q.contains(' ')
        && (ql.starts_with("http://")
            || ql.starts_with("https://")
            || ql.starts_with("localhost")
            || ql.starts_with("127.0.0.1")
            || (ql.contains('.') && !ql.starts_with('.') && !ql.ends_with('.')));
    if looks_like_url && let Some(normalized) = normalize_omnibox_input(q, None) {
        push_unique(OmniboxSuggestion {
            kind: OmniboxSuggestionKind::DirectUrl,
            title: pretty_url_display(&normalized),
            subtitle: loc.pick("前往网址", "Open URL").to_owned(),
            target_url: normalized,
            inline_completion: None,
        });
    }

    // 3. Visited history matching URL or page title
    for u in recent_urls {
        let ul = u.to_ascii_lowercase();
        let pretty = pretty_url_display(u);
        let pl = pretty.to_ascii_lowercase();
        let title = recent_titles
            .get(u)
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| pretty.clone());
        let tl = title.to_ascii_lowercase();
        if ul.contains(&ql) || pl.contains(&ql) || tl.contains(&ql) {
            let inline = pl.strip_prefix(&ql).filter(|s| !s.is_empty()).map(str::to_owned);
            push_unique(OmniboxSuggestion {
                kind: OmniboxSuggestionKind::History,
                title,
                subtitle: pretty,
                target_url: u.clone(),
                inline_completion: inline,
            });
        }
    }

    // 4. Curated domain prefix & substring completions
    for &(dom, name) in POPULAR_OMNIBOX_DOMAINS {
        let dl = dom.to_ascii_lowercase();
        let nl = name.to_ascii_lowercase();
        if dl.starts_with(&ql) || nl.starts_with(&ql) || dl.contains(&ql) || nl.contains(&ql) {
            let is_local = dom.starts_with("localhost");
            let target = if is_local {
                format!("http://{dom}")
            } else {
                format!("https://{dom}")
            };
            let inline = dl.strip_prefix(&ql).filter(|s| !s.is_empty()).map(str::to_owned);
            push_unique(OmniboxSuggestion {
                kind: if is_local {
                    OmniboxSuggestionKind::LocalDev
                } else {
                    OmniboxSuggestionKind::Domain
                },
                title: name.to_owned(),
                subtitle: dom.to_owned(),
                target_url: target,
                inline_completion: inline,
            });
        }
    }

    // 5. Web search fallback (Grok Build style: always available cleanly at the bottom)
    let search_url = format!("https://cn.bing.com/search?q={}", url_encode_query(q));
    push_unique(OmniboxSuggestion {
        kind: OmniboxSuggestionKind::Search,
        title: q.to_owned(),
        subtitle: loc.pick("网页搜索", "Search the web").to_owned(),
        target_url: search_url,
        inline_completion: None,
    });

    out
}

/// Pure Grok Build omnibox popover open condition:
/// NEVER opens on unclicked URL bar, untouched active URL, or empty input.
pub fn should_open_omnibox_dropdown(
    editing: bool,
    focused: bool,
    user_typed: bool,
    query: &str,
    suggestion_count: usize,
) -> bool {
    editing && focused && user_typed && !query.trim().is_empty() && suggestion_count > 0
}

/// Split a URL into `(scheme, host_and_port, path_query_hash)` matching Grok Build's
/// dimmed-scheme / crisp-host / dimmed-path unfocused omnibox styling.
pub fn split_url_for_grok_display(url: &str) -> (&str, &str, &str) {
    let trimmed = url.trim();
    let (scheme, after_scheme) = if let Some(rest) = trimmed.strip_prefix("https://") {
        ("https://", rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http://", rest)
    } else {
        return ("", trimmed, "");
    };
    let split_at = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let (host_port, tail) = after_scheme.split_at(split_at);
    let clean_tail = if tail == "/" { "" } else { tail };
    (scheme, host_port, clean_tail)
}

/// Split `text` into alternating `(segment, is_match)` runs for case-insensitive
/// query-substring highlighting inside Grok Build autocomplete rows.
pub fn split_highlight_runs(text: &str, query: &str) -> Vec<(String, bool)> {
    let q = query.trim();
    if q.is_empty() || text.is_empty() {
        return vec![(text.to_owned(), false)];
    }
    let t_chars: Vec<char> = text.chars().collect();
    let q_chars: Vec<char> = q
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    if q_chars.is_empty() || q_chars.len() > t_chars.len() {
        return vec![(text.to_owned(), false)];
    }
    let t_lower: Vec<char> = t_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut runs: Vec<(String, bool)> = Vec::new();
    let mut i = 0usize;
    let mut plain_start = 0usize;
    let qlen = q_chars.len();
    while i + qlen <= t_lower.len() {
        if t_lower[i..i + qlen] == q_chars[..] {
            if plain_start < i {
                runs.push((t_chars[plain_start..i].iter().collect(), false));
            }
            runs.push((t_chars[i..i + qlen].iter().collect(), true));
            i += qlen;
            plain_start = i;
        } else {
            i += 1;
        }
    }
    if plain_start < t_chars.len() {
        runs.push((t_chars[plain_start..].iter().collect(), false));
    }
    if runs.is_empty() {
        vec![(text.to_owned(), false)]
    } else {
        runs
    }
}

fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{other:02X}");
            }
        }
    }
    out
}

pub struct BrowserHost {
    pub tabs: Vec<BrowserTab>,
    pub active_idx: usize,
    next_id: u64,
    pub recently_closed_tabs: Vec<ClosedBrowserTab>,
    pub address_editor: Entity<Editor>,
    pub start_address_editor: Entity<Editor>,
    pub eval_editor: Entity<Editor>,
    pub annotation_editor: Entity<Editor>,
    pub find_editor: Entity<Editor>,
    pub omnibox_selected_idx: Option<usize>,
    /// True ONLY after the user explicitly clicks the URL bar or presses `⌘L`.
    pub omnibox_editing: bool,
    /// True ONLY after the user actually types or presses Up/Down while editing the URL bar.
    pub omnibox_user_typed: bool,
    /// Window-space bounds of `#browser-omnibox` used to anchor the floating Grok Build popover.
    pub omnibox_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Start-page hero omnibox autocomplete state (same Grok Build popover, zero layout shift).
    pub start_omnibox_selected_idx: Option<usize>,
    pub start_omnibox_editing: bool,
    pub start_omnibox_user_typed: bool,
    pub start_omnibox_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub console_open: bool,
    pub console_tall: bool,
    pub devtools_height: f32,
    pub(crate) dragging_devtools: bool,
    pub(crate) devtools_drag_anchor: Option<(f32, f32)>,
    pub devtools_tab: BrowserDevToolsTab,
    pub console_errors_only: bool,
    pub network_failures_only: bool,
    pub find_open: bool,
    pub find_current: usize,
    pub find_total: usize,
    pub full_stage: bool,
    /// Constant layout width pinned on `WKWebView` during 120fps live `全宽浏览 <-> 恢复分栏`
    /// transitions so WebKit performs zero mid-flight CSS reflows while keeping video playback live.
    pub(crate) full_stage_slide_width: Option<f32>,
    pub offscreen_capture_active: bool,
    pub recent_urls: Vec<String>,
    pub recent_titles: HashMap<String, String>,
    pub favicons: HashMap<String, FaviconSlot>,
    favicon_order: VecDeque<String>,
    favicon_req_tx: async_channel::Sender<(String, Vec<String>)>,
    pub(crate) retired_images: Vec<Arc<RenderImage>>,
    backing_clock: u64,
    pub tab_drag: Option<BrowserTabDrag>,
    pub hovered_tab_id: Option<u64>,
    pub(crate) workspace_html_cache: Option<WorkspaceHtmlCache>,
    pub(crate) event_tx: async_channel::Sender<(u64, u64, WebViewEvent)>,
    pub(crate) snapshot_tx:
        async_channel::Sender<(u64, SnapshotPurpose, Result<CapturedSnapshot, String>)>,
    pub(crate) was_occluded: bool,
    pub(crate) webview_suppressed: bool,
    /// Persistent reusable `WindowKind::PopUp` overlay panel for zero-freeze browser menus over live video.
    pub(crate) popup_window: Option<WindowHandle<BrowserPopupMenuView>>,
    pub(crate) popup_guard: Option<FloatingPopupGuard>,
    pub(crate) popup_active_menu: Option<Menu>,
    pub(crate) popup_epoch: u64,
    pub(crate) popup_dismiss_tx: async_channel::Sender<u64>,
    pub(crate) viewport_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) more_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) doc_add_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) tab_btn_bounds: Rc<RefCell<HashMap<u64, Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

pub const POPUP_SHADOW_PAD: f32 = 26.0;

/// Floating `WindowKind::PopUp` menu view rendering Kwork's native frosted-glass dropdowns
/// directly in a borderless child `NSPanel` above `WKWebView` so live videos NEVER freeze!
pub struct BrowserPopupMenuView {
    workbench: WeakEntity<KarWorkbench>,
    parent_window: AnyWindowHandle,
    menu: Menu,
    width: f32,
}

impl BrowserPopupMenuView {
    fn run_on_workbench(
        &self,
        close_after: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut KarWorkbench, &mut Window, &mut Context<KarWorkbench>) + 'static,
    ) {
        let weak = self.workbench.clone();
        let parent_win = self.parent_window;
        let _ = parent_win.update(cx, |_, win, cx| {
            let _ = weak.update(cx, |wb, cx| {
                if close_after {
                    wb.close_menu(cx);
                }
                f(wb, win, cx);
            });
        });
        if !close_after {
            cx.notify();
        }
    }

    fn dismiss(&self, cx: &mut Context<Self>) {
        let weak = self.workbench.clone();
        let parent_win = self.parent_window;
        let _ = parent_win.update(cx, |_, _, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.close_menu(cx);
            });
        });
    }
}

impl Render for BrowserPopupMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = StudioPalette::get(cx);
        let Some(wb_ent) = self.workbench.upgrade() else {
            return div().size_full().into_any_element();
        };
        let rows = {
            let wb = wb_ent.read(cx);
            let loc = wb.ui_locale;
            let zh = loc == crate::ui_primitives::UiLocale::Zh;
            match self.menu {
                Menu::BrowserViewport => {
                    let (viewport, landscape, eff_zoom, fit_scale) =
                        wb.browser.active_tab().map_or(
                            (BrowserViewportPreset::Fluid, false, 1.0, 1.0),
                            |t| (t.viewport, t.device_landscape, t.effective_user_zoom(), t.last_fit_scale),
                        );
                    let mut rows: Vec<AnyElement> = vec![
                        menu_caption(
                            loc.pick(
                                "页面视口与缩放（默认流式 1:1）",
                                "Viewport & Zoom (1:1 Fluid Default)",
                            ),
                            &s,
                        )
                        .into_any_element(),
                    ];
                    for (preset, id, svg) in [
                        (BrowserViewportPreset::Fluid, "pop-vp-fluid", SVG_DEVICE_FLUID),
                        (BrowserViewportPreset::Desktop1440, "pop-vp-desktop", SVG_DEVICE_DESKTOP),
                        (BrowserViewportPreset::Tablet, "pop-vp-tablet", SVG_DEVICE_TABLET),
                        (BrowserViewportPreset::Mobile, "pop-vp-mobile", SVG_DEVICE_MOBILE),
                    ] {
                        let chosen = viewport == preset;
                        let label = if zh { preset.label_zh() } else { preset.label_en() };
                        rows.push(
                            menu_item(
                                id,
                                Some(pro_symbol(
                                    "0 0 24 24",
                                    svg,
                                    14.,
                                    if chosen { s.pro.accent_info } else { s.muted },
                                )),
                                label,
                                &s,
                            )
                            .when(chosen, |r| r.child(menu_check(&s)))
                            .on_press(cx, move |view, _, cx| {
                                view.run_on_workbench(true, cx, move |wb, _, cx| {
                                    wb.set_browser_viewport(preset, cx);
                                });
                            })
                            .into_any_element(),
                        );
                    }
                    if matches!(viewport, BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet) {
                        rows.push(menu_divider(&s).into_any_element());
                        rows.push(
                            menu_item(
                                "pop-vp-rotate",
                                Some(pro_symbol("0 0 24 24", SVG_ROTATE_DEVICE, 14., s.muted)),
                                if landscape {
                                    loc.pick("切换为竖屏模式", "Switch to Portrait")
                                } else {
                                    loc.pick("切换为横屏模式", "Switch to Landscape")
                                },
                                &s,
                            )
                            .on_press(cx, |view, _, cx| {
                                view.run_on_workbench(true, cx, |wb, _, cx| {
                                    if let Some(tab) = wb.browser.active_tab_mut() {
                                        tab.flip_device_orientation();
                                    }
                                    cx.notify();
                                });
                            })
                            .into_any_element(),
                        );
                    }
                    rows.push(menu_divider(&s).into_any_element());
                    let zoom_pct = (eff_zoom * 100.0).round() as i32;
                    let fit_pct = (fit_scale * 100.0).round() as i32;
                    rows.push(
                        menu_caption(
                            if zh {
                                format!("内容缩放 {zoom_pct}% · 适配 {fit_pct}%（双指捏合 / ⌘+滚轮）")
                            } else {
                                format!("Zoom {zoom_pct}% · Fit {fit_pct}% (Pinch / ⌘+Scroll)")
                            },
                            &s,
                        )
                        .into_any_element(),
                    );
                    rows.push(
                        menu_icon_item("pop-vp-zoom-in", ProIcon::Plus, loc.pick("放大内容", "Zoom in"), &s)
                            .child(menu_hint("⌘+", &s))
                            .on_press(cx, |view, _, cx| {
                                view.run_on_workbench(false, cx, |wb, _, cx| {
                                    wb.adjust_browser_zoom(Some(0.15), cx);
                                });
                            })
                            .into_any_element(),
                    );
                    rows.push(
                        menu_icon_item("pop-vp-zoom-out", ProIcon::Minus, loc.pick("缩小内容", "Zoom out"), &s)
                            .child(menu_hint("⌘-", &s))
                            .on_press(cx, |view, _, cx| {
                                view.run_on_workbench(false, cx, |wb, _, cx| {
                                    wb.adjust_browser_zoom(Some(-0.15), cx);
                                });
                            })
                            .into_any_element(),
                    );
                    rows.push(
                        menu_icon_item(
                            "pop-vp-zoom-reset",
                            ProIcon::Refresh,
                            loc.pick("重置为 100% 显示", "Reset to 100%"),
                            &s,
                        )
                        .child(menu_hint("⌘0", &s))
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, _, cx| {
                                wb.adjust_browser_zoom(None, cx);
                            });
                        })
                        .into_any_element(),
                    );
                    rows
                }
                Menu::BrowserMore => {
                    let active_url = wb
                        .browser
                        .active_tab()
                        .map_or_else(String::new, |t| t.url.clone());
                    let has_live_page = !active_url.is_empty();
                    let full_stage = wb.browser.full_stage;
                    let ext_url = active_url;
                    vec![
                        menu_icon_item(
                            "pop-more-new-tab",
                            ProIcon::Plus,
                            loc.pick("新建浏览器标签页", "New browser tab"),
                            &s,
                        )
                        .child(menu_hint("⌘T", &s))
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                wb.new_browser_subtab(win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-more-find",
                            ProIcon::Search,
                            loc.pick("页内查找文本…", "Find in page…"),
                            &s,
                        )
                        .disabled(!has_live_page)
                        .child(menu_hint("⌘F", &s))
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                wb.open_browser_find_bar(win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-more-hard-reload",
                            ProIcon::Refresh,
                            loc.pick("忽略缓存强制刷新", "Hard reload (bypass cache)"),
                            &s,
                        )
                        .disabled(!has_live_page)
                        .child(menu_hint("⌘⇧R", &s))
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                wb.hard_reload_active_browser(win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_divider(&s).into_any_element(),
                        menu_icon_item(
                            "pop-more-fullstage",
                            ProIcon::Expand,
                            if full_stage {
                                loc.pick("恢复与对话并排分栏", "Restore split with chat")
                            } else {
                                loc.pick("展开全宽浏览模式", "Expand full-width browser")
                            },
                            &s,
                        )
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, _, cx| {
                                wb.toggle_browser_full_stage(cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-more-devtools",
                            ProIcon::Code,
                            loc.pick("打开系统 WebKit 检查器", "Open WebKit Inspector"),
                            &s,
                        )
                        .disabled(!has_live_page)
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, _, cx| {
                                if let Some(tab) = wb.browser.active_tab()
                                    && let Some(ref wv) = tab.webview
                                {
                                    if wv.is_devtools_open() {
                                        wv.close_devtools();
                                    } else {
                                        wv.open_devtools();
                                    }
                                }
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-more-external",
                            ProIcon::ExternalArrow,
                            loc.pick("在系统默认浏览器中打开", "Open in default browser"),
                            &s,
                        )
                        .disabled(!has_live_page)
                        .on_press(cx, move |view, _, cx| {
                            let u = ext_url.clone();
                            view.run_on_workbench(true, cx, move |_, _, cx| {
                                if !u.is_empty() {
                                    cx.open_url(&u);
                                }
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                    ]
                }
                Menu::BrowserTabActions(tab_id) => {
                    let tab_count = wb.browser.tabs.len();
                    let idx = wb
                        .browser
                        .tabs
                        .iter()
                        .position(|t| t.id == tab_id)
                        .unwrap_or(0);
                    let tab_url = wb
                        .browser
                        .tab_by_id(tab_id)
                        .map_or_else(String::new, |t| t.url.clone());
                    let has_url = !tab_url.is_empty();
                    let has_right = idx + 1 < tab_count;
                    let can_reopen = !wb.browser.recently_closed_tabs.is_empty();
                    let copy_url = tab_url;
                    vec![
                        menu_icon_item("pop-tab-new", ProIcon::Plus, loc.pick("新建标签页", "New Tab"), &s)
                            .child(menu_hint("⌘T", &s))
                            .on_press(cx, |view, _, cx| {
                                view.run_on_workbench(true, cx, |wb, win, cx| {
                                    wb.new_browser_subtab(win, cx);
                                });
                            })
                            .into_any_element(),
                        menu_icon_item(
                            "pop-tab-reopen",
                            ProIcon::Refresh,
                            loc.pick("重新打开关闭的标签页", "Reopen Closed Tab"),
                            &s,
                        )
                        .disabled(!can_reopen)
                        .child(menu_hint("⌘⇧T", &s))
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                let _ = wb.reopen_closed_browser_tab(win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-tab-reload",
                            ProIcon::Refresh,
                            loc.pick("重新加载标签页", "Reload Tab"),
                            &s,
                        )
                        .disabled(!has_url)
                        .child(menu_hint("⌘R", &s))
                        .on_press(cx, move |view, _, cx| {
                            view.run_on_workbench(true, cx, move |wb, win, cx| {
                                wb.reload_browser_subtab(tab_id, win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_item(
                            "pop-tab-dup",
                            Some(pro_symbol("0 0 24 24", SVG_DUPLICATE_TAB, 14., s.muted)),
                            loc.pick("复制标签页", "Duplicate Tab"),
                            &s,
                        )
                        .on_press(cx, move |view, _, cx| {
                            view.run_on_workbench(true, cx, move |wb, win, cx| {
                                wb.duplicate_browser_subtab(tab_id, win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item("pop-tab-copy", ProIcon::Copy, loc.pick("复制网址", "Copy URL"), &s)
                            .disabled(!has_url)
                            .on_press(cx, move |view, _, cx| {
                                let u = copy_url.clone();
                                view.run_on_workbench(true, cx, move |wb, _, cx| {
                                    if !u.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(u));
                                        wb.notify_toast(loc.pick("已复制网址", "URL copied"), cx);
                                    }
                                    cx.notify();
                                });
                            })
                            .into_any_element(),
                        menu_divider(&s).into_any_element(),
                        menu_icon_item("pop-tab-close", ProIcon::Close, loc.pick("关闭标签页", "Close Tab"), &s)
                            .child(menu_hint("⌘W", &s))
                            .on_press(cx, move |view, _, cx| {
                                view.run_on_workbench(true, cx, move |wb, win, cx| {
                                    if wb.browser.tabs.len() > 1 {
                                        wb.close_browser_subtab(tab_id, win, cx);
                                    } else {
                                        wb.reset_active_browser_to_home(win, cx);
                                    }
                                });
                            })
                            .into_any_element(),
                        menu_icon_item(
                            "pop-tab-close-others",
                            ProIcon::Close,
                            loc.pick("关闭其他标签页", "Close Other Tabs"),
                            &s,
                        )
                        .disabled(tab_count <= 1)
                        .on_press(cx, move |view, _, cx| {
                            view.run_on_workbench(true, cx, move |wb, win, cx| {
                                wb.close_other_browser_subtabs(tab_id, win, cx);
                            });
                        })
                        .into_any_element(),
                        menu_icon_item(
                            "pop-tab-close-right",
                            ProIcon::ArrowRight,
                            loc.pick("关闭右侧标签页", "Close Tabs to the Right"),
                            &s,
                        )
                        .disabled(!has_right)
                        .on_press(cx, move |view, _, cx| {
                            view.run_on_workbench(true, cx, move |wb, win, cx| {
                                wb.close_browser_subtabs_to_right(tab_id, win, cx);
                            });
                        })
                        .into_any_element(),
                    ]
                }
                Menu::DocAdd => {
                    let slash_disabled = !wb.access_mode.is_writable()
                        && !matches!(wb.access_mode, crate::types::ChatAccessMode::NoneSelected);
                    let mut rows: Vec<AnyElement> = [
                        (RightPaneSurface::Browser, ProIcon::Globe, loc.pick("浏览器", "Browser")),
                        (RightPaneSurface::Terminal, ProIcon::Terminal, loc.pick("终端", "Terminal")),
                        (RightPaneSurface::Files, ProIcon::Folder, loc.pick("文件", "Files")),
                        (RightPaneSurface::GitWorkbench, ProIcon::GitBranch, loc.pick("变更", "Diff")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (surface, icon, name))| {
                        menu_icon_item(("pop-surface", i), icon, name, &s)
                            .on_press(cx, move |view, _, cx| {
                                let surf = surface.clone();
                                view.run_on_workbench(true, cx, move |wb, _, cx| {
                                    wb.open_surface(&surf, cx);
                                });
                            })
                            .into_any_element()
                    })
                    .collect();
                    rows.push(
                        menu_icon_item(
                            "pop-surface-doc-library",
                            ProIcon::PageDoc,
                            loc.pick("文档", "Documents"),
                            &s,
                        )
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, _, cx| {
                                wb.close_all_overlays(cx);
                                wb.open_office_gallery_stage(cx);
                            });
                        })
                        .into_any_element(),
                    );
                    rows.push(
                        menu_icon_item(
                            "pop-surface-open-doc",
                            ProIcon::Folder,
                            loc.pick("打开文件…", "Open file…"),
                            &s,
                        )
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                wb.close_all_overlays(cx);
                                wb.pick_documents(win, cx);
                            });
                        })
                        .into_any_element(),
                    );
                    rows.push(menu_divider(&s).into_any_element());
                    rows.push(
                        menu_icon_item(
                            "pop-surface-commands",
                            ProIcon::Bolt,
                            loc.pick("对话指令…", "Chat commands…"),
                            &s,
                        )
                        .disabled(slash_disabled)
                        .on_press(cx, |view, _, cx| {
                            view.run_on_workbench(true, cx, |wb, win, cx| {
                                wb.open_slash_picker(win, cx);
                            });
                        })
                        .into_any_element(),
                    );
                    rows
                }
                _ => Vec::new(),
            }
        };

        div()
            .id("browser-floating-popup-root")
            .size_full()
            .p(px(POPUP_SHADOW_PAD))
            .font_family(crate::ui_primitives::ui_font(cx))
            .text_color(s.ink)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.dismiss(cx)),
            )
            .child(
                crate::ui_primitives::frosted_panel(&s)
                    .id("browser-floating-popup-surface")
                    .role(Role::Menu)
                    .w(px(self.width))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("browser-floating-popup-rows")
                            .max_h(px(420.))
                            .overflow_y_scroll()
                            .p(px(4.))
                            .flex()
                            .flex_col()
                            .children(rows),
                    ),
            )
            .into_any_element()
    }
}

impl BrowserHost {
    pub fn new(window: &mut Window, cx: &mut Context<KarWorkbench>) -> Self {
        let (event_tx, event_rx) = async_channel::unbounded::<(u64, u64, WebViewEvent)>();
        let (snapshot_tx, snapshot_rx) =
            async_channel::bounded::<(u64, SnapshotPurpose, Result<CapturedSnapshot, String>)>(32);
        let (popup_dismiss_tx, popup_dismiss_rx) = async_channel::bounded::<u64>(16);

        let address_editor = cx.new(|cx| {
            let mut ed = Editor::new(
                "输入网址、端口或搜索…",
                InputMode::Single,
                window,
                cx,
            );
            ed.set_placeholder("输入网址、端口或搜索…");
            ed.font_size = FS_CONTROL;
            ed
        });

        let start_address_editor = cx.new(|cx| {
            let mut ed = Editor::new(
                "输入网址、localhost 端口，或直接搜索网页…",
                InputMode::Single,
                window,
                cx,
            );
            ed.set_placeholder("输入网址、localhost 端口，或直接搜索网页…");
            ed.font_size = FS_UI;
            ed
        });

        let eval_editor = cx.new(|cx| {
            let mut ed = Editor::new("执行 JavaScript 表达式…", InputMode::Single, window, cx);
            ed.set_placeholder("输入 JS 表达式回车执行，如 document.title");
            ed.font_size = FS_META;
            ed
        });

        let annotation_editor = cx.new(|cx| {
            let mut ed = Editor::new("输入对该元素的修改批注…", InputMode::Single, window, cx);
            ed.set_placeholder("补充修改批注（如：改为圆角深蓝、调整间距），回车保存…");
            ed.font_size = FS_META;
            ed
        });

        let find_editor = cx.new(|cx| {
            let mut ed = Editor::new("查找页面内容…", InputMode::Single, window, cx);
            ed.set_placeholder("在当前页面中查找文本…");
            ed.font_size = FS_META;
            ed
        });

        let sub_addr = cx.subscribe_in(
            &address_editor,
            window,
            |wb, ed_ent, ev: &EditEvent, win, cx| match ev {
                EditEvent::Submitted => {
                    let raw = ed_ent.read(cx).value().to_owned();
                    let chosen = if wb.browser.omnibox_editing && wb.browser.omnibox_user_typed {
                        wb.browser.omnibox_selected_idx.and_then(|idx| {
                            let list = compute_omnibox_suggestions(
                                &raw,
                                &wb.browser.recent_urls,
                                &wb.browser.recent_titles,
                                wb.ui_locale,
                            );
                            list.get(idx).map(|s| s.target_url.clone())
                        })
                    } else {
                        None
                    };
                    wb.browser.omnibox_selected_idx = None;
                    wb.browser.omnibox_editing = false;
                    wb.browser.omnibox_user_typed = false;
                    let target = chosen.unwrap_or(raw);
                    wb.navigate_active_browser(&target, win, cx);
                }
                EditEvent::Escape => {
                    wb.browser.omnibox_selected_idx = None;
                    wb.browser.omnibox_editing = false;
                    wb.browser.omnibox_user_typed = false;
                    let mut live_wv = None;
                    if let Some(tab) = wb.browser.active_tab() {
                        let cur = tab.url.clone();
                        ed_ent.update(cx, |ed, cx| ed.set_value(cur, win, cx));
                        if !tab.url.is_empty() && !tab.page_load_failed && tab.last_visible {
                            live_wv = tab.webview.clone();
                        }
                    }
                    wb.focus_handle.focus(win, cx);
                    if let Some(wv) = live_wv {
                        wv.focus();
                    }
                    cx.notify();
                }
                EditEvent::Changed => {
                    let raw = ed_ent.read(cx).value().to_owned();
                    if wb.browser.omnibox_editing
                        && wb.is_browser_address_effectively_focused(win, cx)
                    {
                        let has_query = !raw.trim().is_empty();
                        wb.browser.omnibox_user_typed = has_query;
                        wb.browser.omnibox_selected_idx = has_query.then_some(0);
                    } else {
                        wb.browser.omnibox_user_typed = false;
                        wb.browser.omnibox_selected_idx = None;
                    }
                    cx.notify();
                }
                EditEvent::Focused => {
                    wb.browser.omnibox_selected_idx = None;
                    cx.notify();
                }
                EditEvent::Blurred => {
                    wb.browser.omnibox_selected_idx = None;
                    wb.browser.omnibox_editing = false;
                    wb.browser.omnibox_user_typed = false;
                    cx.notify();
                }
                EditEvent::Navigate(down) => {
                    if !wb.browser.omnibox_editing {
                        return;
                    }
                    let raw = ed_ent.read(cx).value().to_owned();
                    if raw.trim().is_empty() {
                        wb.browser.omnibox_selected_idx = None;
                        wb.browser.omnibox_user_typed = false;
                        cx.notify();
                        return;
                    }
                    wb.browser.omnibox_user_typed = true;
                    let list = compute_omnibox_suggestions(
                        &raw,
                        &wb.browser.recent_urls,
                        &wb.browser.recent_titles,
                        wb.ui_locale,
                    );
                    if list.is_empty() {
                        wb.browser.omnibox_selected_idx = None;
                    } else {
                        let last = list.len() - 1;
                        let next = match (wb.browser.omnibox_selected_idx, *down) {
                            (None, true) => 0,
                            (None, false) => last,
                            (Some(i), true) => (i + 1).min(last),
                            (Some(i), false) => i.saturating_sub(1),
                        };
                        wb.browser.omnibox_selected_idx = Some(next);
                    }
                    cx.notify();
                }
            },
        );

        let sub_start_addr = cx.subscribe_in(
            &start_address_editor,
            window,
            |wb, ed_ent, ev: &EditEvent, win, cx| match ev {
                EditEvent::Submitted => {
                    let raw = ed_ent.read(cx).value().trim().to_owned();
                    let chosen = if wb.browser.start_omnibox_editing && wb.browser.start_omnibox_user_typed {
                        wb.browser.start_omnibox_selected_idx.and_then(|idx| {
                            let list = compute_omnibox_suggestions(
                                &raw,
                                &wb.browser.recent_urls,
                                &wb.browser.recent_titles,
                                wb.ui_locale,
                            );
                            list.get(idx).map(|s| s.target_url.clone())
                        })
                    } else {
                        None
                    };
                    wb.browser.start_omnibox_selected_idx = None;
                    wb.browser.start_omnibox_editing = false;
                    wb.browser.start_omnibox_user_typed = false;
                    let target = chosen.unwrap_or(raw);
                    if !target.is_empty() {
                        ed_ent.update(cx, |ed, cx| ed.set_value("", win, cx));
                        wb.navigate_active_browser(&target, win, cx);
                    }
                }
                EditEvent::Escape => {
                    wb.browser.start_omnibox_selected_idx = None;
                    wb.browser.start_omnibox_editing = false;
                    wb.browser.start_omnibox_user_typed = false;
                    ed_ent.update(cx, |ed, cx| ed.set_value("", win, cx));
                    wb.focus_handle.focus(win, cx);
                    cx.notify();
                }
                EditEvent::Changed => {
                    let raw = ed_ent.read(cx).value().to_owned();
                    let focused = ed_ent.read(cx).focus.is_focused(win);
                    if wb.browser.start_omnibox_editing && focused {
                        let has_q = !raw.trim().is_empty();
                        wb.browser.start_omnibox_user_typed = has_q;
                        wb.browser.start_omnibox_selected_idx = has_q.then_some(0);
                    } else {
                        wb.browser.start_omnibox_user_typed = false;
                        wb.browser.start_omnibox_selected_idx = None;
                    }
                    cx.notify();
                }
                EditEvent::Focused => {
                    wb.browser.start_omnibox_selected_idx = None;
                    cx.notify();
                }
                EditEvent::Blurred => {
                    wb.browser.start_omnibox_selected_idx = None;
                    wb.browser.start_omnibox_editing = false;
                    wb.browser.start_omnibox_user_typed = false;
                    cx.notify();
                }
                EditEvent::Navigate(down) => {
                    if !wb.browser.start_omnibox_editing {
                        return;
                    }
                    let raw = ed_ent.read(cx).value().to_owned();
                    if raw.trim().is_empty() {
                        wb.browser.start_omnibox_selected_idx = None;
                        wb.browser.start_omnibox_user_typed = false;
                        cx.notify();
                        return;
                    }
                    wb.browser.start_omnibox_user_typed = true;
                    let list = compute_omnibox_suggestions(
                        &raw,
                        &wb.browser.recent_urls,
                        &wb.browser.recent_titles,
                        wb.ui_locale,
                    );
                    if list.is_empty() {
                        wb.browser.start_omnibox_selected_idx = None;
                    } else {
                        let last = list.len() - 1;
                        let next = match (wb.browser.start_omnibox_selected_idx, *down) {
                            (None, true) => 0,
                            (None, false) => last,
                            (Some(i), true) => (i + 1).min(last),
                            (Some(i), false) => i.saturating_sub(1),
                        };
                        wb.browser.start_omnibox_selected_idx = Some(next);
                    }
                    cx.notify();
                }
            },
        );

        let sub_eval = cx.subscribe_in(
            &eval_editor,
            window,
            |wb, ed_ent, ev: &EditEvent, win, cx| {
                if *ev == EditEvent::Submitted {
                    let expr = ed_ent.read(cx).value().trim().to_owned();
                    if !expr.is_empty() {
                        ed_ent.update(cx, |ed, cx| ed.set_value("", win, cx));
                        wb.eval_in_active_browser(&expr, cx);
                    }
                }
            },
        );

        let sub_ann = cx.subscribe_in(
            &annotation_editor,
            window,
            |wb, ed_ent, ev: &EditEvent, win, cx| match ev {
                EditEvent::Changed => {
                    let val = ed_ent.read(cx).value().to_owned();
                    wb.update_selected_annotation_note(val, cx);
                }
                EditEvent::Submitted => {
                    let val = ed_ent.read(cx).value().trim().to_owned();
                    wb.update_selected_annotation_note(val, cx);
                    let loc = wb.ui_locale;
                    wb.notify_toast(
                        loc.pick(
                            "已保存元素批注，可继续点选其他元素或点击「发送修改」",
                            "Saved element note — pick more elements or click Ask for Changes",
                        ),
                        cx,
                    );
                }
                EditEvent::Escape => {
                    wb.focus_handle.focus(win, cx);
                }
                EditEvent::Focused | EditEvent::Blurred | EditEvent::Navigate(_) => {}
            },
        );

        let sub_find = cx.subscribe_in(
            &find_editor,
            window,
            |wb, ed_ent, ev: &EditEvent, win, cx| match ev {
                EditEvent::Changed => {
                    let q = ed_ent.read(cx).value().to_owned();
                    wb.run_browser_find(&q, false, true, cx);
                }
                EditEvent::Submitted => {
                    let q = ed_ent.read(cx).value().to_owned();
                    wb.run_browser_find(&q, false, false, cx);
                }
                EditEvent::Escape => {
                    wb.close_browser_find_bar(win, cx);
                }
                EditEvent::Focused | EditEvent::Blurred | EditEvent::Navigate(_) => {}
            },
        );

        cx.spawn_in(window, async move |weak, cx| {
            while let Ok(first_item) = event_rx.recv().await {
                let mut batch = vec![first_item];
                while batch.len() < 128
                    && let Ok(next_item) = event_rx.try_recv()
                {
                    batch.push(next_item);
                }
                let Ok(()) = weak.update_in(cx, |wb, window, cx| {
                    let mut ui_changed = false;
                    for (tab_id, wv_epoch, event) in batch {
                        ui_changed |=
                            wb.handle_browser_webview_event(tab_id, wv_epoch, event, window, cx);
                    }
                    if ui_changed {
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();

        cx.spawn_in(window, async move |weak, cx| {
            while let Ok((tab_id, purpose, result)) = snapshot_rx.recv().await {
                let mut result = result;
                let decoded_backing = match &mut result {
                    Ok(captured) => {
                        if let Some(bgra) = captured.bgra_bytes.take() {
                            image::RgbaImage::from_raw(captured.width, captured.height, bgra)
                                .map(|buf| Arc::new(RenderImage::new([image::Frame::new(buf)])))
                        } else if !captured.png_bytes.is_empty() {
                            let bytes = captured.png_bytes.clone();
                            cx.background_executor()
                                .spawn(async move { decode_png_to_bgra_render_image(&bytes) })
                                .await
                        } else {
                            None
                        }
                    }
                    Err(_) => None,
                };
                let Ok(()) = weak.update_in(cx, |wb, window, cx| {
                    wb.handle_browser_snapshot_result(
                        tab_id,
                        purpose,
                        result,
                        decoded_backing,
                        window,
                        cx,
                    );
                }) else {
                    break;
                };
            }
        })
        .detach();

        let (favicon_req_tx, favicon_res_rx) = spawn_favicon_worker();
        cx.spawn_in(window, async move |weak, cx| {
            while let Ok((domain_key, img_opt)) = favicon_res_rx.recv().await {
                let Ok(()) = weak.update_in(cx, |wb, window, cx| {
                    match img_opt {
                        Some((image, dark_on_transparent)) => {
                            wb.browser.insert_favicon(
                                domain_key,
                                FaviconSlot::Ready {
                                    image,
                                    dark_on_transparent,
                                },
                            );
                            wb.browser.flush_retired_images(window);
                            cx.notify();
                        }
                        None => {
                            wb.browser
                                .insert_favicon(domain_key, FaviconSlot::Failed(Instant::now()));
                            wb.browser.flush_retired_images(window);
                        }
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();

        // Pre-warm CoreText's CJK (`PingFang SC` across Regular / Medium / Semibold / Bold faces),
        // Apple Symbols (`⌘⇧↵×`), and monospace font cascades once at window creation so Frame #0
        // of opening Browser (`⌘⇧B`) never pays a ~10ms `CTFontCreateForString` face load stall!
        let mut ui_style = window.text_style();
        ui_style.font_family = crate::ui_primitives::ui_font(cx);
        let warm_ui = SharedString::from(
            "浏览器 输入网址、localhost 端口，或直接搜索网页… 必应搜索 百度 MDN 文档 最近访问 全宽浏览 恢复分栏 点选批注 流式 1:1 新标签页 正在打开页面 Apple 官方网站 Microsoft",
        );
        for weight in [
            FontWeight::NORMAL,
            FontWeight::MEDIUM,
            FontWeight::SEMIBOLD,
            FontWeight::BOLD,
        ] {
            let mut st = ui_style.clone();
            st.font_weight = weight;
            let run = st.to_run(warm_ui.len());
            let _ = window
                .text_system()
                .shape_line(warm_ui.clone(), px(FS_UI), &[run], None);
        }
        let mut mono_style = ui_style;
        mono_style.font_family = mono_font(cx);
        for weight in [FontWeight::NORMAL, FontWeight::BOLD] {
            let mut st = mono_style.clone();
            st.font_weight = weight;
            let warm_mono =
                SharedString::from("⌘⇧B ⌘L ⌘T ↵ LOCAL FILE cn.bing.com baidu.com github.com");
            let mono_run = st.to_run(warm_mono.len());
            let _ = window
                .text_system()
                .shape_line(warm_mono, px(FS_TAG), &[mono_run], None);
        }

        cx.spawn_in(window, async move |weak, cx| {
            while let Ok(dismiss_epoch) = popup_dismiss_rx.recv().await {
                let Ok(()) = weak.update_in(cx, |wb, _, cx| {
                    if wb.browser.popup_epoch == dismiss_epoch {
                        wb.close_menu(cx);
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();

        Self {
            tabs: vec![BrowserTab::new(1)],
            active_idx: 0,
            next_id: 2,
            recently_closed_tabs: Vec::new(),
            address_editor,
            start_address_editor,
            eval_editor,
            annotation_editor,
            find_editor,
            omnibox_selected_idx: None,
            omnibox_editing: false,
            omnibox_user_typed: false,
            omnibox_bounds: Rc::new(Cell::new(Bounds::default())),
            start_omnibox_selected_idx: None,
            start_omnibox_editing: false,
            start_omnibox_user_typed: false,
            start_omnibox_bounds: Rc::new(Cell::new(Bounds::default())),
            console_open: false,
            console_tall: false,
            devtools_height: 204.0,
            dragging_devtools: false,
            devtools_drag_anchor: None,
            devtools_tab: BrowserDevToolsTab::Console,
            console_errors_only: false,
            network_failures_only: false,
            find_open: false,
            find_current: 0,
            find_total: 0,
            full_stage: false,
            full_stage_slide_width: None,
            offscreen_capture_active: false,
            recent_urls: Vec::new(),
            recent_titles: HashMap::new(),
            favicons: HashMap::new(),
            favicon_order: VecDeque::new(),
            favicon_req_tx,
            retired_images: Vec::new(),
            backing_clock: 0,
            tab_drag: None,
            hovered_tab_id: None,
            workspace_html_cache: None,
            event_tx,
            snapshot_tx,
            was_occluded: false,
            webview_suppressed: false,
            popup_window: None,
            popup_guard: None,
            popup_active_menu: None,
            popup_epoch: 0,
            popup_dismiss_tx,
            viewport_btn_bounds: Rc::new(Cell::new(None)),
            more_btn_bounds: Rc::new(Cell::new(None)),
            doc_add_btn_bounds: Rc::new(Cell::new(None)),
            tab_btn_bounds: Rc::new(RefCell::new(HashMap::new())),
            _subscriptions: vec![sub_addr, sub_start_addr, sub_eval, sub_ann, sub_find],
        }
    }

    pub fn active_tab(&self) -> Option<&BrowserTab> {
        self.tabs.get(self.active_idx)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut BrowserTab> {
        self.tabs.get_mut(self.active_idx)
    }

    pub fn tab_by_id(&self, id: u64) -> Option<&BrowserTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut BrowserTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn record_recent(&mut self, url: &str) {
        if url.is_empty() || url.starts_with("about:") || url.starts_with("data:") {
            return;
        }
        let canon = url.trim_end_matches('/');
        self.recent_urls
            .retain(|u| u.trim_end_matches('/') != canon);
        self.recent_urls.insert(0, url.to_owned());
        if self.recent_urls.len() > MAX_RECENT_URLS {
            self.recent_urls.truncate(MAX_RECENT_URLS);
        }
    }

    pub(crate) fn next_backing_seq(&mut self) -> u64 {
        self.backing_clock = self.backing_clock.wrapping_add(1);
        self.backing_clock
    }

    /// Deterministically remove retired `RenderImage` textures from GPUI's `MetalAtlas`
    /// and schedule background C-allocator pressure relief when viewport-sized rasters free.
    pub(crate) fn flush_retired_images(&mut self, window: &mut Window) {
        if self.retired_images.is_empty() {
            return;
        }
        let mut released_large = false;
        for img in self.retired_images.drain(..) {
            if img.size(0).width.0 > 256 {
                released_large = true;
            }
            let _ = window.drop_image(img);
        }
        if released_large {
            kantor_mem::release_free_memory_soon(Duration::from_millis(1200));
        }
    }

    /// Cap resident Retina backing textures across tabs to `MAX_RESIDENT_TAB_BACKINGS`
    /// so opening up to 24 tabs never accumulates gigabytes of background GPU/CPU frames.
    pub(crate) fn evict_excess_tab_backings(&mut self) {
        loop {
            let live_count = self
                .tabs
                .iter()
                .filter(|t| t.backing_image.is_some())
                .count();
            if live_count <= MAX_RESIDENT_TAB_BACKINGS {
                break;
            }
            let victim_idx = self
                .tabs
                .iter()
                .enumerate()
                .filter(|&(idx, t)| idx != self.active_idx && t.backing_image.is_some())
                .min_by_key(|&(_, t)| t.backing_touch_seq)
                .map(|(idx, _)| idx);
            let Some(idx) = victim_idx else {
                break;
            };
            self.tabs[idx].clear_backing_into(&mut self.retired_images);
        }
    }

    /// Evict all non-active tab backing images immediately when leaving the Browser pane
    /// so background GPU/CPU buffers return to the OS instead of sitting idle.
    pub(crate) fn evict_inactive_tab_backings(&mut self) {
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if idx != self.active_idx && tab.backing_image.is_some() {
                tab.clear_backing_into(&mut self.retired_images);
            }
        }
    }

    /// Safari-style Tab Hibernation: cap simultaneous live `WKWebView` instances to `max_live`
    /// (protecting the active tab, fullscreen/loading tabs, and the most recently visited tabs),
    /// tearing down excess idle `com.apple.WebKit.WebContent` processes while preserving URL,
    /// title, favicon, viewport, and zoom for instant revival on click.
    pub(crate) fn hibernate_excess_live_webviews(&mut self, max_live: usize) -> usize {
        let mut evicted = 0usize;
        loop {
            let live_count = self.tabs.iter().filter(|t| t.webview.is_some()).count();
            if live_count <= max_live {
                break;
            }
            let victim_idx = self
                .tabs
                .iter()
                .enumerate()
                .filter(|&(idx, t)| {
                    idx != self.active_idx
                        && t.webview.is_some()
                        && !t.in_window_fullscreen
                        && !t.loading
                })
                .min_by_key(|&(_, t)| t.last_active_at)
                .map(|(idx, _)| idx);
            let Some(idx) = victim_idx else {
                break;
            };
            let tab = &mut self.tabs[idx];
            if let Some(ref wv) = tab.webview {
                if wv.is_focused() {
                    wv.focus_parent();
                }
                wv.set_visible(false);
            }
            tab.wv_epoch = tab.wv_epoch.wrapping_add(1);
            tab.webview = None;
            tab.last_visible = false;
            tab.pull_refresh_started_at = None;
            tab.clear_backing_into(&mut self.retired_images);
            evicted += 1;
        }
        if evicted > 0 {
            kantor_mem::release_free_memory_soon(Duration::from_millis(900));
        }
        evicted
    }

    /// Periodically hibernate background tabs untouched for longer than `idle_after`
    /// (called off the hot render path from the existing background ticker).
    pub(crate) fn hibernate_idle_background_tabs(&mut self, idle_after: Duration) -> usize {
        let now = Instant::now();
        let mut evicted = 0usize;
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if idx == self.active_idx
                || tab.webview.is_none()
                || tab.in_window_fullscreen
                || tab.loading
            {
                continue;
            }
            if now.saturating_duration_since(tab.last_active_at) >= idle_after {
                if let Some(ref wv) = tab.webview {
                    wv.set_visible(false);
                }
                tab.wv_epoch = tab.wv_epoch.wrapping_add(1);
                tab.webview = None;
                tab.last_visible = false;
                tab.pull_refresh_started_at = None;
                tab.clear_backing_into(&mut self.retired_images);
                evicted += 1;
            }
        }
        if evicted > 0 {
            kantor_mem::release_free_memory_soon(Duration::from_millis(900));
        }
        evicted
    }

    pub fn favicon_for_url(&self, url: &str) -> Option<Arc<RenderImage>> {
        let (domain_key, _) = parse_favicon_domain_and_host(url)?;
        match self.favicons.get(&domain_key) {
            Some(FaviconSlot::Ready { image, .. }) => Some(image.clone()),
            _ => None,
        }
    }

    pub(crate) fn insert_favicon(&mut self, domain_key: String, slot: FaviconSlot) {
        if let Some(FaviconSlot::Ready { image, .. }) =
            self.favicons.insert(domain_key.clone(), slot)
        {
            self.retired_images.push(image);
        }
        self.favicon_order.retain(|k| k != &domain_key);
        self.favicon_order.push_back(domain_key);
        while self.favicon_order.len() > MAX_FAVICON_CACHE {
            let Some(evicted_key) = self.favicon_order.pop_front() else {
                break;
            };
            if let Some(FaviconSlot::Ready { image, .. }) = self.favicons.remove(&evicted_key) {
                self.retired_images.push(image);
            }
        }
    }

    fn record_recent_title(&mut self, url: &str, title: &str) {
        let clean = title.trim();
        if url.is_empty() || clean.is_empty() {
            return;
        }
        if self.recent_titles.len() >= MAX_RECENT_TITLES && !self.recent_titles.contains_key(url) {
            let keep: std::collections::HashSet<&str> = self
                .recent_urls
                .iter()
                .flat_map(|u| [u.as_str(), u.trim_end_matches('/')])
                .collect();
            self.recent_titles.retain(|k, _| keep.contains(k.as_str()));
        }
        self.recent_titles.insert(url.to_owned(), clean.to_owned());
        let trimmed = url.trim_end_matches('/');
        if trimmed != url {
            self.recent_titles
                .insert(trimmed.to_owned(), clean.to_owned());
        }
    }

    pub fn ensure_favicon_loaded(&mut self, url_or_host: &str, explicit_icon: Option<&str>) {
        let Some((domain_key, host)) = parse_favicon_domain_and_host(url_or_host) else {
            return;
        };
        if is_local_or_private_host(&host) {
            return;
        }
        let has_explicit = explicit_icon.is_some_and(|s| !s.trim().is_empty());
        match self.favicons.get(&domain_key) {
            Some(FaviconSlot::Ready { .. } | FaviconSlot::Loading) => return,
            Some(FaviconSlot::Failed(at))
                if !has_explicit && at.elapsed() < Duration::from_secs(90) =>
            {
                return;
            }
            _ => {}
        }
        let candidates = build_favicon_candidates(&host, &domain_key, explicit_icon);
        if candidates.is_empty() {
            return;
        }
        self.insert_favicon(domain_key.clone(), FaviconSlot::Loading);
        if let Err(err) = self.favicon_req_tx.try_send((domain_key.clone(), candidates)) {
            self.favicons.remove(&domain_key);
            self.favicon_order.retain(|k| k != &domain_key);
            log::debug!("favicon queue busy or closed for {domain_key}: {err}");
        }
    }
}

pub fn compact_url_display(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("file://") {
        let leaf = rest.rsplit('/').find(|seg| !seg.is_empty()).unwrap_or(rest);
        return url::form_urlencoded::parse(leaf.as_bytes())
            .next()
            .map_or_else(|| leaf.to_owned(), |(k, _)| k.into_owned());
    }
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    stripped.trim_end_matches('/').to_owned()
}

/// Human-friendly URL display that decodes percent-encoded UTF-8 query/path characters
/// (e.g. `%E5%9B%BD%E8%80%83` -> `国考`) so Recent Visits & Omnibox labels read cleanly.
pub fn pretty_url_display(url: &str) -> String {
    let compact = compact_url_display(url);
    percent_decode_utf8_lossy(&compact)
}

fn percent_decode_utf8_lossy(input: &str) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%'
            && let (Some(&b_hi), Some(&b_lo)) = (bytes.get(i + 1), bytes.get(i + 2))
            && let (Some(hi), Some(lo)) =
                ((b_hi as char).to_digit(16), (b_lo as char).to_digit(16))
        {
            raw.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            raw.push(b);
            i += 1;
        }
    }
    String::from_utf8(raw).unwrap_or_else(|_| input.to_owned())
}

pub fn parse_favicon_domain_and_host(url_or_host: &str) -> Option<(String, String)> {
    let raw = url_or_host.trim();
    if raw.is_empty() || raw.starts_with("about:") || raw.starts_with("file://") {
        return None;
    }
    let host = if raw.is_ascii() {
        let after_scheme = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))
            .unwrap_or(raw);
        let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        let h = if host_port.starts_with('[') {
            host_port
                .find(']')
                .and_then(|end| host_port.get(..=end))
                .unwrap_or(host_port)
        } else {
            host_port.split(':').next().unwrap_or(host_port)
        };
        let lower = h.trim().to_ascii_lowercase();
        if lower.is_empty() || lower.chars().any(char::is_whitespace) {
            return None;
        }
        lower
    } else {
        let parsed = url::Url::parse(raw)
            .or_else(|_| url::Url::parse(&format!("https://{raw}")))
            .ok()?;
        let h = parsed.host_str()?.trim().to_ascii_lowercase();
        if h.is_empty() {
            return None;
        }
        h
    };
    let domain_key = if let Some(stripped) = host.strip_prefix("www.") {
        if stripped.contains('.') {
            stripped.to_owned()
        } else {
            host.clone()
        }
    } else if host == "apple.cn" {
        "apple.com.cn".to_owned()
    } else {
        host.clone()
    };
    Some((domain_key, host))
}

fn is_local_or_private_host(host: &str) -> bool {
    host == "localhost"
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".test")
}

pub fn build_favicon_candidates(
    host: &str,
    domain_key: &str,
    explicit_icon: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::with_capacity(5);
    let mut push_unique = |u: String| {
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    };
    if let Some(exp) = explicit_icon.map(str::trim)
        && (exp.starts_with("https://")
            || exp.starts_with("http://")
            || exp.starts_with("data:image/"))
    {
        push_unique(exp.to_owned());
    }
    let fetch_host = if host == "apple.cn" {
        "www.apple.com.cn"
    } else {
        host
    };
    push_unique(format!("https://{fetch_host}/favicon.ico"));
    push_unique(format!("https://{fetch_host}/apple-touch-icon.png"));
    if fetch_host != format!("www.{domain_key}") && domain_key.matches('.').count() >= 1 {
        push_unique(format!("https://www.{domain_key}/favicon.ico"));
    }
    push_unique(format!("https://icons.duckduckgo.com/ip3/{fetch_host}.ico"));
    out
}

fn favicon_cache_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".kar")
        .join("favicons")
}

fn favicon_cache_path(domain_key: &str) -> PathBuf {
    const HEX_DIGITS: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let digest = ring::digest::digest(&ring::digest::SHA256, domain_key.as_bytes());
    let mut hex = String::with_capacity(32);
    for &b in digest.as_ref().iter().take(16) {
        if let Some(&hi) = HEX_DIGITS.get(usize::from(b >> 4)) {
            hex.push(hi);
        }
        if let Some(&lo) = HEX_DIGITS.get(usize::from(b & 0x0f)) {
            hex.push(lo);
        }
    }
    favicon_cache_dir().join(format!("{hex}.png"))
}

pub fn decode_favicon_bytes_to_rgba(raw_bytes: &[u8]) -> Option<image::RgbaImage> {
    if raw_bytes.is_empty() || raw_bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let dyn_img = image::load_from_memory(raw_bytes).ok()?;
    let (w, h) = (dyn_img.width(), dyn_img.height());
    if w < 8 || h < 8 {
        return None;
    }
    let resized = if w > 48 || h > 48 {
        dyn_img.resize(48, 48, image::imageops::FilterType::Lanczos3)
    } else {
        dyn_img
    };
    Some(resized.into_rgba8())
}

/// Detect favicons composed of dark/black strokes on a transparent background (e.g. `github.com`,
/// `x.com`, `vercel.com`, `notion.so`) so Dark Mode gives them a crisp Safari-style light pill.
fn rgba_is_dark_on_transparent(rgba: &image::RgbaImage) -> bool {
    let mut total = 0u64;
    let mut transparent = 0u64;
    let mut visible = 0u64;
    let mut luma_sum = 0.0f64;
    for px in rgba.pixels() {
        total += 1;
        let [r, g, b, a] = px.0;
        if a < 96 {
            transparent += 1;
        } else {
            visible += 1;
            let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
            luma_sum += luma;
        }
    }
    if total == 0 || visible == 0 {
        return false;
    }
    let trans_ratio = (transparent as f64) / (total as f64);
    let avg_luma = luma_sum / (visible as f64);
    trans_ratio >= 0.14 && avg_luma < 72.0
}

fn rgba_to_bgra_render_image(mut rgba: image::RgbaImage) -> (Arc<RenderImage>, bool) {
    let dark_on_transparent = rgba_is_dark_on_transparent(&rgba);
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    (
        Arc::new(RenderImage::new([image::Frame::new(rgba)])),
        dark_on_transparent,
    )
}

fn decode_data_uri_image_bytes(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.strip_prefix("data:image/")?;
    let (meta, payload) = rest.split_once(',')?;
    if meta.to_ascii_lowercase().contains(";base64") {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .ok()
    } else {
        None
    }
}

fn spawn_favicon_worker() -> (
    async_channel::Sender<(String, Vec<String>)>,
    async_channel::Receiver<(String, Option<(Arc<RenderImage>, bool)>)>,
) {
    let (req_tx, req_rx) = async_channel::bounded::<(String, Vec<String>)>(64);
    let (res_tx, res_rx) = async_channel::bounded::<(String, Option<(Arc<RenderImage>, bool)>)>(64);
    if let Err(err) = std::thread::Builder::new()
        .name("kwrok-favicon-fetcher".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    log::warn!("failed to build favicon tokio runtime: {err}");
                    return;
                }
            };
            rt.block_on(async move {
                let client = match reqwest::Client::builder()
                    .timeout(Duration::from_secs(4))
                    .connect_timeout(Duration::from_millis(2500))
                    .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.3 Safari/605.1.15")
                    .build()
                {
                    Ok(c) => Some(c),
                    Err(err) => {
                        log::warn!("failed to build favicon HTTP client: {err}");
                        None
                    }
                };
                let cache_dir = favicon_cache_dir();
                if let Err(err) = std::fs::create_dir_all(&cache_dir) {
                    log::debug!("favicon cache dir unavailable ({cache_dir:?}): {err}");
                }

                while let Ok((domain_key, candidates)) = req_rx.recv().await {
                    let disk_path = favicon_cache_path(&domain_key);
                    if let Ok(cached_bytes) = std::fs::read(&disk_path)
                        && let Some(rgba) = decode_favicon_bytes_to_rgba(&cached_bytes)
                    {
                        if res_tx
                            .send((domain_key, Some(rgba_to_bgra_render_image(rgba))))
                            .await
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }

                    let mut resolved: Option<image::RgbaImage> = None;
                    for cand in candidates {
                        if cand.starts_with("data:image/") {
                            if let Some(raw) = decode_data_uri_image_bytes(&cand)
                                && let Some(rgba) = decode_favicon_bytes_to_rgba(&raw)
                            {
                                resolved = Some(rgba);
                                break;
                            }
                            continue;
                        }
                        let Some(ref http) = client else {
                            continue;
                        };
                        let Ok(resp) = http.get(&cand).send().await else {
                            continue;
                        };
                        if !resp.status().is_success() {
                            continue;
                        }
                        if resp.content_length().is_some_and(|len| len > 1_048_576) {
                            continue;
                        }
                        let Ok(bytes) = resp.bytes().await else {
                            continue;
                        };
                        if bytes.len() <= 1_048_576
                            && let Some(rgba) = decode_favicon_bytes_to_rgba(&bytes)
                        {
                            resolved = Some(rgba);
                            break;
                        }
                    }

                    let send_res = if let Some(rgba) = resolved {
                        let mut png_buf = std::io::Cursor::new(Vec::with_capacity(4096));
                        if rgba
                            .write_to(&mut png_buf, image::ImageFormat::Png)
                            .is_ok()
                            && let Err(err) = std::fs::write(&disk_path, png_buf.into_inner())
                        {
                            log::debug!("failed writing favicon cache {disk_path:?}: {err}");
                        }
                        res_tx
                            .send((domain_key, Some(rgba_to_bgra_render_image(rgba))))
                            .await
                    } else {
                        res_tx.send((domain_key, None)).await
                    };
                    if send_res.is_err() {
                        break;
                    }
                }
            });
        })
    {
        log::warn!("failed to spawn kwrok-favicon-fetcher thread: {err}");
    }
    (req_tx, res_rx)
}

/// Render a website's real favicon (live `RenderImage` from DOM `<link rel="icon">` / `/favicon.ico`
/// with disk cache, backed by crisp brand-accurate vector logos and Safari-style domain monograms).
fn render_site_favicon(
    url_or_host: &str,
    favicons: &HashMap<String, FaviconSlot>,
    size_px: f32,
    s: &StudioPalette,
) -> AnyElement {
    let raw = url_or_host.trim();
    let radius = (size_px * 0.25).clamp(3.0, 6.0);
    if raw.is_empty() {
        return pro_symbol("0 0 24 24", SVG_TAB_START_PAGE, size_px, s.muted).into_any_element();
    }
    if raw.starts_with("file://") {
        return div()
            .size(px(size_px))
            .flex_none()
            .rounded(px(radius))
            .bg(s.pro.accent_info.opacity(0.14))
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::Code, size_px * 0.72, s.pro.accent_info))
            .into_any_element();
    }
    if let Some((domain_key, host)) = parse_favicon_domain_and_host(raw) {
        if let Some(FaviconSlot::Ready {
            image: render_img,
            dark_on_transparent,
        }) = favicons.get(&domain_key)
        {
            let pad_for_dark = s.dark && *dark_on_transparent;
            let inner_px = if pad_for_dark {
                (size_px * 0.78).round().max(10.0)
            } else {
                size_px
            };
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .when(pad_for_dark, |d| d.bg(gpui::rgb(0xf1f5f9)))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(render_img.clone())
                        .size(px(inner_px))
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element();
        }
        if is_local_or_private_host(&host) {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(s.pro.green_soft)
                .flex()
                .items_center()
                .justify_center()
                .child(pro_icon(ProIcon::Terminal, size_px * 0.68, s.pro.green_ink))
                .into_any_element();
        }
        // Instant zero-latency authentic vector brand logos while network fetch warms or when offline
        if domain_key.ends_with("baidu.com") {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(gpui::rgb(0x2932e1))
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_BAIDU, size_px * 0.76, gpui::white()))
                .into_any_element();
        }
        if domain_key.ends_with("bing.com") {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(gpui::rgb(0x0078d4))
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_BING, size_px * 0.76, gpui::white()))
                .into_any_element();
        }
        if domain_key.ends_with("github.com") {
            let (bg, fg): (Hsla, Hsla) = if s.dark {
                (gpui::rgb(0xf0f6fc).into(), gpui::rgb(0x0d1117).into())
            } else {
                (gpui::rgb(0x24292f).into(), gpui::white())
            };
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(bg)
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_GITHUB, size_px * 0.78, fg))
                .into_any_element();
        }
        if domain_key.ends_with("mozilla.org") {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(gpui::rgb(0x111827))
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol(
                    "0 0 24 24",
                    SVG_BRAND_MDN,
                    size_px * 0.80,
                    gpui::rgb(0x60a5fa).into(),
                ))
                .into_any_element();
        }
        if domain_key.ends_with("apple.com")
            || domain_key.ends_with("apple.com.cn")
            || domain_key == "apple.cn"
        {
            let (bg, fg): (Hsla, Hsla) = if s.dark {
                (gpui::rgb(0xf5f5f7).into(), gpui::rgb(0x1d1d1f).into())
            } else {
                (gpui::rgb(0x1d1d1f).into(), gpui::white())
            };
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(bg)
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_APPLE, size_px * 0.78, fg))
                .into_any_element();
        }
        if domain_key.ends_with("youtube.com") || domain_key == "youtu.be" {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(gpui::rgb(0xff0000))
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_YOUTUBE, size_px * 0.78, gpui::white()))
                .into_any_element();
        }
        if domain_key.ends_with("google.com") {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(if s.dark { gpui::rgb(0xffffff) } else { gpui::rgb(0xf1f5f9) })
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol(
                    "0 0 24 24",
                    SVG_BRAND_GOOGLE,
                    size_px * 0.78,
                    gpui::rgb(0x2563eb).into(),
                ))
                .into_any_element();
        }
        if domain_key.ends_with("bilibili.com") {
            return div()
                .size(px(size_px))
                .flex_none()
                .rounded(px(radius))
                .bg(gpui::rgb(0x00aeec))
                .flex()
                .items_center()
                .justify_center()
                .child(pro_symbol("0 0 24 24", SVG_BRAND_BILIBILI, size_px * 0.76, gpui::white()))
                .into_any_element();
        }

        // Clean Safari-grade domain monogram badge (never generic wireframe globe spam)
        let ch = domain_key
            .chars()
            .find(|c| c.is_alphanumeric())
            .unwrap_or('W')
            .to_ascii_uppercase();
        let hash = domain_key
            .bytes()
            .fold(2166136261u32, |acc, b| (acc ^ (b as u32)).wrapping_mul(16777619));
        let palette_rgb: [u32; 6] = [
            0x2563eb, 0x0891b2, 0x4f46e5, 0x0d9488, 0xd97706, 0x7c3aed,
        ];
        let bg_hex = palette_rgb
            .get((hash as usize) % palette_rgb.len())
            .copied()
            .unwrap_or(0x2563eb);
        return div()
            .size(px(size_px))
            .flex_none()
            .rounded(px(radius))
            .bg(gpui::rgb(bg_hex))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size_px * 0.62).round().max(8.5)))
            .line_height(px(size_px))
            .font_weight(FontWeight::BOLD)
            .text_color(gpui::white())
            .child(ch.to_string())
            .into_any_element();
    }

    pro_symbol("0 0 24 24", SVG_TAB_START_PAGE, size_px, s.muted).into_any_element()
}

fn decode_png_to_bgra_render_image(png_bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = image::load_from_memory(png_bytes).ok()?.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn error_host_display(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        if parsed.scheme() == "file" {
            return compact_url_display(url);
        }
        if let Some(h) = parsed.host_str()
            && !h.is_empty()
        {
            return match parsed.port() {
                Some(port) => format!("{h}:{port}"),
                None => h.to_owned(),
            };
        }
    }
    let short = compact_url_display(url);
    short
        .split(['/', '?', '#'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&short)
        .chars()
        .take(64)
        .collect()
}

fn format_browser_load_error(code: i64, url: &str, raw_msg: &str, zh: bool) -> String {
    let host = error_host_display(url);
    let is_local = url.starts_with("http://localhost")
        || url.starts_with("http://127.0.0.1")
        || url.starts_with("http://[::1]");
    match code {
        -1004 if is_local => {
            if zh {
                format!(
                    "无法连接到本地服务 {host} — 请先在终端启动对应的开发服务器（如 npm run dev / vite / cargo run）"
                )
            } else {
                format!("Cannot connect to {host} — start your local dev server first")
            }
        }
        -1004 => {
            if zh {
                format!("无法连接到服务器 {host}（连接被拒绝或端口未开放）")
            } else {
                format!("Could not connect to server {host}")
            }
        }
        -1003 => {
            if zh {
                format!("无法解析域名 {host} — 请检查网址拼写或当前网络连接")
            } else {
                format!("DNS lookup failed for {host} — check the address or network connection")
            }
        }
        -1009 => {
            if zh {
                "当前未连接到互联网，请检查系统网络设置后重试".into()
            } else {
                "The Internet connection appears to be offline".into()
            }
        }
        -1001 => {
            if zh {
                format!("打开 {host} 请求超时 — 目标网站响应缓慢或当前网络不可达")
            } else {
                format!("Timed out while loading {host}")
            }
        }
        -1022 => {
            if zh {
                format!("安全传输策略拦截了明文连接 ({host})")
            } else {
                format!("App Transport Security blocked cleartext connection ({host})")
            }
        }
        -1206..=-1200 => {
            if zh {
                format!("HTTPS 安全连接或证书校验失败 ({host})：{raw_msg}")
            } else {
                format!("TLS/SSL handshake failed ({host}): {raw_msg}")
            }
        }
        _ => {
            if zh {
                if raw_msg.trim().is_empty() {
                    format!("页面加载失败 ({host})")
                } else {
                    format!("页面加载失败：{raw_msg}")
                }
            } else if raw_msg.trim().is_empty() {
                format!("Failed to load {host}")
            } else {
                format!("Failed to load page: {raw_msg}")
            }
        }
    }
}

fn discover_workspace_html_files(root: &std::path::Path, max_files: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if found.len() >= max_files || depth > 2 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.')
                || matches!(
                    name,
                    "node_modules" | "target" | "dist" | "build" | "vendor" | ".git"
                )
            {
                continue;
            }
            if path.is_dir() {
                stack.push((path, depth + 1));
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm"))
            {
                if let Ok(rel) = path.strip_prefix(root) {
                    found.push(rel.to_path_buf());
                }
                if found.len() >= max_files {
                    break;
                }
            }
        }
    }
    found.sort();
    found
}

pub(crate) fn capture_anchor_bounds(slot: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            slot.set(Some(bounds));
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn capture_tab_anchor_bounds(
    map: Rc<RefCell<HashMap<u64, Bounds<Pixels>>>>,
    tab_id: u64,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            if let Ok(mut guard) = map.try_borrow_mut() {
                guard.insert(tab_id, bounds);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

impl KarWorkbench {
    /// Returns true when `menu` should render in Kwork's native macOS borderless `WindowKind::PopUp`
    /// child panel above a live `WKWebView` so videos continue playing at 60/120fps without freezing!
    pub(crate) fn menu_uses_browser_floating_popup(&self, menu: Menu) -> bool {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = menu;
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            if self.browser.offscreen_capture_active
                || self.main_stage_view != MainStageView::Conversation
                || self.layout_mode == WorkspaceLayoutMode::ChatFocus
                || self.right_surface != RightPaneSurface::Browser
                || self.is_browser_video_fullscreen()
            {
                return false;
            }
            let has_live_wv = self.browser.active_tab().is_some_and(|t| {
                !t.url.is_empty() && !t.page_load_failed && t.webview.is_some()
            });
            has_live_wv
                && matches!(
                    menu,
                    Menu::BrowserViewport
                        | Menu::BrowserMore
                        | Menu::BrowserTabActions(_)
                        | Menu::DocAdd
                )
        }
    }

    pub(crate) fn dismiss_browser_floating_popup(&mut self) {
        self.browser.popup_epoch = self.browser.popup_epoch.wrapping_add(1);
        self.browser.popup_active_menu = None;
        self.browser.popup_guard = None;
    }

    pub(crate) fn teardown_browser_floating_popup(&mut self, cx: &mut App) {
        self.dismiss_browser_floating_popup();
        if let Some(popup_win) = self.browser.popup_window.take() {
            let _ = popup_win.update(cx, |_, win, _| win.remove_window());
        }
    }

    pub(crate) fn refresh_browser_floating_popup(&self, cx: &mut App) {
        if self.browser.popup_active_menu.is_some()
            && let Some(popup_win) = self.browser.popup_window
        {
            let _ = popup_win.update(cx, |_, win, cx| {
                cx.notify();
                win.refresh();
            });
        }
    }

    pub fn is_browser_webview_suppressed(&self) -> bool {
        self.browser.webview_suppressed
    }

    pub fn is_browser_floating_popup_visible(entity: &Entity<Self>, cx: &mut App) -> bool {
        let Some(popup_win) = entity.read(cx).browser.popup_window else {
            return false;
        };
        popup_win
            .update(cx, |_, win, _| is_floating_popup_visible(win))
            .unwrap_or(false)
    }

    fn browser_floating_popup_spec(
        &self,
        menu: Menu,
        window: &Window,
    ) -> (f32, f32, bool, LogicalRect) {
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let fallback_right = LogicalRect {
            x: (vw - 44.0).max(16.0),
            y: 82.0,
            width: 28.0,
            height: 26.0,
        };
        let bounds_to_rect = |b: Bounds<Pixels>| LogicalRect {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            width: f32::from(b.size.width).max(1.0),
            height: f32::from(b.size.height).max(1.0),
        };
        match menu {
            Menu::BrowserViewport => {
                let has_rotate = self.browser.active_tab().is_some_and(|t| {
                    matches!(
                        t.viewport,
                        BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet
                    )
                });
                let anchor = self
                    .browser
                    .viewport_btn_bounds
                    .get()
                    .map(bounds_to_rect)
                    .unwrap_or(LogicalRect {
                        x: (vw - 88.0).max(16.0),
                        y: 82.0,
                        width: 48.0,
                        height: 26.0,
                    });
                (252.0, if has_rotate { 366.0 } else { 324.0 }, true, anchor)
            }
            Menu::BrowserMore => {
                let anchor = self
                    .browser
                    .more_btn_bounds
                    .get()
                    .map(bounds_to_rect)
                    .unwrap_or(fallback_right);
                (236.0, 228.0, true, anchor)
            }
            Menu::BrowserTabActions(tab_id) => {
                let anchor = self
                    .menu_cursor_anchor
                    .map(|p| LogicalRect {
                        x: f32::from(p.x),
                        y: (f32::from(p.y) - 6.0).max(0.0),
                        width: 1.0,
                        height: 1.0,
                    })
                    .or_else(|| {
                        self.browser
                            .tab_btn_bounds
                            .try_borrow()
                            .ok()
                            .and_then(|m| m.get(&tab_id).copied())
                            .map(bounds_to_rect)
                    })
                    .unwrap_or(LogicalRect {
                        x: (vw * 0.52).max(16.0),
                        y: 44.0,
                        width: 140.0,
                        height: 28.0,
                    });
                (244.0, 294.0, false, anchor)
            }
            Menu::DocAdd => {
                let anchor = self
                    .browser
                    .doc_add_btn_bounds
                    .get()
                    .map(bounds_to_rect)
                    .unwrap_or(LogicalRect {
                        x: (vw * 0.56).max(16.0),
                        y: 12.0,
                        width: 26.0,
                        height: 26.0,
                    });
                (196.0, 260.0, false, anchor)
            }
            _ => (236.0, 240.0, true, fallback_right),
        }
    }

    pub(crate) fn present_browser_floating_popup(
        &mut self,
        menu: Menu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.menu_uses_browser_floating_popup(menu) {
            self.dismiss_browser_floating_popup();
            return;
        }
        let (popup_w, popup_h, align_end, anchor_rect) =
            self.browser_floating_popup_spec(menu, window);
        self.browser.popup_guard = None;
        self.browser.popup_epoch = self.browser.popup_epoch.wrapping_add(1);
        let epoch = self.browser.popup_epoch;
        self.browser.popup_active_menu = Some(menu);

        let existing_popup = self.browser.popup_window;
        let weak_wb = cx.weak_entity();
        let parent_handle = window.window_handle();
        let dismiss_tx = self.browser.popup_dismiss_tx.clone();

        cx.spawn_in(window, async move |weak, cx| {
            let still_active = weak
                .read_with(cx, |wb, _| {
                    wb.browser.popup_epoch == epoch && wb.open_menu == Some(menu)
                })
                .unwrap_or(false);
            if !still_active {
                return;
            }

            // Lazily open the reusable transparent `WindowKind::PopUp` NSPanel outside any
            // `KarWorkbench` update so its initial `BrowserPopupMenuView::render` reads safely.
            let popup_handle = if let Some(existing) = existing_popup {
                existing
            } else {
                let opts = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(
                            px(popup_w + POPUP_SHADOW_PAD * 2.0),
                            px(popup_h + POPUP_SHADOW_PAD * 2.0),
                        ),
                    ))),
                    titlebar: None,
                    focus: false,
                    show: false,
                    kind: WindowKind::PopUp,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    window_background: WindowBackgroundAppearance::Transparent,
                    tabbing_identifier: None,
                    ..Default::default()
                };
                let opened = cx.update(|_, cx| {
                    cx.open_window(opts, move |_, cx| {
                        cx.new(|_| BrowserPopupMenuView {
                            workbench: weak_wb,
                            parent_window: parent_handle,
                            menu,
                            width: popup_w,
                        })
                    })
                });
                match opened {
                    Ok(Ok(h)) => {
                        let _ = weak.update(cx, |wb, _| {
                            wb.browser.popup_window = Some(h);
                        });
                        h
                    }
                    Ok(Err(err)) => {
                        log::warn!("failed to create browser floating popup panel: {err:#}");
                        let _ = weak.update(cx, |wb, cx| {
                            if wb.browser.popup_epoch == epoch {
                                wb.dismiss_browser_floating_popup();
                                cx.notify();
                            }
                        });
                        return;
                    }
                    Err(_) => return,
                }
            };

            let target_res = cx.update(|parent_win, cx| {
                popup_handle.update(cx, |view, popup_win, cx| {
                    view.menu = menu;
                    view.width = popup_w;
                    cx.notify();
                    popup_win.refresh();
                    FloatingPopupTarget::new(popup_win, &*parent_win)
                })
            });
            let target = match target_res {
                Ok(Ok(Ok(t))) => t,
                Ok(Ok(Err(err))) => {
                    log::warn!("failed to capture floating popup handles: {err}");
                    let _ = weak.update(cx, |wb, cx| {
                        if wb.browser.popup_epoch == epoch {
                            wb.dismiss_browser_floating_popup();
                            cx.notify();
                        }
                    });
                    return;
                }
                Ok(Err(err)) => {
                    log::warn!("floating popup window handle stale ({err:#}); clearing");
                    let _ = weak.update(cx, |wb, cx| {
                        wb.browser.popup_window = None;
                        if wb.browser.popup_epoch == epoch {
                            wb.dismiss_browser_floating_popup();
                            cx.notify();
                        }
                    });
                    return;
                }
                Err(_) => return,
            };

            // Runs on macOS main thread OUTSIDE any GPUI `AppCell` borrow so synchronous AppKit
            // `setFrameSize:` / `displayLayer:` renders the Metal popup frame with zero re-entrancy!
            let on_dismiss: Arc<dyn Fn() + Send + Sync + 'static> = Arc::new(move || {
                let _ = dismiss_tx.try_send(epoch);
            });
            match target.attach(
                anchor_rect,
                align_end,
                (popup_w, popup_h),
                POPUP_SHADOW_PAD,
                on_dismiss,
            ) {
                Ok(guard) => {
                    let _ = weak.update(cx, |wb, _| {
                        if wb.browser.popup_epoch == epoch && wb.open_menu == Some(menu) {
                            wb.browser.popup_guard = Some(guard);
                        }
                    });
                }
                Err(err) => {
                    log::warn!("attach floating popup failed: {err}");
                    let _ = weak.update(cx, |wb, cx| {
                        if wb.browser.popup_epoch == epoch {
                            wb.dismiss_browser_floating_popup();
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
    }

    pub fn set_browser_console_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.browser.console_open = open;
        for tab in &self.browser.tabs {
            if let Some(ref wv) = tab.webview {
                wv.set_telemetry_verbose(open);
            }
        }
        cx.notify();
    }

    /// Hide every live child WebView immediately (called when overlays open, layout collapses,
    /// or non-browser surfaces are active), returning AppKit firstResponder to GPUI if held.
    pub(crate) fn hide_all_browser_webviews(&mut self) {
        self.dismiss_browser_floating_popup();
        for tab in &mut self.browser.tabs {
            if tab.in_window_fullscreen {
                tab.in_window_fullscreen = false;
                if let Some(ref wv) = tab.webview {
                    wv.exit_fullscreen();
                }
            }
            if let Some(ref wv) = tab.webview {
                wv.set_visible(false);
            }
            tab.last_visible = false;
        }
    }

    pub fn is_browser_video_fullscreen(&self) -> bool {
        self.right_surface == RightPaneSurface::Browser
            && self.browser.active_tab().is_some_and(|t| {
                t.in_window_fullscreen && !t.url.is_empty() && !t.page_load_failed
            })
    }

    /// Left margin (logical pt) preserved uncovered when a browser video enters in-window
    /// fullscreen: `SIDEBAR_RAIL_W` whenever the sidebar is in rail mode
    /// mode so the user can watch widescreen/fullscreen video while monitoring agent spinners
    /// and `?` permission/question badges on the left; `0.0` otherwise.
    pub(crate) fn browser_video_fullscreen_left_inset(&self) -> f32 {
        if self.is_sidebar_rail() {
            crate::ui_primitives::SIDEBAR_RAIL_W
        } else {
            0.0
        }
    }

    pub fn exit_browser_video_fullscreen(&mut self, cx: &mut Context<Self>) -> bool {
        let mut exited = false;
        for tab in &mut self.browser.tabs {
            if tab.in_window_fullscreen {
                tab.in_window_fullscreen = false;
                if let Some(ref wv) = tab.webview {
                    wv.exit_fullscreen();
                }
                exited = true;
            }
        }
        if exited {
            cx.notify();
        }
        exited
    }

    /// Tear down all background WebViews when the user explicitly closes the Browser dock tab,
    /// stopping any active `<video>`/`<audio>` playback, WebSockets, or background timers.
    pub fn teardown_browser_on_dock_close(&mut self) {
        self.dismiss_browser_floating_popup();
        if self.right_surface == RightPaneSurface::Browser {
            self.browser.full_stage = false;
        }
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.find_open = false;
        let retired = &mut self.browser.retired_images;
        for tab in &mut self.browser.tabs {
            if let Some(ref wv) = tab.webview
                && wv.is_focused()
            {
                wv.focus_parent();
            }
            tab.wv_epoch = tab.wv_epoch.wrapping_add(1);
            tab.webview = None;
            tab.last_visible = false;
            tab.loading = false;
            tab.inspect_mode = false;
            tab.in_window_fullscreen = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.clear_backing_into(retired);
        }
        kantor_mem::release_free_memory_soon(Duration::from_millis(800));
    }

    pub(crate) fn blur_active_browser_webview(&self) {
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.focus_parent();
        }
    }

    pub(crate) fn has_visible_native_browser_webview(&self) -> bool {
        self.right_surface == RightPaneSurface::Browser
            && !self.browser.webview_suppressed
            && self
                .browser
                .active_tab()
                .is_some_and(|t| t.last_visible && t.webview.is_some())
    }

    pub fn focus_chat_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
    }

    pub fn is_chat_composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.composer_editor.read(cx).focus.is_focused(window)
    }

    /// Reconcile native WebView visibility at the root of `KarWorkbench::render` so hidden/occluded
    /// tabs never float over GPUI modals, menus, drawers, or other right-pane tabs.
    pub(crate) fn sync_browser_webview_visibility(
        &mut self,
        browser_pane_mounted: bool,
        occluded: bool,
        window: &mut Window,
    ) {
        self.browser.flush_retired_images(window);
        if occluded && !self.browser.was_occluded {
            if let Some(tab) = self.browser.active_tab()
                && (tab.backing_image.is_none()
                    || tab.in_window_fullscreen
                    || tab
                        .last_backing_refresh_at
                        .is_none_or(|t| t.elapsed() > Duration::from_millis(450)))
                && let Some(ref wv) = tab.webview
            {
                let tab_id = tab.id;
                let tx = self.browser.snapshot_tx.clone();
                wv.capture_snapshot_png_fast_backing(move |res| {
                    let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
                });
            }
        }
        self.browser.was_occluded = occluded;

        let suppressed = !browser_pane_mounted || occluded;
        let was_suppressed = self.browser.webview_suppressed;
        self.browser.webview_suppressed = suppressed;
        if !browser_pane_mounted && !was_suppressed {
            self.browser.evict_inactive_tab_backings();
            self.browser.flush_retired_images(window);
        }
        if was_suppressed && !suppressed {
            window.request_animation_frame();
        }

        let active_id = if !suppressed {
            self.browser.active_tab().map(|t| t.id)
        } else {
            None
        };
        for tab in &mut self.browser.tabs {
            let should_show =
                Some(tab.id) == active_id && !tab.url.is_empty() && !tab.page_load_failed;
            if !should_show {
                if let Some(ref wv) = tab.webview
                    && (tab.last_visible || wv.is_visible())
                {
                    wv.set_visible(false);
                }
                tab.last_visible = false;
            }
        }
    }

    pub fn open_browser_dock_tab(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Conversation;
        self.browser_tab_open = true;
        self.right_surface = RightPaneSurface::Browser;
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
        let _ = self.workspace_html_files_nonblocking(cx);
        cx.notify();
    }

    pub fn force_expire_workspace_html_cache(&mut self) {
        if let Some(ref mut cache) = self.browser.workspace_html_cache {
            cache.updated_at = Some(Instant::now() - Duration::from_secs(60));
            cache.refreshing = false;
        }
    }

    /// O(1) main-thread Stale-While-Revalidate cache for workspace HTML files:
    /// NEVER performs synchronous `std::fs::read_dir` on the main UI thread (neither on cold start
    /// nor on 15s TTL expiry); returns cached `Arc<[PathBuf]>` immediately and refreshes on GPUI's
    /// background executor, calling `cx.notify()` only when the discovered file list changes.
    pub(crate) fn workspace_html_files_nonblocking(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Arc<[PathBuf]> {
        let workspace = self.effective_workspace_dir();
        if self
            .browser
            .workspace_html_cache
            .as_ref()
            .is_none_or(|c| c.workspace != workspace)
        {
            self.browser.workspace_html_cache = Some(WorkspaceHtmlCache {
                workspace: workspace.clone(),
                files: Arc::from([]),
                updated_at: None,
                refreshing: false,
            });
        }
        let (cached_files, should_refresh) = match self.browser.workspace_html_cache.as_mut() {
            Some(cache) => {
                let expired = cache
                    .updated_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(15));
                let trigger = !cache.refreshing && expired;
                if trigger {
                    cache.refreshing = true;
                }
                (cache.files.clone(), trigger)
            }
            None => (Arc::from([]), false),
        };
        if should_refresh {
            let ws_bg = workspace.clone();
            let scan_task = cx
                .background_executor()
                .spawn(async move { Arc::<[PathBuf]>::from(discover_workspace_html_files(&ws_bg, 6)) });
            cx.spawn(async move |weak, cx| {
                let discovered = scan_task.await;
                let _ = weak.update(cx, |wb, cx| {
                    if let Some(ref mut cache) = wb.browser.workspace_html_cache
                        && cache.workspace == workspace
                    {
                        let changed = cache.files != discovered;
                        cache.files = discovered;
                        cache.updated_at = Some(Instant::now());
                        cache.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        cached_files
    }

    /// Codex standard `⌘⇧B`: toggle the built-in Browser panel open/closed from anywhere.
    pub fn toggle_browser_dock_tab(&mut self, cx: &mut Context<Self>) {
        if self.main_stage_view == MainStageView::Conversation
            && self.browser_tab_open
            && self.right_surface == RightPaneSurface::Browser
            && self.layout_mode != WorkspaceLayoutMode::ChatFocus
        {
            if self.browser.full_stage {
                self.set_browser_full_stage(false, cx);
            }
            self.hide_all_browser_webviews();
            self.set_layout_mode(WorkspaceLayoutMode::ChatFocus, cx);
        } else {
            self.open_browser_dock_tab(cx);
        }
    }

    pub fn is_browser_address_effectively_focused(&self, window: &Window, cx: &App) -> bool {
        let webview_owns_responder = self
            .browser
            .active_tab()
            .and_then(|t| t.webview.as_ref())
            .is_some_and(|wv| wv.is_focused());
        self.browser.address_editor.read(cx).focus.is_focused(window) && !webview_owns_responder
    }

    pub fn is_browser_omnibox_dropdown_open(&self, window: &Window, cx: &App) -> bool {
        if self.right_surface != RightPaneSurface::Browser || self.is_browser_video_fullscreen() {
            return false;
        }
        let focused = self.is_browser_address_effectively_focused(window, cx);
        let val = self.browser.address_editor.read(cx).value();
        let trimmed = val.trim();
        if !should_open_omnibox_dropdown(
            self.browser.omnibox_editing,
            focused,
            self.browser.omnibox_user_typed,
            trimmed,
            1,
        ) {
            return false;
        }
        !compute_omnibox_suggestions(
            trimmed,
            &self.browser.recent_urls,
            &self.browser.recent_titles,
            self.ui_locale,
        )
        .is_empty()
    }

    pub fn dismiss_browser_omnibox_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.start_omnibox_editing = false;
        self.browser.start_omnibox_user_typed = false;
        self.browser.start_omnibox_selected_idx = None;
        let addr_focused = self.browser.address_editor.read(cx).focus.is_focused(window);
        let start_focused = self
            .browser
            .start_address_editor
            .read(cx)
            .focus
            .is_focused(window);
        if addr_focused || start_focused {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn focus_browser_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        let fallback_url = if let Some(tab) = self.browser.active_tab() {
            if let Some(ref wv) = tab.webview {
                wv.focus_parent();
                // Proactively warm a fresh Retina backing snapshot while the user reads/selects
                // the URL so opening the floating autocomplete popover never shows a stale scroll frame.
                if tab.last_visible
                    && !tab.url.is_empty()
                    && !tab.page_load_failed
                    && tab
                        .last_backing_refresh_at
                        .is_none_or(|t| t.elapsed() > Duration::from_millis(350))
                {
                    let tab_id = tab.id;
                    let tx = self.browser.snapshot_tx.clone();
                    wv.capture_snapshot_png_fast_backing(move |res| {
                        let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
                    });
                }
            }
            (!tab.url.is_empty()).then(|| tab.url.clone())
        } else {
            None
        };
        // Temporarily keep `omnibox_editing = false` while pre-filling so `set_value`
        // does not mark the URL as user-typed; the dropdown stays closed until the user types.
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.start_omnibox_editing = false;
        self.browser.start_omnibox_user_typed = false;
        self.browser.start_omnibox_selected_idx = None;
        self.browser.address_editor.update(cx, |ed, cx| {
            if ed.value().trim().is_empty()
                && let Some(u) = fallback_url
            {
                ed.set_value(u, window, cx);
            }
            ed.focus(window, cx);
            ed.select_all(window, cx);
        });
        self.browser.omnibox_editing = true;
        self.browser.omnibox_user_typed = false;
        cx.notify();
    }

    fn set_address_editor_if_changed(
        &self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.browser.address_editor.read(cx).value() != url {
            let owned = url.to_owned();
            self.browser
                .address_editor
                .update(cx, |ed, cx| ed.set_value(owned, window, cx));
        }
    }

    pub fn focus_browser_start_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.focus_parent();
        }
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.start_omnibox_editing = true;
        self.browser.start_omnibox_user_typed = !self
            .browser
            .start_address_editor
            .read(cx)
            .value()
            .trim()
            .is_empty();
        self.browser.start_address_editor.update(cx, |ed, cx| {
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub fn open_browser_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        let has_page = self
            .browser
            .active_tab()
            .is_some_and(|t| !t.url.is_empty() && t.webview.is_some());
        if !has_page {
            return;
        }
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.focus_parent();
        }
        self.browser.find_open = true;
        let existing = self.browser.find_editor.read(cx).value().to_owned();
        self.browser.find_editor.update(cx, |ed, cx| {
            ed.focus(window, cx);
            ed.select_all(window, cx);
        });
        if !existing.trim().is_empty() {
            self.run_browser_find(&existing, false, true, cx);
        }
        cx.notify();
    }

    pub fn browser_find_step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if !self.browser.find_open {
            return;
        }
        let q = self.browser.find_editor.read(cx).value().to_owned();
        if !q.trim().is_empty() {
            self.run_browser_find(&q, backwards, false, cx);
        }
    }

    pub fn close_browser_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browser.find_open = false;
        self.browser.find_current = 0;
        self.browser.find_total = 0;
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.clear_find();
        }
        if self.browser.find_editor.read(cx).focus.is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn run_browser_find(
        &mut self,
        query: &str,
        backwards: bool,
        reset: bool,
        cx: &mut Context<Self>,
    ) {
        if query.trim().is_empty() {
            self.browser.find_current = 0;
            self.browser.find_total = 0;
            if let Some(tab) = self.browser.active_tab()
                && let Some(ref wv) = tab.webview
            {
                wv.clear_find();
            }
            cx.notify();
            return;
        }
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.find_in_page(query, backwards, reset);
        }
    }

    pub fn reload_active_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_active_browser_inner(false, window, cx);
    }

    pub fn hard_reload_active_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_active_browser_inner(true, window, cx);
    }

    fn reload_active_browser_inner(
        &mut self,
        bypass_cache: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut retry_url = None;
        let mut watch_info = None;
        if let Some(tab) = self.browser.active_tab_mut() {
            if tab.url.is_empty() {
                return;
            }
            if tab.page_load_failed || tab.webview.is_none() {
                retry_url = Some(tab.url.clone());
            } else if let Some(ref wv) = tab.webview {
                tab.nav_seq = tab.nav_seq.wrapping_add(1);
                tab.loading = true;
                tab.load_progress = 0.08;
                tab.in_window_fullscreen = false;
                wv.set_fullscreen_immediate(false);
                tab.page_load_failed = false;
                tab.last_error_banner = None;
                tab.detected_content_width = None;
                tab.detected_overflow_width = None;
                let reload_res = if bypass_cache {
                    wv.reload_bypassing_cache()
                } else {
                    wv.reload()
                };
                match reload_res {
                    Ok(()) => {
                        watch_info = Some((tab.id, tab.nav_seq));
                    }
                    Err(err) => {
                        log::warn!("browser reload failed for {}: {err}", tab.url);
                        tab.loading = false;
                        tab.load_progress = 0.0;
                        tab.page_load_failed = true;
                        tab.last_error_banner = Some(err);
                    }
                }
            }
        }
        if let Some(url) = retry_url {
            self.navigate_active_browser_resolved(url, false, window, cx);
        } else if let Some((tid, seq)) = watch_info {
            if bypass_cache {
                let loc = self.ui_locale;
                self.notify_toast(
                    loc.pick("正在忽略缓存强制刷新页面…", "Hard reloading page…"),
                    cx,
                );
            }
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
            cx.notify();
        } else {
            cx.notify();
        }
    }

    pub fn browser_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        let mut watch_info = None;
        let mut synced_url = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && let Some(ref wv) = tab.webview
            && wv.can_go_back()
        {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            let was_failed = tab.page_load_failed;
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            match wv.go_back() {
                Ok(()) => {
                    tab.can_go_back = wv.can_go_back();
                    tab.can_go_forward = wv.can_go_forward();
                    if was_failed
                        && let Some(cur) = wv.current_url()
                        && !cur.starts_with("about:blank")
                    {
                        tab.url = cur.clone();
                        synced_url = Some(cur);
                    }
                    watch_info = Some((tab.id, tab.nav_seq));
                }
                Err(err) => {
                    log::warn!("browser go_back failed: {err}");
                    tab.last_error_banner = Some(err);
                }
            }
        }
        if let Some(u) = synced_url {
            self.set_address_editor_if_changed(&u, window, cx);
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
        }
        cx.notify();
    }

    pub fn browser_go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        let mut watch_info = None;
        let mut synced_url = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && let Some(ref wv) = tab.webview
            && wv.can_go_forward()
        {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            let was_failed = tab.page_load_failed;
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            match wv.go_forward() {
                Ok(()) => {
                    tab.can_go_back = wv.can_go_back();
                    tab.can_go_forward = wv.can_go_forward();
                    if was_failed
                        && let Some(cur) = wv.current_url()
                        && !cur.starts_with("about:blank")
                    {
                        tab.url = cur.clone();
                        synced_url = Some(cur);
                    }
                    watch_info = Some((tab.id, tab.nav_seq));
                }
                Err(err) => {
                    log::warn!("browser go_forward failed: {err}");
                    tab.last_error_banner = Some(err);
                }
            }
        }
        if let Some(u) = synced_url {
            self.set_address_editor_if_changed(&u, window, cx);
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
        }
        cx.notify();
    }

    pub fn adjust_browser_zoom(&mut self, delta: Option<f64>, cx: &mut Context<Self>) {
        if let Some(tab) = self.browser.active_tab_mut() {
            let next = match delta {
                Some(d) => ((tab.effective_user_zoom() + d) * 20.0).round() / 20.0,
                None => 1.0,
            }
            .clamp(0.4, 2.5);
            tab.zoom = next;
            tab.magnification = 1.0;
            let fit = tab.last_fit_scale;
            if let Some(ref wv) = tab.webview {
                wv.set_user_zoom(fit, next);
            }
        }
        self.refresh_browser_floating_popup(cx);
        cx.notify();
    }

    /// Smooth continuous multiplicative zoom driven by `⌘`/`Ctrl` + mouse wheel (or JS fallback).
    /// Strictly floored at `100%` (`1.0`) so mouse & trackpad gestures never shrink pages below `1:1`.
    pub fn scale_browser_zoom_by(
        &mut self,
        tab_id: u64,
        factor: f64,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let mut changed = false;
        if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
            if tab.in_window_fullscreen {
                return;
            }
            // If the page is optically pinched (`magnification > 1.0`) and zooming out, smoothly
            // unwind optical magnification back down to `1.0` first (restoring horizontal swipe).
            if tab.magnification > 1.005 && factor < 1.0 {
                let next_mag = (tab.magnification * factor).clamp(1.0, 2.5);
                if (next_mag - tab.magnification).abs() >= 0.002 {
                    tab.magnification = next_mag;
                    if let Some(ref wv) = tab.webview {
                        wv.set_magnification(next_mag);
                    }
                    changed = true;
                }
            } else {
                if tab.zoom <= 1.0 && factor < 1.0 {
                    return;
                }
                let min_floor = if factor < 1.0 {
                    1.0
                } else {
                    tab.zoom.min(1.0)
                };
                let next = (tab.zoom * factor).clamp(min_floor, 2.5);
                if (next - tab.zoom).abs() < 0.002 {
                    return;
                }
                tab.zoom = next;
                let fit = tab.last_fit_scale;
                if let Some(ref wv) = tab.webview {
                    wv.set_user_zoom(fit, next);
                }
                changed = true;
            }
        }
        if changed {
            self.refresh_browser_floating_popup(cx);
            cx.notify();
        }
    }

    /// Two-finger double-tap smart zoom toggle (`100% <-> 150%`).
    pub fn toggle_browser_smart_zoom(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
            if tab.in_window_fullscreen {
                return;
            }
            let next = if (tab.effective_user_zoom() - 1.0).abs() < 0.08 {
                1.5
            } else {
                1.0
            };
            tab.zoom = next;
            tab.magnification = 1.0;
            let fit = tab.last_fit_scale;
            if let Some(ref wv) = tab.webview {
                wv.set_user_zoom(fit, next);
            }
            changed = true;
        }
        if changed {
            self.refresh_browser_floating_popup(cx);
            cx.notify();
        }
    }

    pub fn set_browser_viewport(
        &mut self,
        preset: BrowserViewportPreset,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.dismiss_browser_floating_popup();
        if let Some(tab) = self.browser.active_tab_mut() {
            if tab.in_window_fullscreen {
                tab.in_window_fullscreen = false;
                if let Some(ref wv) = tab.webview {
                    wv.exit_fullscreen();
                }
            }
            let preset_changed = tab.viewport != preset;
            let prev_emulation = tab.viewport.device_emulation();
            let next_emulation = preset.device_emulation();
            let emulation_changed = prev_emulation != next_emulation;
            tab.viewport = preset;
            if preset == BrowserViewportPreset::Fluid && preset_changed {
                tab.zoom = 1.0;
            }
            tab.magnification = 1.0;
            let is_remote_web = (tab.url.starts_with("https://") || tab.url.starts_with("http://"))
                && !tab.url.starts_with("http://localhost")
                && !tab.url.starts_with("http://127.0.0.1")
                && !tab.url.starts_with("http://[::1]");
            let will_reload = emulation_changed && is_remote_web;
            if will_reload {
                tab.clear_detected_widths();
            }
            if !matches!(
                preset,
                BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet
            ) {
                tab.device_landscape = false;
            }
            let (sw, sh) = tab.stage_size.unwrap_or((
                tab.last_bounds.width.max(360.0),
                tab.last_bounds.height.max(480.0),
            ));
            let (_, fit) = preset.compute_fit_layout(
                sw,
                sh,
                tab.effective_detected_width(),
                tab.device_landscape,
            );
            tab.last_fit_scale = fit;
            let uz = tab.zoom;
            if let Some(ref wv) = tab.webview {
                if emulation_changed {
                    wv.set_device_emulation(next_emulation);
                }
                wv.set_overflow_probe_enabled(preset.base_device_size().is_some());
                wv.set_user_zoom(fit, uz);
                if will_reload {
                    // Reload remote websites (e.g. baidu.com, taobao.com) with the new iPhone/iPad/Mac
                    // User-Agent so server-side mobile/desktop templates switch authentically like Safari!
                    tab.nav_seq = tab.nav_seq.wrapping_add(1);
                    tab.loading = true;
                    tab.load_progress = 0.08;
                    tab.page_load_failed = false;
                    tab.last_error_banner = None;
                    if let Err(err) = wv.reload() {
                        log::warn!("viewport emulation reload failed for {}: {err}", tab.url);
                        tab.loading = false;
                        tab.load_progress = 0.0;
                    }
                } else if preset_changed && preset.base_device_size().is_some()
                    && let Err(err) = wv.eval_fire_and_forget(
                        "if (window.__kwrokReportState) { setTimeout(window.__kwrokReportState, 80); setTimeout(window.__kwrokReportState, 220); }",
                    )
                {
                    log::debug!("report state after viewport switch skipped: {err}");
                }
            }
        }
        cx.notify();
    }

    pub fn reset_active_browser_to_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_all_browser_webviews();
        self.browser.find_open = false;
        self.browser.find_current = 0;
        self.browser.find_total = 0;
        let active_idx = self.browser.active_idx;
        if let Some(tab) = self.browser.tabs.get_mut(active_idx) {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.wv_epoch = tab.wv_epoch.wrapping_add(1);
            tab.url.clear();
            tab.title.clear();
            tab.favicon_url.clear();
            tab.custom_title_pinned = false;
            tab.loading = false;
            tab.can_go_back = false;
            tab.can_go_forward = false;
            tab.inspect_mode = false;
            tab.in_window_fullscreen = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.clear_detected_widths();
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            tab.clear_backing_into(&mut self.browser.retired_images);
            tab.webview = None;
        }
        self.browser.flush_retired_images(window);
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.address_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
        });
        cx.notify();
    }

    pub fn open_url_in_browser(
        &mut self,
        raw_input: &str,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.open_url_in_browser_checked(raw_input, new_tab, true, window, cx);
    }

    pub(crate) fn open_url_in_browser_checked(
        &mut self,
        raw_input: &str,
        new_tab: bool,
        focus_webview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let workspace = self.effective_workspace_dir();
        let Some(target_url) = normalize_omnibox_input(raw_input, Some(&workspace)) else {
            return Err(format!("无效或受安全限制的网址：{raw_input}"));
        };

        self.open_browser_dock_tab(cx);
        if self.browser.tabs.is_empty() {
            let id = self.browser.next_id;
            self.browser.next_id += 1;
            self.browser.tabs.push(BrowserTab::new(id));
            self.browser.active_idx = 0;
        } else if new_tab {
            self.hide_all_browser_webviews();
            if self.browser.tabs.len() < MAX_BROWSER_TABS {
                let id = self.browser.next_id;
                self.browser.next_id += 1;
                self.browser.tabs.push(BrowserTab::new(id));
                self.browser.active_idx = self.browser.tabs.len() - 1;
            }
        }

        self.navigate_active_browser_resolved(target_url, focus_webview, window, cx);
        window.refresh();
        Ok(self.browser.active_tab().map_or(1, |t| t.id))
    }

    pub fn open_html_in_browser(
        &mut self,
        title: &str,
        html: String,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_browser_dock_tab(cx);
        if self.browser.tabs.is_empty()
            || (new_tab && self.browser.tabs.len() < MAX_BROWSER_TABS)
        {
            self.hide_all_browser_webviews();
            let id = self.browser.next_id;
            self.browser.next_id += 1;
            self.browser.tabs.push(BrowserTab::new(id));
            self.browser.active_idx = self.browser.tabs.len() - 1;
        }
        let synthetic_url = "about:preview".to_owned();
        self.browser
            .address_editor
            .update(cx, |ed, cx| ed.set_value(synthetic_url.clone(), window, cx));
        let active_idx = self.browser.active_idx;
        if let Some(tab) = self.browser.tabs.get_mut(active_idx) {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.url = synthetic_url;
            tab.title = title.to_owned();
            tab.custom_title_pinned = !title.trim().is_empty();
            tab.loading = false;
            tab.inspect_mode = false;
            tab.in_window_fullscreen = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.clear_detected_widths();
            tab.last_error_banner = None;
            tab.page_load_failed = false;
            tab.clear_backing_into(&mut self.browser.retired_images);
            if let Some(ref wv) = tab.webview {
                if let Err(err) = wv.load_html(&html) {
                    log::warn!("browser load_html failed: {err}");
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(err);
                }
            } else {
                tab.pending_html = Some(html);
            }
        }
        self.browser.flush_retired_images(window);
        cx.notify();
    }

    pub fn navigate_active_browser(
        &mut self,
        raw_input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.effective_workspace_dir();
        let Some(url) = normalize_omnibox_input(raw_input, Some(&workspace)) else {
            let loc = self.ui_locale;
            if !raw_input.trim().is_empty() {
                self.notify_warning(
                    loc.pick(
                        "无法打开该地址：请检查网址格式（已拦截不安全的脚本协议）",
                        "Invalid or blocked URL scheme",
                    ),
                    cx,
                );
            }
            return;
        };
        self.navigate_active_browser_resolved(url, true, window, cx);
    }

    fn navigate_active_browser_resolved(
        &mut self,
        url: String,
        focus_webview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.record_recent(&url);
        self.browser.ensure_favicon_loaded(&url, None);
        self.browser
            .address_editor
            .update(cx, |ed, cx| ed.set_value(url.clone(), window, cx));

        if self.browser.tabs.is_empty() {
            let id = self.browser.next_id;
            self.browser.next_id += 1;
            self.browser.tabs.push(BrowserTab::new(id));
            self.browser.active_idx = 0;
        }

        let composer_focused = self.composer_editor.read(cx).focus.is_focused(window);
        let suppressed = self.browser.webview_suppressed;
        let active_idx = self.browser.active_idx;
        let mut watch_info = None;
        if let Some(tab) = self.browser.tabs.get_mut(active_idx) {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            watch_info = Some((tab.id, tab.nav_seq));
            if tab.url != url {
                tab.favicon_url.clear();
                tab.clear_backing_into(&mut self.browser.retired_images);
                tab.annotations.clear();
                tab.selected_annotation_idx = None;
                tab.clear_detected_widths();
            } else {
                tab.backing_dirty = true;
            }
            tab.url.clone_from(&url);
            tab.pending_navigation_url = Some(url.clone());
            tab.custom_title_pinned = false;
            tab.pending_html = None;
            tab.loading = true;
            tab.load_progress = 0.08;
            tab.inspect_mode = false;
            tab.in_window_fullscreen = false;
            tab.last_error_banner = None;
            tab.page_load_failed = false;
            if let Some(ref wv) = tab.webview {
                wv.set_fullscreen_immediate(false);
                if let Err(err) = wv.load_url(&url) {
                    tab.loading = false;
                    tab.load_progress = 0.0;
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(err);
                } else if focus_webview && !composer_focused && !suppressed {
                    wv.focus();
                }
            }
        }
        // Keep GPUI focus in sync with AppKit `firstResponder`: when `WKWebView` takes focus after
        // submitting an address, blur `address_editor` / `start_address_editor` so clicking later re-focuses cleanly.
        if focus_webview
            && !composer_focused
            && !suppressed
            && (self.browser.address_editor.read(cx).focus.is_focused(window)
                || self
                    .browser
                    .start_address_editor
                    .read(cx)
                    .focus
                    .is_focused(window))
        {
            self.focus_handle.focus(window, cx);
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
        }
        cx.notify();
    }

    fn spawn_browser_loading_watchdog(
        &self,
        tab_id: u64,
        expected_seq: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |weak, cx| {
            for delay_ms in [1_500u64, 4_000, 10_000, 18_000] {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay_ms))
                    .await;
                let mut keep_polling = false;
                let _ = weak.update_in(cx, |wb, _, cx| {
                    if let Some(tab) = wb.browser.tab_by_id_mut(tab_id)
                        && tab.nav_seq == expected_seq
                        && tab.loading
                    {
                        if let Some(ref wv) = tab.webview {
                            tab.can_go_back = wv.can_go_back();
                            tab.can_go_forward = wv.can_go_forward();
                            if !wv.is_loading() {
                                tab.loading = false;
                                cx.notify();
                            } else {
                                keep_polling = true;
                            }
                        }
                    }
                });
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn new_browser_subtab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.tabs.len() >= MAX_BROWSER_TABS {
            let loc = self.ui_locale;
            self.notify_toast(
                loc.pick(
                    "已达到内置浏览器最大标签页上限（24 个）",
                    "Maximum browser tab limit (24) reached",
                ),
                cx,
            );
            return;
        }
        self.hide_all_browser_webviews();
        let id = self.browser.next_id;
        self.browser.next_id += 1;
        self.browser.tabs.push(BrowserTab::new(id));
        self.browser.active_idx = self.browser.tabs.len() - 1;
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser.address_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
        });
        cx.notify();
    }

    pub fn select_browser_subtab(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx == self.browser.active_idx {
            return;
        }
        let Some(url) = self.browser.tabs.get(idx).map(|t| t.url.clone()) else {
            return;
        };
        self.dismiss_browser_floating_popup();
        let prev_idx = self.browser.active_idx;
        if let Some(prev_tab) = self.browser.tabs.get_mut(prev_idx) {
            if prev_tab.in_window_fullscreen {
                prev_tab.in_window_fullscreen = false;
                if let Some(ref wv) = prev_tab.webview {
                    wv.exit_fullscreen();
                }
            }
            if let Some(ref wv) = prev_tab.webview {
                wv.set_visible(false);
            }
            prev_tab.last_visible = false;
        }
        self.browser.active_idx = idx;
        let touch = self.browser.next_backing_seq();
        if let Some(tab) = self.browser.tabs.get_mut(idx) {
            tab.backing_touch_seq = touch;
            tab.last_active_at = Instant::now();
        }
        self.browser.evict_excess_tab_backings();
        self.browser.hibernate_excess_live_webviews(MAX_LIVE_WEBVIEWS);
        self.browser.flush_retired_images(window);
        self.browser.omnibox_editing = false;
        self.browser.omnibox_user_typed = false;
        self.browser.omnibox_selected_idx = None;
        self.browser
            .address_editor
            .update(cx, |ed, cx| ed.set_value(url, window, cx));
        cx.notify();
    }

    pub fn close_browser_subtab(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.browser.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        if let Some(ref wv) = self.browser.tabs.get(pos).and_then(|t| t.webview.as_ref()) {
            if wv.is_focused() {
                wv.focus_parent();
            }
            wv.set_visible(false);
        }
        let mut removed = self.browser.tabs.remove(pos);
        if !removed.url.is_empty() && !removed.url.starts_with("about:") {
            self.browser.recently_closed_tabs.push(ClosedBrowserTab {
                url: removed.url.clone(),
                title: removed.title.clone(),
                viewport: removed.viewport,
            });
            if self.browser.recently_closed_tabs.len() > 16 {
                let overflow = self.browser.recently_closed_tabs.len() - 16;
                self.browser.recently_closed_tabs.drain(0..overflow);
            }
        }
        removed.clear_backing_into(&mut self.browser.retired_images);
        drop(removed);
        self.browser.flush_retired_images(window);
        kantor_mem::release_free_memory_soon(Duration::from_millis(1000));
        if self.browser.tabs.is_empty() {
            let id = self.browser.next_id;
            self.browser.next_id += 1;
            self.browser.tabs.push(BrowserTab::new(id));
            self.browser.active_idx = 0;
        } else if self.browser.active_idx >= self.browser.tabs.len() {
            self.browser.active_idx = self.browser.tabs.len() - 1;
        } else if pos < self.browser.active_idx {
            self.browser.active_idx -= 1;
        }
        let url = self
            .browser
            .active_tab()
            .map_or_else(String::new, |t| t.url.clone());
        self.set_address_editor_if_changed(&url, window, cx);
        cx.notify();
    }

    pub fn reopen_closed_browser_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(closed) = self.browser.recently_closed_tabs.pop() else {
            return false;
        };
        let _ = self.exit_browser_video_fullscreen(cx);
        let reuse_empty = self.browser.tabs.len() == 1
            && self
                .browser
                .active_tab()
                .is_some_and(|t| t.url.is_empty());
        if self
            .open_url_in_browser_checked(&closed.url, !reuse_empty, true, window, cx)
            .is_ok()
        {
            if let Some(tab) = self.browser.active_tab_mut() {
                if !closed.title.is_empty() {
                    tab.title = closed.title;
                }
                tab.viewport = closed.viewport;
            }
            cx.notify();
            return true;
        }
        false
    }

    pub fn select_adjacent_browser_subtab(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let len = self.browser.tabs.len();
        if len <= 1 {
            return;
        }
        let cur = self.browser.active_idx as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.select_browser_subtab(next, window, cx);
    }

    pub fn select_browser_subtab_by_number(
        &mut self,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let len = self.browser.tabs.len();
        if len == 0 || number == 0 {
            return;
        }
        let target = if number == 9 {
            len - 1
        } else {
            (number - 1).min(len - 1)
        };
        if target != self.browser.active_idx {
            self.select_browser_subtab(target, window, cx);
        }
    }

    pub fn duplicate_browser_subtab(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.browser.tabs.len() >= MAX_BROWSER_TABS {
            let loc = self.ui_locale;
            self.notify_toast(
                loc.pick(
                    "已达到内置浏览器最大标签页上限（24 个）",
                    "Maximum browser tab limit (24) reached",
                ),
                cx,
            );
            return;
        }
        let Some((pos, src_url, src_title, src_favicon, src_viewport, src_zoom)) = self
            .browser
            .tabs
            .iter()
            .enumerate()
            .find(|(_, t)| t.id == tab_id)
            .map(|(p, t)| {
                (
                    p,
                    t.url.clone(),
                    t.title.clone(),
                    t.favicon_url.clone(),
                    t.viewport,
                    t.zoom,
                )
            })
        else {
            return;
        };

        self.hide_all_browser_webviews();
        let new_id = self.browser.next_id;
        self.browser.next_id += 1;
        let mut dup = BrowserTab::new(new_id);
        dup.title = src_title;
        dup.favicon_url = src_favicon;
        dup.viewport = src_viewport;
        dup.zoom = src_zoom;
        let insert_idx = (pos + 1).min(self.browser.tabs.len());
        self.browser.tabs.insert(insert_idx, dup);
        self.browser.active_idx = insert_idx;

        if src_url.is_empty() {
            self.browser
                .address_editor
                .update(cx, |ed, cx| ed.set_value("", window, cx));
            cx.notify();
        } else {
            self.navigate_active_browser_resolved(src_url, false, window, cx);
        }
    }

    pub fn reload_browser_subtab(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.browser.active_tab().is_some_and(|t| t.id == tab_id) {
            self.reload_active_browser(window, cx);
            return;
        }
        let mut watch_info = None;
        let mut reload_failed = false;
        if let Some(tab) = self.browser.tab_by_id_mut(tab_id)
            && !tab.url.is_empty()
            && let Some(ref wv) = tab.webview
        {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.loading = true;
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            match wv.reload() {
                Ok(()) => {
                    watch_info = Some((tab.id, tab.nav_seq));
                }
                Err(err) => {
                    log::warn!("background tab reload failed for {}: {err}", tab.url);
                    tab.loading = false;
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(err);
                    reload_failed = true;
                }
            }
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
            cx.notify();
        } else if reload_failed {
            cx.notify();
        }
    }

    pub fn close_other_browser_subtabs(
        &mut self,
        keep_tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.browser.tabs.iter().any(|t| t.id == keep_tab_id) {
            return;
        }
        let retired = &mut self.browser.retired_images;
        let closed_buf = &mut self.browser.recently_closed_tabs;
        for tab in &mut self.browser.tabs {
            if tab.id != keep_tab_id {
                if !tab.url.is_empty() && !tab.url.starts_with("about:") {
                    closed_buf.push(ClosedBrowserTab {
                        url: tab.url.clone(),
                        title: tab.title.clone(),
                        viewport: tab.viewport,
                    });
                }
                if let Some(ref wv) = tab.webview {
                    if wv.is_focused() {
                        wv.focus_parent();
                    }
                    wv.set_visible(false);
                }
                tab.clear_backing_into(retired);
            }
        }
        if closed_buf.len() > 16 {
            let overflow = closed_buf.len() - 16;
            closed_buf.drain(0..overflow);
        }
        self.browser.tabs.retain(|t| t.id == keep_tab_id);
        self.browser.active_idx = 0;
        self.browser.flush_retired_images(window);
        kantor_mem::release_free_memory_soon(Duration::from_millis(1000));
        let url = self
            .browser
            .active_tab()
            .map_or_else(String::new, |t| t.url.clone());
        self.set_address_editor_if_changed(&url, window, cx);
        cx.notify();
    }

    pub fn close_browser_subtabs_to_right(
        &mut self,
        from_tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.browser.tabs.iter().position(|t| t.id == from_tab_id) else {
            return;
        };
        if pos + 1 >= self.browser.tabs.len() {
            return;
        }
        let retired = &mut self.browser.retired_images;
        let closed_buf = &mut self.browser.recently_closed_tabs;
        if let Some(tail) = self.browser.tabs.get_mut((pos + 1)..) {
            for tab in tail {
                if !tab.url.is_empty() && !tab.url.starts_with("about:") {
                    closed_buf.push(ClosedBrowserTab {
                        url: tab.url.clone(),
                        title: tab.title.clone(),
                        viewport: tab.viewport,
                    });
                }
                if let Some(ref wv) = tab.webview {
                    if wv.is_focused() {
                        wv.focus_parent();
                    }
                    wv.set_visible(false);
                }
                tab.clear_backing_into(retired);
            }
        }
        if closed_buf.len() > 16 {
            let overflow = closed_buf.len() - 16;
            closed_buf.drain(0..overflow);
        }
        self.browser.tabs.truncate(pos + 1);
        self.browser.flush_retired_images(window);
        kantor_mem::release_free_memory_soon(Duration::from_millis(1000));
        if self.browser.active_idx >= self.browser.tabs.len() {
            self.browser.active_idx = self.browser.tabs.len() - 1;
        }
        let url = self
            .browser
            .active_tab()
            .map_or_else(String::new, |t| t.url.clone());
        self.set_address_editor_if_changed(&url, window, cx);
        cx.notify();
    }

    pub fn update_browser_tab_drag(&mut self, mouse_x: f32, cx: &mut Context<Self>) {
        let tab_count = self.browser.tabs.len();
        let Some(mut drag) = self.browser.tab_drag.clone() else {
            return;
        };
        drag.current_mouse_x = mouse_x;
        let dx = drag.current_mouse_x - drag.press_mouse_x;
        if !drag.active {
            if dx.abs() < 4.5 || tab_count <= 1 {
                self.browser.tab_drag = Some(drag);
                return;
            }
            drag.active = true;
            self.open_menu = None;
            self.dismiss_browser_floating_popup();
        }
        let stride = drag.tab_stride.max(1.0);
        let max_x = ((tab_count.saturating_sub(1)) as f32) * stride;
        drag.max_x = max_x;
        let drag_x = (drag.origin_slot_x + dx).clamp(0.0, max_x);
        let target_idx = ((drag_x + stride * 0.5) / stride)
            .floor()
            .clamp(0.0, (tab_count.saturating_sub(1)) as f32) as usize;
        if let Some(cur_idx) = self.browser.tabs.iter().position(|t| t.id == drag.tab_id)
            && cur_idx != target_idx
        {
            let moved = self.browser.tabs.remove(cur_idx);
            self.browser.tabs.insert(target_idx, moved);
            self.browser.active_idx = target_idx;
        }
        self.browser.tab_drag = Some(drag);
        cx.notify();
    }

    pub fn finish_browser_tab_drag(&mut self, cx: &mut Context<Self>) {
        if self.browser.tab_drag.take().is_some() {
            cx.notify();
        }
    }

    pub fn toggle_browser_inspect_mode(&mut self, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        if let Some(tab) = self.browser.active_tab_mut() {
            if tab.webview.is_none() || tab.url.is_empty() {
                return;
            }
            tab.inspect_mode = !tab.inspect_mode;
            let active = tab.inspect_mode;
            if let Some(ref wv) = tab.webview {
                wv.set_inspect_mode(active);
                if active {
                    wv.focus();
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn update_selected_annotation_note(
        &mut self,
        note: String,
        cx: &mut Context<Self>,
    ) {
        let mut updated_target = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && let Some(idx) = tab.selected_annotation_idx
            && let Some(ann) = tab.annotations.get_mut(idx)
        {
            ann.note = note;
            tab.sync_pins_to_webview();
            updated_target = tab.compose_annotations_target();
        }
        if let Some(tgt) = updated_target {
            self.pinned_target = Some(tgt);
        }
        cx.notify();
    }

    pub fn remove_browser_annotation(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next_note = String::new();
        let mut next_target = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && idx < tab.annotations.len()
        {
            tab.annotations.remove(idx);
            tab.reindex_annotations();
            tab.sync_pins_to_webview();
            if let Some(sel) = tab.selected_annotation_idx
                && let Some(ann) = tab.annotations.get(sel)
            {
                next_note.clone_from(&ann.note);
            }
            next_target = tab.compose_annotations_target();
        }
        self.browser
            .annotation_editor
            .update(cx, |ed, cx| ed.set_value(next_note, window, cx));
        if next_target.is_some() {
            self.pinned_target = next_target;
        } else if self
            .pinned_target
            .as_ref()
            .is_some_and(SelectionTarget::is_web)
        {
            self.pinned_target = None;
        }
        cx.notify();
    }

    /// Codex "Ask for changes" workflow: attach a Retina screenshot + all visual element
    /// annotations and either focus the Chat Composer (`submit_immediately = false`) or
    /// dispatch straight to the active agent (`submit_immediately = true`).
    pub fn send_browser_annotations_to_chat(
        &mut self,
        submit_immediately: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.browser.active_tab()
            && let Some(target) = tab.compose_annotations_target()
        {
            self.pinned_target = Some(target);
        }
        let current_composer = self.composer_editor.read(cx).value().trim().to_owned();
        if current_composer.is_empty()
            && let Some(tab) = self.browser.active_tab()
            && !tab.annotations.is_empty()
        {
            let summary = if tab.annotations.len() == 1 {
                let a = &tab.annotations[0];
                if !a.note.trim().is_empty() {
                    a.note.trim().to_owned()
                } else {
                    format!("请根据选中的网页元素 <{}> 优化修改对应前端代码。", a.tag_name)
                }
            } else {
                let mut lines = vec![format!(
                    "请按照以下 {} 处网页元素标注修改对应前端源码并保持视觉一致：",
                    tab.annotations.len()
                )];
                for a in &tab.annotations {
                    let note = if a.note.trim().is_empty() {
                        "请检查并优化此处样式与交互"
                    } else {
                        a.note.trim()
                    };
                    lines.push(format!("{}. <{}> (`{}`)：{}", a.index, a.tag_name, a.selector, note));
                }
                lines.join("\n")
            };
            self.composer_editor
                .update(cx, |ed, cx| ed.set_value(summary, window, cx));
        }

        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            let tab_id = tab.id;
            let tx = self.browser.snapshot_tx.clone();
            let purpose = if submit_immediately {
                SnapshotPurpose::AttachAndSubmitAnnotations
            } else {
                SnapshotPurpose::AttachToChat
            };
            wv.capture_snapshot_png(move |res| {
                let _ = tx.try_send((tab_id, purpose, res));
            });
        } else {
            self.reveal_chat_composer(window, cx);
            if submit_immediately {
                self.submit_composer_prompt(window, cx);
            }
        }
    }

    pub fn capture_browser_to_chat(&mut self, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        let Some(tab) = self.browser.active_tab() else {
            return;
        };
        let Some(ref wv) = tab.webview else {
            self.notify_warning(
                loc.pick("请先打开一个网页再截图", "Open a web page before capturing"),
                cx,
            );
            return;
        };
        let tab_id = tab.id;
        let tx = self.browser.snapshot_tx.clone();
        wv.capture_snapshot_png(move |res| {
            let _ = tx.try_send((tab_id, SnapshotPurpose::AttachToChat, res));
        });
    }

    pub fn refresh_active_browser_snapshot(&self) {
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            let tab_id = tab.id;
            let tx = self.browser.snapshot_tx.clone();
            wv.capture_snapshot_png_fast_backing(move |res| {
                let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
            });
        }
    }

    /// Pre-warm the GPU-resident BGRA backing texture on toolbar hover or before layout slides.
    /// Uses a 450ms cooldown when dirty/missing and a calm 2500ms cooldown on static pages so
    /// casual mouse movement across headers/toolbars never triggers redundant Retina snapshots.
    pub fn refresh_active_browser_snapshot_debounced(&mut self) {
        let tx = self.browser.snapshot_tx.clone();
        if let Some(tab) = self.browser.active_tab_mut()
            && !tab.url.is_empty()
            && !tab.page_load_failed
            && let Some(ref wv) = tab.webview
        {
            let now = Instant::now();
            let min_interval = if tab.backing_image.is_none() || tab.backing_dirty {
                Duration::from_millis(450)
            } else {
                Duration::from_millis(2500)
            };
            if tab
                .last_backing_refresh_at
                .is_some_and(|t| now.duration_since(t) < min_interval)
            {
                return;
            }
            tab.last_backing_refresh_at = Some(now);
            tab.backing_dirty = false;
            let tab_id = tab.id;
            wv.capture_snapshot_png_fast_backing(move |res| {
                let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
            });
        }
    }

    pub fn refresh_active_browser_snapshot_for_transition(&mut self) {
        if let Some(tab) = self.browser.active_tab_mut() {
            tab.backing_dirty = true;
        }
        self.refresh_active_browser_snapshot_debounced();
    }

    pub fn replace_active_browser_backing(
        &mut self,
        backing: Arc<RenderImage>,
        dims: (u32, u32),
        window: &mut Window,
    ) {
        let touch_seq = self.browser.next_backing_seq();
        let active_idx = self.browser.active_idx;
        if let Some(tab) = self.browser.tabs.get_mut(active_idx) {
            tab.replace_backing_into(backing, dims, touch_seq, &mut self.browser.retired_images);
        } else {
            self.browser.retired_images.push(backing);
        }
        self.browser.evict_excess_tab_backings();
        self.browser.flush_retired_images(window);
    }

    pub fn prepare_for_offscreen_screenshot(&mut self) {
        self.browser.offscreen_capture_active = true;
        let tx = self.browser.snapshot_tx.clone();
        let active_idx = self.browser.active_idx;
        if let Some(tab) = self.browser.tabs.get_mut(active_idx) {
            // Retire any earlier pre-transition BGRA backing texture so `render_to_image()`
            // paints the freshly captured settled snapshot rather than an older backing frame.
            tab.clear_backing_into(&mut self.browser.retired_images);
            if let Some(ref wv) = tab.webview {
                let tab_id = tab.id;
                wv.capture_snapshot_png(move |res| {
                    let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
                });
            }
        }
    }

    pub fn highlight_selector_in_browser(
        &mut self,
        url: &str,
        selector: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_browser_dock_tab(cx);
        let matches_existing = self
            .browser
            .tabs
            .iter()
            .position(|t| t.url == url || compact_url_display(&t.url) == compact_url_display(url));
        if let Some(idx) = matches_existing {
            self.select_browser_subtab(idx, window, cx);
        } else if !url.is_empty() {
            self.open_url_in_browser(url, false, window, cx);
        }
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"body\"".into());
            let js = format!(
                r#"(function() {{
                    const el = document.querySelector({sel_json});
                    if (!el) return;
                    el.scrollIntoView({{ block: 'center', inline: 'nearest', behavior: 'smooth' }});
                    const prevOutline = el.style.outline;
                    const prevOffset = el.style.outlineOffset;
                    el.style.outline = '2.5px solid #2563eb';
                    el.style.outlineOffset = '3px';
                    setTimeout(() => {{ el.style.outline = prevOutline; el.style.outlineOffset = prevOffset; }}, 1600);
                }})()"#
            );
            if let Err(err) = wv.eval_fire_and_forget(&js) {
                log::debug!("annotation scroll highlight skipped: {err}");
            }
        }
    }

    pub fn send_browser_errors_to_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        let Some(tab) = self.browser.active_tab() else {
            return;
        };
        let errors: Vec<_> = tab
            .console
            .iter()
            .filter(|c| c.level.is_error() || c.level.is_warn())
            .rev()
            .take(8)
            .collect();
        if errors.is_empty() {
            self.notify_toast(
                loc.pick("当前页面暂无控制台报错", "No console errors on this page"),
                cx,
            );
            return;
        }
        let mut summary = String::new();
        for item in errors.into_iter().rev() {
            if !summary.is_empty() {
                summary.push('\n');
            }
            if item.source.is_empty() {
                summary.push_str(&format!("[{}] {}", item.level.label(), item.message));
            } else {
                summary.push_str(&format!(
                    "[{} @ {}] {}",
                    item.level.label(),
                    item.source,
                    item.message
                ));
            }
        }
        let tab_id = tab.id;
        let url = tab.url.clone();
        let title = tab.display_title(loc == crate::ui_primitives::UiLocale::Zh);
        let host_label = compact_url_display(&url);
        if let Some(ref wv) = tab.webview {
            wv.focus_parent();
        }
        self.pinned_target = Some(SelectionTarget {
            tab_id,
            file_path: None,
            doc_name: if host_label.is_empty() {
                title.clone()
            } else {
                host_label
            },
            kind: OfficeKind::Word,
            base_revision: None,
            locator: SelectionLocator::WebElement {
                url,
                page_title: title,
                selector: "window.console".into(),
                tag_name: "console.error".into(),
                bounds_summary: String::new(),
                computed_styles: String::new(),
                html_snippet: summary.clone(),
            },
            excerpt: summary.lines().next().unwrap_or_default().to_owned(),
        });
        self.reveal_chat_composer(window, cx);
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        self.notify_toast(
            loc.pick(
                "已将网页控制台报错引用到对话输入框",
                "Attached console errors to chat composer",
            ),
            cx,
        );
        cx.notify();
    }

    pub fn send_browser_network_failures_to_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let Some(tab) = self.browser.active_tab() else {
            return;
        };
        let failed: Vec<_> = tab
            .network
            .iter()
            .filter(|n| !n.ok || n.status >= 400 || n.status == 0)
            .rev()
            .take(8)
            .collect();
        if failed.is_empty() {
            self.notify_toast(
                loc.pick("当前页面暂无失败的网络请求", "No failed network requests"),
                cx,
            );
            return;
        }
        let mut summary = String::new();
        for item in failed.into_iter().rev() {
            if !summary.is_empty() {
                summary.push('\n');
            }
            let st = if item.status == 0 {
                "ERR/CORS".to_owned()
            } else {
                item.status.to_string()
            };
            let err_tail = if item.error.is_empty() {
                String::new()
            } else {
                format!(" — {}", item.error)
            };
            summary.push_str(&format!(
                "[{} {} · {}ms] {}{}",
                item.method, st, item.duration_ms, item.url, err_tail
            ));
        }
        let tab_id = tab.id;
        let url = tab.url.clone();
        let title = tab.display_title(loc == crate::ui_primitives::UiLocale::Zh);
        let host_label = compact_url_display(&url);
        if let Some(ref wv) = tab.webview {
            wv.focus_parent();
        }
        self.pinned_target = Some(SelectionTarget {
            tab_id,
            file_path: None,
            doc_name: if host_label.is_empty() {
                title.clone()
            } else {
                host_label
            },
            kind: OfficeKind::Word,
            base_revision: None,
            locator: SelectionLocator::WebElement {
                url,
                page_title: title,
                selector: "window.fetch".into(),
                tag_name: "console.error".into(),
                bounds_summary: String::new(),
                computed_styles: String::new(),
                html_snippet: summary.clone(),
            },
            excerpt: summary.lines().next().unwrap_or_default().to_owned(),
        });
        self.reveal_chat_composer(window, cx);
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        self.notify_toast(
            loc.pick(
                "已将失败的网络接口请求引用到对话输入框",
                "Attached failed network requests to chat composer",
            ),
            cx,
        );
        cx.notify();
    }

    fn eval_in_active_browser(&mut self, expr: &str, cx: &mut Context<Self>) {
        let tx = self.browser.event_tx.clone();
        let Some(tab) = self.browser.active_tab_mut() else {
            return;
        };
        let tab_id = tab.id;
        let wv_epoch = tab.wv_epoch;
        tab.push_console(BrowserConsoleItem {
            level: ConsoleLevel::Info,
            message: format!("> {expr}"),
            source: "eval".into(),
            timestamp_ms: epoch_ms_now(),
        });
        if let Some(ref wv) = tab.webview {
            let code_json = serde_json::to_string(expr).unwrap_or_else(|_| "\"\"".into());
            let wrapped = format!(
                "window.__kwrokEval ? window.__kwrokEval({code_json}) : JSON.stringify({{ ok: true, result: eval({code_json}) }})"
            );
            if let Err(err) = wv.eval(&wrapped, move |reply| {
                let outer = serde_json::from_str::<String>(&reply).unwrap_or(reply);
                let (level, display) =
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&outer) {
                        if v.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
                            let err_msg = v
                                .get("error")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("Evaluation failed");
                            (ConsoleLevel::Error, format!("Error: {err_msg}"))
                        } else if let Some(res) = v.get("result") {
                            match res {
                                serde_json::Value::String(s) => (ConsoleLevel::Log, s.clone()),
                                other => (ConsoleLevel::Log, other.to_string()),
                            }
                        } else {
                            (ConsoleLevel::Log, outer)
                        }
                    } else {
                        (ConsoleLevel::Log, outer)
                    };
                if let Err(send_err) = tx.try_send((
                    tab_id,
                    wv_epoch,
                    WebViewEvent::Ipc(BrowserIpcEvent::Console {
                        level,
                        message: format!("← {display}"),
                        source: "eval".into(),
                        timestamp_ms: epoch_ms_now(),
                    }),
                )) {
                    log::debug!("dropping eval console event: {send_err}");
                }
            }) {
                log::warn!("browser JS eval failed: {err}");
                tab.push_console(BrowserConsoleItem {
                    level: ConsoleLevel::Error,
                    message: format!("← Error: {err}"),
                    source: "eval".into(),
                    timestamp_ms: epoch_ms_now(),
                });
            }
        }
        cx.notify();
    }

    fn handle_browser_shortcut(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            "l" if !shift => self.focus_browser_address_bar(window, cx),
            "r" if !shift => self.reload_active_browser(window, cx),
            "r" if shift => self.hard_reload_active_browser(window, cx),
            "[" if !shift => self.browser_go_back(window, cx),
            "]" if !shift => self.browser_go_forward(window, cx),
            "arrowleft" if !shift => self.browser_go_back(window, cx),
            "arrowright" if !shift => self.browser_go_forward(window, cx),
            "[" if shift => self.select_adjacent_browser_subtab(-1, window, cx),
            "]" if shift => self.select_adjacent_browser_subtab(1, window, cx),
            "1" if !shift => self.select_browser_subtab_by_number(1, window, cx),
            "2" if !shift => self.select_browser_subtab_by_number(2, window, cx),
            "3" if !shift => self.select_browser_subtab_by_number(3, window, cx),
            "4" if !shift => self.select_browser_subtab_by_number(4, window, cx),
            "5" if !shift => self.select_browser_subtab_by_number(5, window, cx),
            "6" if !shift => self.select_browser_subtab_by_number(6, window, cx),
            "7" if !shift => self.select_browser_subtab_by_number(7, window, cx),
            "8" if !shift => self.select_browser_subtab_by_number(8, window, cx),
            "9" if !shift => self.select_browser_subtab_by_number(9, window, cx),
            "=" | "+" => self.adjust_browser_zoom(Some(0.15), cx),
            "-" if !shift => self.adjust_browser_zoom(Some(-0.15), cx),
            "0" if !shift => self.adjust_browser_zoom(None, cx),
            "f" if !shift => self.open_browser_find_bar(window, cx),
            "g" if !shift => self.browser_find_step(false, cx),
            "g" if shift => self.browser_find_step(true, cx),
            "t" if !shift => self.new_browser_subtab(window, cx),
            "t" if shift => {
                let _ = self.reopen_closed_browser_tab(window, cx);
            }
            "w" if !shift => {
                if self.browser.tabs.len() > 1 {
                    if let Some(tid) = self.browser.active_tab().map(|t| t.id) {
                        self.close_browser_subtab(tid, window, cx);
                    }
                } else if self
                    .browser
                    .active_tab()
                    .is_some_and(|t| !t.url.is_empty())
                {
                    self.reset_active_browser_to_home(window, cx);
                } else {
                    self.close_surface(&RightPaneSurface::Browser, cx);
                }
            }
            "b" if shift => self.toggle_browser_dock_tab(cx),
            "j" if !shift => self.toggle_document_pane(cx),
            "." | "\\" if !shift => self.toggle_sidebar(cx),
            "k" if !shift => self.toggle_command_palette(window, cx),
            "," if !shift => self.toggle_settings(self.active_settings_tab, cx),
            "n" if !shift => self.start_new_chat(window, cx),
            _ => {}
        }
    }

    fn handle_browser_webview_event(
        &mut self,
        tab_id: u64,
        wv_epoch: u64,
        event: WebViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .browser
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .is_none_or(|t| t.wv_epoch != wv_epoch)
        {
            return false;
        }
        let is_active = self.browser.active_tab().is_some_and(|t| t.id == tab_id);
        match event {
            WebViewEvent::Navigated(url) => {
                if !url.is_empty() && !url.starts_with("about:blank") {
                    self.browser.record_recent(&url);
                    self.browser.ensure_favicon_loaded(&url, None);
                    let mut changed = false;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if tab.url != url {
                            changed = true;
                            tab.favicon_url.clear();
                            if tab.in_window_fullscreen {
                                tab.in_window_fullscreen = false;
                                if let Some(ref wv) = tab.webview {
                                    wv.set_fullscreen_immediate(false);
                                }
                            }
                            tab.annotations.clear();
                            tab.selected_annotation_idx = None;
                            tab.clear_detected_widths();
                            tab.url.clone_from(&url);
                        }
                        if tab.pending_navigation_url.is_some() {
                            tab.pending_navigation_url = Some(url.clone());
                        }
                        if let Some(ref wv) = tab.webview {
                            let b = wv.can_go_back();
                            let f = wv.can_go_forward();
                            if tab.can_go_back != b || tab.can_go_forward != f {
                                tab.can_go_back = b;
                                tab.can_go_forward = f;
                                changed = true;
                            }
                        }
                    }
                    if is_active && !self.is_browser_address_effectively_focused(window, cx) {
                        self.set_address_editor_if_changed(&url, window, cx);
                    }
                    return changed;
                }
                false
            }
            WebViewEvent::TitleChanged(title) => {
                let mut url_for_title = String::new();
                let mut changed = false;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if !title.trim().is_empty() {
                        tab.custom_title_pinned = false;
                        if tab.title != title {
                            tab.title.clone_from(&title);
                            changed = true;
                        }
                        url_for_title.clone_from(&tab.url);
                    } else if !tab.custom_title_pinned && !tab.title.is_empty() {
                        tab.title.clear();
                        changed = true;
                    }
                    if let Some(ref wv) = tab.webview {
                        let b = wv.can_go_back();
                        let f = wv.can_go_forward();
                        if tab.can_go_back != b || tab.can_go_forward != f {
                            tab.can_go_back = b;
                            tab.can_go_forward = f;
                            changed = true;
                        }
                    }
                }
                if !url_for_title.is_empty() {
                    self.browser.record_recent_title(&url_for_title, &title);
                }
                changed
            }
            WebViewEvent::LoadStarted(url) => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.loading = true;
                    tab.load_progress = tab.load_progress.max(0.08);
                    tab.inspect_mode = false;
                    if tab.in_window_fullscreen {
                        tab.in_window_fullscreen = false;
                        if let Some(ref wv) = tab.webview {
                            wv.set_fullscreen_immediate(false);
                        }
                    }
                    tab.page_load_failed = false;
                    tab.last_error_banner = None;
                    if !url.is_empty() && !url.starts_with("about:blank") {
                        tab.url.clone_from(&url);
                    }
                    if let Some(ref wv) = tab.webview {
                        tab.can_go_back = wv.can_go_back();
                        tab.can_go_forward = wv.can_go_forward();
                    }
                }
                if is_active
                    && !url.is_empty()
                    && !url.starts_with("about:blank")
                    && !self.is_browser_address_effectively_focused(window, cx)
                {
                    self.set_address_editor_if_changed(&url, window, cx);
                }
                true
            }
            WebViewEvent::LoadProgress(progress) => {
                let p = progress.clamp(0.0, 1.0);
                let mut changed = false;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    let prev = tab.load_progress;
                    if (p - prev).abs() >= 0.015 || p >= 0.999 || (p <= 0.001 && prev > 0.001) {
                        tab.load_progress = p;
                        if p >= 0.999 {
                            tab.loading = false;
                        }
                        changed = is_active;
                    }
                }
                changed
            }
            WebViewEvent::LoadFinished(url) => {
                let tx = self.browser.snapshot_tx.clone();
                let mut settle_pull: Option<(Duration, Rc<BrowserWebView>)> = None;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.pending_navigation_url = None;
                    tab.loading = false;
                    tab.load_progress = 1.0;
                    tab.page_load_failed = false;
                    tab.backing_dirty = true;
                    tab.last_backing_refresh_at = Some(Instant::now());
                    if !url.is_empty() && !url.starts_with("about:blank") {
                        tab.url.clone_from(&url);
                    }
                    tab.sync_pins_to_webview();
                    if let Some(ref wv) = tab.webview {
                        if let Some(started) = tab.pull_refresh_started_at.take() {
                            let min_show = Duration::from_millis(360);
                            if started.elapsed() >= min_show {
                                wv.finish_pull_to_refresh();
                            } else {
                                settle_pull = Some((
                                    min_show.saturating_sub(started.elapsed()),
                                    wv.clone(),
                                ));
                            }
                        }
                        tab.can_go_back = wv.can_go_back();
                        tab.can_go_forward = wv.can_go_forward();
                        if is_active && !tab.in_window_fullscreen {
                            wv.capture_snapshot_png_fast_backing(move |res| {
                                let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
                            });
                        }
                    }
                }
                if let Some((wait, wv_rc)) = settle_pull {
                    cx.spawn_in(window, async move |_, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = cx.update(|_, _| {
                            wv_rc.finish_pull_to_refresh();
                        });
                    })
                    .detach();
                }
                if is_active
                    && !url.is_empty()
                    && !url.starts_with("about:blank")
                    && !self.is_browser_address_effectively_focused(window, cx)
                {
                    self.set_address_editor_if_changed(&url, window, cx);
                }
                true
            }
            WebViewEvent::HistoryStateChanged {
                url,
                can_go_back,
                can_go_forward,
            } => {
                let mut changed = false;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.pending_navigation_url = None;
                    if tab.can_go_back != can_go_back || tab.can_go_forward != can_go_forward {
                        tab.can_go_back = can_go_back;
                        tab.can_go_forward = can_go_forward;
                        changed = true;
                    }
                    if !url.is_empty() && !url.starts_with("about:blank") && tab.url != url {
                        tab.url.clone_from(&url);
                        changed = true;
                    }
                }
                if is_active
                    && !url.is_empty()
                    && !url.starts_with("about:blank")
                    && !self.is_browser_address_effectively_focused(window, cx)
                {
                    self.set_address_editor_if_changed(&url, window, cx);
                }
                changed
            }
            WebViewEvent::LoadFailed { url, code, message } => {
                let zh = self.ui_locale == crate::ui_primitives::UiLocale::Zh;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.pending_navigation_url = None;
                    let effective_url = if url.is_empty() {
                        tab.url.clone()
                    } else {
                        url
                    };
                    let friendly = format_browser_load_error(code, &effective_url, &message, zh);
                    tab.loading = false;
                    tab.load_progress = 0.0;
                    tab.inspect_mode = false;
                    tab.in_window_fullscreen = false;
                    if tab.pull_refresh_started_at.take().is_some()
                        && let Some(ref wv) = tab.webview
                    {
                        wv.finish_pull_to_refresh();
                    }
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(friendly.clone());
                    if let Some(ref wv) = tab.webview {
                        wv.set_fullscreen_immediate(false);
                        if wv.is_focused() {
                            wv.focus_parent();
                        }
                        wv.set_visible(false);
                    }
                    tab.last_visible = false;
                    tab.push_console(BrowserConsoleItem {
                        level: ConsoleLevel::Error,
                        message: friendly,
                        source: format!("navigation ({code})"),
                        timestamp_ms: epoch_ms_now(),
                    });
                }
                true
            }
            WebViewEvent::NewWindowRequested(url) => {
                if !url.is_empty() && !url.starts_with("about:blank") {
                    if let Ok(new_id) =
                        self.open_url_in_browser_checked(&url, true, false, window, cx)
                        && let Some(t) = self.browser.tab_by_id_mut(new_id)
                    {
                        t.opened_by_script = true;
                    }
                }
                true
            }
            WebViewEvent::CloseRequested => {
                if self.browser.tabs.len() > 1 {
                    self.close_browser_subtab(tab_id, window, cx);
                } else if is_active {
                    self.reset_active_browser_to_home(window, cx);
                }
                true
            }
            WebViewEvent::DownloadStarted { url: _, file_name } => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if let Some(ref wv) = tab.webview
                        && !wv.is_loading()
                    {
                        tab.loading = false;
                        tab.load_progress = 0.0;
                    }
                }
                let msg = match self.ui_locale {
                    crate::ui_primitives::UiLocale::Zh => format!("正在下载：{file_name}"),
                    crate::ui_primitives::UiLocale::En => format!("Downloading {file_name}…"),
                };
                self.notify_toast(msg, cx);
                true
            }
            WebViewEvent::DownloadCompleted {
                url: _,
                path,
                success,
            } => {
                let loc = self.ui_locale;
                if success {
                    let label = path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("文件");
                    let msg = match loc {
                        crate::ui_primitives::UiLocale::Zh => {
                            format!("下载完成：{label}（已保存至「下载」文件夹）")
                        }
                        crate::ui_primitives::UiLocale::En => {
                            format!("Saved {label} to Downloads")
                        }
                    };
                    self.notify_toast(msg, cx);
                } else {
                    self.notify_warning(
                        loc.pick("文件下载中断或失败", "Download failed"),
                        cx,
                    );
                }
                true
            }
            WebViewEvent::ZoomBy(factor) => {
                self.scale_browser_zoom_by(tab_id, factor, cx);
                false
            }
            WebViewEvent::ZoomToggleSmart => {
                self.toggle_browser_smart_zoom(tab_id, cx);
                false
            }
            WebViewEvent::MagnificationSynced(mag) => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if tab.in_window_fullscreen {
                        return false;
                    }
                    let next = mag.clamp(1.0, 2.5);
                    if (tab.magnification - next).abs() > 0.008 {
                        tab.magnification = next;
                        self.refresh_browser_floating_popup(cx);
                        return is_active;
                    }
                }
                false
            }
            WebViewEvent::MagnificationSettleRequested => {
                let mut changed = false;
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if !tab.in_window_fullscreen
                        && let Some(ref wv) = tab.webview
                    {
                        let settled = wv.reconcile_magnification_after_settle().clamp(1.0, 2.5);
                        if (tab.magnification - settled).abs() > 0.008 {
                            tab.magnification = settled;
                            changed = is_active;
                        }
                    }
                }
                if changed {
                    self.refresh_browser_floating_popup(cx);
                }
                // Re-check once after WebKit's native pinch snap-back / SmartMagnify animation finishes
                // (~240ms) so `allowsBackForwardNavigationGestures` & the toolbar zoom pill stay exact.
                cx.spawn_in(window, async move |weak, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(260))
                        .await;
                    let _ = weak.update(cx, |wb, cx| {
                        let active_matches = wb.browser.active_tab().is_some_and(|t| t.id == tab_id);
                        if let Some(tab) = wb.browser.tab_by_id_mut(tab_id)
                            && tab.wv_epoch == wv_epoch
                            && !tab.in_window_fullscreen
                            && let Some(ref wv) = tab.webview
                        {
                            let settled = wv.reconcile_magnification_after_settle().clamp(1.0, 2.5);
                            if (tab.magnification - settled).abs() > 0.008 {
                                tab.magnification = settled;
                                wb.refresh_browser_floating_popup(cx);
                                if active_matches {
                                    cx.notify();
                                }
                            }
                        }
                    });
                })
                .detach();
                changed
            }
            WebViewEvent::PullToRefreshTriggered => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.loading = true;
                    tab.load_progress = 0.14;
                    tab.page_load_failed = false;
                    tab.last_error_banner = None;
                    tab.pull_refresh_started_at = Some(std::time::Instant::now());
                    // Safety fallback: if a cached / SPA / aborted reload never emits
                    // `LoadFinished` or `LoadFailed`, settle the pull-to-refresh spring
                    // back smoothly so the spinner can never hang indefinitely.
                    cx.spawn_in(window, async move |weak, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(2600))
                            .await;
                        let _ = weak.update(cx, |wb, cx| {
                            if let Some(t) = wb.browser.tab_by_id_mut(tab_id)
                                && t.wv_epoch == wv_epoch
                                && t.pull_refresh_started_at.is_some()
                            {
                                let still_loading = t.webview.as_ref().is_some_and(|w| w.is_loading());
                                if !still_loading {
                                    t.pull_refresh_started_at = None;
                                    t.loading = false;
                                    t.load_progress = 0.0;
                                    if let Some(ref wv) = t.webview {
                                        wv.finish_pull_to_refresh();
                                    }
                                    if wb.browser.active_tab().is_some_and(|a| a.id == tab_id) {
                                        cx.notify();
                                    }
                                }
                            }
                        });
                    })
                    .detach();
                }
                is_active
            }
            WebViewEvent::Ipc(ipc) => match ipc {
                BrowserIpcEvent::State {
                    url,
                    title,
                    ready_state,
                    can_go_back: _,
                    can_go_forward: _,
                    content_width,
                    scroll_width,
                    inner_width: _,
                    favicon_url,
                } => {
                    let snap_tx = self.browser.snapshot_tx.clone();
                    let mut stale_unloading_ipc = false;
                    let mut effective_url_for_meta = String::new();
                    let mut changed = false;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        // Guard against timers/observers in the previous document firing while
                        // a provisional cross-origin navigation (`pending_navigation_url`) has not yet committed!
                        if let Some(ref pending) = tab.pending_navigation_url
                            && !url.is_empty()
                            && url != *pending
                        {
                            stale_unloading_ipc = true;
                        } else {
                            if !url.is_empty()
                                && !url.starts_with("about:blank")
                                && tab.url != url
                            {
                                tab.url.clone_from(&url);
                                changed = true;
                            }
                            if !favicon_url.is_empty() && tab.favicon_url != favicon_url {
                                tab.favicon_url.clone_from(&favicon_url);
                                changed = true;
                            }
                            effective_url_for_meta.clone_from(&tab.url);
                            if !title.is_empty() {
                                tab.custom_title_pinned = false;
                                if tab.title != title {
                                    tab.title.clone_from(&title);
                                    changed = true;
                                }
                            }
                            let mut fit_changed = false;
                            let mut widths_updated = false;
                            if content_width > 0 {
                                let cw = (content_width as f32).clamp(360.0, 1920.0);
                                if tab.detected_content_width.is_none_or(|prev| cw > prev + 4.0) {
                                    tab.detected_content_width = Some(cw);
                                    widths_updated = true;
                                }
                            }
                            if scroll_width > 0 {
                                let ow = (scroll_width as f32).clamp(360.0, 1920.0);
                                if tab.detected_overflow_width.is_none_or(|prev| ow > prev + 4.0) {
                                    tab.detected_overflow_width = Some(ow);
                                    widths_updated = true;
                                }
                            }
                            if widths_updated && tab.viewport.base_device_size().is_some() {
                                let (sw, sh) = tab.stage_size.unwrap_or((
                                    tab.last_bounds.width + 32.0,
                                    tab.last_bounds.height + 62.0,
                                ));
                                if sw > 4.0 {
                                    let (_, new_fit) = tab.viewport.compute_fit_layout(
                                        sw,
                                        sh,
                                        tab.effective_detected_width(),
                                        tab.device_landscape,
                                    );
                                    if (tab.last_fit_scale - new_fit).abs() > 0.002 {
                                        tab.last_fit_scale = new_fit;
                                        fit_changed = true;
                                        changed = true;
                                    }
                                }
                            }
                            let dom_ready =
                                matches!(ready_state.as_str(), "interactive" | "complete");
                            if dom_ready {
                                if tab.loading {
                                    tab.loading = false;
                                    changed = true;
                                }
                                if ready_state == "complete" && tab.load_progress < 0.999 {
                                    tab.load_progress = 1.0;
                                    changed = true;
                                }
                                if tab.page_load_failed {
                                    tab.page_load_failed = false;
                                    changed = true;
                                }
                            }
                            let uz = tab.zoom;
                            let fit = tab.last_fit_scale;
                            let now = Instant::now();
                            let cooldown_ok = tab
                                .last_backing_refresh_at
                                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(800));
                            // Only warm fast-backing snapshot on State when missing (or device-fit changed),
                            // NEVER spamming GPU readbacks during video playback or SPA title updates!
                            let need_warm_snap = is_active
                                && dom_ready
                                && !tab.in_window_fullscreen
                                && (tab.backing_image.is_none() || (fit_changed && cooldown_ok));
                            if let Some(ref wv) = tab.webview {
                                if fit_changed {
                                    wv.set_user_zoom(fit, uz);
                                }
                                let b = wv.can_go_back();
                                let f = wv.can_go_forward();
                                if tab.can_go_back != b || tab.can_go_forward != f {
                                    tab.can_go_back = b;
                                    tab.can_go_forward = f;
                                    changed = true;
                                }
                                if need_warm_snap {
                                    tab.last_backing_refresh_at = Some(now);
                                    wv.capture_snapshot_png_fast_backing(move |res| {
                                        let _ = snap_tx.try_send((
                                            tab_id,
                                            SnapshotPurpose::CacheOnly,
                                            res,
                                        ));
                                    });
                                }
                            }
                        }
                    }
                    if !stale_unloading_ipc && !effective_url_for_meta.is_empty() {
                        if !title.is_empty() {
                            self.browser
                                .record_recent_title(&effective_url_for_meta, &title);
                        }
                        self.browser.ensure_favicon_loaded(
                            &effective_url_for_meta,
                            (!favicon_url.is_empty()).then_some(favicon_url.as_str()),
                        );
                    }
                    if !stale_unloading_ipc
                        && is_active
                        && !url.is_empty()
                        && !url.starts_with("about:blank")
                        && !self.is_browser_address_effectively_focused(window, cx)
                    {
                        self.set_address_editor_if_changed(&url, window, cx);
                    }
                    changed
                }
                BrowserIpcEvent::ZoomBy { factor } => {
                    self.scale_browser_zoom_by(tab_id, factor, cx);
                    false
                }
                BrowserIpcEvent::VideoFullscreen {
                    active,
                    origin_rect,
                } => {
                    if active {
                        self.open_menu = None;
                        self.dismiss_browser_floating_popup();
                    }
                    let fs_left_inset = self.browser_video_fullscreen_left_inset();
                    let mut changed = false;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if tab.in_window_fullscreen != active {
                            tab.in_window_fullscreen = active;
                            changed = true;
                        }
                        if active {
                            tab.magnification = 1.0;
                        }
                        if let Some(ref wv) = tab.webview {
                            wv.set_fullscreen_immediate_with_origin_and_inset(
                                active,
                                origin_rect,
                                fs_left_inset,
                            );
                        }
                    }
                    changed
                }
                BrowserIpcEvent::Console {
                    level,
                    message,
                    source,
                    timestamp_ms,
                } => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.push_console(BrowserConsoleItem {
                            level,
                            message,
                            source,
                            timestamp_ms,
                        });
                    }
                    self.browser.console_open
                }
                BrowserIpcEvent::Network {
                    method,
                    url,
                    status,
                    ok,
                    duration_ms,
                    initiator,
                    error,
                    timestamp_ms,
                } => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.push_network(BrowserNetworkItem {
                            method,
                            url,
                            status,
                            ok,
                            duration_ms,
                            initiator,
                            error,
                            timestamp_ms,
                        });
                    }
                    self.browser.console_open
                }
                BrowserIpcEvent::FindResult {
                    query: _,
                    current,
                    total,
                } => {
                    if is_active {
                        self.browser.find_current = current;
                        self.browser.find_total = total;
                        return true;
                    }
                    false
                }
                BrowserIpcEvent::Shortcut {
                    key,
                    shift,
                    alt: _,
                } => {
                    if is_active {
                        self.handle_browser_shortcut(&key, shift, window, cx);
                        return true;
                    }
                    false
                }
                BrowserIpcEvent::InspectCancelled => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.inspect_mode = false;
                    }
                    true
                }
                BrowserIpcEvent::AnnotationPickMore => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.inspect_mode = true;
                    }
                    true
                }
                BrowserIpcEvent::AnnotationNoteUpdated { selector, note } => {
                    let mut updated_target = None;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if let Some(pos) =
                            tab.annotations.iter().position(|a| a.selector == selector)
                        {
                            tab.annotations[pos].note = note.clone();
                            tab.selected_annotation_idx = Some(pos);
                            updated_target = tab.compose_annotations_target();
                        }
                    }
                    if let Some(tgt) = updated_target {
                        self.pinned_target = Some(tgt);
                    }
                    if is_active {
                        self.browser
                            .annotation_editor
                            .update(cx, |ed, cx| ed.set_value(note, window, cx));
                    }
                    true
                }
                BrowserIpcEvent::AnnotationRemoved { selector } => {
                    if let Some(pos) = self
                        .browser
                        .tab_by_id(tab_id)
                        .and_then(|t| t.annotations.iter().position(|a| a.selector == selector))
                    {
                        self.remove_browser_annotation(pos, window, cx);
                        return false;
                    }
                    false
                }
                BrowserIpcEvent::AnnotationClearAll => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.inspect_mode = false;
                        tab.clear_annotations();
                    }
                    if self
                        .pinned_target
                        .as_ref()
                        .is_some_and(SelectionTarget::is_web)
                    {
                        self.pinned_target = None;
                    }
                    self.browser
                        .annotation_editor
                        .update(cx, |ed, cx| ed.set_value("", window, cx));
                    true
                }
                BrowserIpcEvent::AnnotationDispatch {
                    submit_immediately,
                    selector,
                    note,
                } => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if !selector.is_empty()
                            && let Some(pos) =
                                tab.annotations.iter().position(|a| a.selector == selector)
                        {
                            tab.annotations[pos].note = note;
                            tab.selected_annotation_idx = Some(pos);
                            tab.sync_pins_to_webview();
                        }
                        if submit_immediately && tab.inspect_mode {
                            tab.inspect_mode = false;
                            if let Some(ref wv) = tab.webview {
                                wv.set_inspect_mode(false);
                            }
                        }
                    }
                    self.send_browser_annotations_to_chat(submit_immediately, window, cx);
                    true
                }
                BrowserIpcEvent::ScrollTopState { .. } => false,
                BrowserIpcEvent::CorruptedStream { url } => {
                    let now = Instant::now();
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        let effective_url = if url.is_empty() {
                            tab.url.clone()
                        } else {
                            url
                        };
                        let recently_healed = tab
                            .last_corrupted_heal
                            .as_ref()
                            .is_some_and(|(prev, at)| {
                                prev == &effective_url
                                    && now.saturating_duration_since(*at).as_secs() < 20
                            });
                        if !recently_healed
                            && let Some(ref wv) = tab.webview
                        {
                            tab.last_corrupted_heal = Some((effective_url.clone(), now));
                            tab.loading = true;
                            tab.load_progress = 0.12;
                            log::warn!(
                                "browser detected corrupted mid-stream HTML on {effective_url}; bypassing cache with clean reload"
                            );
                            if let Err(err) = wv.reload_bypassing_cache() {
                                log::warn!("corrupted-stream cache-bypass reload failed: {err}");
                            }
                            return is_active;
                        }
                    }
                    false
                }
                BrowserIpcEvent::CloseRequested => {
                    let script_opened = self
                        .browser
                        .tab_by_id_mut(tab_id)
                        .is_some_and(|t| t.opened_by_script);
                    if script_opened && self.browser.tabs.len() > 1 {
                        self.close_browser_subtab(tab_id, window, cx);
                        return true;
                    }
                    false
                }
                BrowserIpcEvent::ElementPicked {
                    url,
                    title,
                    selector,
                    tag_name,
                    component_name,
                    text_excerpt,
                    html_snippet,
                    bounds_summary,
                    computed_styles,
                } => {
                    let mut composed_target = None;
                    let mut selected_note = String::new();
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if let Some(existing_idx) =
                            tab.annotations.iter().position(|a| a.selector == selector)
                        {
                            tab.selected_annotation_idx = Some(existing_idx);
                            selected_note.clone_from(&tab.annotations[existing_idx].note);
                        } else {
                            if tab.annotations.len() >= MAX_ANNOTATIONS_PER_TAB {
                                tab.annotations.remove(0);
                            }
                            let idx = tab.annotations.len() + 1;
                            tab.annotations.push(BrowserAnnotation {
                                index: idx,
                                url,
                                page_title: title,
                                selector,
                                tag_name,
                                component_name,
                                text_excerpt,
                                html_snippet,
                                bounds_summary,
                                computed_styles,
                                note: String::new(),
                            });
                            tab.reindex_annotations();
                            tab.selected_annotation_idx =
                                Some(tab.annotations.len().saturating_sub(1));
                        }
                        tab.sync_pins_to_webview();
                        composed_target = tab.compose_annotations_target();
                    }
                    if let Some(tgt) = composed_target {
                        self.pinned_target = Some(tgt);
                    }
                    if is_active {
                        self.browser
                            .annotation_editor
                            .update(cx, |ed, cx| ed.set_value(selected_note, window, cx));
                    }
                    true
                }
            },
        }
    }

    fn handle_browser_snapshot_result(
        &mut self,
        tab_id: u64,
        purpose: SnapshotPurpose,
        result: Result<CapturedSnapshot, String>,
        decoded_backing: Option<Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        match result {
            Ok(captured) => {
                let touch_seq = self.browser.next_backing_seq();
                if let Some(pos) = self.browser.tabs.iter().position(|t| t.id == tab_id) {
                    let tab = &mut self.browser.tabs[pos];
                    let accept_backing = !matches!(purpose, SnapshotPurpose::CacheOnly)
                        || (!tab.url.is_empty() && !tab.page_load_failed);
                    if let Some(backing) = decoded_backing {
                        if accept_backing {
                            tab.replace_backing_into(
                                backing,
                                (captured.width, captured.height),
                                touch_seq,
                                &mut self.browser.retired_images,
                            );
                        } else {
                            self.browser.retired_images.push(backing);
                        }
                    } else if accept_backing {
                        tab.snapshot_dims = Some((captured.width, captured.height));
                    }
                    if !matches!(purpose, SnapshotPurpose::CacheOnly)
                        && let Some(ref wv) = tab.webview
                    {
                        wv.focus_parent();
                    }
                    self.browser.evict_excess_tab_backings();
                } else if let Some(backing) = decoded_backing {
                    self.browser.retired_images.push(backing);
                }
                self.browser.flush_retired_images(window);
                if matches!(
                    purpose,
                    SnapshotPurpose::AttachToChat | SnapshotPurpose::AttachAndSubmitAnnotations
                ) {
                    let dir = std::env::temp_dir().join("kwrok-browser-captures");
                    let _ = std::fs::create_dir_all(&dir);
                    let path = dir.join(format!("browser-{}.png", epoch_ms_now()));
                    match std::fs::write(&path, &captured.png_bytes) {
                        Ok(()) => {
                            if !self.pending_attachments.contains(&path) {
                                self.pending_attachments.push(path);
                            }
                            self.reveal_chat_composer(window, cx);
                            if purpose == SnapshotPurpose::AttachAndSubmitAnnotations {
                                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                                    tab.clear_annotations();
                                }
                                self.browser
                                    .annotation_editor
                                    .update(cx, |ed, cx| ed.set_value("", window, cx));
                                self.submit_composer_prompt(window, cx);
                                self.notify_toast(
                                    loc.pick(
                                        "已附带页面高清截图与元素标注发送给智能体修改",
                                        "Sent visual annotations & Retina screenshot to agent",
                                    ),
                                    cx,
                                );
                            } else {
                                self.composer_editor
                                    .update(cx, |ed, cx| ed.focus(window, cx));
                                self.notify_toast(
                                    loc.pick(
                                        "已将网页高清截图添加至对话附件",
                                        "Attached Retina page screenshot to chat",
                                    ),
                                    cx,
                                );
                            }
                        }
                        Err(err) => {
                            self.notify_warning(format!("保存截图失败：{err}"), cx);
                        }
                    }
                }
            }
            Err(err) => {
                if !matches!(purpose, SnapshotPurpose::CacheOnly) {
                    self.notify_warning(err, cx);
                }
            }
        }
        // Only wake GPUI render when the snapshot is actually needed on screen (e.g. offscreen
        // capture, Chat attachment, or while WKWebView is hidden behind a menu/slide transition).
        // When WKWebView is live on top, silently storing `backing_image` avoids redundant Metal redraws!
        if !matches!(purpose, SnapshotPurpose::CacheOnly)
            || self.browser.webview_suppressed
            || self.browser.offscreen_capture_active
        {
            cx.notify();
        }
    }

    fn render_browser_viewport_menu(
        &self,
        viewport: BrowserViewportPreset,
        landscape: bool,
        zoom: f64,
        fit_scale: f64,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == crate::ui_primitives::UiLocale::Zh;
        let mut rows: Vec<AnyElement> = vec![
            menu_caption(
                loc.pick(
                    "页面视口与缩放（默认流式 1:1）",
                    "Viewport & Zoom (1:1 Fluid Default)",
                ),
                s,
            )
            .into_any_element(),
        ];

        for (preset, id, svg) in [
            (BrowserViewportPreset::Fluid, "vp-fluid", SVG_DEVICE_FLUID),
            (
                BrowserViewportPreset::Desktop1440,
                "vp-desktop",
                SVG_DEVICE_DESKTOP,
            ),
            (
                BrowserViewportPreset::Tablet,
                "vp-tablet",
                SVG_DEVICE_TABLET,
            ),
            (
                BrowserViewportPreset::Mobile,
                "vp-mobile",
                SVG_DEVICE_MOBILE,
            ),
        ] {
            let chosen = viewport == preset;
            let label = if zh {
                preset.label_zh()
            } else {
                preset.label_en()
            };
            rows.push(
                menu_item(
                    id,
                    Some(pro_symbol(
                        "0 0 24 24",
                        svg,
                        14.,
                        if chosen { s.pro.accent_info } else { s.muted },
                    )),
                    label,
                    s,
                )
                .when(chosen, |r| r.child(menu_check(s)))
                .on_press(cx, move |wb, _, cx| wb.set_browser_viewport(preset, cx))
                .into_any_element(),
            );
        }

        if matches!(
            viewport,
            BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet
        ) {
            rows.push(menu_divider(s).into_any_element());
            rows.push(
                menu_item(
                    "vp-rotate-orientation",
                    Some(pro_symbol("0 0 24 24", SVG_ROTATE_DEVICE, 14., s.muted)),
                    if landscape {
                        loc.pick("切换为竖屏模式", "Switch to Portrait")
                    } else {
                        loc.pick("切换为横屏模式", "Switch to Landscape")
                    },
                    s,
                )
                .on_press(cx, |wb, _, cx| {
                    wb.open_menu = None;
                    if let Some(tab) = wb.browser.active_tab_mut() {
                        tab.flip_device_orientation();
                    }
                    cx.notify();
                })
                .into_any_element(),
            );
        }

        rows.push(menu_divider(s).into_any_element());
        let zoom_pct = (zoom * 100.0).round() as i32;
        let fit_pct = (fit_scale * 100.0).round() as i32;
        rows.push(
            menu_caption(
                if zh {
                    format!("内容缩放 {zoom_pct}% · 适配 {fit_pct}%（双指捏合 / ⌘+滚轮）")
                } else {
                    format!("Zoom {zoom_pct}% · Fit {fit_pct}% (Pinch / ⌘+Scroll)")
                },
                s,
            )
            .into_any_element(),
        );
        rows.push(
            menu_icon_item(
                "vp-zoom-in",
                ProIcon::Plus,
                loc.pick("放大内容", "Zoom in"),
                s,
            )
            .child(menu_hint("⌘+", s))
            .on_press(cx, |wb, _, cx| {
                wb.adjust_browser_zoom(Some(0.15), cx);
            })
            .into_any_element(),
        );
        rows.push(
            menu_icon_item(
                "vp-zoom-out",
                ProIcon::Minus,
                loc.pick("缩小内容", "Zoom out"),
                s,
            )
            .child(menu_hint("⌘-", s))
            .on_press(cx, |wb, _, cx| {
                wb.adjust_browser_zoom(Some(-0.15), cx);
            })
            .into_any_element(),
        );
        rows.push(
            menu_icon_item(
                "vp-zoom-reset",
                ProIcon::Refresh,
                loc.pick("重置为 100% 显示", "Reset to 100%"),
                s,
            )
            .child(menu_hint("⌘0", s))
            .on_press(cx, |wb, _, cx| {
                wb.open_menu = None;
                wb.adjust_browser_zoom(None, cx);
            })
            .into_any_element(),
        );

        self.render_menu(
            Menu::BrowserViewport,
            MenuPlacement::BelowEnd,
            252.,
            rows,
            s,
            cx,
        )
    }

    fn render_browser_more_menu(
        &self,
        has_live_page: bool,
        active_url: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ext_url = active_url.to_owned();
        let rows: Vec<AnyElement> = vec![
            menu_icon_item(
                "browser-more-new-tab",
                ProIcon::Plus,
                loc.pick("新建浏览器标签页", "New browser tab"),
                s,
            )
            .child(menu_hint("⌘T", s))
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                wb.new_browser_subtab(win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-home",
                ProIcon::Home,
                loc.pick("返回起始页", "Start page"),
                s,
            )
            .disabled(!has_live_page)
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                wb.reset_active_browser_to_home(win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-screenshot",
                ProIcon::Paperclip,
                loc.pick("截图添加到对话", "Attach page screenshot"),
                s,
            )
            .disabled(!has_live_page)
            .on_press(cx, |wb, _, cx| {
                wb.open_menu = None;
                wb.capture_browser_to_chat(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-find",
                ProIcon::Search,
                loc.pick("页内查找文本…", "Find in page…"),
                s,
            )
            .disabled(!has_live_page)
            .child(menu_hint("⌘F", s))
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                wb.open_browser_find_bar(win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-hard-reload",
                ProIcon::Refresh,
                loc.pick("忽略缓存强制刷新", "Hard reload (bypass cache)"),
                s,
            )
            .disabled(!has_live_page)
            .child(menu_hint("⌘⇧R", s))
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                wb.hard_reload_active_browser(win, cx);
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "browser-more-fullstage",
                ProIcon::Expand,
                if self.browser.full_stage {
                    loc.pick("恢复与对话并排分栏", "Restore split with chat")
                } else {
                    loc.pick("展开全宽浏览模式", "Expand full-width browser")
                },
                s,
            )
            .on_press(cx, |wb, _, cx| {
                wb.open_menu = None;
                wb.toggle_browser_full_stage(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-devtools",
                ProIcon::Code,
                loc.pick("打开系统 WebKit 检查器", "Open WebKit Inspector"),
                s,
            )
            .disabled(!has_live_page)
            .on_press(cx, |wb, _, cx| {
                wb.open_menu = None;
                if let Some(tab) = wb.browser.active_tab()
                    && let Some(ref wv) = tab.webview
                {
                    if wv.is_devtools_open() {
                        wv.close_devtools();
                    } else {
                        wv.open_devtools();
                    }
                }
                cx.notify();
            })
            .into_any_element(),
            menu_icon_item(
                "browser-more-external",
                ProIcon::ExternalArrow,
                loc.pick("在系统默认浏览器中打开", "Open in default browser"),
                s,
            )
            .disabled(!has_live_page)
            .on_press(cx, move |wb, _, cx| {
                wb.open_menu = None;
                if !ext_url.is_empty() {
                    cx.open_url(&ext_url);
                }
                cx.notify();
            })
            .into_any_element(),
        ];

        self.render_menu(
            Menu::BrowserMore,
            MenuPlacement::BelowEnd,
            236.,
            rows,
            s,
            cx,
        )
    }

    fn render_browser_tab_context_menu(
        &self,
        tab_id: u64,
        idx: usize,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let tab_count = self.browser.tabs.len();
        let tab_url = self
            .browser
            .tab_by_id(tab_id)
            .map_or_else(String::new, |t| t.url.clone());
        let has_url = !tab_url.is_empty();
        let has_right = idx + 1 < tab_count;
        let copy_url = tab_url.clone();

        let rows: Vec<AnyElement> = vec![
            menu_icon_item(
                ("browser-tab-ctx-new", tab_id as usize),
                ProIcon::Plus,
                loc.pick("新建标签页", "New Tab"),
                s,
            )
            .child(menu_hint("⌘T", s))
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                wb.new_browser_subtab(win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-reopen", tab_id as usize),
                ProIcon::Refresh,
                loc.pick("重新打开关闭的标签页", "Reopen Closed Tab"),
                s,
            )
            .disabled(self.browser.recently_closed_tabs.is_empty())
            .child(menu_hint("⌘⇧T", s))
            .on_press(cx, |wb, win, cx| {
                wb.open_menu = None;
                let _ = wb.reopen_closed_browser_tab(win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-reload", tab_id as usize),
                ProIcon::Refresh,
                loc.pick("重新加载标签页", "Reload Tab"),
                s,
            )
            .disabled(!has_url)
            .child(menu_hint("⌘R", s))
            .on_press(cx, move |wb, win, cx| {
                wb.open_menu = None;
                wb.reload_browser_subtab(tab_id, win, cx);
            })
            .into_any_element(),
            menu_item(
                ("browser-tab-ctx-dup", tab_id as usize),
                Some(pro_symbol("0 0 24 24", SVG_DUPLICATE_TAB, 14., s.muted)),
                loc.pick("复制标签页", "Duplicate Tab"),
                s,
            )
            .on_press(cx, move |wb, win, cx| {
                wb.open_menu = None;
                wb.duplicate_browser_subtab(tab_id, win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-copy-url", tab_id as usize),
                ProIcon::Copy,
                loc.pick("复制网址", "Copy URL"),
                s,
            )
            .disabled(!has_url)
            .on_press(cx, move |wb, _, cx| {
                wb.open_menu = None;
                if !copy_url.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                    wb.notify_toast(loc.pick("已复制网址", "URL copied"), cx);
                }
                cx.notify();
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-close", tab_id as usize),
                ProIcon::Close,
                loc.pick("关闭标签页", "Close Tab"),
                s,
            )
            .child(menu_hint("⌘W", s))
            .on_press(cx, move |wb, win, cx| {
                wb.open_menu = None;
                if wb.browser.tabs.len() > 1 {
                    wb.close_browser_subtab(tab_id, win, cx);
                } else {
                    wb.reset_active_browser_to_home(win, cx);
                }
            })
            .into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-close-others", tab_id as usize),
                ProIcon::Close,
                loc.pick("关闭其他标签页", "Close Other Tabs"),
                s,
            )
            .disabled(tab_count <= 1)
            .on_press(cx, move |wb, win, cx| {
                wb.open_menu = None;
                wb.close_other_browser_subtabs(tab_id, win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                ("browser-tab-ctx-close-right", tab_id as usize),
                ProIcon::ArrowRight,
                loc.pick("关闭右侧标签页", "Close Tabs to the Right"),
                s,
            )
            .disabled(!has_right)
            .on_press(cx, move |wb, win, cx| {
                wb.open_menu = None;
                wb.close_browser_subtabs_to_right(tab_id, win, cx);
            })
            .into_any_element(),
        ];

        self.render_menu_at_cursor(
            Menu::BrowserTabActions(tab_id),
            MenuPlacement::BelowStart,
            244.,
            rows,
            s,
            cx,
        )
    }

    pub(crate) fn render_browser_dock_body(
        &mut self,
        pane_w: f32,
        _single_dock: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let zh = loc == crate::ui_primitives::UiLocale::Zh;
        if self.browser.tabs.is_empty() {
            let id = self.browser.next_id;
            self.browser.next_id += 1;
            self.browser.tabs.push(BrowserTab::new(id));
            self.browser.active_idx = 0;
        }
        let active_idx = self
            .browser
            .active_idx
            .min(self.browser.tabs.len().saturating_sub(1));
        self.browser.active_idx = active_idx;

        let tab_favicon_reqs: Vec<(String, String)> = self
            .browser
            .tabs
            .iter()
            .filter(|t| !t.url.is_empty())
            .map(|t| (t.url.clone(), t.favicon_url.clone()))
            .collect();
        for (u, fav) in tab_favicon_reqs {
            self.browser
                .ensure_favicon_loaded(&u, (!fav.is_empty()).then_some(fav.as_str()));
        }

        let tab_count = self.browser.tabs.len();
        let Some(active_tab_ref) = self.browser.tabs.get(active_idx) else {
            return div().size_full().into_any_element();
        };
        let active_tab_id = active_tab_ref.id;
        let active_url = active_tab_ref.url.clone();
        let active_loading = active_tab_ref.loading;
        let active_load_progress = active_tab_ref.load_progress;
        let can_back = active_tab_ref.can_go_back;
        let can_fwd = active_tab_ref.can_go_forward;
        let inspect_on = active_tab_ref.inspect_mode;
        let in_window_fs = active_tab_ref.in_window_fullscreen;
        let viewport = active_tab_ref.viewport;
        let device_landscape = active_tab_ref.device_landscape;
        let zoom = active_tab_ref.zoom;
        let effective_zoom = active_tab_ref.effective_user_zoom();
        let last_fit_scale = active_tab_ref.last_fit_scale;
        let detected_content_w = active_tab_ref.effective_detected_width();
        let known_stage = active_tab_ref.stage_size;
        let annotations = active_tab_ref.annotations.clone();
        let err_banner = active_tab_ref.last_error_banner.clone();
        let active_failed = active_tab_ref.page_load_failed;
        let cached_backing = active_tab_ref.backing_image.clone();
        let snap_dims = active_tab_ref.snapshot_dims;
        let active_existing_wv = active_tab_ref.webview.clone();
        let active_last_dark_canvas = active_tab_ref.last_dark_canvas;
        let has_live_page = !active_url.is_empty();
        let _compact_toolbar = pane_w < 680.;
        let ultra_compact_toolbar = pane_w < 460.;

        // ── 1. Safari-Grade Interactive Tab Strip (Crowded Favicon Tiles, Active Expansion, Live Drag & Spring Glide) ─
        let subtab_strip = {
            let avail_w = (pane_w - 12. - 34.).max(120.);
            let last_avail_w =
                window.use_keyed_state("browser-subtab-last-avail-w", cx, |_, _| avail_w);
            let resizing_strip = (*last_avail_w.read(cx) - avail_w).abs() > 0.5;
            if resizing_strip {
                last_avail_w.update(cx, |v, _| *v = avail_w);
            }
            let layout = SafariTabLayout::compute(avail_w, tab_count, 196.0, 96.0, 206.0, 204.0);
            let drag_stride = layout.inactive_w.max(38.0);
            let animated_track_w = pro_spring_f32(
                "browser-subtab-track-w",
                layout.total_w.max(1.0),
                if resizing_strip { 0.0 } else { 0.18 },
                window,
                cx,
            )
            .max(layout.total_w);
            let track_visual_w = animated_track_w.max(layout.total_w);
            let scroll_viewport_w = track_visual_w.min(avail_w);

            let active_drag = self
                .browser
                .tab_drag
                .as_ref()
                .filter(|d| d.active)
                .cloned();
            let active_drag_tid = active_drag.as_ref().map(|d| d.tab_id);
            let hovered_tid = self.browser.hovered_tab_id;

            let well_bg = if s.dark {
                pro_mix_color(s.stage, s.tray, 0.72)
            } else {
                pro_mix_color(s.tray, s.soft, 0.42)
            };
            let active_pill_bg = if s.dark {
                pro_mix_color(s.card, s.ink, 0.065)
            } else {
                s.card
            };
            let active_pill_border = if s.dark {
                s.line_strong.opacity(0.78)
            } else {
                s.line_soft
            };
            let hover_pill_bg = if s.dark {
                s.ink.opacity(0.06)
            } else {
                s.card.opacity(0.62)
            };

            let mut ordered_indices: Vec<usize> = (0..tab_count).collect();
            ordered_indices.sort_by_key(|&idx| {
                let tid = self.browser.tabs.get(idx).map_or(0, |t| t.id);
                if active_drag_tid == Some(tid) {
                    2u8
                } else if idx == active_idx {
                    1u8
                } else {
                    0u8
                }
            });

            let mut track = div()
                .id("browser-subtabs-track")
                .relative()
                .w(px(track_visual_w))
                .h(px(28.))
                .flex_none();

            for idx in ordered_indices {
                let Some(t) = self.browser.tabs.get(idx) else {
                    continue;
                };
                let tid = t.id;
                let selected = idx == active_idx;
                let is_dragged = active_drag_tid == Some(tid);
                let is_hovered = hovered_tid == Some(tid) && active_drag_tid.is_none();
                let is_compact_tile = layout.compact_inactive && !selected && !is_dragged;
                let title = t.display_title(zh);
                let tip_title = SharedString::from(title.clone());
                let tab_url = t.url.clone();
                let loading = t.loading;
                let show_close = tab_count > 1 || !tab_url.is_empty();
                let ctx_menu = Menu::BrowserTabActions(tid);
                let ctx_open = self.open_menu == Some(ctx_menu);
                let next_tid = self.browser.tabs.get(idx + 1).map(|nt| nt.id);
                let show_right_sep = next_tid.is_some_and(|ntid| {
                    !selected
                        && idx + 1 != active_idx
                        && !is_dragged
                        && active_drag_tid != Some(ntid)
                        && hovered_tid != Some(tid)
                        && hovered_tid != Some(ntid)
                });

                let max_drag_x = ((tab_count.saturating_sub(1)) as f32) * drag_stride;
                let drag_visual_x = active_drag.as_ref().and_then(|d| {
                    (d.tab_id == tid).then(|| {
                        (d.origin_slot_x + (d.current_mouse_x - d.press_mouse_x))
                            .clamp(0.0, max_drag_x)
                    })
                });
                let target_x = match drag_visual_x {
                    Some(dx) => dx,
                    None => layout.slot_x(idx, active_idx),
                };
                let target_w = layout.slot_w(idx, active_idx);
                let slot_secs = if is_dragged || resizing_strip {
                    0.0
                } else {
                    0.19
                };
                let spring_x = pro_spring_f32(
                    ("browser-tab-slot-x", tid as usize),
                    target_x,
                    slot_secs,
                    window,
                    cx,
                );
                let spring_w = pro_spring_f32(
                    ("browser-tab-slot-w", tid as usize),
                    target_w,
                    slot_secs,
                    window,
                    cx,
                );
                let slot_x = match drag_visual_x {
                    Some(dx) => dx,
                    None => spring_x,
                };
                let slot_w = if is_dragged { target_w } else { spring_w };

                let already_settled =
                    tid == 1 || t.created_at.elapsed() >= Duration::from_millis(350);
                let seeded = window.use_keyed_state(
                    ("browser-tab-appear-seed", tid as usize),
                    cx,
                    |_, _| already_settled,
                );
                let was_seeded = *seeded.read(cx);
                if !was_seeded {
                    seeded.update(cx, |v, _| *v = true);
                    if window.is_visible() {
                        window.request_animation_frame();
                    }
                }
                let entry_t = pro_spring_f32(
                    ("browser-tab-appear", tid as usize),
                    if was_seeded { 1.0 } else { 0.0 },
                    0.18,
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);
                let outer_w = (slot_w - 3.0).max(34.0);
                let pill_w = (outer_w * (0.82 + 0.18 * entry_t)).round().max(32.0);
                let icon_size = if is_compact_tile { 15. } else { 14. };
                let center_active_safari = layout.compact_inactive && (selected || is_dragged);

                let icon_el: AnyElement = if loading {
                    isolated_spinner(
                        ("browser-subtab-spin", tid as usize),
                        if is_compact_tile { 13. } else { 12. },
                        s.pro.accent_info,
                        window,
                        cx,
                    )
                    .into_any_element()
                } else {
                    render_site_favicon(&tab_url, &self.browser.favicons, icon_size, s)
                };

                let group_name = SharedString::from(format!("browser-subtab-grp-{tid}"));
                let mini_close = is_compact_tile && outer_w < 56.0;
                let close_btn = close_button(
                    SharedString::from(format!("browser-subtab-close-{tid}")),
                    format!("{} {title}", loc.pick("关闭", "Close")),
                    s,
                )
                .size(px(if mini_close { 14. } else { 18. }))
                .tip_above(loc.pick("关闭标签页", "Close tab"))
                .on_press(cx, move |wb, win, cx| {
                    wb.close_browser_subtab(tid, win, cx);
                });

                let pill_shadow = if is_dragged {
                    vec![BoxShadow {
                        color: gpui::black().opacity(if s.dark { 0.45 } else { 0.16 }),
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(14.),
                        spread_radius: px(0.),
                        inset: false,
                    }]
                } else if selected {
                    vec![BoxShadow {
                        color: gpui::black().opacity(if s.dark { 0.28 } else { 0.08 }),
                        offset: point(px(0.), px(1.5)),
                        blur_radius: px(5.),
                        spread_radius: px(0.),
                        inset: false,
                    }]
                } else {
                    Vec::new()
                };

                let tab_bounds_map = self.browser.tab_btn_bounds.clone();
                let tab_pill = div()
                    .id(("browser-subtab-btn", tid as usize))
                    .relative()
                    .w(px(pill_w))
                    .h(px(28.))
                    .map(|d| {
                        if is_compact_tile {
                            d.px(px(4.)).justify_center()
                        } else if center_active_safari {
                            d.pl(px(22.))
                                .pr(px(if show_close { 24. } else { 22. }))
                                .justify_center()
                        } else {
                            d.pl(px(9.)).pr(px(if show_close { 25. } else { 9. }))
                        }
                    })
                    .rounded(px(7.5))
                    .opacity(0.35 + 0.65 * entry_t)
                    .bg(if selected || is_dragged {
                        active_pill_bg
                    } else if is_hovered {
                        hover_pill_bg
                    } else {
                        gpui::transparent_black()
                    })
                    .when(selected || is_dragged, |d| {
                        d.border_1()
                            .border_color(active_pill_border)
                            .shadow(pill_shadow)
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.5))
                    .cursor_pointer()
                    .when(is_compact_tile, |d| {
                        d.tooltip(move |window, cx| Tooltip::new(tip_title.clone()).build(window, cx))
                    })
                    .child(capture_tab_anchor_bounds(tab_bounds_map, tid))
                    .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                        if *hovered {
                            if wb.browser.hovered_tab_id != Some(tid) {
                                wb.browser.hovered_tab_id = Some(tid);
                                cx.notify();
                            }
                        } else if wb.browser.hovered_tab_id == Some(tid) {
                            wb.browser.hovered_tab_id = None;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                            gpui_kit::component::GlobalState::suppress_text_selection(cx);
                            wb.close_menu(cx);
                            if let Some(cur_pos) =
                                wb.browser.tabs.iter().position(|tab| tab.id == tid)
                            {
                                if cur_pos != wb.browser.active_idx {
                                    wb.select_browser_subtab(cur_pos, win, cx);
                                }
                                wb.blur_active_browser_webview();
                                let max_x = ((wb.browser.tabs.len().saturating_sub(1)) as f32)
                                    * drag_stride;
                                wb.browser.tab_drag = Some(BrowserTabDrag {
                                    tab_id: tid,
                                    press_mouse_x: f32::from(ev.position.x),
                                    current_mouse_x: f32::from(ev.position.x),
                                    origin_slot_x: (cur_pos as f32) * drag_stride,
                                    tab_stride: drag_stride,
                                    max_x,
                                    active: false,
                                });
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |wb, _, win, cx| {
                            wb.close_menu(cx);
                            if wb.browser.tabs.len() > 1 {
                                wb.close_browser_subtab(tid, win, cx);
                            } else {
                                wb.reset_active_browser_to_home(win, cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                            wb.open_context_menu_at(ctx_menu, ev.position, win, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(div().flex_none().flex().items_center().child(icon_el))
                    .when(!is_compact_tile, |d| {
                        d.child(
                            div()
                                .when(!center_active_safari, |t| t.flex_1())
                                .min_w_0()
                                .truncate()
                                .text_left()
                                .text_size(s.font_size(FS_META))
                                .font_weight(if selected {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if selected || is_hovered {
                                    s.ink
                                } else {
                                    s.muted
                                })
                                .child(title),
                        )
                    });

                let tab_with_menu: AnyElement =
                    if ctx_open && !self.menu_uses_browser_floating_popup(ctx_menu) {
                        menu_host(
                            tab_pill,
                            self.render_browser_tab_context_menu(tid, idx, s, cx),
                        )
                        .into_any_element()
                    } else {
                        tab_pill.into_any_element()
                    };

                track = track.child(
                    div()
                        .absolute()
                        .left(px(slot_x + 1.5))
                        .top(px(if is_dragged { -0.5 } else { 0.0 }))
                        .w(px(outer_w))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .group(group_name.clone())
                        .child(tab_with_menu)
                        .when(show_close, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(if mini_close { 1. } else { 5. }))
                                    .top(px(if mini_close { 1. } else { 5. }))
                                    .when(mini_close, |badge| {
                                        badge
                                            .rounded_full()
                                            .bg(if s.dark {
                                                s.card.opacity(0.92)
                                            } else {
                                                s.card.opacity(0.96)
                                            })
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .when(!selected, |st_div| {
                                        st_div
                                            .opacity(0.)
                                            .group_hover(group_name, |st| st.opacity(1.))
                                    })
                                    .child(close_btn),
                            )
                        })
                        .when(show_right_sep, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(-2.0))
                                    .top(px(7.))
                                    .w(px(1.))
                                    .h(px(14.))
                                    .rounded_full()
                                    .bg(s.line_soft),
                            )
                        }),
                );
            }

            let scroll_wrap = div()
                .id("browser-subtabs-scroll")
                .w(px(scroll_viewport_w))
                .h(px(28.))
                .flex_none()
                .overflow_x_scroll()
                .flex()
                .items_center()
                .child(track);

            div()
                .id("browser-subtabs-bar")
                .h(px(36.))
                .px(px(6.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(well_bg)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|wb, ev: &MouseDownEvent, win, cx| {
                        if ev.click_count == 2 {
                            wb.new_browser_subtab(win, cx);
                        }
                    }),
                )
                .child(scroll_wrap)
                .child(
                    icon_button_sm(
                        "browser-new-subtab-strip",
                        ProIcon::Plus,
                        loc.pick("新建标签页 (⌘T)", "New tab (⌘T)"),
                        s,
                    )
                    .tip_above(loc.pick("新建标签页 ⌘T", "New tab ⌘T"))
                    .on_press(cx, |wb, win, cx| wb.new_browser_subtab(win, cx)),
                )
                .child(div().flex_1().h_full())
                .into_any_element()
        };
        let live_native_wv = has_live_page && !active_failed;

        // ── 2. Navigation, Omnibox, Codex Annotate, Viewport & DevTools Bar ───
        let webview_focused = self
            .browser
            .tabs
            .get(active_idx)
            .and_then(|t| t.webview.as_ref())
            .is_some_and(|wv| wv.is_focused());
        if webview_focused && self.browser.address_editor.read(cx).focus.is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        let addr_ent = self.browser.address_editor.clone();
        let addr_focused = addr_ent.read(cx).focus.is_focused(window) && !webview_focused;
        let addr_focus_t = pro_spring_f32(
            "browser-omnibox-focus-spring",
            f32::from(addr_focused),
            0.18,
            window,
            cx,
        )
        .clamp(0., 1.);
        let addr_val = addr_ent.read(cx).value().trim().to_owned();
        let is_local_url = active_url.starts_with("http://localhost")
            || active_url.starts_with("http://127.0.0.1")
            || active_url.starts_with("http://[::1]");
        let is_file = active_url.starts_with("file://");
        let show_go_btn = addr_focused && !addr_val.is_empty() && addr_val != active_url;

        let omnibox_bg = pro_mix_color(
            transparent_black(),
            if s.dark {
                s.card.blend(white().opacity(0.05))
            } else {
                s.card
            },
            addr_focus_t,
        );
        let omnibox_border = pro_mix_color(
            transparent_black(),
            s.pro.accent_info.opacity(0.68),
            addr_focus_t,
        );
        let omnibox_suggestions = if self.browser.omnibox_editing
            && addr_focused
            && self.browser.omnibox_user_typed
            && !addr_val.is_empty()
        {
            compute_omnibox_suggestions(
                &addr_val,
                &self.browser.recent_urls,
                &self.browser.recent_titles,
                loc,
            )
        } else {
            Vec::new()
        };
        let inline_ghost = if self.browser.omnibox_editing
            && addr_focused
            && self.browser.omnibox_user_typed
            && !addr_val.is_empty()
        {
            omnibox_suggestions
                .first()
                .and_then(|s| s.inline_completion.clone())
        } else {
            None
        };

        let omnibox_actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .when(addr_focused && !addr_val.is_empty(), |bar| {
                let clear_ent = addr_ent.clone();
                bar.child(
                    Tactile::ghost("browser-clear-omnibox", s)
                        .size(px(18.))
                        .justify_center()
                        .tip_above(loc.pick("清空输入", "Clear"))
                        .child(pro_icon(ProIcon::Close, 10.5, s.muted))
                        .on_press(cx, move |wb, win, cx| {
                            wb.blur_active_browser_webview();
                            wb.browser.omnibox_user_typed = false;
                            wb.browser.omnibox_selected_idx = None;
                            clear_ent.update(cx, |ed, cx| {
                                ed.set_value("", win, cx);
                                ed.focus(win, cx);
                            });
                            wb.browser.omnibox_editing = true;
                            cx.notify();
                        }),
                )
            })
            .when(show_go_btn, |bar| {
                let go_ent = addr_ent.clone();
                bar.child(
                    Tactile::ghost("browser-omnibox-go", s)
                        .size(px(20.))
                        .justify_center()
                        .tip_above(loc.pick("前往 ↵", "Go ↵"))
                        .child(pro_icon(ProIcon::ArrowRight, 12., s.pro.accent_info))
                        .on_press(cx, move |wb, win, cx| {
                            let raw = go_ent.read(cx).value().to_owned();
                            wb.navigate_active_browser(&raw, win, cx);
                        }),
                )
            });

        let omnibox_bounds_sink = self.browser.omnibox_bounds.clone();
        let omnibox_bounds_probe = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                omnibox_bounds_sink.set(bounds);
            },
        )
        .absolute()
        .inset_0();

        let inline_ghost_for_tab = inline_ghost.clone();
        let addr_val_for_tab = addr_val.clone();
        let omnibox = div()
            .id("browser-omnibox")
            .relative()
            .flex_1()
            .min_w(px(if ultra_compact_toolbar { 48. } else { 96. }))
            .h(px(26.))
            .px(px(if addr_focused { 8. } else { 6. }))
            .rounded(px(R_CTRL))
            .bg(omnibox_bg)
            .border_1()
            .border_color(omnibox_border)
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_text()
            .capture_key_down(cx.listener(move |wb, ev: &KeyDownEvent, win, cx| {
                let no_mods = !ev.keystroke.modifiers.shift
                    && !ev.keystroke.modifiers.platform
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt;
                if no_mods
                    && let Some(ref suffix) = inline_ghost_for_tab
                {
                    let accept_tab = ev.keystroke.key == "tab"
                        && !wb.browser.address_editor.read(cx).is_composing();
                    let accept_right = ev.keystroke.key == "right" && {
                        let ed = wb.browser.address_editor.read(cx);
                        let sel = ed.selection();
                        !ed.is_composing() && sel.start == sel.end && sel.end == ed.value().len()
                    };
                    if accept_tab || accept_right {
                        let completed = format!("{addr_val_for_tab}{suffix}");
                        let end_pos = completed.len();
                        wb.browser.address_editor.update(cx, |ed, cx| {
                            ed.set_value(completed, win, cx);
                            ed.set_cursor(end_pos, win, cx);
                        });
                        wb.browser.omnibox_editing = true;
                        wb.browser.omnibox_user_typed = true;
                        win.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, win, cx| {
                    if !addr_focused || !wb.browser.omnibox_editing {
                        wb.focus_browser_address_bar(win, cx);
                    } else {
                        wb.blur_active_browser_webview();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(omnibox_bounds_probe)
            .when(is_local_url && !addr_focused, |d| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(s.pro.green),
                )
            })
            .when(!is_local_url && is_file && !addr_focused, |d| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .px(px(4.))
                        .py(px(0.5))
                        .rounded(px(3.))
                        .bg(s.pro.accent_info.opacity(0.14))
                        .font_family(mono_font(cx))
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.accent_info)
                        .child("FILE"),
                )
            })
            .when(!is_local_url && !is_file && !has_live_page && !addr_focused, |d| {
                d.child(pro_icon(ProIcon::Search, 12., s.muted))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(19.))
                    .overflow_hidden()
                    .child(
                        div()
                            .size_full()
                            .when(!addr_focused && has_live_page, |d| d.opacity(0.))
                            .child(self.browser.address_editor.clone()),
                    )
                    .when_some(inline_ghost.clone(), |slot, suffix| {
                        let typed = addr_val.clone();
                        slot.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .text_size(s.font_size(FS_CONTROL))
                                .child(
                                    div()
                                        .opacity(0.)
                                        .whitespace_nowrap()
                                        .child(typed),
                                )
                                .child(
                                    div()
                                        .text_color(s.faint)
                                        .whitespace_nowrap()
                                        .child(suffix),
                                ),
                        )
                    })
                    .when(!addr_focused, |slot| {
                        // First click on an unfocused address bar cleanly reclaims AppKit
                        // `firstResponder` from `WKWebView`, focuses `address_editor`, selects the
                        // entire URL (like Grok Build / Safari), and stops root `track_focus` bubbling!
                        let (scheme, host, tail) = split_url_for_grok_display(&active_url);
                        let scheme_s = scheme.to_owned();
                        let host_s = host.to_owned();
                        let tail_s = tail.to_owned();
                        slot.child(
                            div()
                                .id("browser-omnibox-focus-catcher")
                                .absolute()
                                .inset_0()
                                .size_full()
                                .flex()
                                .items_center()
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|wb, _, win, cx| {
                                        wb.focus_browser_address_bar(win, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .when(has_live_page, |d| {
                                    d.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .when(!scheme_s.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .text_color(s.muted.opacity(0.55))
                                                        .child(scheme_s),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .text_color(s.ink)
                                                    .child(host_s),
                                            )
                                            .when(!tail_s.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(s.muted)
                                                        .child(tail_s),
                                                )
                                            }),
                                    )
                                }),
                        )
                    }),
            )
            .child(omnibox_actions);

        let annotate_blue = s.pro.accent_info;
        let ann_count = annotations.len();
        let inspect_active_or_has_pins = inspect_on || ann_count > 0;
        let inspect_color = if inspect_active_or_has_pins {
            annotate_blue
        } else {
            s.text
        };
        let show_annotate_label = pane_w >= 460.;
        let inspect_btn = Tactile::ghost("browser-inspect-btn", s)
            .flex_none()
            .whitespace_nowrap()
            .h(px(CTRL_SM_H))
            .px(px(if show_annotate_label { 8. } else { 6. }))
            .radius(R_CTRL)
            .gap(px(5.))
            .lit(inspect_on)
            .disabled(!has_live_page)
            .tip_above(loc.pick("点选批注网页元素", "Annotate elements or regions"))
            .child(pro_symbol(
                "0 0 24 24",
                "<path d=\"M4 7a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3v4.5M10.5 20H7a3 3 0 0 1-3-3V7\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" fill=\"none\"/><path d=\"M13.5 13.5l7 2.8-3.1 1.1-1.1 3.1-2.8-7z\" stroke=\"currentColor\" stroke-width=\"1.7\" stroke-linejoin=\"round\" fill=\"none\"/>",
                14.,
                inspect_color,
            ))
            .when(show_annotate_label, |b| {
                b.child(
                    div()
                        .text_size(s.font_size(FS_CONTROL))
                        .text_color(inspect_color)
                        .child(loc.pick("批注", "Annotate")),
                )
            })
            .when(ann_count > 0, |b| {
                b.child(
                    div()
                        .px(px(5.))
                        .py(px(0.5))
                        .rounded(px(R_PILL))
                        .bg(annotate_blue.opacity(0.16))
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(annotate_blue)
                        .child(ann_count.to_string()),
                )
            })
            .on_press(cx, |wb, _, cx| wb.toggle_browser_inspect_mode(cx));

        let vp_svg = match viewport {
            BrowserViewportPreset::Fluid => SVG_DEVICE_MOBILE,
            BrowserViewportPreset::Desktop1440 => SVG_DEVICE_DESKTOP,
            BrowserViewportPreset::Tablet => SVG_DEVICE_TABLET,
            BrowserViewportPreset::Mobile => SVG_DEVICE_MOBILE,
        };
        let vp_custom =
            viewport != BrowserViewportPreset::Fluid || (effective_zoom - 1.0).abs() > 0.01;
        let vp_color = if vp_custom {
            annotate_blue
        } else {
            s.text
        };
        let vp_label = if (effective_zoom - 1.0).abs() > 0.01 {
            format!("{}%", (effective_zoom * 100.0).round() as i32)
        } else if zh {
            viewport.short_zh().to_owned()
        } else {
            viewport.short_en().to_owned()
        };
        let vp_popup_inline = if self.menu_uses_browser_floating_popup(Menu::BrowserViewport) {
            div().into_any_element()
        } else {
            self.render_browser_viewport_menu(
                viewport,
                device_landscape,
                effective_zoom,
                last_fit_scale,
                s,
                cx,
            )
        };
        let viewport_menu = menu_host(
            div()
                .relative()
                .child(capture_anchor_bounds(
                    self.browser.viewport_btn_bounds.clone(),
                ))
                .child(
                    Tactile::ghost("browser-viewport-btn", s)
                        .h(px(CTRL_SM_H))
                        .px(px(if vp_custom { 6. } else { 5. }))
                        .radius(R_CTRL)
                        .gap(px(4.))
                        .lit(self.open_menu == Some(Menu::BrowserViewport) || vp_custom)
                        .tip_above(loc.pick("设备视口与缩放", "Device viewport & zoom"))
                        .child(pro_symbol("0 0 24 24", vp_svg, 13.5, vp_color))
                        .when(vp_custom && !ultra_compact_toolbar, |b| {
                            b.child(
                                div()
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(vp_color)
                                    .child(vp_label),
                            )
                        })
                        .on_press(cx, |wb, win, cx| {
                            wb.toggle_menu_in_window(Menu::BrowserViewport, win, cx);
                        }),
                ),
            vp_popup_inline,
        );

        let console_open = self.browser.console_open;
        let console_color = if console_open {
            annotate_blue
        } else {
            s.text
        };
        let console_btn = Tactile::ghost("browser-console-toggle-btn", s)
            .size(px(CTRL_SM_H))
            .justify_center()
            .radius(R_CTRL)
            .lit(console_open)
            .tip_above(loc.pick("开发者控制台", "DevTools Console"))
            .child(pro_icon(ProIcon::Terminal, 13.5, console_color))
            .on_press(cx, |wb, _, cx| {
                let next = !wb.browser.console_open;
                wb.set_browser_console_open(next, cx);
            });

        let more_popup_inline = if self.menu_uses_browser_floating_popup(Menu::BrowserMore) {
            div().into_any_element()
        } else {
            self.render_browser_more_menu(has_live_page, &active_url, s, cx)
        };
        let more_menu = menu_host(
            div()
                .relative()
                .child(capture_anchor_bounds(self.browser.more_btn_bounds.clone()))
                .child(
                    icon_button_sm(
                        "browser-more-btn",
                        ProIcon::MoreHorizontal,
                        loc.pick("更多操作", "More actions"),
                        s,
                    )
                    .tip_above(loc.pick("更多操作", "More actions"))
                    .lit(self.open_menu == Some(Menu::BrowserMore))
                    .on_press(cx, |wb, win, cx| {
                        wb.toggle_menu_in_window(Menu::BrowserMore, win, cx);
                    }),
                ),
            more_popup_inline,
        );

        // Safari 2px hairline progress bar overlay anchored to the bottom edge of `toolbar`:
        // ZERO layout shift on `WKWebView` (never pushes stage down by 1.5px!) and ZERO idle CPU wakeups!
        let show_progress_hairline = active_loading && active_load_progress < 0.999;
        let progress_target = if show_progress_hairline {
            active_load_progress.clamp(0.08, 0.96)
        } else {
            1.0
        };
        let progress_frac = if show_progress_hairline {
            pro_spring_f32(
                "browser-safari-load-progress",
                progress_target,
                0.14,
                window,
                cx,
            )
            .clamp(0.06, 1.0)
        } else {
            0.0
        };

        let toolbar = div()
            .id("browser-toolbar-row")
            .relative()
            .h(px(36.))
            .px(px(if ultra_compact_toolbar { 6. } else { 10. }))
            .overflow_hidden()
            .border_b_1()
            .border_color(s.line_soft)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if ultra_compact_toolbar { 2. } else { 3. }))
            .child(
                icon_button_sm(
                    "browser-back",
                    ProIcon::ArrowLeft,
                    loc.pick("后退 ⌘[", "Back ⌘["),
                    s,
                )
                .tip_above(loc.pick("后退 ⌘[", "Back ⌘["))
                .disabled(!can_back)
                .on_press(cx, |wb, win, cx| wb.browser_go_back(win, cx)),
            )
            .when(!ultra_compact_toolbar || can_fwd, |bar| {
                bar.child(
                    icon_button_sm(
                        "browser-forward",
                        ProIcon::ArrowRight,
                        loc.pick("前进 ⌘]", "Forward ⌘]"),
                        s,
                    )
                    .tip_above(loc.pick("前进 ⌘]", "Forward ⌘]"))
                    .disabled(!can_fwd)
                    .on_press(cx, |wb, win, cx| wb.browser_go_forward(win, cx)),
                )
            })
            .child(if active_loading {
                icon_button_sm(
                    "browser-stop-load",
                    ProIcon::Close,
                    loc.pick("停止加载", "Stop loading"),
                    s,
                )
                .tip_above(loc.pick("停止加载", "Stop loading"))
                .on_press(cx, |wb, _, cx| {
                    if let Some(tab) = wb.browser.active_tab_mut() {
                        tab.loading = false;
                        if let Some(ref wv) = tab.webview {
                            wv.stop_loading();
                        }
                    }
                    cx.notify();
                })
                .into_any_element()
            } else {
                icon_button_sm(
                    "browser-reload",
                    ProIcon::Refresh,
                    loc.pick("刷新 ⌘R", "Reload ⌘R"),
                    s,
                )
                .tip_above(loc.pick("刷新 ⌘R", "Reload ⌘R"))
                .disabled(!has_live_page)
                .on_press(cx, |wb, win, cx| wb.reload_active_browser(win, cx))
                .into_any_element()
            })
            .child(omnibox)
            .child(inspect_btn)
            .child(
                div()
                    .w(px(1.))
                    .h(px(14.))
                    .mx(px(3.))
                    .bg(s.line_soft)
                    .flex_none(),
            )
            .child(viewport_menu)
            .child(console_btn)
            .child(more_menu)
            .when(show_progress_hairline, |bar| {
                bar.child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .h(px(2.))
                        .w(relative(progress_frac))
                        .rounded_r(px(1.))
                        .bg(annotate_blue.opacity(0.92)),
                )
            });

        // Note: Omnibox autocomplete now floats over the page as a Grok Build elevated popover
        // mounted at root (`render_browser_omnibox_popover`) with zero layout shift.

        // ── 2c. In-Page Find Bar (`⌘F`, smooth spring disclosure) ──────────────
        let show_find_bar = self.browser.find_open && has_live_page;
        let build_find_bar = || {
            let find_ent = self.browser.find_editor.clone();
            let q_str = find_ent.read(cx).value().to_owned();
            let cur = self.browser.find_current;
            let tot = self.browser.find_total;
            let count_label = if q_str.trim().is_empty() {
                String::new()
            } else if tot == 0 {
                loc.pick("无匹配", "0 matches").to_owned()
            } else {
                format!("{cur} / {tot}")
            };

            div()
                .h(px(35.))
                .px(px(10.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.surface)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_none().child(pro_icon(ProIcon::Search, 12.5, s.muted)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(280.))
                        .h(px(25.))
                        .px(px(8.))
                        .rounded(px(R_SM))
                        .bg(if s.dark { s.soft } else { s.tray })
                        .flex()
                        .items_center()
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, _, win, cx| {
                                wb.blur_active_browser_webview();
                                find_ent.update(cx, |ed, cx| ed.focus(win, cx));
                            }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(18.))
                                .child(self.browser.find_editor.clone()),
                        ),
                )
                .when(!count_label.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(R_PILL))
                            .bg(if tot == 0 { s.pro.red_soft } else { s.soft })
                            .font_features(tnum_features())
                            .text_size(px(FS_TAG))
                            .text_color(if tot == 0 { s.pro.red_ink } else { s.muted })
                            .child(count_label),
                    )
                })
                .child(
                    icon_button_sm(
                        "browser-find-prev",
                        ProIcon::ChevronUp,
                        loc.pick("上一个匹配", "Previous match"),
                        s,
                    )
                    .disabled(tot == 0)
                    .on_press(cx, |wb, _, cx| {
                        let q = wb.browser.find_editor.read(cx).value().to_owned();
                        wb.run_browser_find(&q, true, false, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "browser-find-next",
                        ProIcon::ChevronDown,
                        loc.pick("下一个匹配 (Enter)", "Next match (Enter)"),
                        s,
                    )
                    .disabled(tot == 0)
                    .on_press(cx, |wb, _, cx| {
                        let q = wb.browser.find_editor.read(cx).value().to_owned();
                        wb.run_browser_find(&q, false, false, cx);
                    }),
                )
                .child(
                    icon_button_sm(
                        "browser-find-close",
                        ProIcon::Close,
                        loc.pick("关闭查找 (Esc)", "Close find (Esc)"),
                        s,
                    )
                    .on_press(cx, |wb, win, cx| wb.close_browser_find_bar(win, cx)),
                )
                .into_any_element()
        };
        let find_bar_fold = if live_native_wv {
            if show_find_bar {
                build_find_bar()
            } else {
                div().into_any_element()
            }
        } else {
            let find_bar_el = build_find_bar();
            pro_fold("browser-find-bar-fold", show_find_bar, 35., 0., move || {
                find_bar_el
            })
            .into_any_element()
        };

        let show_err_strip = err_banner.is_some() && !active_failed;
        let retained_err =
            window.use_keyed_state("browser-err-strip-last-msg", cx, |_, _| String::new());
        if let Some(ref msg) = err_banner
            && retained_err.read(cx).as_str() != msg.as_str()
        {
            let next = msg.clone();
            retained_err.update(cx, |slot, _| *slot = next);
        }
        let err_msg_for_strip = err_banner
            .clone()
            .unwrap_or_else(|| retained_err.read(cx).clone());
        let build_error_strip = || {
            div()
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(s.pro.red_ink.opacity(0.18))
                .bg(s.pro.red_soft)
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.pro.red_ink)
                        .child(err_msg_for_strip.clone()),
                )
                .child(
                    text_button_sm("browser-dismiss-err", loc.pick("忽略", "Dismiss"), s).on_press(
                        cx,
                        |wb, _, cx| {
                            if let Some(tab) = wb.browser.active_tab_mut() {
                                tab.last_error_banner = None;
                            }
                            cx.notify();
                        },
                    ),
                )
                .into_any_element()
        };
        let error_strip_fold = if live_native_wv {
            if show_err_strip {
                build_error_strip()
            } else {
                div().into_any_element()
            }
        } else {
            let err_el = build_error_strip();
            pro_fold("browser-error-strip-fold", show_err_strip, 32., 0., move || {
                err_el
            })
            .into_any_element()
        };

        // Loading progress hairline is now rendered as a zero-layout-shift absolute 2px overlay on `toolbar`!
        let loading_bar = div().into_any_element();

        // ── 4. Spring-Animated & Drag-Resizable DevTools Inspector Height ─────
        let desired_dt_h = if self.browser.console_open {
            if self.browser.dragging_devtools {
                self.browser.devtools_height
            } else if self.browser.console_tall {
                self.browser.devtools_height.max(316.0)
            } else {
                self.browser.devtools_height
            }
        } else {
            0.0
        };
        // When dragging or hosting a live native WKWebView, snap the height spring directly so
        // zero discarded 120fps frames run while WKWebView commits its atomic single-step resize.
        let live_dt_h = if self.browser.dragging_devtools || live_native_wv {
            pro_spring_f32("browser-devtools-drawer-h", desired_dt_h, 0.0, window, cx).max(0.0)
        } else {
            pro_spring_f32("browser-devtools-drawer-h", desired_dt_h, 0.22, window, cx).max(0.0)
        };
        let dt_open_alpha = if live_native_wv {
            if self.browser.console_open { 1.0 } else { 0.35 }
        } else {
            pro_spring_f32(
                "browser-devtools-alpha",
                f32::from(self.browser.console_open),
                0.16,
                window,
                cx,
            )
            .clamp(0.35, 1.0)
        };

        // ── 5. Main Stage: Start Page OR Error Card OR 100%-Fit Live WebView ──
        let stage_area = if !has_live_page {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(self.render_browser_start_page(pane_w, s, window, cx))
                .into_any_element()
        } else if active_failed {
            let detail = err_banner.unwrap_or_else(|| {
                loc.pick(
                    "无法加载该页面，请检查网址或网络连接。",
                    "Unable to load this page.",
                )
                .into()
            });
            let retry_url = active_url.clone();
            let err_card = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    card_box(s)
                        .w_full()
                        .max_w(px(460.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(pro_icon(ProIcon::AlertTriangle, 18., s.pro.amber_ink))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_SECTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.ink)
                                        .child(
                                            loc.pick("网页暂时无法打开", "Page Could Not Be Loaded"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_UI))
                                .line_height(px(21.))
                                .text_color(s.text)
                                .child(detail),
                        )
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(R_SM))
                                .bg(s.tray)
                                .font_family(mono_font(cx))
                                .text_size(px(FS_TAG))
                                .text_color(s.muted)
                                .truncate()
                                .child(active_url.clone()),
                        )
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    primary_button_sm(
                                        "browser-err-retry",
                                        loc.pick("重新加载", "Retry"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, win, cx| {
                                        wb.navigate_active_browser_resolved(
                                            retry_url.clone(),
                                            true,
                                            win,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    soft_button_sm(
                                        "browser-err-home",
                                        loc.pick("返回起始页", "Start page"),
                                        s,
                                    )
                                    .on_press(cx, |wb, win, cx| {
                                        wb.reset_active_browser_to_home(win, cx);
                                    }),
                                ),
                        ),
                );
            pro_view_transition_fill(
                "browser-empty-stage-vtx",
                SharedString::from(format!("failed-{active_tab_id}")),
                err_card,
            )
        } else {
            let bench = cx.weak_entity();
            let stage_bench = cx.weak_entity();
            let suppressed = self.browser.webview_suppressed;
            let theme_is_dark = s.dark;
            let user_zoom = zoom;
            let existing_wv = active_existing_wv;
            let last_dark_canvas = active_last_dark_canvas;
            let slide_layout_width = self.browser.full_stage_slide_width;
            let fs_left_inset = self.browser_video_fullscreen_left_inset();

            let win_h = f32::from(window.viewport_size().height);
            let extra_bars_h = if show_find_bar { 35. } else { 0. }
                + if show_err_strip { 32. } else { 0. };
            let max_avail_h = (win_h - 120. - extra_bars_h - live_dt_h).max(140.);
            let (est_stage_w, raw_stage_h) =
                known_stage.unwrap_or((pane_w.max(180.), max_avail_h));
            let est_stage_h = raw_stage_h.min(max_avail_h);
            let (constrained_box, device_fit_scale) = viewport.compute_fit_layout(
                est_stage_w,
                est_stage_h,
                detected_content_w,
                device_landscape,
            );
            let is_device_frame = constrained_box.is_some();

            let sync_js_zoom = inspect_on || !annotations.is_empty();

            let (slot_est_w, slot_est_h) =
                constrained_box.unwrap_or((pane_w.max(1.), est_stage_h.max(1.)));
            let proportional_backing_w = snap_dims
                .filter(|&(sw, sh)| sw > 0 && sh > 0)
                .and_then(|(sw, sh)| {
                    let slot_aspect = slot_est_w / slot_est_h.max(1.);
                    let snap_aspect = sw as f32 / sh as f32;
                    ((slot_aspect - snap_aspect).abs() > 0.05)
                        .then_some((slot_est_h * snap_aspect).max(1.))
                });

            // CRITICAL: Keep the pre-decoded BGRA `RenderImage` (`cached_backing`) PERMANENTLY
            // mounted underneath `WKWebView` so its texture stays 100% resident in GPUI's Metal
            // atlas (`0.0ms` upload stall on menu open AND `0`-frame flash on menu open/close!),
            // and lock proportional width during `全宽浏览` <-> `恢复分栏` slide frames so text never stretches!
            let webview_slot = div()
                .relative()
                .overflow_hidden()
                .map(|d| {
                    if let Some((fw, fh)) = constrained_box {
                        d.w(px(fw)).h(px(fh)).bg(s.card)
                    } else {
                        d.size_full().bg(s.card)
                    }
                })
                .map(|d| {
                    if let Some(backing) = cached_backing {
                        let pic = img(backing)
                            .absolute()
                            .left_0()
                            .top_0()
                            .h_full()
                            .object_fit(ObjectFit::Fill);
                        d.child(match proportional_backing_w {
                            Some(pw) => pic.w(px(pw)),
                            None => pic.w_full(),
                        })
                    } else {
                        d
                    }
                })
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .size_full()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, win, cx| {
                                    let x = f32::from(bounds.origin.x);
                                    let y = f32::from(bounds.origin.y);
                                    let w = f32::from(bounds.size.width);
                                    let h = f32::from(bounds.size.height);
                                    if w < 4.0 || h < 4.0 {
                                        return;
                                    }
                                    let vp_size = win.viewport_size();
                                    let win_full_w = f32::from(vp_size.width).max(1.0);
                                    let win_full_h = f32::from(vp_size.height).max(1.0);
                                    let rect = if in_window_fs {
                                        let inset = fs_left_inset.clamp(0.0, (win_full_w - 1.0).max(0.0));
                                        LogicalRect {
                                            x: inset,
                                            y: 0.0,
                                            width: (win_full_w - inset).max(1.0),
                                            height: win_full_h,
                                        }
                                    } else {
                                        LogicalRect {
                                            x,
                                            y,
                                            width: w,
                                            height: h,
                                        }
                                    };
                                    let live_fit_scale = if in_window_fs {
                                        1.0
                                    } else if is_device_frame {
                                        device_fit_scale
                                    } else {
                                        viewport
                                            .compute_fit_layout(
                                                w,
                                                h,
                                                detected_content_w,
                                                device_landscape,
                                            )
                                            .1
                                    };
                                    let effective_user_zoom = if in_window_fs { 1.0 } else { user_zoom };
                                    let slide_w = if !in_window_fs && !is_device_frame {
                                        slide_layout_width
                                    } else {
                                        None
                                    };
                                    // Fast path (99.99% of frames): atomic frame + visibility + base `pageZoom` (leaving GPU `magnification` untouched)!
                                    if let Some(ref wv) = existing_wv {
                                        if last_dark_canvas != Some(theme_is_dark) {
                                            wv.set_canvas_dark(theme_is_dark);
                                        }
                                        wv.sync_viewport(
                                            rect,
                                            !suppressed,
                                            live_fit_scale,
                                            effective_user_zoom,
                                            sync_js_zoom,
                                            in_window_fs,
                                            slide_w,
                                        );
                                        let _ = bench.update(cx, |wb, cx| {
                                            let hide_now =
                                                wb.browser.webview_suppressed || suppressed;
                                            let offscreen_now =
                                                wb.browser.offscreen_capture_active;
                                            let dragging_now = wb.is_pane_dragging();
                                            let mut schedule_refresh: Option<(
                                                u64,
                                                u64,
                                                Rc<BrowserWebView>,
                                            )> = None;
                                            if let Some(tab) =
                                                wb.browser.tab_by_id_mut(active_tab_id)
                                            {
                                                tab.last_dark_canvas = Some(theme_is_dark);
                                                if !in_window_fs {
                                                    tab.last_fit_scale = live_fit_scale;
                                                }
                                                let resized =
                                                    (tab.last_bounds.width - rect.width).abs()
                                                        > 6.0
                                                        || (tab.last_bounds.height - rect.height)
                                                            .abs()
                                                            > 6.0;
                                                if !hide_now
                                                    && !offscreen_now
                                                    && !dragging_now
                                                    && !in_window_fs
                                                    && slide_w.is_none()
                                                    && resized
                                                    && !tab.loading
                                                    && let Some(ref wv_rc) = tab.webview
                                                {
                                                    tab.resize_snap_seq =
                                                        tab.resize_snap_seq.wrapping_add(1);
                                                    schedule_refresh = Some((
                                                        tab.id,
                                                        tab.resize_snap_seq,
                                                        wv_rc.clone(),
                                                    ));
                                                }
                                                if tab.url.is_empty()
                                                    || tab.page_load_failed
                                                    || hide_now
                                                {
                                                    if hide_now {
                                                        wv.set_visible(false);
                                                    }
                                                    tab.last_visible = false;
                                                } else {
                                                    tab.last_bounds = rect;
                                                    tab.last_visible = true;
                                                }
                                            }
                                            if let Some((tid, seq, wv_rc)) = schedule_refresh {
                                                let snap_tx = wb.browser.snapshot_tx.clone();
                                                cx.spawn_in(win, async move |weak, cx| {
                                                    cx.background_executor()
                                                        .timer(std::time::Duration::from_millis(200))
                                                        .await;
                                                    let _ = weak.update(cx, |wb, _| {
                                                        if let Some(t) =
                                                            wb.browser.tab_by_id_mut(tid)
                                                            && t.resize_snap_seq == seq
                                                            && !wb.is_pane_dragging()
                                                            && !wb.browser.webview_suppressed
                                                        {
                                                            wv_rc.capture_snapshot_png_fast_backing(
                                                                move |res| {
                                                                    let _ = snap_tx.try_send((
                                                                        tid,
                                                                        SnapshotPurpose::CacheOnly,
                                                                        res,
                                                                    ));
                                                                },
                                                            );
                                                        }
                                                    });
                                                })
                                                .detach();
                                            }
                                        });
                                        return;
                                    }
                                    let _ = bench.update(cx, |wb, cx| {
                                        let tx = wb.browser.event_tx.clone();
                                        let hide_now = wb.browser.webview_suppressed || suppressed;
                                        let verbose_telemetry = wb.browser.console_open;
                                        let Some(tab) = wb.browser.tab_by_id_mut(active_tab_id)
                                        else {
                                            return;
                                        };
                                        if tab.url.is_empty() || tab.page_load_failed {
                                            tab.last_visible = false;
                                            return;
                                        }
                                        if tab.webview.is_none() {
                                            tab.wv_epoch = tab.wv_epoch.wrapping_add(1);
                                            let tid = tab.id;
                                            let epoch = tab.wv_epoch;
                                            let show_initially = !hide_now;
                                            let init = WebViewInit {
                                                initial_url: tab
                                                    .pending_html
                                                    .is_none()
                                                    .then(|| tab.url.clone()),
                                                initial_html: tab.pending_html.take(),
                                                bounds: rect,
                                                visible: show_initially,
                                                device_emulation: tab.viewport.device_emulation(),
                                                on_event: Arc::new(move |ev| {
                                                    let _ = tx.try_send((tid, epoch, ev));
                                                }),
                                            };
                                            match BrowserWebView::build(win, init) {
                                                Ok(wv) => {
                                                    wv.set_canvas_dark(theme_is_dark);
                                                    wv.set_telemetry_verbose(verbose_telemetry);
                                                    wv.set_overflow_probe_enabled(
                                                        tab.viewport.base_device_size().is_some(),
                                                    );
                                                    wv.sync_viewport(
                                                        rect,
                                                        show_initially,
                                                        live_fit_scale,
                                                        effective_user_zoom,
                                                        sync_js_zoom,
                                                        in_window_fs,
                                                        slide_w,
                                                    );
                                                    if !in_window_fs && user_zoom > 1.001 {
                                                        wv.set_user_zoom(live_fit_scale, user_zoom);
                                                    }
                                                    tab.last_dark_canvas = Some(theme_is_dark);
                                                    tab.last_fit_scale = live_fit_scale;
                                                    tab.last_bounds = rect;
                                                    tab.last_visible = show_initially;
                                                    tab.last_active_at = Instant::now();
                                                    tab.webview = Some(Rc::new(wv));
                                                    wb.browser.hibernate_excess_live_webviews(
                                                        MAX_LIVE_WEBVIEWS,
                                                    );
                                                }
                                                Err(err) => {
                                                    tab.loading = false;
                                                    tab.page_load_failed = true;
                                                    tab.last_error_banner = Some(err);
                                                    cx.notify();
                                                }
                                            }
                                        }
                                    });
                                },
                            )
                            .size_full(),
                        ),
                );

            let stage_probe = div()
                .absolute()
                .inset_0()
                .size_full()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, _, cx| {
                            let sw = f32::from(bounds.size.width);
                            let sh = f32::from(bounds.size.height);
                            if sw < 4.0 || sh < 4.0 {
                                return;
                            }
                            let _ = stage_bench.update(cx, |wb, cx| {
                                if let Some(tab) = wb.browser.tab_by_id_mut(active_tab_id) {
                                    let changed = tab.stage_size.is_none_or(|(pw, ph)| {
                                        (pw - sw).abs() > 0.5 || (ph - sh).abs() > 0.5
                                    });
                                    if changed {
                                        tab.stage_size = Some((sw, sh));
                                        if tab.viewport.base_device_size().is_some() {
                                            cx.notify();
                                        }
                                    }
                                }
                            });
                        },
                    )
                    .size_full(),
                );

            if let Some((dev_w, dev_h)) = viewport.device_dimensions(device_landscape) {
                let bezel_scale = constrained_box.map_or(1.0, |(fw, _)| fw / dev_w.max(1.0));
                let pct = (bezel_scale * 100.0).round() as i32;
                let bezel_header = div()
                    .h(px(26.))
                    .px(px(10.))
                    .bg(s.surface)
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono_font(cx))
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(format!(
                                "{} · {}×{} ({pct}%)",
                                if zh {
                                    viewport.short_zh()
                                } else {
                                    viewport.short_en()
                                },
                                dev_w as i32,
                                dev_h as i32
                            )),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(
                                matches!(
                                    viewport,
                                    BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet
                                ),
                                |r| {
                                    r.child(
                                        Tactile::ghost("browser-bezel-rotate", s)
                                            .size(px(20.))
                                            .justify_center()
                                            .tip_above(loc.pick("旋转横竖屏", "Rotate"))
                                            .child(pro_symbol(
                                                "0 0 24 24",
                                                SVG_ROTATE_DEVICE,
                                                12.,
                                                s.muted,
                                            ))
                                            .on_press(cx, |wb, _, cx| {
                                                if let Some(tab) = wb.browser.active_tab_mut() {
                                                    tab.flip_device_orientation();
                                                }
                                                cx.notify();
                                            }),
                                    )
                                },
                            )
                            .child(
                                Tactile::ghost("browser-bezel-autofit", s)
                                    .h(px(20.))
                                    .px(px(5.))
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.pro.accent_info)
                                    .tip_above(loc.pick("恢复流式 1:1", "Fluid 1:1"))
                                    .child(loc.pick("流式 1:1 ×", "1:1 ×"))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.set_browser_viewport(
                                            BrowserViewportPreset::Fluid,
                                            cx,
                                        );
                                    }),
                            ),
                    );

                let device_card = div()
                    .flex_none()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(s.line_strong)
                    .overflow_hidden()
                    .bg(s.card)
                    .flex()
                    .flex_col()
                    .child(bezel_header)
                    .child(webview_slot);

                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(s.tray)
                    .overflow_hidden()
                    .child(stage_probe)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .p(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .child(device_card),
                    )
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(s.card)
                    .overflow_hidden()
                    .child(stage_probe)
                    .child(webview_slot)
                    .into_any_element()
            }
        };

        // ── 6. Spring-Animated & Drag-Resizable DevTools Inspector Drawer ─────
        let console_drawer = (self.browser.console_open || live_dt_h > 1.0)
            .then(|| {
                self.render_browser_devtools_drawer(pane_w, live_dt_h, dt_open_alpha, s, cx)
            });

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(subtab_strip)
            .child(toolbar)
            .child(find_bar_fold)
            .child(error_strip_fold)
            .child(loading_bar)
            .child(stage_area)
            .when_some(console_drawer, |d, drawer| d.child(drawer))
            .into_any_element()
    }

    /// Floating Grok Build-parity omnibox autocomplete popover anchored directly below
    /// `#browser-omnibox` (or `#browser-hero-omnibox` on the Start Page). Never shifts webpage
    /// layout, NEVER opens before the user explicitly clicks and types a non-empty query, and
    /// dismisses cleanly on the first click anywhere outside the input & popover.
    pub(crate) fn render_browser_omnibox_popover(
        &self,
        s: &StudioPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.right_surface != RightPaneSurface::Browser
            || self.main_stage_view != MainStageView::Conversation
            || self.layout_mode == WorkspaceLayoutMode::ChatFocus
            || self.is_browser_video_fullscreen()
        {
            return None;
        }
        let top_focused = self.is_browser_address_effectively_focused(window, cx);
        let top_val = self.browser.address_editor.read(cx).value().trim().to_owned();
        let top_open = should_open_omnibox_dropdown(
            self.browser.omnibox_editing,
            top_focused,
            self.browser.omnibox_user_typed,
            &top_val,
            1,
        );
        let start_focused = self.browser.start_address_editor.read(cx).focus.is_focused(window);
        let start_val = self
            .browser
            .start_address_editor
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let has_live_page = self
            .browser
            .active_tab()
            .is_some_and(|t| !t.url.is_empty());
        let start_open = !top_open
            && !has_live_page
            && should_open_omnibox_dropdown(
                self.browser.start_omnibox_editing,
                start_focused,
                self.browser.start_omnibox_user_typed,
                &start_val,
                1,
            );
        if !top_open && !start_open {
            return None;
        }
        let (addr_val, b, sel_idx, from_start_bar) = if top_open {
            (
                top_val,
                self.browser.omnibox_bounds.get(),
                self.browser.omnibox_selected_idx,
                false,
            )
        } else {
            (
                start_val,
                self.browser.start_omnibox_bounds.get(),
                self.browser.start_omnibox_selected_idx,
                true,
            )
        };
        let loc = self.ui_locale;
        let suggestions = compute_omnibox_suggestions(
            &addr_val,
            &self.browser.recent_urls,
            &self.browser.recent_titles,
            loc,
        );
        if suggestions.is_empty() {
            return None;
        }

        let vp = window.viewport_size();
        let win_w = f32::from(vp.width);
        let win_h = f32::from(vp.height);
        let pop_w = if f32::from(b.size.width) > 40. {
            if from_start_bar {
                f32::from(b.size.width).min((win_w - 16.).max(220.))
            } else {
                (f32::from(b.size.width) + 16.)
                    .clamp(300., 540.)
                    .min((win_w - 16.).max(220.))
            }
        } else {
            420.0f32.min((win_w - 16.).max(220.))
        };
        let pop_left = if f32::from(b.size.width) > 40. {
            let raw_left = if from_start_bar {
                f32::from(b.origin.x)
            } else {
                f32::from(b.origin.x) - 8.
            };
            raw_left.clamp(8., (win_w - pop_w - 8.).max(8.))
        } else {
            ((win_w - pop_w) * 0.5).max(8.)
        };
        let pop_top = if f32::from(b.size.height) > 4. {
            (f32::from(b.origin.y) + f32::from(b.size.height) + 6.)
                .clamp(44., (win_h - 140.).max(44.))
        } else {
            88.
        };
        let pop_max_h = (win_h - pop_top - 12.).clamp(120., 320.);

        let pop_bg: Hsla = s.card;
        let pop_border = if s.dark {
            white().opacity(0.11)
        } else {
            black().opacity(0.10)
        };
        let row_sel_bg = if s.dark {
            white().opacity(0.085)
        } else {
            black().opacity(0.055)
        };
        let row_hover_bg = if s.dark {
            white().opacity(0.05)
        } else {
            black().opacity(0.035)
        };
        let plate_bg = if s.dark {
            white().opacity(0.06)
        } else {
            black().opacity(0.045)
        };
        let pop_shadow = vec![
            BoxShadow {
                color: black().opacity(if s.dark { 0.46 } else { 0.16 }),
                offset: point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(-2.),
                inset: false,
            },
            BoxShadow {
                color: black().opacity(if s.dark { 0.28 } else { 0.06 }),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            },
        ];

        let query_ref = addr_val.clone();
        let pop_bounds_cell = Rc::new(Cell::new(Bounds::new(
            point(px(pop_left), px(pop_top)),
            size(px(pop_w), px(pop_max_h)),
        )));
        let pop_bounds_writer = pop_bounds_cell.clone();
        let pop_bounds_probe = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                pop_bounds_writer.set(bounds);
            },
        )
        .absolute()
        .inset_0();

        let anchor_bounds = b;
        let pop_bounds_reader = pop_bounds_cell;
        let dismiss_outside = cx.listener(move |wb, _, win, cx| {
            wb.dismiss_browser_omnibox_editing(win, cx);
        });
        let outside_capture = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, win, cx| {
                    if phase.capture()
                        && !anchor_bounds.contains(&ev.position)
                        && !pop_bounds_reader.get().contains(&ev.position)
                    {
                        dismiss_outside(ev, win, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.));

        let mut list = div()
            .id("browser-omnibox-suggestions")
            .absolute()
            .left(px(pop_left))
            .top(px(pop_top))
            .w(px(pop_w))
            .max_h(px(pop_max_h))
            .p(px(4.))
            .rounded(px(10.))
            .bg(pop_bg)
            .border_1()
            .border_color(pop_border)
            .shadow(pop_shadow)
            .occlude()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(pop_bounds_probe)
            .child(outside_capture);

        for (idx, sug) in suggestions.into_iter().enumerate() {
            let selected = sel_idx == Some(idx);
            let target_url = sug.target_url.clone();
            let is_search = sug.kind == OmniboxSuggestionKind::Search;
            let is_local = sug.kind == OmniboxSuggestionKind::LocalDev;

            if is_search && idx > 0 {
                list = list.child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(s.line_soft));
            }

            let icon_el: AnyElement = if is_search {
                pro_icon(ProIcon::Search, 12.5, if selected { s.ink } else { s.muted })
            } else if is_local {
                pro_icon(ProIcon::Terminal, 12.5, s.pro.green)
            } else {
                render_site_favicon(&sug.target_url, &self.browser.favicons, 15., s)
            };

            let icon_plate = div()
                .size(px(22.))
                .flex_none()
                .rounded(px(6.))
                .bg(plate_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(icon_el);

            let row_content: AnyElement = if is_search {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .overflow_hidden()
                    .text_size(s.font_size(13.))
                    .line_height(px(18.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(s.muted)
                            .child(loc.pick("搜索", "Search for")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(sug.title),
                    )
                    .into_any_element()
            } else {
                let title_runs = split_highlight_runs(&sug.title, &query_ref);
                let url_runs = split_highlight_runs(&sug.subtitle, &query_ref);
                let title_line = div()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_size(s.font_size(13.))
                    .line_height(px(18.))
                    .children(title_runs.into_iter().map(|(seg, matched)| {
                        div()
                            .whitespace_nowrap()
                            .font_weight(if matched {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if matched { s.ink } else { s.text })
                            .child(seg)
                    }));
                let url_line = div()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_size(s.font_size(11.5))
                    .line_height(px(15.))
                    .children(url_runs.into_iter().map(|(seg, matched)| {
                        div()
                            .whitespace_nowrap()
                            .font_weight(if matched {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if matched {
                                s.ink.opacity(0.84)
                            } else {
                                s.muted
                            })
                            .child(seg)
                    }));
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(title_line)
                    .child(url_line)
                    .into_any_element()
            };

            list = list.child(
                div()
                    .id(("omnibox-sug-row", idx))
                    .px(px(8.))
                    .py(px(if is_search { 7. } else { 6. }))
                    .rounded(px(6.))
                    .bg(if selected {
                        row_sel_bg
                    } else {
                        transparent_black()
                    })
                    .hover(move |h| h.bg(row_hover_bg))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, _, win, cx| {
                            wb.browser.omnibox_selected_idx = None;
                            wb.browser.omnibox_editing = false;
                            wb.browser.omnibox_user_typed = false;
                            wb.browser.start_omnibox_selected_idx = None;
                            wb.browser.start_omnibox_editing = false;
                            wb.browser.start_omnibox_user_typed = false;
                            if from_start_bar {
                                wb.browser
                                    .start_address_editor
                                    .update(cx, |ed, cx| ed.set_value("", win, cx));
                            }
                            wb.navigate_active_browser(&target_url, win, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(icon_plate)
                    .child(row_content)
                    .when(selected, |r| {
                        r.child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(plate_bg)
                                .text_size(s.font_size(10.5))
                                .text_color(s.muted)
                                .child("↵"),
                        )
                    }),
            );
        }

        Some(deferred(list).with_priority(7).into_any_element())
    }

    fn render_browser_start_page(
        &mut self,
        pane_w: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let html_files = self.workspace_html_files_nonblocking(cx);
        let compact_grid = pane_w < 640.;

        let sites = [
            (
                loc.pick("必应搜索", "Bing"),
                "cn.bing.com",
                "https://cn.bing.com",
            ),
            (
                loc.pick("百度", "Baidu"),
                "baidu.com",
                "https://www.baidu.com",
            ),
            ("GitHub", "github.com", "https://github.com"),
            (
                loc.pick("MDN 文档", "MDN Docs"),
                "developer.mozilla.org",
                "https://developer.mozilla.org/zh-CN/",
            ),
        ];
        for (_, _, site_url) in sites {
            self.browser.ensure_favicon_loaded(site_url, None);
        }
        let recent_snapshot: Vec<String> =
            self.browser.recent_urls.iter().take(6).cloned().collect();
        for u in &recent_snapshot {
            self.browser.ensure_favicon_loaded(u, None);
        }

        // 1. Live Inline Editable Start-Page Omnibox (click directly to type URL, localhost port, or search)
        let start_ent = self.browser.start_address_editor.clone();
        let start_focused = start_ent.read(cx).focus.is_focused(window);
        let start_focus_t = pro_spring_f32(
            "browser-start-omnibox-focus-spring",
            f32::from(start_focused),
            0.18,
            window,
            cx,
        )
        .clamp(0., 1.);
        let start_val = start_ent.read(cx).value().trim().to_owned();
        let start_border = pro_mix_color(
            s.line_soft,
            s.pro.accent_info.opacity(0.9),
            start_focus_t,
        );
        let start_bg = pro_mix_color(
            s.card,
            if s.dark {
                pro_mix_color(s.card, s.ink, 0.04)
            } else {
                s.card
            },
            start_focus_t,
        );

        let start_bounds_sink = self.browser.start_omnibox_bounds.clone();
        let start_bounds_probe = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                start_bounds_sink.set(bounds);
            },
        )
        .absolute()
        .inset_0();

        let hero_omnibox = div()
            .id("browser-hero-omnibox")
            .relative()
            .w_full()
            .h(px(44.))
            .px(px(14.))
            .rounded(px(R_CARD))
            .bg(start_bg)
            .border_1()
            .border_color(start_border)
            .when(start_focused, |d| {
                d.shadow(vec![BoxShadow {
                    color: s.pro.accent_info.opacity(if s.dark { 0.22 } else { 0.14 }),
                    offset: point(px(0.), px(2.)),
                    blur_radius: px(12.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, win, cx| {
                    if !start_focused || !wb.browser.start_omnibox_editing {
                        wb.focus_browser_start_bar(win, cx);
                    }
                    win.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .child(start_bounds_probe)
            .child(pro_icon(
                ProIcon::Search,
                14.5,
                if start_focused {
                    s.pro.accent_info
                } else {
                    s.muted
                },
            ))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .overflow_hidden()
                    .child(div().size_full().child(start_ent.clone()))
                    .when(!start_focused, |slot| {
                        slot.child(
                            div()
                                .id("browser-hero-omnibox-focus-catcher")
                                .absolute()
                                .inset_0()
                                .size_full()
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|wb, _, win, cx| {
                                        wb.focus_browser_start_bar(win, cx);
                                        win.prevent_default();
                                        cx.stop_propagation();
                                    }),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .on_mouse_down(MouseButton::Left, |_, win, cx| {
                        win.prevent_default();
                        cx.stop_propagation();
                    })
                    .when(!start_val.is_empty(), |acts| {
                        let clear_ent = start_ent.clone();
                        let submit_ent = start_ent.clone();
                        acts.child(
                            Tactile::ghost("browser-start-clear", s)
                                .size(px(22.))
                                .justify_center()
                                .tip_above(loc.pick("清空", "Clear"))
                                .child(pro_icon(ProIcon::Close, 11., s.muted))
                                .on_press(cx, move |wb, win, cx| {
                                    wb.browser.start_omnibox_user_typed = false;
                                    wb.browser.start_omnibox_selected_idx = None;
                                    clear_ent.update(cx, |ed, cx| {
                                        ed.set_value("", win, cx);
                                        ed.focus(win, cx);
                                    });
                                    wb.browser.start_omnibox_editing = true;
                                    cx.notify();
                                }),
                        )
                        .child(
                            primary_button_sm(
                                "browser-start-submit",
                                loc.pick("前往 ↵", "Go ↵"),
                                s,
                            )
                            .on_press(cx, move |wb, win, cx| {
                                let raw = submit_ent.read(cx).value().trim().to_owned();
                                if !raw.is_empty() {
                                    submit_ent.update(cx, |ed, cx| ed.set_value("", win, cx));
                                    wb.navigate_active_browser(&raw, win, cx);
                                }
                            }),
                        )
                    })
                    .when(start_val.is_empty(), |acts| {
                        acts.child(
                            div()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(R_SM))
                                .bg(s.soft)
                                .font_family(mono_font(cx))
                                .text_size(px(FS_TAG))
                                .text_color(s.faint)
                                .child("⌘L"),
                        )
                    }),
            );

        // 2. Quick Access Responsive Tile Grid with Real Site Favicons
        let mut quick_grid = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(10.));
        for (ix, (label, host, site_url)) in sites.into_iter().enumerate() {
            let icon_badge = render_site_favicon(site_url, &self.browser.favicons, 28., s);
            quick_grid = quick_grid.child(
                Tactile::soft(("browser-quick-site", ix), s)
                    .fills(s.card, pro_mix_color(s.card, s.ink, 0.04))
                    .outlined(s.line_soft, s.line_strong)
                    .flex_1()
                    .min_w(px(if compact_grid { 180. } else { 128. }))
                    .h(px(58.))
                    .px(px(12.))
                    .radius(R_CARD)
                    .gap(px(10.))
                    .child(icon_badge)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.muted)
                                    .child(host),
                            ),
                    )
                    .on_press(cx, move |wb, win, cx| {
                        wb.open_url_in_browser(site_url, false, win, cx);
                    }),
            );
        }

        let html_section = (!html_files.is_empty()).then(|| {
            let mut list = div()
                .p(px(14.))
                .rounded(px(R_CARD))
                .bg(s.card)
                .border_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("工作区网页文件", "Workspace HTML Files")),
                );
            let mut chips = div().flex().flex_wrap().gap(px(6.));
            for (ix, rel) in html_files.into_iter().enumerate() {
                let rel_str = rel.display().to_string();
                let open_arg = rel_str.clone();
                chips = chips.child(
                    soft_button_sm(("browser-ws-html", ix), rel_str, s).on_press(
                        cx,
                        move |wb, win, cx| {
                            wb.open_url_in_browser(&open_arg, false, win, cx);
                        },
                    ),
                );
            }
            list = list.child(chips);
            list
        });

        let recent_section = (!recent_snapshot.is_empty()).then(|| {
            let mut card = div()
                .p(px(14.))
                .rounded(px(R_CARD))
                .bg(s.card)
                .border_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .pb(px(3.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("最近访问", "Recent")),
                );
            for (ix, url) in recent_snapshot.into_iter().enumerate() {
                let go = url.clone();
                let site_logo = render_site_favicon(&url, &self.browser.favicons, 16., s);
                let clean_url = pretty_url_display(&url);
                let saved_title = self
                    .browser
                    .recent_titles
                    .get(&url)
                    .or_else(|| self.browser.recent_titles.get(url.trim_end_matches('/')))
                    .cloned();
                let host_hint = parse_favicon_domain_and_host(&url).map(|(_, h)| h);
                card = card.child(
                    Tactile::ghost(("browser-recent-url", ix), s)
                        .w_full()
                        .h(px(34.))
                        .px(px(8.))
                        .radius(R_SM)
                        .gap(px(9.))
                        .child(site_logo)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.ink)
                                        .when(saved_title.is_none(), |d| d.font_family(mono_font(cx)))
                                        .child(saved_title.clone().unwrap_or_else(|| clean_url.clone())),
                                )
                                .when_some(
                                    saved_title.as_ref().and(host_hint),
                                    |d, host_lbl| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .max_w(px(160.))
                                                .truncate()
                                                .font_family(mono_font(cx))
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.faint)
                                                .child(host_lbl),
                                        )
                                    },
                                ),
                        )
                        .child(pro_icon(ProIcon::ChevronRight, 12., s.faint))
                        .on_press(cx, move |wb, win, cx| {
                            wb.open_url_in_browser(&go, false, win, cx);
                        }),
                );
            }
            card
        });

        div()
            .id("browser-start-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .px(px(if compact_grid { 16. } else { 24. }))
            .py(px(28.))
            .child(
                div()
                    .w_full()
                    .max_w(px(620.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick("浏览器", "Browser")),
                            )
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(px(R_SM))
                                    .bg(s.soft)
                                    .font_family(mono_font(cx))
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child("⌘⇧B"),
                            ),
                    )
                    .child(hero_omnibox)
                    .child(quick_grid)
                    .when_some(html_section, |d, c| d.child(c))
                    .when_some(recent_section, |d, c| d.child(c)),
            )
            .into_any_element()
    }

    fn render_browser_devtools_drawer(
        &self,
        pane_w: f32,
        drawer_h: f32,
        open_alpha: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let active_dt = self.browser.devtools_tab;
        let errors_only = self.browser.console_errors_only;
        let net_fails_only = self.browser.network_failures_only;
        let tall = self.browser.console_tall || self.browser.devtools_height >= 300.0;
        let compact_dt = pane_w < 540.;
        let narrow_dt = pane_w < 430.;

        let (err_cnt, warn_cnt, fail_net_cnt, total_net_cnt) = self
            .browser
            .active_tab()
            .map_or((0, 0, 0, 0), |t| {
                (
                    t.error_count,
                    t.warn_count,
                    t.failed_network_count,
                    t.network.len(),
                )
            });

        let console_tab_content = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .child(loc.pick("控制台", "Console"))
            .when(err_cnt + warn_cnt > 0, |b| {
                b.child(
                    div()
                        .px(px(4.))
                        .rounded(px(R_PILL))
                        .bg(if err_cnt > 0 {
                            s.pro.red_soft
                        } else {
                            s.pro.amber_soft
                        })
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if err_cnt > 0 {
                            s.pro.red_ink
                        } else {
                            s.pro.amber_ink
                        })
                        .child((err_cnt + warn_cnt).to_string()),
                )
            });

        let network_tab_content = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .child(loc.pick("网络请求", "Network"))
            .when(total_net_cnt > 0, |b| {
                b.child(
                    div()
                        .px(px(4.))
                        .rounded(px(R_PILL))
                        .bg(if fail_net_cnt > 0 {
                            s.pro.red_soft
                        } else {
                            s.soft
                        })
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if fail_net_cnt > 0 {
                            s.pro.red_ink
                        } else {
                            s.muted
                        })
                        .child(if fail_net_cnt > 0 {
                            format!("{fail_net_cnt}!")
                        } else {
                            total_net_cnt.to_string()
                        }),
                )
            });

        let dt_tabs = SelectionStrip::new(
            "browser-devtools-tabs",
            loc.pick("开发者工具面板", "DevTools tabs"),
            Group::Choices,
            vec![
                Item::new(
                    "dt-console",
                    loc.pick("控制台", "Console"),
                    active_dt == BrowserDevToolsTab::Console,
                    cx,
                    |wb, _, cx| {
                        wb.browser.devtools_tab = BrowserDevToolsTab::Console;
                        cx.notify();
                    },
                )
                .content(console_tab_content),
                Item::new(
                    "dt-network",
                    loc.pick("网络请求", "Network"),
                    active_dt == BrowserDevToolsTab::Network,
                    cx,
                    |wb, _, cx| {
                        wb.browser.devtools_tab = BrowserDevToolsTab::Network;
                        cx.notify();
                    },
                )
                .content(network_tab_content),
            ],
            s,
        );

        let resize_handle = div()
            .id("browser-devtools-resize-handle")
            .h(px(4.))
            .w_full()
            .flex_none()
            .cursor_row_resize()
            .hover(|st| st.bg(s.pro.accent_info.opacity(0.28)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, ev: &MouseDownEvent, _, cx| {
                    let start_h = if wb.browser.console_tall {
                        wb.browser.devtools_height.max(316.0)
                    } else {
                        wb.browser.devtools_height
                    };
                    wb.blur_active_browser_webview();
                    wb.browser.devtools_height = start_h;
                    wb.browser.console_tall = false;
                    wb.browser.dragging_devtools = true;
                    wb.browser.devtools_drag_anchor = Some((f32::from(ev.position.y), start_h));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        let header = div()
            .h(px(32.))
            .px(px(8.))
            .overflow_hidden()
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(if narrow_dt { 4. } else { 8. }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(if narrow_dt { 4. } else { 6. }))
                    .child(dt_tabs)
                    .when(!narrow_dt, |left| {
                        left.child(if active_dt == BrowserDevToolsTab::Console {
                            text_button_sm(
                                "browser-console-filter",
                                if errors_only {
                                    if compact_dt {
                                        loc.pick("报错", "Errors")
                                    } else {
                                        loc.pick("仅报错/警告", "Errors & warns")
                                    }
                                } else if compact_dt {
                                    loc.pick("全部", "All")
                                } else {
                                    loc.pick("全部日志", "All logs")
                                },
                                s,
                            )
                            .flex_none()
                            .whitespace_nowrap()
                            .lit(errors_only)
                            .on_press(cx, |wb, _, cx| {
                                wb.browser.console_errors_only = !wb.browser.console_errors_only;
                                cx.notify();
                            })
                            .into_any_element()
                        } else {
                            text_button_sm(
                                "browser-network-filter",
                                if net_fails_only {
                                    if compact_dt {
                                        loc.pick("失败", "Failed")
                                    } else {
                                        loc.pick("仅失败请求", "Failed only")
                                    }
                                } else if compact_dt {
                                    loc.pick("全部", "All")
                                } else {
                                    loc.pick("全部请求", "All requests")
                                },
                                s,
                            )
                            .flex_none()
                            .whitespace_nowrap()
                            .lit(net_fails_only)
                            .on_press(cx, |wb, _, cx| {
                                wb.browser.network_failures_only = !wb.browser.network_failures_only;
                                cx.notify();
                            })
                            .into_any_element()
                        })
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(
                        active_dt == BrowserDevToolsTab::Console
                            && (err_cnt > 0 || warn_cnt > 0)
                            && !narrow_dt,
                        |row| {
                            row.child(
                                primary_button_sm(
                                    "browser-send-errors-chat",
                                    if compact_dt {
                                        loc.pick("修复", "Fix")
                                    } else {
                                        loc.pick("发送报错到对话", "Fix in chat")
                                    },
                                    s,
                                )
                                .flex_none()
                                .whitespace_nowrap()
                                .on_press(cx, |wb, win, cx| wb.send_browser_errors_to_chat(win, cx)),
                            )
                        },
                    )
                    .when(
                        active_dt == BrowserDevToolsTab::Network && fail_net_cnt > 0 && !narrow_dt,
                        |row| {
                            row.child(
                                primary_button_sm(
                                    "browser-send-net-chat",
                                    if compact_dt {
                                        loc.pick("排查", "Debug")
                                    } else {
                                        loc.pick("发送失败接口到对话", "Debug in chat")
                                    },
                                    s,
                                )
                                .flex_none()
                                .whitespace_nowrap()
                                .on_press(cx, |wb, win, cx| {
                                    wb.send_browser_network_failures_to_chat(win, cx);
                                }),
                            )
                        },
                    )
                    .child(
                        text_button_sm("browser-devtools-clear", loc.pick("清空", "Clear"), s)
                            .flex_none()
                            .whitespace_nowrap()
                            .on_press(cx, move |wb, _, cx| {
                                if let Some(tab) = wb.browser.active_tab_mut() {
                                    if active_dt == BrowserDevToolsTab::Console {
                                        tab.clear_console();
                                    } else {
                                        tab.clear_network();
                                    }
                                }
                                cx.notify();
                            }),
                    )
                    .child(
                        icon_button_sm(
                            "browser-devtools-height",
                            if tall {
                                ProIcon::ChevronDown
                            } else {
                                ProIcon::ChevronUp
                            },
                            if tall {
                                loc.pick("恢复默认高度", "Compact height")
                            } else {
                                loc.pick("增高面板（也可拖动顶边调节）", "Expand drawer height")
                            },
                            s,
                        )
                        .flex_none()
                        .on_press(cx, move |wb, _, cx| {
                            if tall {
                                wb.browser.console_tall = false;
                                wb.browser.devtools_height = 204.0;
                            } else {
                                wb.browser.console_tall = true;
                                wb.browser.devtools_height = wb.browser.devtools_height.max(316.0);
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        icon_button_sm(
                            "browser-console-close",
                            ProIcon::Close,
                            loc.pick("收起面板", "Close drawer"),
                            s,
                        )
                        .flex_none()
                        .on_press(cx, |wb, _, cx| {
                            wb.set_browser_console_open(false, cx);
                        }),
                    ),
            );

        let body_alpha = (drawer_h / 48.0).clamp(0.0, 1.0) * open_alpha;

        if active_dt == BrowserDevToolsTab::Network {
            let net_items: Vec<_> = self
                .browser
                .active_tab()
                .map(|t| {
                    t.network
                        .iter()
                        .filter(|n| !net_fails_only || !n.ok || n.status >= 400 || n.status == 0)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let mut net_list = div()
                .id("browser-network-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(10.))
                .py(px(6.))
                .font_family(mono_font(cx))
                .text_size(px(FS_TAG))
                .flex()
                .flex_col()
                .gap(px(3.));

            if net_items.is_empty() {
                net_list = net_list.child(
                    div()
                        .py(px(8.))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "暂无捕获到的 Fetch / XHR 网络请求",
                            "No fetch / XHR requests recorded yet",
                        )),
                );
            } else {
                for (ix, item) in net_items.into_iter().enumerate() {
                    let failed = !item.ok || item.status >= 400 || item.status == 0;
                    let (st_fg, st_bg) = if item.status == 0 || item.status >= 500 {
                        (s.pro.red_ink, s.pro.red_soft)
                    } else if item.status >= 400 {
                        (s.pro.amber_ink, s.pro.amber_soft)
                    } else {
                        (s.pro.green_ink, s.pro.green_soft)
                    };
                    let status_label = if item.status == 0 {
                        "ERR".to_owned()
                    } else {
                        item.status.to_string()
                    };
                    net_list = net_list.child(
                        div()
                            .id(("browser-net-row", ix))
                            .w_full()
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .bg(if failed {
                                s.pro.red_soft.opacity(0.32)
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(|st| st.bg(s.hover))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .px(px(4.5))
                                            .rounded(px(3.))
                                            .bg(st_bg)
                                            .font_features(tnum_features())
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(st_fg)
                                            .child(status_label),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.muted)
                                            .child(item.method),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(if failed { s.pro.red_ink } else { s.ink })
                                            .child(if item.error.is_empty() {
                                                item.url
                                            } else {
                                                format!("{} ({})", item.url, item.error)
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_features(tnum_features())
                                    .text_color(s.faint)
                                    .child(format!("{} · {}ms", item.initiator, item.duration_ms)),
                            ),
                    );
                }
            }

            return div()
                .h(px(drawer_h))
                .w_full()
                .flex_none()
                .overflow_hidden()
                .opacity(body_alpha)
                .border_t_1()
                .border_color(s.line)
                .bg(s.surface)
                .flex()
                .flex_col()
                .child(resize_handle)
                .child(header)
                .child(pro_view_transition_fill(
                    "browser-dt-body-vtx",
                    "dt-net",
                    net_list,
                ));
        }

        let items: Vec<_> = self
            .browser
            .active_tab()
            .map(|t| {
                t.console
                    .iter()
                    .filter(|c| !errors_only || c.level.is_error() || c.level.is_warn())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let mut log_list = div()
            .id("browser-console-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(6.))
            .font_family(mono_font(cx))
            .text_size(px(FS_TAG))
            .flex()
            .flex_col()
            .gap(px(3.));

        if items.is_empty() {
            log_list = log_list.child(
                div()
                    .py(px(8.))
                    .text_color(s.muted)
                    .child(loc.pick("暂无控制台输出", "No console messages yet")),
            );
        } else {
            for (ix, item) in items.into_iter().enumerate() {
                let (fg, bg, badge) = match item.level {
                    ConsoleLevel::Error => (s.pro.red_ink, s.pro.red_soft.opacity(0.42), Some("ERR")),
                    ConsoleLevel::Warn => (s.pro.amber_ink, s.pro.amber_soft.opacity(0.42), Some("WARN")),
                    ConsoleLevel::Info => (s.pro.accent_info, gpui::transparent_black(), Some("INFO")),
                    ConsoleLevel::Log => (s.text, gpui::transparent_black(), None),
                };
                let copy_txt = item.message.clone();
                log_list = log_list.child(
                    div()
                        .id(("browser-con-row", ix))
                        .w_full()
                        .px(px(6.))
                        .py(px(2.5))
                        .rounded(px(4.))
                        .bg(bg)
                        .hover(|st| st.bg(s.hover))
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_txt.clone()));
                            let loc = wb.ui_locale;
                            wb.notify_toast(
                                loc.pick("已复制该条控制台日志", "Copied console message"),
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_start()
                                .gap(px(6.))
                                .when_some(badge, |r, b| {
                                    r.child(
                                        div()
                                            .flex_none()
                                            .px(px(4.))
                                            .rounded(px(3.))
                                            .bg(s.soft)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(fg)
                                            .child(b),
                                    )
                                })
                                .child(div().flex_1().min_w_0().text_color(fg).child(item.message)),
                        )
                        .when(!item.source.is_empty(), |r| {
                            r.child(
                                div()
                                    .flex_none()
                                    .max_w(px(140.))
                                    .truncate()
                                    .text_color(s.faint)
                                    .child(item.source),
                            )
                        }),
                );
            }
        }

        let eval_ent = self.browser.eval_editor.clone();
        let eval_bar = div()
            .h(px(29.))
            .px(px(10.))
            .border_t_1()
            .border_color(s.line_soft)
            .bg(s.card)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, win, cx| {
                    wb.blur_active_browser_webview();
                    eval_ent.update(cx, |ed, cx| ed.focus(win, cx));
                }),
            )
            .child(
                div()
                    .font_family(mono_font(cx))
                    .text_size(s.font_size(FS_TAG))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.pro.accent_info)
                    .child("›"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(19.))
                    .child(self.browser.eval_editor.clone()),
            );

        div()
            .h(px(drawer_h))
            .w_full()
            .flex_none()
            .overflow_hidden()
            .opacity(body_alpha)
            .border_t_1()
            .border_color(s.line)
            .bg(s.surface)
            .flex()
            .flex_col()
            .child(resize_handle)
            .child(header)
            .child(pro_view_transition_fill(
                "browser-dt-body-vtx",
                "dt-con",
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(log_list)
                    .child(eval_bar),
            ))
    }
}

#[allow(dead_code)]
const _: f32 = CTRL_H + R_CARD + ICON_SM;

#[cfg(test)]
mod tests {
    use super::{
        BrowserAnnotation, BrowserConsoleItem, BrowserNetworkItem, BrowserTab,
        BrowserViewportPreset, MAX_CONSOLE_ITEMS, MAX_NETWORK_ITEMS, build_favicon_candidates,
        compact_url_display, decode_favicon_bytes_to_rgba, parse_favicon_domain_and_host,
        pretty_url_display,
    };
    use kwrok_webview::ConsoleLevel;

    #[test]
    fn fluid_default_and_device_viewports_scale_cleanly() {
        // 1. Default preset is `Fluid` (`流式 1:1`): stays strictly 1:1 (`fit == 1.0`, `box == None`)
        //    at every stage width without auto-shrinking.
        let fluid = BrowserViewportPreset::default();
        assert_eq!(fluid, BrowserViewportPreset::Fluid);
        let (box_resp, fit_resp) = fluid.compute_fit_layout(520.0, 720.0, None, false);
        assert_eq!(box_resp, None);
        assert!((fit_resp - 1.0).abs() < 1e-6);

        let (box_narrow, fit_narrow) = fluid.compute_fit_layout(520.0, 720.0, Some(1440.0), false);
        assert_eq!(box_narrow, None);
        assert!((fit_narrow - 1.0).abs() < 1e-6);

        // 1b. Desktop 1440×900 device frame scales proportionally inside narrower stages.
        let (desk_box, desk_scale) =
            BrowserViewportPreset::Desktop1440.compute_fit_layout(720.0, 600.0, None, false);
        let (dw, dh) = desk_box.expect("desktop 1440 device box");
        assert!(dw <= 720.0 && dh <= 600.0);
        assert!(((dw / desk_scale as f32) - 1440.0).abs() < 2.0);

        // 2. Mobile 390×844 inside a 520×500 stage (e.g. with DevTools open) scales proportionally
        //    so 100% of the 390×844 screen fits without chopping off the bottom!
        let (mob_box, mob_scale) =
            BrowserViewportPreset::Mobile.compute_fit_layout(520.0, 500.0, None, false);
        let (mw, mh) = mob_box.expect("mobile device box");
        assert!(mw <= 520.0 && mh <= 450.0);
        assert!(((mw / mob_scale as f32) - 390.0).abs() < 2.0);

        // 2b. Wide 1170px PC-only page inside Mobile 390×844 shrinks `pageZoom` proportionally
        //     (`390 / 1170`) while keeping the `390×844` device frame intact, preventing right-edge clipping!
        let (mob_pc_box, mob_pc_scale) =
            BrowserViewportPreset::Mobile.compute_fit_layout(600.0, 960.0, Some(1170.0), false);
        assert_eq!(mob_pc_box, Some((390.0, 844.0)));
        assert!((mob_pc_scale - (390.0 / 1170.0)).abs() < 1e-4);
        assert!(((mh / mob_scale as f32) - 844.0).abs() < 2.0);

        // Landscape rotation swaps 390×844 -> 844×390
        assert_eq!(
            BrowserViewportPreset::Mobile.device_dimensions(true),
            Some((844.0, 390.0))
        );

        assert_eq!(compact_url_display("http://localhost:5173/"), "localhost:5173");
        assert_eq!(compact_url_display("https://docs.rs/gpui/"), "docs.rs/gpui");
    }

    #[test]
    fn console_network_and_multi_annotation_compose_work_cleanly() {
        let mut tab = BrowserTab::new(1);
        for i in 0..(MAX_CONSOLE_ITEMS + 5) {
            tab.push_console(BrowserConsoleItem {
                level: if i == 0 {
                    ConsoleLevel::Error
                } else {
                    ConsoleLevel::Log
                },
                message: format!("msg {i}"),
                source: "test".into(),
                timestamp_ms: i as u64,
            });
        }
        assert_eq!(tab.console.len(), MAX_CONSOLE_ITEMS);
        assert_eq!(tab.error_count, 0);

        for i in 0..(MAX_NETWORK_ITEMS + 3) {
            tab.push_network(BrowserNetworkItem {
                method: "GET".into(),
                url: format!("/api/{i}"),
                status: if i == 0 { 500 } else { 200 },
                ok: i != 0,
                duration_ms: 12,
                initiator: "fetch".into(),
                error: String::new(),
                timestamp_ms: i as u64,
            });
        }
        assert_eq!(tab.network.len(), MAX_NETWORK_ITEMS);
        assert_eq!(tab.failed_network_count, 0);

        tab.url = "http://localhost:5173/".into();
        tab.annotations.push(BrowserAnnotation {
            index: 1,
            url: tab.url.clone(),
            page_title: "Demo".into(),
            selector: "#cta".into(),
            tag_name: "button#cta".into(),
            component_name: "React <DeployButton>".into(),
            text_excerpt: "Deploy".into(),
            html_snippet: "<button id=\"cta\">Deploy</button>".into(),
            bounds_summary: "w=120px, h=36px".into(),
            computed_styles: "display: flex".into(),
            note: "改成圆角渐变蓝".into(),
        });
        tab.annotations.push(BrowserAnnotation {
            index: 2,
            url: tab.url.clone(),
            page_title: "Demo".into(),
            selector: "h1.hero".into(),
            tag_name: "h1.hero".into(),
            component_name: String::new(),
            text_excerpt: "Welcome".into(),
            html_snippet: "<h1 class=\"hero\">Welcome</h1>".into(),
            bounds_summary: "w=400px, h=48px".into(),
            computed_styles: "font-size: 28px".into(),
            note: "居中对齐".into(),
        });
        let target = tab.compose_annotations_target().expect("composed target");
        let prompt = target.compose_prompt("请执行上述两处修改");
        assert!(prompt.contains("React <DeployButton>"));
        assert!(prompt.contains("改成圆角渐变蓝"));
        assert!(prompt.contains("居中对齐"));
    }

    #[test]
    fn favicon_domain_candidates_decoding_and_pretty_utf8_urls_work() {
        assert_eq!(
            parse_favicon_domain_and_host("https://www.baidu.com/s?wd=test"),
            Some(("baidu.com".into(), "www.baidu.com".into()))
        );
        assert_eq!(
            parse_favicon_domain_and_host("https://apple.cn/"),
            Some(("apple.com.cn".into(), "apple.cn".into()))
        );
        assert_eq!(
            parse_favicon_domain_and_host("cn.bing.com"),
            Some(("cn.bing.com".into(), "cn.bing.com".into()))
        );

        let cands = build_favicon_candidates(
            "www.baidu.com",
            "baidu.com",
            Some("https://www.baidu.com/img/baidu_85beaf5496f291521eb75ba38eacbd87.svg"),
        );
        assert!(cands.iter().any(|c| c == "https://www.baidu.com/favicon.ico"));

        assert_eq!(
            pretty_url_display("https://www.baidu.com/s?wd=%E5%9B%BD%E8%80%83%E7%AC%94%E8%AF%95"),
            "www.baidu.com/s?wd=国考笔试"
        );

        // 1x1 spacer PNG must be rejected so tracking pixels never overwrite crisp brand logos
        let mut tiny_buf = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut tiny_buf, image::ImageFormat::Png)
            .unwrap();
        assert!(decode_favicon_bytes_to_rgba(tiny_buf.get_ref()).is_none());

        // Real 32x32 PNG & ICO favicons decode cleanly and clamp oversized dimensions to <=64x64
        let mut ico_buf = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(32, 32, image::Rgba([41, 50, 225, 255]))
            .write_to(&mut ico_buf, image::ImageFormat::Ico)
            .unwrap();
        let decoded_ico = decode_favicon_bytes_to_rgba(ico_buf.get_ref()).expect("valid 32x32 ICO");
        assert_eq!((decoded_ico.width(), decoded_ico.height()), (32, 32));

        let mut hi_res_png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(180, 180, image::Rgba([0, 120, 212, 255]))
            .write_to(&mut hi_res_png, image::ImageFormat::Png)
            .unwrap();
        let decoded_png =
            decode_favicon_bytes_to_rgba(hi_res_png.get_ref()).expect("valid 180x180 apple-touch-icon");
        assert_eq!((decoded_png.width(), decoded_png.height()), (48, 48));
    }

    #[test]
    fn safari_tab_layout_expands_active_and_compresses_inactive_when_crowded() {
        use super::SafariTabLayout;
        // 1. Single tab keeps generous consistent width
        let single = SafariTabLayout::compute(700.0, 1, 160.0, 96.0, 168.0, 176.0);
        assert_eq!(single.active_w, 160.0);
        assert!(!single.compact_inactive);

        // 2. Comfortable 3 tabs share uniform width
        let comfy = SafariTabLayout::compute(600.0, 3, 196.0, 96.0, 206.0, 204.0);
        assert_eq!(comfy.active_w, 200.0);
        assert_eq!(comfy.inactive_w, 200.0);
        assert!(!comfy.compact_inactive);

        // 3. Crowded 10 tabs in 600px: Safari expands active tab (`>=132px`) & compacts inactive to favicon tiles (`38..73px`)
        let crowded = SafariTabLayout::compute(600.0, 10, 196.0, 96.0, 206.0, 204.0);
        assert!(crowded.compact_inactive);
        assert!(crowded.active_w >= 132.0 && crowded.active_w <= 204.0);
        assert!(crowded.inactive_w >= 38.0 && crowded.inactive_w < 74.0);
        // Active slot geometry is contiguous across all 10 tabs
        let active_i = 6;
        assert_eq!(crowded.slot_x(0, active_i), 0.0);
        assert_eq!(
            crowded.slot_x(active_i, active_i),
            (active_i as f32) * crowded.inactive_w
        );
        assert_eq!(
            crowded.slot_x(active_i + 1, active_i),
            crowded.slot_x(active_i, active_i) + crowded.active_w
        );
        assert_eq!(
            crowded.slot_x(9, active_i) + crowded.slot_w(9, active_i),
            crowded.total_w
        );
    }

    #[test]
    fn grok_build_omnibox_suggestions_complete_domains_ports_history_and_search() {
        use super::{OmniboxSuggestionKind, compute_omnibox_suggestions};
        use crate::ui_primitives::UiLocale;
        use std::collections::HashMap;

        let recent = vec!["https://github.com/github/copilot-plugins".to_owned()];
        let mut titles = HashMap::new();
        titles.insert(
            "https://github.com/github/copilot-plugins".to_owned(),
            "GitHub Copilot Plugins".to_owned(),
        );

        // Prefix completion for popular domain (`you` -> `youtube.com` with ghost `tube.com`)
        let yt = compute_omnibox_suggestions("you", &recent, &titles, UiLocale::Zh);
        assert!(yt.iter().any(|s| s.target_url == "https://youtube.com"
            && s.inline_completion.as_deref() == Some("tube.com")));
        assert!(yt.iter().any(|s| s.kind == OmniboxSuggestionKind::Search));

        // Numeric port shortcut (`5173` -> `http://localhost:5173`)
        let port = compute_omnibox_suggestions("5173", &recent, &titles, UiLocale::En);
        assert_eq!(port[0].kind, OmniboxSuggestionKind::LocalDev);
        assert_eq!(port[0].target_url, "http://localhost:5173");

        // Visited history match
        let hist = compute_omnibox_suggestions("copilot", &recent, &titles, UiLocale::Zh);
        assert!(hist.iter().any(|s| s.kind == OmniboxSuggestionKind::History
            && s.target_url.contains("copilot-plugins")));
    }

    #[test]
    fn grok_build_omnibox_popover_trigger_url_formatting_and_highlight_runs() {
        use super::{
            should_open_omnibox_dropdown, split_highlight_runs, split_url_for_grok_display,
        };

        // Never opens by default when URL bar wasn't clicked or before the user types
        assert!(!should_open_omnibox_dropdown(false, false, false, "git", 3));
        assert!(!should_open_omnibox_dropdown(false, true, true, "git", 3));
        assert!(!should_open_omnibox_dropdown(true, true, false, "https://github.com", 3));
        assert!(!should_open_omnibox_dropdown(true, true, true, "   ", 3));
        assert!(!should_open_omnibox_dropdown(true, true, true, "git", 0));
        assert!(should_open_omnibox_dropdown(true, true, true, "git", 2));

        // Unfocused URL display keeps scheme dimmed, host crisp, path dimmed
        assert_eq!(
            split_url_for_grok_display("https://github.com/kense-labs/kwork?tab=code"),
            ("https://", "github.com", "/kense-labs/kwork?tab=code")
        );
        assert_eq!(
            split_url_for_grok_display("https://youtube.com/"),
            ("https://", "youtube.com", "")
        );
        assert_eq!(
            split_url_for_grok_display("http://localhost:5173/dashboard"),
            ("http://", "localhost:5173", "/dashboard")
        );

        // Case-insensitive UTF-8 safe substring highlighting
        assert_eq!(
            split_highlight_runs("GitHub Copilot Plugins", "git"),
            vec![("Git".to_owned(), true), ("Hub Copilot Plugins".to_owned(), false)]
        );
        assert_eq!(
            split_highlight_runs("必应搜索 Bing", "bing"),
            vec![("必应搜索 ".to_owned(), false), ("Bing".to_owned(), true)]
        );
    }
}
