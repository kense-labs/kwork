//! Native in-workbench System WebView Browser (`WKWebView` / `WebView2`) with:
//! - Smart 100% Full-Content Adaptive Scaling (`AutoFit`) + Proportional Device Emulation
//! - Codex-class Multi-Element Visual Annotation & One-Click "Ask for Changes"
//! - React Fiber / Vue VNode Component Name Detection
//! - Live Console + Fetch/XHR Network Inspector with One-Click Agent Diagnosis
//! - Zero-DOM-Mutation In-Page Find (`⌘F`) & Focused-WebView Shortcut Bridge
//! - Sub-4ms Retina Snapshot Compositing for Zero Z-Order Bleed under GPUI Overlays

use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{prelude::*, *};
use kui::{
    components::pro_chrome::{
        pro_ease, pro_fold, pro_mark_selected, pro_mix_color, pro_pill_indicator, pro_presence,
        pro_selection_sensor, pro_spring_f32, pro_view_transition_fill,
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        family::disabled_motion,
        pro_icons::{ProIcon, pro_icon, pro_symbol},
    },
};
use kwrok_webview::{
    BrowserIpcEvent, BrowserWebView, CapturedSnapshot, ConsoleLevel, LogicalRect, WebViewEvent,
    WebViewInit, normalize_omnibox_input,
};

use crate::{
    types::{OfficeKind, SelectionLocator, SelectionTarget},
    ui_motion::{
        MenuPlacement, Tactile, close_button, icon_button_sm, menu_caption, menu_check,
        menu_divider, menu_hint, menu_host, menu_icon_item, menu_item, primary_button_sm,
        selection::{Group, Item, SelectionStrip},
        soft_button_sm, spinner, text_button_sm,
    },
    ui_primitives::{
        CTRL_H, CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, FS_UI, ICON_SM,
        ICON_XS, R_CARD, R_CTRL, R_PILL, R_SM, StudioPalette, card_box, mono_font, tnum_features,
    },
    workbench::{KarWorkbench, MainStageView, Menu, RightPaneSurface, WorkspaceLayoutMode},
};

pub(crate) const DEVTOOLS_MIN_H: f32 = 136.0;
pub(crate) const DEVTOOLS_MAX_H: f32 = 460.0;

const MAX_CONSOLE_ITEMS: usize = 200;
const MAX_NETWORK_ITEMS: usize = 200;
const MAX_RECENT_URLS: usize = 12;
const MAX_ANNOTATIONS_PER_TAB: usize = 12;
pub const MAX_BROWSER_TABS: usize = 24;
pub const DEFAULT_DESKTOP_LAYOUT_WIDTH: f32 = 1280.0;

const SVG_CROSSHAIR_PICKER: &str = r#"<circle cx="12" cy="12" r="7.5" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="12" r="2.2" fill="currentColor"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3" stroke="currentColor" stroke-linecap="round" stroke-width="1.8"/>"#;
const SVG_CAMERA_SHOT: &str = r#"<path d="M4 8.5A2.5 2.5 0 0 1 6.5 6h1.38a1.5 1.5 0 0 0 1.25-.67l.74-1.11A1.5 1.5 0 0 1 11.12 3.5h1.76a1.5 1.5 0 0 1 1.25.67l.74 1.11a1.5 1.5 0 0 0 1.25.67h1.38A2.5 2.5 0 0 1 20 8.5v8A2.5 2.5 0 0 1 17.5 19h-11A2.5 2.5 0 0 1 4 16.5v-8Z" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="12.2" r="3.2" stroke="currentColor" stroke-width="1.8"/>"#;
const SVG_DEVICE_MOBILE: &str = r#"<rect x="6.5" y="2.5" width="11" height="19" rx="2.4" stroke="currentColor" stroke-width="1.8"/><path d="M10.5 18.5h3" stroke="currentColor" stroke-linecap="round" stroke-width="1.8"/>"#;
const SVG_DEVICE_TABLET: &str = r#"<rect x="4.5" y="2.5" width="15" height="19" rx="2.4" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="18.5" r="0.9" fill="currentColor"/>"#;
const SVG_DEVICE_DESKTOP: &str = r#"<rect x="2.5" y="3.5" width="19" height="13" rx="2" stroke="currentColor" stroke-width="1.75"/><path d="M8.5 20.5h7M12 16.5v4" stroke="currentColor" stroke-linecap="round" stroke-width="1.75"/>"#;
const SVG_DEVICE_AUTOFIT: &str = r#"<rect x="2.5" y="4" width="19" height="16" rx="2.2" stroke="currentColor" stroke-width="1.7"/><path d="M6.5 10.5V7.5h3M17.5 10.5V7.5h-3M6.5 13.5v3h3M17.5 13.5v3h-3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.65"/>"#;
const SVG_DEVICE_FLUID: &str = r#"<rect x="2.5" y="4" width="15.5" height="11.5" rx="1.8" stroke="currentColor" stroke-width="1.7"/><path d="M7.5 19h5.5M10.25 15.5V19" stroke="currentColor" stroke-linecap="round" stroke-width="1.7"/><rect x="15.5" y="9" width="6" height="10.5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.6"/>"#;
const SVG_ROTATE_DEVICE: &str = r#"<path d="M16.5 4.5h3v3M19.2 4.8A8.5 8.5 0 1 0 20.5 12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserViewportPreset {
    /// Content-aware 100% full-content scaling: keeps responsive apps at crisp 1:1 while scaling
    /// desktop-only or horizontally-overflowing pages proportionally so 100% of content is visible!
    #[default]
    AutoFit,
    /// Forces a 1280px desktop layout viewport scaled 100% edge-to-edge into any narrow split pane.
    Desktop1280,
    /// Native 1:1 CSS pixel viewport (`window.innerWidth == pane_width`) for responsive breakpoint testing.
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
            Self::AutoFit => Self::Desktop1280,
            Self::Desktop1280 => Self::Fluid,
            Self::Fluid => Self::Desktop1440,
            Self::Desktop1440 => Self::Tablet,
            Self::Tablet => Self::Mobile,
            Self::Mobile => Self::AutoFit,
        }
    }

    pub fn base_device_size(self) -> Option<(f32, f32)> {
        match self {
            Self::AutoFit | Self::Desktop1280 | Self::Fluid => None,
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
                let avail_w = (stage_w - 24.).max(80.);
                let avail_h = (stage_h - 54.).max(80.);
                let fit = (avail_w / dev_w).min(avail_h / dev_h).min(1.0);
                let fw = (dev_w * fit).round().max(64.);
                let fh = (dev_h * fit).round().max(64.);
                (Some((fw, fh)), f64::from(fit))
            }
            None => match self {
                Self::AutoFit => {
                    if let Some(req_w) = detected_content_w {
                        let target_w = req_w.clamp(360.0, 1920.0);
                        let sw = stage_w.max(64.);
                        let fit = if sw < target_w {
                            f64::from(sw / target_w)
                        } else {
                            1.0
                        };
                        (None, fit)
                    } else {
                        (None, 1.0)
                    }
                }
                Self::Desktop1280 => {
                    let target_w = detected_content_w
                        .unwrap_or(DEFAULT_DESKTOP_LAYOUT_WIDTH)
                        .max(DEFAULT_DESKTOP_LAYOUT_WIDTH)
                        .clamp(DEFAULT_DESKTOP_LAYOUT_WIDTH, 1920.0);
                    let sw = stage_w.max(64.);
                    let fit = if sw < target_w {
                        f64::from(sw / target_w)
                    } else {
                        1.0
                    };
                    (None, fit)
                }
                Self::Fluid | Self::Desktop1440 | Self::Tablet | Self::Mobile => (None, 1.0),
            },
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::AutoFit => "智能满屏 100%",
            Self::Desktop1280 => "桌面满屏 1280px",
            Self::Fluid => "流式响应 1:1",
            Self::Desktop1440 => "桌面画框 1440×900",
            Self::Tablet => "平板 iPad 820×1180",
            Self::Mobile => "手机 iPhone 390×844",
        }
    }

    pub fn short_zh(self) -> &'static str {
        match self {
            Self::AutoFit => "满屏自适应",
            Self::Desktop1280 => "桌面 1280",
            Self::Fluid => "流式 1:1",
            Self::Desktop1440 => "桌面 1440",
            Self::Tablet => "平板 820",
            Self::Mobile => "手机 390",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::AutoFit => "Auto-Fit 100%",
            Self::Desktop1280 => "Desktop Fit 1280px",
            Self::Fluid => "Fluid 1:1",
            Self::Desktop1440 => "Desktop 1440×900",
            Self::Tablet => "Tablet 820×1180",
            Self::Mobile => "Mobile 390×844",
        }
    }

    pub fn short_en(self) -> &'static str {
        match self {
            Self::AutoFit => "Auto-Fit",
            Self::Desktop1280 => "1280px Fit",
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
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub zoom: f64,
    pub last_fit_scale: f64,
    pub detected_content_width: Option<f32>,
    pub stage_size: Option<(f32, f32)>,
    pub viewport: BrowserViewportPreset,
    pub device_landscape: bool,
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
    pub snapshot: Option<Arc<Image>>,
    pub backing_image: Option<Arc<RenderImage>>,
    pub snapshot_dims: Option<(u32, u32)>,
    pub resize_snap_seq: u64,
    pub last_error_banner: Option<String>,
    pub page_load_failed: bool,
    pub nav_seq: u64,
    pub custom_title_pinned: bool,
    pub opened_by_script: bool,
}

impl BrowserTab {
    fn new(id: u64) -> Self {
        Self {
            id,
            url: String::new(),
            title: String::new(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            zoom: 1.0,
            last_fit_scale: 1.0,
            detected_content_width: None,
            stage_size: None,
            viewport: BrowserViewportPreset::AutoFit,
            device_landscape: false,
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
            snapshot: None,
            backing_image: None,
            snapshot_dims: None,
            resize_snap_seq: 0,
            last_error_banner: None,
            page_load_failed: false,
            nav_seq: 0,
            custom_title_pinned: false,
            opened_by_script: false,
        }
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
                    "note": a.note,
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

pub struct BrowserHost {
    pub tabs: Vec<BrowserTab>,
    pub active_idx: usize,
    next_id: u64,
    pub address_editor: Entity<Editor>,
    pub eval_editor: Entity<Editor>,
    pub annotation_editor: Entity<Editor>,
    pub find_editor: Entity<Editor>,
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
    pub offscreen_capture_active: bool,
    pub recent_urls: Vec<String>,
    pub(crate) event_tx: async_channel::Sender<(u64, WebViewEvent)>,
    pub(crate) snapshot_tx:
        async_channel::Sender<(u64, SnapshotPurpose, Result<CapturedSnapshot, String>)>,
    pub(crate) was_occluded: bool,
    pub(crate) webview_suppressed: bool,
    _subscriptions: Vec<Subscription>,
}

impl BrowserHost {
    pub fn new(window: &mut Window, cx: &mut Context<KarWorkbench>) -> Self {
        let (event_tx, event_rx) = async_channel::unbounded::<(u64, WebViewEvent)>();
        let (snapshot_tx, snapshot_rx) =
            async_channel::bounded::<(u64, SnapshotPurpose, Result<CapturedSnapshot, String>)>(32);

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
                    wb.navigate_active_browser(&raw, win, cx);
                }
                EditEvent::Escape => {
                    if let Some(tab) = wb.browser.active_tab() {
                        let cur = tab.url.clone();
                        ed_ent.update(cx, |ed, cx| ed.set_value(cur, win, cx));
                    }
                    wb.focus_handle.focus(win, cx);
                    cx.notify();
                }
                EditEvent::Changed | EditEvent::Focused | EditEvent::Blurred => {
                    cx.notify();
                }
                EditEvent::Navigate(_) => {}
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
            while let Ok((tab_id, event)) = event_rx.recv().await {
                let Ok(()) = weak.update_in(cx, |wb, window, cx| {
                    wb.handle_browser_webview_event(tab_id, event, window, cx);
                }) else {
                    break;
                };
            }
        })
        .detach();

        cx.spawn_in(window, async move |weak, cx| {
            while let Ok((tab_id, purpose, result)) = snapshot_rx.recv().await {
                let decoded_backing = match &result {
                    Ok(captured) => {
                        let bytes = captured.png_bytes.clone();
                        cx.background_executor()
                            .spawn(async move { decode_png_to_bgra_render_image(&bytes) })
                            .await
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

        Self {
            tabs: vec![BrowserTab::new(1)],
            active_idx: 0,
            next_id: 2,
            address_editor,
            eval_editor,
            annotation_editor,
            find_editor,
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
            offscreen_capture_active: false,
            recent_urls: Vec::new(),
            event_tx,
            snapshot_tx,
            was_occluded: false,
            webview_suppressed: false,
            _subscriptions: vec![sub_addr, sub_eval, sub_ann, sub_find],
        }
    }

    pub fn active_tab(&self) -> Option<&BrowserTab> {
        self.tabs.get(self.active_idx)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut BrowserTab> {
        self.tabs.get_mut(self.active_idx)
    }

    pub fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut BrowserTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn record_recent(&mut self, url: &str) {
        if url.is_empty() || url.starts_with("about:") || url.starts_with("data:") {
            return;
        }
        self.recent_urls.retain(|u| u != url);
        self.recent_urls.insert(0, url.to_owned());
        if self.recent_urls.len() > MAX_RECENT_URLS {
            self.recent_urls.truncate(MAX_RECENT_URLS);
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

fn format_browser_load_error(code: i64, url: &str, raw_msg: &str, zh: bool) -> String {
    let host = compact_url_display(url);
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

impl KarWorkbench {
    /// Hide every live child WebView immediately (called when overlays open, layout collapses,
    /// or non-browser surfaces are active), returning AppKit firstResponder to GPUI if held.
    pub(crate) fn hide_all_browser_webviews(&mut self) {
        for tab in &mut self.browser.tabs {
            if let Some(ref wv) = tab.webview {
                wv.set_visible(false);
            }
            tab.last_visible = false;
        }
    }

    /// Tear down all background WebViews when the user explicitly closes the Browser dock tab,
    /// stopping any active `<video>`/`<audio>` playback, WebSockets, or background timers.
    pub fn teardown_browser_on_dock_close(&mut self) {
        self.browser.full_stage = false;
        self.browser.find_open = false;
        for tab in &mut self.browser.tabs {
            if let Some(ref wv) = tab.webview
                && wv.is_focused()
            {
                wv.focus_parent();
            }
            tab.webview = None;
            tab.last_visible = false;
            tab.loading = false;
            tab.inspect_mode = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.snapshot = None;
            tab.backing_image = None;
            tab.snapshot_dims = None;
        }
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
        if occluded && !self.browser.was_occluded {
            if let Some(tab) = self.browser.active_tab()
                && tab.backing_image.is_none()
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
        if self.detected_dev_ports.is_empty() {
            self.detected_dev_ports = crate::forge_devices_voice::probe_local_dev_ports(&[]);
        }
        cx.notify();
    }

    /// Codex standard `⌘⇧B`: toggle the built-in Browser panel open/closed from anywhere.
    pub fn toggle_browser_dock_tab(&mut self, cx: &mut Context<Self>) {
        if self.main_stage_view == MainStageView::Conversation
            && self.browser_tab_open
            && self.right_surface == RightPaneSurface::Browser
            && self.layout_mode != WorkspaceLayoutMode::ChatFocus
        {
            self.browser.full_stage = false;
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

    pub fn focus_browser_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fallback_url = if let Some(tab) = self.browser.active_tab() {
            if let Some(ref wv) = tab.webview {
                wv.focus_parent();
            }
            (!tab.url.is_empty()).then(|| tab.url.clone())
        } else {
            None
        };
        self.browser.address_editor.update(cx, |ed, cx| {
            if ed.value().trim().is_empty()
                && let Some(u) = fallback_url
            {
                ed.set_value(u, window, cx);
            }
            ed.focus(window, cx);
            ed.select_all(window, cx);
        });
        cx.notify();
    }

    pub fn open_browser_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                tab.page_load_failed = false;
                tab.last_error_banner = None;
                tab.detected_content_width = None;
                if bypass_cache {
                    let _ = wv.reload_bypassing_cache();
                } else {
                    let _ = wv.reload();
                }
                watch_info = Some((tab.id, tab.nav_seq));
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
        }
    }

    pub fn browser_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut watch_info = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && let Some(ref wv) = tab.webview
            && wv.can_go_back()
        {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            let _ = wv.go_back();
            tab.can_go_back = wv.can_go_back();
            tab.can_go_forward = wv.can_go_forward();
            watch_info = Some((tab.id, tab.nav_seq));
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
        }
        cx.notify();
    }

    pub fn browser_go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut watch_info = None;
        if let Some(tab) = self.browser.active_tab_mut()
            && let Some(ref wv) = tab.webview
            && wv.can_go_forward()
        {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            let _ = wv.go_forward();
            tab.can_go_back = wv.can_go_back();
            tab.can_go_forward = wv.can_go_forward();
            watch_info = Some((tab.id, tab.nav_seq));
        }
        if let Some((tid, seq)) = watch_info {
            self.spawn_browser_loading_watchdog(tid, seq, window, cx);
        }
        cx.notify();
    }

    pub fn adjust_browser_zoom(&mut self, delta: Option<f64>, cx: &mut Context<Self>) {
        if let Some(tab) = self.browser.active_tab_mut() {
            let next = match delta {
                Some(d) => ((tab.zoom + d) * 20.0).round() / 20.0,
                None => 1.0,
            }
            .clamp(0.4, 2.5);
            tab.zoom = next;
            let eff = tab.effective_zoom();
            if let Some(ref wv) = tab.webview {
                wv.set_zoom(eff);
            }
        }
        cx.notify();
    }

    /// Smooth continuous multiplicative zoom driven by trackpad two-finger pinch or `⌘`/`Ctrl` + mouse wheel.
    pub fn scale_browser_zoom_by(
        &mut self,
        tab_id: u64,
        factor: f64,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
            let next = (tab.zoom * factor).clamp(0.4, 2.5);
            if (next - tab.zoom).abs() < 0.001 {
                return;
            }
            tab.zoom = next;
            let eff = tab.effective_zoom();
            if let Some(ref wv) = tab.webview {
                wv.set_zoom(eff);
            }
            cx.notify();
        }
    }

    /// Two-finger double-tap smart zoom toggle (`100% <-> 150%`).
    pub fn toggle_browser_smart_zoom(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
            tab.zoom = if (tab.zoom - 1.0).abs() < 0.08 {
                1.5
            } else {
                1.0
            };
            let eff = tab.effective_zoom();
            if let Some(ref wv) = tab.webview {
                wv.set_zoom(eff);
            }
            cx.notify();
        }
    }

    pub fn set_browser_viewport(
        &mut self,
        preset: BrowserViewportPreset,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        if let Some(tab) = self.browser.active_tab_mut() {
            tab.viewport = preset;
            if !matches!(
                preset,
                BrowserViewportPreset::Mobile | BrowserViewportPreset::Tablet
            ) {
                tab.device_landscape = false;
            }
        }
        cx.notify();
    }

    pub fn reset_active_browser_to_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_all_browser_webviews();
        self.browser.find_open = false;
        self.browser.find_current = 0;
        self.browser.find_total = 0;
        if let Some(tab) = self.browser.active_tab_mut() {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.url.clear();
            tab.title.clear();
            tab.custom_title_pinned = false;
            tab.loading = false;
            tab.can_go_back = false;
            tab.can_go_forward = false;
            tab.inspect_mode = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.detected_content_width = None;
            tab.page_load_failed = false;
            tab.last_error_banner = None;
            tab.snapshot = None;
            tab.backing_image = None;
            tab.snapshot_dims = None;
            tab.webview = None;
        }
        self.browser.address_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
            ed.focus(window, cx);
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
        if let Some(tab) = self.browser.active_tab_mut() {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            tab.url = synthetic_url;
            tab.title = title.to_owned();
            tab.custom_title_pinned = !title.trim().is_empty();
            tab.loading = false;
            tab.inspect_mode = false;
            tab.annotations.clear();
            tab.selected_annotation_idx = None;
            tab.detected_content_width = None;
            tab.last_error_banner = None;
            tab.page_load_failed = false;
            tab.snapshot = None;
            tab.backing_image = None;
            tab.snapshot_dims = None;
            if let Some(ref wv) = tab.webview {
                let _ = wv.load_html(&html);
            } else {
                tab.pending_html = Some(html);
            }
        }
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
        self.browser.record_recent(&url);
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
        let mut watch_info = None;
        if let Some(tab) = self.browser.active_tab_mut() {
            tab.nav_seq = tab.nav_seq.wrapping_add(1);
            watch_info = Some((tab.id, tab.nav_seq));
            if tab.url != url {
                tab.snapshot = None;
                tab.backing_image = None;
                tab.snapshot_dims = None;
                tab.annotations.clear();
                tab.selected_annotation_idx = None;
                tab.detected_content_width = None;
                if tab.viewport == BrowserViewportPreset::AutoFit {
                    tab.last_fit_scale = 1.0;
                    let eff = tab.effective_zoom();
                    if let Some(ref wv) = tab.webview {
                        wv.set_zoom(eff);
                    }
                }
            }
            tab.url.clone_from(&url);
            tab.pending_navigation_url = Some(url.clone());
            tab.custom_title_pinned = false;
            tab.pending_html = None;
            tab.loading = true;
            tab.inspect_mode = false;
            tab.last_error_banner = None;
            tab.page_load_failed = false;
            if let Some(ref wv) = tab.webview {
                if let Err(err) = wv.load_url(&url) {
                    tab.loading = false;
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(err);
                } else if focus_webview && !composer_focused && !suppressed {
                    wv.focus();
                }
            }
        }
        // Keep GPUI focus in sync with AppKit `firstResponder`: when `WKWebView` takes focus after
        // submitting an address, blur `address_editor` so clicking the URL later always re-focuses cleanly.
        if focus_webview
            && !composer_focused
            && !suppressed
            && self.browser.address_editor.read(cx).focus.is_focused(window)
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
        self.browser.address_editor.update(cx, |ed, cx| {
            ed.set_value("", window, cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub fn select_browser_subtab(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.browser.tabs.len() {
            return;
        }
        self.hide_all_browser_webviews();
        self.browser.active_idx = idx;
        let url = self.browser.tabs[idx].url.clone();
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
        if let Some(ref wv) = self.browser.tabs[pos].webview {
            if wv.is_focused() {
                wv.focus_parent();
            }
            wv.set_visible(false);
        }
        self.browser.tabs.remove(pos);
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
        self.browser
            .address_editor
            .update(cx, |ed, cx| ed.set_value(url, window, cx));
        cx.notify();
    }

    pub fn toggle_browser_inspect_mode(&mut self, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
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
            if active {
                self.notify_toast(
                    loc.pick(
                        "点选批注已开启：悬停预览组件名与样式，点击任意元素即可添加批注（Esc 取消）",
                        "Annotate mode: hover to inspect React/Vue components & click to pin notes (Esc to cancel)",
                    ),
                    cx,
                );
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

    pub fn prepare_for_offscreen_screenshot(&mut self) {
        self.browser.offscreen_capture_active = true;
        if let Some(tab) = self.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            let tab_id = tab.id;
            let tx = self.browser.snapshot_tx.clone();
            wv.capture_snapshot_png(move |res| {
                let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
            });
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
            let _ = wv.eval_fire_and_forget(&js);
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
            let _ = wv.eval(&wrapped, move |reply| {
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
                let _ = tx.try_send((
                    tab_id,
                    WebViewEvent::Ipc(BrowserIpcEvent::Console {
                        level,
                        message: format!("← {display}"),
                        source: "eval".into(),
                        timestamp_ms: epoch_ms_now(),
                    }),
                ));
            });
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
            "=" | "+" => self.adjust_browser_zoom(Some(0.15), cx),
            "-" if !shift => self.adjust_browser_zoom(Some(-0.15), cx),
            "0" if !shift => self.adjust_browser_zoom(None, cx),
            "f" if !shift => self.open_browser_find_bar(window, cx),
            "t" if !shift => self.new_browser_subtab(window, cx),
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
            "." if !shift => self.set_sidebar_open(!self.sidebar_open, cx),
            "k" if !shift => self.toggle_command_palette(window, cx),
            _ => {}
        }
    }

    fn handle_browser_webview_event(
        &mut self,
        tab_id: u64,
        event: WebViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_active = self.browser.active_tab().is_some_and(|t| t.id == tab_id);
        match event {
            WebViewEvent::Navigated(url) => {
                if !url.is_empty() && !url.starts_with("about:blank") {
                    self.browser.record_recent(&url);
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        if tab.url != url {
                            tab.annotations.clear();
                            tab.selected_annotation_idx = None;
                            tab.detected_content_width = None;
                        }
                        tab.url.clone_from(&url);
                        if let Some(ref wv) = tab.webview {
                            tab.can_go_back = wv.can_go_back();
                            tab.can_go_forward = wv.can_go_forward();
                        }
                    }
                    if is_active && !self.is_browser_address_effectively_focused(window, cx) {
                        self.browser
                            .address_editor
                            .update(cx, |ed, cx| ed.set_value(url, window, cx));
                    }
                }
            }
            WebViewEvent::TitleChanged(title) => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if !title.trim().is_empty() {
                        tab.custom_title_pinned = false;
                        tab.title = title;
                    } else if !tab.custom_title_pinned {
                        tab.title.clear();
                    }
                    if let Some(ref wv) = tab.webview {
                        tab.can_go_back = wv.can_go_back();
                        tab.can_go_forward = wv.can_go_forward();
                    }
                }
            }
            WebViewEvent::LoadStarted(url) => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.loading = true;
                    tab.inspect_mode = false;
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
                    self.browser
                        .address_editor
                        .update(cx, |ed, cx| ed.set_value(url, window, cx));
                }
            }
            WebViewEvent::LoadFinished(url) => {
                let tx = self.browser.snapshot_tx.clone();
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.pending_navigation_url = None;
                    tab.loading = false;
                    tab.page_load_failed = false;
                    if !url.is_empty() && !url.starts_with("about:blank") {
                        tab.url.clone_from(&url);
                    }
                    tab.sync_pins_to_webview();
                    if let Some(ref wv) = tab.webview {
                        tab.can_go_back = wv.can_go_back();
                        tab.can_go_forward = wv.can_go_forward();
                        wv.capture_snapshot_png_fast_backing(move |res| {
                            let _ = tx.try_send((tab_id, SnapshotPurpose::CacheOnly, res));
                        });
                    }
                }
                if is_active
                    && !url.is_empty()
                    && !url.starts_with("about:blank")
                    && !self.is_browser_address_effectively_focused(window, cx)
                {
                    self.browser
                        .address_editor
                        .update(cx, |ed, cx| ed.set_value(url, window, cx));
                }
            }
            WebViewEvent::HistoryStateChanged {
                url,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.pending_navigation_url = None;
                    tab.can_go_back = can_go_back;
                    tab.can_go_forward = can_go_forward;
                    if !url.is_empty() && !url.starts_with("about:blank") {
                        tab.url.clone_from(&url);
                    }
                }
                if is_active
                    && !url.is_empty()
                    && !url.starts_with("about:blank")
                    && !self.is_browser_address_effectively_focused(window, cx)
                {
                    self.browser
                        .address_editor
                        .update(cx, |ed, cx| ed.set_value(url, window, cx));
                }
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
                    tab.inspect_mode = false;
                    tab.page_load_failed = true;
                    tab.last_error_banner = Some(friendly.clone());
                    if let Some(ref wv) = tab.webview {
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
            }
            WebViewEvent::CloseRequested => {
                if self.browser.tabs.len() > 1 {
                    self.close_browser_subtab(tab_id, window, cx);
                } else if is_active {
                    self.reset_active_browser_to_home(window, cx);
                }
            }
            WebViewEvent::DownloadStarted { url: _, file_name } => {
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    if let Some(ref wv) = tab.webview
                        && !wv.is_loading()
                    {
                        tab.loading = false;
                    }
                }
                let msg = match self.ui_locale {
                    crate::ui_primitives::UiLocale::Zh => format!("正在下载：{file_name}"),
                    crate::ui_primitives::UiLocale::En => format!("Downloading {file_name}…"),
                };
                self.notify_toast(msg, cx);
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
            }
            WebViewEvent::ZoomBy(factor) => {
                self.scale_browser_zoom_by(tab_id, factor, cx);
                return;
            }
            WebViewEvent::ZoomToggleSmart => {
                self.toggle_browser_smart_zoom(tab_id, cx);
                return;
            }
            WebViewEvent::Ipc(ipc) => match ipc {
                BrowserIpcEvent::State {
                    url,
                    title,
                    ready_state,
                    can_go_back: _,
                    can_go_forward: _,
                    content_width,
                    inner_width: _,
                } => {
                    let snap_tx = self.browser.snapshot_tx.clone();
                    let mut stale_unloading_ipc = false;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        // Guard against timers/observers in the previous document firing while
                        // a provisional cross-origin navigation (`pending_navigation_url`) has not yet committed!
                        if let Some(ref pending) = tab.pending_navigation_url
                            && !url.is_empty()
                            && url != *pending
                        {
                            stale_unloading_ipc = true;
                        } else {
                            if !url.is_empty() && !url.starts_with("about:blank") {
                                tab.url.clone_from(&url);
                            }
                            if !title.is_empty() {
                                tab.custom_title_pinned = false;
                                tab.title = title;
                            }
                            let mut fit_changed = false;
                            if content_width > 0 {
                                let cw = (content_width as f32).clamp(360.0, 1920.0);
                                if tab.detected_content_width.is_none_or(|prev| cw > prev + 4.0) {
                                    tab.detected_content_width = Some(cw);
                                    if tab.viewport.base_device_size().is_none()
                                        && tab.last_bounds.width > 4.0
                                    {
                                        let (_, new_fit) = tab.viewport.compute_fit_layout(
                                            tab.last_bounds.width,
                                            tab.last_bounds.height,
                                            tab.detected_content_width,
                                            tab.device_landscape,
                                        );
                                        tab.last_fit_scale = new_fit;
                                        fit_changed = true;
                                    }
                                }
                            }
                            let dom_ready =
                                matches!(ready_state.as_str(), "interactive" | "complete");
                            if dom_ready {
                                tab.loading = false;
                                tab.page_load_failed = false;
                            }
                            let eff = tab.effective_zoom();
                            let need_warm_snap = dom_ready && (tab.snapshot.is_none() || fit_changed);
                            if let Some(ref wv) = tab.webview {
                                if fit_changed {
                                    wv.set_zoom(eff);
                                }
                                tab.can_go_back = wv.can_go_back();
                                tab.can_go_forward = wv.can_go_forward();
                                if need_warm_snap {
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
                    if !stale_unloading_ipc
                        && is_active
                        && !url.is_empty()
                        && !url.starts_with("about:blank")
                        && !self.is_browser_address_effectively_focused(window, cx)
                    {
                        self.browser
                            .address_editor
                            .update(cx, |ed, cx| ed.set_value(url, window, cx));
                    }
                }
                BrowserIpcEvent::ZoomBy { factor } => {
                    self.scale_browser_zoom_by(tab_id, factor, cx);
                    return;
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
                }
                BrowserIpcEvent::FindResult {
                    query: _,
                    current,
                    total,
                } => {
                    if is_active {
                        self.browser.find_current = current;
                        self.browser.find_total = total;
                    }
                }
                BrowserIpcEvent::Shortcut {
                    key,
                    shift,
                    alt: _,
                } => {
                    if is_active {
                        self.handle_browser_shortcut(&key, shift, window, cx);
                    }
                }
                BrowserIpcEvent::InspectCancelled => {
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.inspect_mode = false;
                    }
                }
                BrowserIpcEvent::CloseRequested => {
                    let script_opened = self
                        .browser
                        .tab_by_id_mut(tab_id)
                        .is_some_and(|t| t.opened_by_script);
                    if script_opened && self.browser.tabs.len() > 1 {
                        self.close_browser_subtab(tab_id, window, cx);
                    }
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
                    let mut pin_num = 1usize;
                    let mut total_pins = 0usize;
                    if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                        tab.inspect_mode = false;
                        if let Some(ref wv) = tab.webview {
                            wv.focus_parent();
                        }
                        if let Some(existing_idx) =
                            tab.annotations.iter().position(|a| a.selector == selector)
                        {
                            tab.selected_annotation_idx = Some(existing_idx);
                            selected_note.clone_from(&tab.annotations[existing_idx].note);
                            pin_num = tab.annotations[existing_idx].index;
                        } else {
                            if tab.annotations.len() >= MAX_ANNOTATIONS_PER_TAB {
                                tab.annotations.remove(0);
                            }
                            let idx = tab.annotations.len() + 1;
                            pin_num = idx;
                            tab.annotations.push(BrowserAnnotation {
                                index: idx,
                                url,
                                page_title: title,
                                selector,
                                tag_name: tag_name.clone(),
                                component_name: component_name.clone(),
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
                        total_pins = tab.annotations.len();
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
                        if total_pins <= 1 {
                            self.reveal_chat_composer(window, cx);
                            self.composer_editor
                                .update(cx, |ed, cx| ed.focus(window, cx));
                        } else {
                            self.browser
                                .annotation_editor
                                .update(cx, |ed, cx| ed.focus(window, cx));
                        }
                    }
                    let comp_suffix = if component_name.is_empty() {
                        String::new()
                    } else {
                        format!(" ({component_name})")
                    };
                    let msg = match self.ui_locale {
                        crate::ui_primitives::UiLocale::Zh => {
                            format!("已添加网页标注 #{pin_num} <{tag_name}>{comp_suffix} — 可输入批注或继续点选多处")
                        }
                        crate::ui_primitives::UiLocale::En => {
                            format!("Pinned #{pin_num} <{tag_name}>{comp_suffix} — add a note or pick more elements")
                        }
                    };
                    self.notify_toast(msg, cx);
                }
            },
        }
        cx.notify();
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
                let img = Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    captured.png_bytes.clone(),
                ));
                if let Some(tab) = self.browser.tab_by_id_mut(tab_id) {
                    tab.snapshot = Some(img);
                    if let Some(backing) = decoded_backing {
                        tab.backing_image = Some(backing);
                    }
                    tab.snapshot_dims = Some((captured.width, captured.height));
                    if !matches!(purpose, SnapshotPurpose::CacheOnly)
                        && let Some(ref wv) = tab.webview
                    {
                        wv.focus_parent();
                    }
                }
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
        cx.notify();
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
                    "页面视口与自适应显示（默认 100% 完整内容）",
                    "Viewport & Adaptive Scaling",
                ),
                s,
            )
            .into_any_element(),
        ];

        for (preset, id, svg) in [
            (
                BrowserViewportPreset::AutoFit,
                "vp-autofit",
                SVG_DEVICE_AUTOFIT,
            ),
            (
                BrowserViewportPreset::Desktop1280,
                "vp-desktop-1280",
                SVG_DEVICE_DESKTOP,
            ),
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
                        tab.device_landscape = !tab.device_landscape;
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
                loc.pick("重置为 100% 满屏显示", "Reset to 100% Fit"),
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
                wb.browser.full_stage = !wb.browser.full_stage;
                cx.notify();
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
        let pane_dragging = self.is_pane_dragging();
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

        let tab_count = self.browser.tabs.len();
        let active_tab_id = self.browser.tabs[active_idx].id;
        let active_url = self.browser.tabs[active_idx].url.clone();
        let active_loading = self.browser.tabs[active_idx].loading;
        let can_back = self.browser.tabs[active_idx].can_go_back;
        let can_fwd = self.browser.tabs[active_idx].can_go_forward;
        let inspect_on = self.browser.tabs[active_idx].inspect_mode;
        let viewport = self.browser.tabs[active_idx].viewport;
        let device_landscape = self.browser.tabs[active_idx].device_landscape;
        let zoom = self.browser.tabs[active_idx].zoom;
        let last_fit_scale = self.browser.tabs[active_idx].last_fit_scale;
        let detected_content_w = self.browser.tabs[active_idx].detected_content_width;
        let known_stage = self.browser.tabs[active_idx].stage_size;
        let annotations = self.browser.tabs[active_idx].annotations.clone();
        let selected_ann_idx = self.browser.tabs[active_idx].selected_annotation_idx;
        let err_cnt = self.browser.tabs[active_idx].error_count;
        let warn_cnt = self.browser.tabs[active_idx].warn_count;
        let fail_net_cnt = self.browser.tabs[active_idx].failed_network_count;
        let err_banner = self.browser.tabs[active_idx].last_error_banner.clone();
        let active_failed = self.browser.tabs[active_idx].page_load_failed;
        let cached_backing = self.browser.tabs[active_idx].backing_image.clone();
        let cached_snapshot = self.browser.tabs[active_idx].snapshot.clone();
        let has_live_page = !active_url.is_empty();
        let compact_toolbar = pane_w < 700.;

        // ── 1. Always-Visible Uniform-Width Tab Strip (open by default even with 1 tab) ─
        let subtab_strip = {
            let avail_w = (pane_w - 52.).max(140.);
            let gap_total = 4.0 * (tab_count.saturating_sub(1) as f32);
            let uniform_tab_w = ((avail_w - gap_total) / (tab_count as f32))
                .clamp(116., 184.)
                .floor();
            let sensor = pro_selection_sensor();
            let selected_key = SharedString::from(format!("browser-subtab-{active_tab_id}"));
            let mut row = div()
                .id("browser-subtabs-scroll")
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .relative()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(pro_pill_indicator(
                    "browser-subtabs-pill",
                    selected_key,
                    sensor.clone(),
                    R_SM,
                    s.card,
                    Some(s.line_soft),
                    true,
                ));

            let idle_tab_fill = pro_mix_color(s.tray, s.card, if s.dark { 0.46 } else { 0.52 });
            let hover_tab_fill = pro_mix_color(s.tray, s.card, 0.82);

            for (idx, t) in self.browser.tabs.iter().enumerate() {
                let selected = idx == active_idx;
                let tid = t.id;
                let title = t.display_title(zh);
                let loading = t.loading;
                let show_close = tab_count > 1 || !t.url.is_empty();
                let group_name = SharedString::from(format!("browser-subtab-grp-{tid}"));
                let icon_el = if loading {
                    spinner(11., s.pro.accent_info, window, cx).into_any_element()
                } else {
                    pro_icon(ProIcon::Globe, 12., if selected { s.ink } else { s.muted })
                };
                let close_btn = close_button(
                    SharedString::from(format!("browser-subtab-close-{tid}")),
                    format!("{} {title}", loc.pick("关闭", "Close")),
                    s,
                )
                .size(px(18.))
                .tip_above(loc.pick("关闭标签页", "Close tab"))
                .on_press(cx, move |wb, win, cx| {
                    wb.close_browser_subtab(tid, win, cx);
                });

                row = row.child(
                    div()
                        .w(px(uniform_tab_w))
                        .h(px(26.))
                        .flex_none()
                        .relative()
                        .flex()
                        .items_center()
                        .group(group_name.clone())
                        .when(selected, |d| d.child(pro_mark_selected(&sensor)))
                        .child(
                            Tactile::ghost(("browser-subtab-btn", tid as usize), s)
                                .fills(
                                    if selected {
                                        gpui::transparent_black()
                                    } else {
                                        idle_tab_fill
                                    },
                                    if selected {
                                        gpui::transparent_black()
                                    } else {
                                        hover_tab_fill
                                    },
                                )
                                .w_full()
                                .h_full()
                                .pl(px(8.))
                                .pr(px(if show_close { 24. } else { 8. }))
                                .radius(R_SM)
                                .gap(px(5.))
                                .ink(if selected { s.ink } else { s.muted }, s.ink)
                                .child(div().flex_none().child(icon_el))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_left()
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(if selected {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(title),
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    wb.select_browser_subtab(idx, win, cx);
                                }),
                        )
                        .when(show_close, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(4.))
                                    .top(px(4.))
                                    .when(!selected, |st_div| {
                                        st_div
                                            .opacity(0.)
                                            .group_hover(group_name, |st| st.opacity(1.))
                                    })
                                    .child(close_btn),
                            )
                        }),
                );
            }

            div()
                .h(px(34.))
                .px(px(8.))
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.tray)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(row)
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
        let is_https = active_url.starts_with("https://");
        let is_file = active_url.starts_with("file://");
        let show_go_btn = addr_focused && !addr_val.is_empty() && addr_val != active_url;

        let omnibox_bg = pro_mix_color(
            if s.dark { s.soft } else { s.tray },
            s.card,
            addr_focus_t,
        );
        let omnibox_border = pro_mix_color(
            s.line_soft,
            s.pro.accent_info.opacity(0.85),
            addr_focus_t,
        );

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
                            clear_ent.update(cx, |ed, cx| {
                                ed.set_value("", win, cx);
                                ed.focus(win, cx);
                            });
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
            })
            .when(has_live_page && !show_go_btn && !addr_focused, |bar| {
                let copy_url = active_url.clone();
                bar.child(
                    Tactile::ghost("browser-copy-url", s)
                        .size(px(20.))
                        .justify_center()
                        .tip_above(loc.pick("复制网址", "Copy URL"))
                        .child(pro_icon(ProIcon::Copy, 11.5, s.muted))
                        .on_press(cx, move |wb, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                            wb.notify_toast(loc.pick("已复制网址", "URL copied"), cx);
                        }),
                )
            });

        let omnibox = div()
            .id("browser-omnibox")
            .flex_1()
            .min_w(px(108.))
            .h(px(30.))
            .px(px(10.))
            .rounded(px(R_CTRL))
            .bg(omnibox_bg)
            .border_1()
            .border_color(omnibox_border)
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, win, cx| {
                    if !addr_focused {
                        wb.focus_browser_address_bar(win, cx);
                    } else {
                        wb.blur_active_browser_webview();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(if is_local_url {
                div()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(s.pro.green_soft)
                    .font_family(mono_font(cx))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.pro.green_ink)
                    .child("LOCAL")
                    .into_any_element()
            } else if is_file {
                div()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(s.pro.accent_info.opacity(0.14))
                    .font_family(mono_font(cx))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(s.pro.accent_info)
                    .child("FILE")
                    .into_any_element()
            } else {
                pro_icon(
                    if addr_focused {
                        ProIcon::Search
                    } else if is_https {
                        ProIcon::Check
                    } else {
                        ProIcon::Globe
                    },
                    12.5,
                    if is_https { s.pro.green_ink } else { s.muted },
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(20.))
                    .overflow_hidden()
                    .child(
                        div()
                            .size_full()
                            .when(!addr_focused && has_live_page, |d| d.opacity(0.))
                            .child(self.browser.address_editor.clone()),
                    )
                    .when(!addr_focused, |slot| {
                        // First click on an unfocused address bar cleanly reclaims AppKit
                        // `firstResponder` from `WKWebView`, focuses `address_editor`, selects the
                        // entire URL (like Chrome/Safari), and stops root `track_focus` bubbling!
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
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .text_color(s.ink)
                                            .child(compact_url_display(&active_url)),
                                    )
                                }),
                        )
                    }),
            )
            .child(omnibox_actions);

        let ann_count = annotations.len();
        let inspect_active_or_has_pins = inspect_on || ann_count > 0;
        let inspect_color = if inspect_active_or_has_pins {
            s.pro.accent_info
        } else {
            s.text
        };
        let inspect_btn = Tactile::ghost("browser-inspect-btn", s)
            .h(px(CTRL_SM_H))
            .px(px(if compact_toolbar { 6. } else { 8. }))
            .radius(R_CTRL)
            .gap(px(4.))
            .lit(inspect_on)
            .disabled(!has_live_page)
            .tip_above(loc.pick("点选批注网页元素", "Inspect & annotate elements"))
            .child(pro_symbol(
                "0 0 24 24",
                SVG_CROSSHAIR_PICKER,
                14.,
                inspect_color,
            ))
            .when(!compact_toolbar, |b| {
                b.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(inspect_color)
                        .child(loc.pick("点选批注", "Annotate")),
                )
            })
            .when(ann_count > 0, |b| {
                b.child(
                    div()
                        .px(px(4.5))
                        .py(px(0.5))
                        .rounded(px(R_PILL))
                        .bg(s.pro.accent_info.opacity(0.14))
                        .font_features(tnum_features())
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(s.pro.accent_info)
                        .child(ann_count.to_string()),
                )
            })
            .on_press(cx, |wb, _, cx| wb.toggle_browser_inspect_mode(cx));

        let shot_btn = Tactile::ghost("browser-capture-shot-btn", s)
            .size(px(CTRL_SM_H))
            .justify_center()
            .radius(R_CTRL)
            .disabled(!has_live_page)
            .tip_above(loc.pick("截图添加到对话", "Attach page screenshot"))
            .child(pro_symbol("0 0 24 24", SVG_CAMERA_SHOT, 14., s.text))
            .on_press(cx, |wb, _, cx| wb.capture_browser_to_chat(cx));

        let vp_svg = match viewport {
            BrowserViewportPreset::AutoFit => SVG_DEVICE_AUTOFIT,
            BrowserViewportPreset::Desktop1280 | BrowserViewportPreset::Desktop1440 => {
                SVG_DEVICE_DESKTOP
            }
            BrowserViewportPreset::Fluid => SVG_DEVICE_FLUID,
            BrowserViewportPreset::Tablet => SVG_DEVICE_TABLET,
            BrowserViewportPreset::Mobile => SVG_DEVICE_MOBILE,
        };
        let vp_custom = viewport != BrowserViewportPreset::AutoFit || (zoom - 1.0).abs() > 0.01;
        let vp_color = if vp_custom {
            s.pro.accent_info
        } else {
            s.text
        };
        let vp_label = if (zoom - 1.0).abs() > 0.01 {
            format!("{}%", (zoom * 100.0).round() as i32)
        } else if zh {
            viewport.short_zh().to_owned()
        } else {
            viewport.short_en().to_owned()
        };
        let viewport_menu = menu_host(
            Tactile::ghost("browser-viewport-btn", s)
                .h(px(CTRL_SM_H))
                .px(px(6.5))
                .radius(R_CTRL)
                .gap(px(4.))
                .lit(self.open_menu == Some(Menu::BrowserViewport) || vp_custom)
                .tip_above(loc.pick("视口与缩放", "Viewport & Zoom"))
                .child(pro_symbol("0 0 24 24", vp_svg, 13.5, vp_color))
                .when(!compact_toolbar || vp_custom, |b| {
                    b.child(
                        div()
                            .font_features(tnum_features())
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(vp_color)
                            .child(vp_label),
                    )
                })
                .on_press(cx, |wb, _, cx| wb.toggle_menu(Menu::BrowserViewport, cx)),
            self.render_browser_viewport_menu(
                viewport,
                device_landscape,
                zoom,
                last_fit_scale,
                s,
                cx,
            ),
        );

        let total_alerts = err_cnt + fail_net_cnt;
        let console_open = self.browser.console_open;
        let console_btn = Tactile::ghost("browser-console-toggle", s)
            .h(px(CTRL_SM_H))
            .px(px(6.))
            .radius(R_CTRL)
            .gap(px(4.))
            .lit(console_open)
            .tip_above(loc.pick("控制台与网络", "Console & Network"))
            .child(pro_icon(
                ProIcon::Terminal,
                13.,
                if total_alerts > 0 {
                    s.pro.red_ink
                } else if warn_cnt > 0 {
                    s.pro.amber_ink
                } else {
                    s.muted
                },
            ))
            .when(total_alerts > 0, |b| {
                b.child(
                    div()
                        .px(px(4.5))
                        .py(px(0.5))
                        .rounded(px(R_PILL))
                        .bg(s.pro.red_soft)
                        .font_features(tnum_features())
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(s.pro.red_ink)
                        .child(total_alerts.to_string()),
                )
            })
            .on_press(cx, |wb, _, cx| {
                wb.browser.console_open = !wb.browser.console_open;
                cx.notify();
            });

        let more_menu = menu_host(
            icon_button_sm(
                "browser-more-btn",
                ProIcon::MoreHorizontal,
                loc.pick("更多操作", "More actions"),
                s,
            )
            .tip_above(loc.pick("更多操作", "More actions"))
            .lit(self.open_menu == Some(Menu::BrowserMore))
            .on_press(cx, |wb, _, cx| wb.toggle_menu(Menu::BrowserMore, cx)),
            self.render_browser_more_menu(has_live_page, &active_url, s, cx),
        );

        let toolbar = div()
            .h(px(40.))
            .px(px(8.))
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.surface)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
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
            .child(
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
            .child(if active_loading {
                Tactile::ghost("browser-loading-spin", s)
                    .size(px(CTRL_SM_H))
                    .justify_center()
                    .tip_above(loc.pick("停止加载", "Stop loading"))
                    .child(spinner(13., s.pro.accent_info, window, cx))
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
            .when(has_live_page, |bar| {
                bar.child(
                    icon_button_sm(
                        "browser-home",
                        ProIcon::Home,
                        loc.pick("起始页", "Start page"),
                        s,
                    )
                    .tip_above(loc.pick("起始页", "Start page"))
                    .on_press(cx, |wb, win, cx| wb.reset_active_browser_to_home(win, cx)),
                )
            })
            .child(omnibox)
            .child(inspect_btn)
            .child(shot_btn)
            .child(viewport_menu)
            .child(console_btn)
            .child(more_menu);

        // ── 2c. In-Page Find Bar (`⌘F`, smooth spring disclosure) ──────────────
        let show_find_bar = self.browser.find_open && has_live_page;
        let find_bar = show_find_bar.then(|| {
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
                .child(pro_icon(ProIcon::Search, 12.5, s.muted))
                .child(
                    div()
                        .flex_1()
                        .max_w(px(280.))
                        .h(px(25.))
                        .px(px(8.))
                        .rounded(px(R_SM))
                        .bg(if s.dark { s.soft } else { s.tray })
                        .flex()
                        .items_center()
                        .cursor_text()
                        .on_mouse_down(MouseButton::Left, {
                            let find_ent = find_ent.clone();
                            move |_, win, cx| {
                                find_ent.update(cx, |ed, cx| ed.focus(win, cx));
                            }
                        })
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
        });
        let find_bar_fold = if live_native_wv {
            find_bar.unwrap_or_else(|| div().into_any_element())
        } else {
            pro_fold(
                "browser-find-bar-fold",
                show_find_bar,
                35.,
                0.,
                move || find_bar.unwrap_or_else(|| div().into_any_element()),
            )
            .into_any_element()
        };

        // ── 3. Kwork Monochrome Visual Element Annotation Workbench ───────────
        let show_annotate = inspect_on || !annotations.is_empty();
        let annotation_workbench = show_annotate.then(|| {
            let mut inner = div()
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .py(px(7.))
                .flex()
                .flex_col()
                .gap(px(6.));

            let top_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(pro_symbol(
                            "0 0 24 24",
                            SVG_CROSSHAIR_PICKER,
                            13.5,
                            s.pro.accent_info,
                        ))
                        .child(
                            div()
                                .truncate()
                                .font_features(tnum_features())
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(if inspect_on && annotations.is_empty() {
                                    loc.pick(
                                        "悬停预览组件，点击任意元素添加批注（Esc 退出）",
                                        "Hover to inspect & click an element to annotate (Esc to exit)",
                                    )
                                    .to_owned()
                                } else if inspect_on {
                                    loc.pick(
                                        "继续点击网页中的下一处元素…",
                                        "Click another element on the page…",
                                    )
                                    .to_owned()
                                } else if zh {
                                    format!("已标注 {} 处元素", annotations.len())
                                } else {
                                    format!("{} pinned", annotations.len())
                                }),
                        )
                        .when(!inspect_on && annotations.len() < MAX_ANNOTATIONS_PER_TAB, |r| {
                            r.child(
                                Tactile::ghost("browser-ann-pick-more", s)
                                    .h(px(24.))
                                    .px(px(7.))
                                    .radius(R_SM)
                                    .gap(px(3.))
                                    .text_size(s.font_size(FS_META))
                                    .ink(s.muted, s.ink)
                                    .child(pro_icon(ProIcon::Plus, 11., s.muted))
                                    .child(loc.pick("继续点选", "Add pin"))
                                    .on_press(cx, |wb, _, cx| wb.toggle_browser_inspect_mode(cx)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(!annotations.is_empty(), |r| {
                            r.child(
                                soft_button_sm(
                                    "browser-ann-attach-chat",
                                    loc.pick("填入对话", "To draft"),
                                    s,
                                )
                                .on_press(cx, |wb, win, cx| {
                                    wb.send_browser_annotations_to_chat(false, win, cx);
                                }),
                            )
                            .child(
                                primary_button_sm(
                                    "browser-ann-submit-now",
                                    loc.pick("发送修改", "Ask AI"),
                                    s,
                                )
                                .child(pro_icon(ProIcon::ArrowRight, 11., s.on_primary))
                                .on_press(cx, |wb, win, cx| {
                                    wb.send_browser_annotations_to_chat(true, win, cx);
                                }),
                            )
                        })
                        .child(
                            icon_button_sm(
                                "browser-ann-dismiss",
                                ProIcon::Close,
                                if inspect_on && annotations.is_empty() {
                                    loc.pick("退出点选模式 (Esc)", "Exit inspect mode")
                                } else {
                                    loc.pick("清空全部标注并关闭", "Clear all annotations")
                                },
                                s,
                            )
                            .on_press(cx, |wb, win, cx| {
                                if let Some(tab) = wb.browser.active_tab_mut() {
                                    tab.inspect_mode = false;
                                    if let Some(ref wv) = tab.webview {
                                        wv.set_inspect_mode(false);
                                    }
                                    tab.clear_annotations();
                                }
                                if wb
                                    .pinned_target
                                    .as_ref()
                                    .is_some_and(SelectionTarget::is_web)
                                {
                                    wb.pinned_target = None;
                                }
                                wb.browser
                                    .annotation_editor
                                    .update(cx, |ed, cx| ed.set_value("", win, cx));
                                cx.notify();
                            }),
                        ),
                );
            inner = inner.child(top_row);

            if !annotations.is_empty() {
                let mut chips_row = div()
                    .id("browser-ann-chips-scroll")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .overflow_x_scroll();
                for (ix, ann) in annotations.iter().enumerate() {
                    let is_sel = selected_ann_idx == Some(ix);
                    let has_note = !ann.note.trim().is_empty();
                    let note_to_load = ann.note.clone();
                    let sel_str = ann.selector.clone();
                    let url_str = ann.url.clone();
                    let chip_text = if !ann.component_name.is_empty() {
                        format!("#{} {} · <{}>", ann.index, ann.component_name, ann.tag_name)
                    } else {
                        format!("#{} <{}>", ann.index, ann.tag_name)
                    };
                    let pill_group = SharedString::from(format!("browser-ann-grp-{ix}"));
                    chips_row = chips_row.child(
                        div()
                            .group(pill_group.clone())
                            .h(px(24.))
                            .pl(px(8.))
                            .pr(px(3.))
                            .rounded(px(R_SM))
                            .bg(if is_sel {
                                s.pro.accent_info.opacity(if s.dark { 0.16 } else { 0.10 })
                            } else {
                                s.soft
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Tactile::ghost(("browser-ann-chip", ix), s)
                                    .h(px(20.))
                                    .px(px(2.))
                                    .gap(px(4.))
                                    .font_family(mono_font(cx))
                                    .text_size(px(10.5))
                                    .text_color(if is_sel {
                                        s.pro.accent_info
                                    } else {
                                        s.ink
                                    })
                                    .when(has_note, |b| {
                                        b.child(
                                            div()
                                                .size(px(5.))
                                                .rounded_full()
                                                .bg(s.pro.accent_info),
                                        )
                                    })
                                    .child(
                                        div()
                                            .max_w(px(184.))
                                            .truncate()
                                            .child(chip_text.clone()),
                                    )
                                    .on_press(cx, move |wb, win, cx| {
                                        if let Some(tab) = wb.browser.active_tab_mut() {
                                            tab.selected_annotation_idx = Some(ix);
                                        }
                                        wb.browser.annotation_editor.update(cx, |ed, cx| {
                                            ed.set_value(note_to_load.clone(), win, cx);
                                            ed.focus(win, cx);
                                        });
                                        wb.highlight_selector_in_browser(
                                            &url_str, &sel_str, win, cx,
                                        );
                                    }),
                            )
                            .child(
                                close_button(
                                    SharedString::from(format!("browser-ann-rm-{ix}")),
                                    format!("移除 {chip_text}"),
                                    s,
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    wb.remove_browser_annotation(ix, win, cx);
                                }),
                            ),
                    );
                }
                inner = inner.child(chips_row);

                let ann_ent = self.browser.annotation_editor.clone();
                let sel_num = selected_ann_idx.map_or(1, |i| i + 1);
                let note_input_row = div()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(R_SM))
                    .bg(if s.dark { s.soft } else { s.tray })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                        ann_ent.update(cx, |ed, cx| ed.focus(win, cx));
                    })
                    .child(
                        div()
                            .px(px(5.5))
                            .py(px(1.))
                            .rounded(px(R_PILL))
                            .bg(s.pro.accent_info.opacity(0.14))
                            .font_features(tnum_features())
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(s.pro.accent_info)
                            .child(format!("#{sel_num}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(19.))
                            .child(self.browser.annotation_editor.clone()),
                    );
                inner = inner.child(note_input_row);
            }

            div()
                .w_full()
                .border_b_1()
                .border_color(s.line_soft)
                .bg(s.surface)
                .flex_none()
                .flex()
                .items_stretch()
                .child(div().w(px(2.5)).flex_none().bg(s.pro.accent_info))
                .child(inner)
                .into_any_element()
        });
        let annotate_fold = if live_native_wv {
            annotation_workbench.unwrap_or_else(|| div().into_any_element())
        } else {
            pro_fold(
                "browser-annotate-fold",
                show_annotate,
                88.,
                0.,
                move || annotation_workbench.unwrap_or_else(|| div().into_any_element()),
            )
            .into_any_element()
        };

        let show_err_strip = err_banner.is_some() && !active_failed;
        let error_strip = show_err_strip.then(|| {
            let msg = err_banner.clone().unwrap_or_default();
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
                        .child(msg),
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
        });
        let error_strip_fold = if live_native_wv {
            error_strip.unwrap_or_else(|| div().into_any_element())
        } else {
            pro_fold(
                "browser-error-strip-fold",
                show_err_strip,
                32.,
                0.,
                move || error_strip.unwrap_or_else(|| div().into_any_element()),
            )
            .into_any_element()
        };

        // Smooth animated 2px top progress glider during active page loads
        let accent_bar = s.pro.accent_info;
        let loading_bar = pro_presence(
            "browser-loading-bar-pres",
            active_loading,
            0.14,
            0.22,
            move |amt| {
                BrowserLoadingBar {
                    opacity: amt,
                    color: accent_bar,
                    paused: pane_dragging,
                }
                .into_any_element()
            },
        );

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
        let spring_dt_h = pro_spring_f32(
            "browser-devtools-drawer-h",
            desired_dt_h,
            0.22,
            window,
            cx,
        )
        .max(0.0);
        let dt_open_alpha = pro_spring_f32(
            "browser-devtools-alpha",
            f32::from(self.browser.console_open),
            0.16,
            window,
            cx,
        )
        .clamp(0.35, 1.0);
        // When a native AppKit WKWebView is mounted, commit drawer height atomically so
        // WKWebView resizes once (`0` cross-process WebKit IPC stutter / seam flashes),
        // while animating interior presence; on pure-GPUI pages, spring height smoothly.
        let live_dt_h = if self.browser.dragging_devtools || live_native_wv {
            desired_dt_h
        } else {
            spring_dt_h
        };

        // ── 5. Main Stage: Start Page OR Error Card OR 100%-Fit Live WebView ──
        let stage_area = if !has_live_page {
            pro_view_transition_fill(
                "browser-empty-stage-vtx",
                SharedString::from(format!("start-{active_tab_id}")),
                self.render_browser_start_page(pane_w, s, cx),
            )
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
            let offscreen_backing = self.browser.offscreen_capture_active;
            let user_zoom = zoom;
            let existing_wv = self.browser.tabs[active_idx].webview.clone();

            let win_h = f32::from(window.viewport_size().height);
            let max_avail_h = (win_h - 92. - live_dt_h).max(160.);
            let fallback_h = (win_h - 110. - live_dt_h).max(180.);
            let (est_stage_w, raw_stage_h) =
                known_stage.unwrap_or((pane_w.max(180.), fallback_h));
            let est_stage_h = raw_stage_h.min(max_avail_h);
            let (constrained_box, device_fit_scale) = viewport.compute_fit_layout(
                est_stage_w,
                est_stage_h,
                detected_content_w,
                device_landscape,
            );
            let is_device_frame = constrained_box.is_some();

            let sync_js_zoom = inspect_on || !annotations.is_empty();

            // CRITICAL: Both the occluded snapshot backing (`img`) and the geometry probe (`canvas`)
            // MUST be `.absolute().inset_0()` inside `.relative()`, and pre-decoded BGRA `RenderImage`
            // (`cached_backing`) paints synchronously on Frame 0 so menu opens NEVER flash!
            let webview_slot = div()
                .relative()
                .map(|d| {
                    if let Some((fw, fh)) = constrained_box {
                        d.w(px(fw)).h(px(fh)).bg(s.card)
                    } else {
                        d.size_full().bg(s.card)
                    }
                })
                .when(suppressed || offscreen_backing, |d| {
                    if let Some(backing) = cached_backing {
                        d.child(
                            img(backing)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
                    } else if let Some(snap) = cached_snapshot {
                        d.child(
                            img(snap)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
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
                                    let rect = LogicalRect {
                                        x,
                                        y,
                                        width: w,
                                        height: h,
                                    };
                                    let live_fit_scale = if is_device_frame {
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
                                    let eff_zoom = (live_fit_scale * user_zoom).clamp(0.18, 3.5);

                                    // Fast path (99.99% of frames): atomic frame + visibility + vector `pageZoom`!
                                    if let Some(ref wv) = existing_wv {
                                        wv.sync_viewport(
                                            rect,
                                            !suppressed,
                                            eff_zoom,
                                            sync_js_zoom,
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
                                                tab.last_fit_scale = live_fit_scale;
                                                let resized =
                                                    (tab.last_bounds.width - rect.width).abs()
                                                        > 6.0
                                                        || (tab.last_bounds.height - rect.height)
                                                            .abs()
                                                            > 6.0;
                                                if !hide_now
                                                    && !offscreen_now
                                                    && !dragging_now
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
                                        let Some(tab) = wb.browser.tab_by_id_mut(active_tab_id)
                                        else {
                                            return;
                                        };
                                        if tab.url.is_empty() || tab.page_load_failed {
                                            tab.last_visible = false;
                                            return;
                                        }
                                        if tab.webview.is_none() {
                                            let tid = tab.id;
                                            let show_initially = !hide_now;
                                            let init = WebViewInit {
                                                initial_url: tab
                                                    .pending_html
                                                    .is_none()
                                                    .then(|| tab.url.clone()),
                                                initial_html: tab.pending_html.take(),
                                                bounds: rect,
                                                visible: show_initially,
                                                on_event: Arc::new(move |ev| {
                                                    let _ = tx.try_send((tid, ev));
                                                }),
                                            };
                                            match BrowserWebView::build(win, init) {
                                                Ok(wv) => {
                                                    wv.sync_viewport(
                                                        rect,
                                                        show_initially,
                                                        eff_zoom,
                                                        sync_js_zoom,
                                                    );
                                                    tab.last_fit_scale = live_fit_scale;
                                                    tab.last_bounds = rect;
                                                    tab.last_visible = show_initially;
                                                    tab.webview = Some(Rc::new(wv));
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
                let pct = (device_fit_scale * 100.0).round() as i32;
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
                            .font_family(mono_font(cx))
                            .font_features(tnum_features())
                            .text_size(px(10.5))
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
                                                    tab.device_landscape = !tab.device_landscape;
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
                                    .text_size(px(10.5))
                                    .text_color(s.pro.accent_info)
                                    .tip_above(loc.pick("恢复满屏自适应", "Auto-Fit 100%"))
                                    .child(loc.pick("满屏 ×", "Auto-Fit ×"))
                                    .on_press(cx, |wb, _, cx| {
                                        wb.set_browser_viewport(
                                            BrowserViewportPreset::AutoFit,
                                            cx,
                                        );
                                    }),
                            ),
                    );

                let device_card = div()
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
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(stage_probe)
                    .child(device_card)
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
            .then(|| self.render_browser_devtools_drawer(live_dt_h, dt_open_alpha, s, cx));

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(subtab_strip)
            .child(toolbar)
            .child(find_bar_fold)
            .child(annotate_fold)
            .child(error_strip_fold)
            .child(loading_bar)
            .child(stage_area)
            .when_some(console_drawer, |d, drawer| d.child(drawer))
            .into_any_element()
    }

    fn render_browser_start_page(
        &self,
        pane_w: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let workspace = self.effective_workspace_dir();
        let html_files = discover_workspace_html_files(&workspace, 6);
        let compact_grid = pane_w < 640.;

        // 1. Editorial Hero + Interactive Omnibox Launch Trigger
        let hero_omnibox = Tactile::soft("browser-hero-omnibox-launch", s)
            .fills(s.card, pro_mix_color(s.card, s.ink, 0.035))
            .outlined(s.line_soft, s.line_strong)
            .w_full()
            .h(px(42.))
            .px(px(14.))
            .radius(R_CARD)
            .gap(px(10.))
            .child(pro_icon(ProIcon::Search, 14., s.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(s.font_size(FS_UI))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "输入网址、localhost 端口，或直接搜索网页…",
                        "Enter a URL, localhost port, or search query…",
                    )),
            )
            .child(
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
            .on_press(cx, |wb, win, cx| {
                wb.focus_browser_address_bar(win, cx);
            });

        // 2. Quick Access Responsive Tile Grid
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
        let mut quick_grid = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(10.));
        for (ix, (label, host, site_url)) in sites.into_iter().enumerate() {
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
                    .child(
                        div()
                            .size(px(30.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(s.soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pro_icon(ProIcon::Globe, 14., s.ink)),
                    )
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
                                    .text_size(px(10.))
                                    .text_color(s.muted)
                                    .child(host),
                            ),
                    )
                    .on_press(cx, move |wb, win, cx| {
                        wb.open_url_in_browser(site_url, false, win, cx);
                    }),
            );
        }

        // 3. Local Dev Servers Card
        let has_ports = !self.detected_dev_ports.is_empty();
        let mut ports_section = div()
            .p(px(16.))
            .rounded(px(R_CARD))
            .bg(s.card)
            .border_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().size(px(7.)).rounded_full().bg(if has_ports {
                                s.pro.green
                            } else {
                                s.faint
                            }))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick("本地开发服务", "Local Dev Servers")),
                            )
                            .when(has_ports, |r| {
                                r.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(R_PILL))
                                        .bg(s.pro.green_soft)
                                        .font_features(tnum_features())
                                        .text_size(px(FS_TAG))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.pro.green_ink)
                                        .child(format!("{} 在线", self.detected_dev_ports.len())),
                                )
                            }),
                    )
                    .child(
                        soft_button_sm(
                            "browser-scan-ports",
                            loc.pick("扫描端口", "Scan ports"),
                            s,
                        )
                        .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                        .on_press(cx, |wb, _, cx| {
                            wb.detected_dev_ports =
                                crate::forge_devices_voice::probe_local_dev_ports(&[]);
                            cx.notify();
                        }),
                    ),
            );

        if !has_ports {
            let mut presets = div().flex().flex_wrap().gap(px(6.));
            for port in [3000u16, 5173, 8080, 4173] {
                let url = format!("http://localhost:{port}");
                presets = presets.child(
                    Tactile::soft(("browser-preset-port", port as usize), s)
                        .h(px(28.))
                        .px(px(10.))
                        .radius(R_SM)
                        .font_family(mono_font(cx))
                        .font_features(tnum_features())
                        .text_size(px(FS_META))
                        .text_color(s.ink)
                        .child(format!("localhost:{port}"))
                        .on_press(cx, move |wb, win, cx| {
                            wb.open_url_in_browser(&url, false, win, cx);
                        }),
                );
            }
            ports_section = ports_section.child(presets);
        } else {
            let mut grid = div().flex().flex_wrap().gap(px(8.));
            for &port in &self.detected_dev_ports {
                let url = format!("http://localhost:{port}");
                grid = grid.child(
                    Tactile::soft(("browser-live-port", port as usize), s)
                        .h(px(34.))
                        .px(px(12.))
                        .radius(R_CTRL)
                        .gap(px(7.))
                        .fills(s.pro.green_soft, s.pro.green_soft)
                        .font_family(mono_font(cx))
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.pro.green_ink)
                        .child(div().size(px(6.)).rounded_full().bg(s.pro.green))
                        .child(format!("localhost:{port}"))
                        .child(pro_icon(ProIcon::ArrowRight, 11.5, s.pro.green_ink))
                        .on_press(cx, move |wb, win, cx| {
                            wb.open_url_in_browser(&url, false, win, cx);
                        }),
                );
            }
            ports_section = ports_section.child(grid);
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

        let recent_section = (!self.browser.recent_urls.is_empty()).then(|| {
            let mut card = div()
                .p(px(14.))
                .rounded(px(R_CARD))
                .bg(s.card)
                .border_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .pb(px(2.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.muted)
                        .child(loc.pick("最近访问", "Recent")),
                );
            for (ix, url) in self.browser.recent_urls.iter().take(5).cloned().enumerate() {
                let go = url.clone();
                card = card.child(
                    Tactile::ghost(("browser-recent-url", ix), s)
                        .w_full()
                        .h(px(30.))
                        .px(px(8.))
                        .radius(R_SM)
                        .gap(px(8.))
                        .child(pro_icon(ProIcon::Globe, 12.5, s.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font(cx))
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(compact_url_display(&url)),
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
            .px(px(if compact_grid { 16. } else { 24. }))
            .py(px(26.))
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
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(pro_icon(ProIcon::Globe, 17., s.ink))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(s.ink)
                                            .child(loc.pick("浏览器", "Browser")),
                                    ),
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
                    .child(ports_section)
                    .when_some(html_section, |d, c| d.child(c))
                    .when_some(recent_section, |d, c| d.child(c)),
            )
            .into_any_element()
    }

    fn render_browser_devtools_drawer(
        &self,
        drawer_h: f32,
        open_alpha: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let active_dt = self.browser.devtools_tab;
        let errors_only = self.browser.console_errors_only;
        let net_fails_only = self.browser.network_failures_only;
        let tall = self.browser.console_tall;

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
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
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
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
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
            .border_b_1()
            .border_color(s.line_soft)
            .bg(s.tray)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(dt_tabs)
                    .child(if active_dt == BrowserDevToolsTab::Console {
                        text_button_sm(
                            "browser-console-filter",
                            if errors_only {
                                loc.pick("仅报错/警告", "Errors & warns")
                            } else {
                                loc.pick("全部日志", "All logs")
                            },
                            s,
                        )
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
                                loc.pick("仅失败请求", "Failed only")
                            } else {
                                loc.pick("全部请求", "All requests")
                            },
                            s,
                        )
                        .lit(net_fails_only)
                        .on_press(cx, |wb, _, cx| {
                            wb.browser.network_failures_only = !wb.browser.network_failures_only;
                            cx.notify();
                        })
                        .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(
                        active_dt == BrowserDevToolsTab::Console && (err_cnt > 0 || warn_cnt > 0),
                        |row| {
                            row.child(
                                primary_button_sm(
                                    "browser-send-errors-chat",
                                    loc.pick("发送报错到对话", "Fix in chat"),
                                    s,
                                )
                                .on_press(cx, |wb, win, cx| wb.send_browser_errors_to_chat(win, cx)),
                            )
                        },
                    )
                    .when(
                        active_dt == BrowserDevToolsTab::Network && fail_net_cnt > 0,
                        |row| {
                            row.child(
                                primary_button_sm(
                                    "browser-send-net-chat",
                                    loc.pick("发送失败接口到对话", "Debug in chat"),
                                    s,
                                )
                                .on_press(cx, |wb, win, cx| {
                                    wb.send_browser_network_failures_to_chat(win, cx);
                                }),
                            )
                        },
                    )
                    .child(
                        text_button_sm("browser-devtools-clear", loc.pick("清空", "Clear"), s)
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
                        .on_press(cx, |wb, _, cx| {
                            wb.browser.console_tall = !wb.browser.console_tall;
                            if !wb.browser.console_tall && wb.browser.devtools_height > 260.0 {
                                wb.browser.devtools_height = 204.0;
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
                        .on_press(cx, |wb, _, cx| {
                            wb.browser.console_open = false;
                            cx.notify();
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
                                            .font_weight(FontWeight::BOLD)
                                            .text_size(px(9.))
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
            .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                eval_ent.update(cx, |ed, cx| ed.focus(win, cx));
            })
            .child(
                div()
                    .font_family(mono_font(cx))
                    .text_size(px(11.))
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

#[derive(IntoElement)]
struct BrowserLoadingBar {
    opacity: f32,
    color: Hsla,
    paused: bool,
}

impl RenderOnce for BrowserLoadingBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let reduced = disabled_motion(cx) || self.paused;
        if !reduced && self.opacity > 0.01 {
            window.request_animation_frame();
        }
        let started = window.use_keyed_state("browser-loading-glider-clock", cx, |_, _| {
            std::time::Instant::now()
        });
        let phase = if reduced {
            0.35
        } else {
            let elapsed = started.read(cx).elapsed().as_secs_f32();
            (elapsed / 1.25).fract()
        };
        let eased = pro_ease(phase);
        let color = self.color;
        let alpha = self.opacity.clamp(0., 1.);

        div()
            .h(px(2.))
            .w_full()
            .flex_none()
            .opacity(alpha)
            .bg(color.opacity(0.16))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, win, _| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        if w <= 1.0 || h <= 0.5 {
                            return;
                        }
                        let seg_w = (w * 0.36).max(48.0).min(w);
                        let travel = w + seg_w;
                        let start_x = -seg_w + travel * eased;
                        let x0 = start_x.clamp(0.0, w);
                        let x1 = (start_x + seg_w).clamp(0.0, w);
                        if x1 > x0 + 0.5 {
                            win.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(bounds.origin.x + px(x0), bounds.origin.y),
                                        size(px(x1 - x0), bounds.size.height),
                                    ),
                                    color,
                                )
                                .corner_radii(px(1.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[allow(dead_code)]
const _: f32 = CTRL_H + R_CARD + ICON_SM;

#[cfg(test)]
mod tests {
    use super::{
        BrowserAnnotation, BrowserConsoleItem, BrowserNetworkItem, BrowserTab,
        BrowserViewportPreset, DEFAULT_DESKTOP_LAYOUT_WIDTH, MAX_CONSOLE_ITEMS, MAX_NETWORK_ITEMS,
        compact_url_display,
    };
    use kwrok_webview::ConsoleLevel;

    #[test]
    fn autofit_and_device_viewports_scale_proportionally_to_100_percent_content() {
        // 1. Default AutoFit: responsive page (`None`) stays crisp 1:1, while desktop 1280px page
        //    (`Some(1280.0)`) scales proportionally (`520 / 1280`) so 100% of content is visible!
        let auto = BrowserViewportPreset::default();
        assert_eq!(auto, BrowserViewportPreset::AutoFit);
        let (_, fit_resp) = auto.compute_fit_layout(520.0, 720.0, None, false);
        assert!((fit_resp - 1.0).abs() < 1e-6);

        let (box_opt, fit_narrow) =
            auto.compute_fit_layout(520.0, 720.0, Some(DEFAULT_DESKTOP_LAYOUT_WIDTH), false);
        assert_eq!(box_opt, None);
        assert!((fit_narrow - (520.0 / 1280.0)).abs() < 1e-4);

        // Wide 1600px stage stays crisp 1:1 (`fit == 1.0`) unless page has wider fixed content
        let (_, fit_wide) =
            auto.compute_fit_layout(1600.0, 900.0, Some(DEFAULT_DESKTOP_LAYOUT_WIDTH), false);
        assert!((fit_wide - 1.0).abs() < 1e-6);

        // 1500px wide dashboard inside a 1000px pane scales proportionally `1000 / 1500`
        let (_, fit_wide_table) = auto.compute_fit_layout(1000.0, 800.0, Some(1500.0), false);
        assert!((fit_wide_table - (1000.0 / 1500.0)).abs() < 1e-4);

        // 2. Mobile 390×844 inside a 520×500 stage (e.g. with DevTools open) scales proportionally
        //    so 100% of the 390×844 screen fits without chopping off the bottom!
        let (mob_box, mob_scale) =
            BrowserViewportPreset::Mobile.compute_fit_layout(520.0, 500.0, None, false);
        let (mw, mh) = mob_box.expect("mobile device box");
        assert!(mw <= 520.0 && mh <= 450.0);
        assert!(((mw / mob_scale as f32) - 390.0).abs() < 2.0);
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
}
