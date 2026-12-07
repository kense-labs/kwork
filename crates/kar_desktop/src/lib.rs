//! Pure-Rust GPUI desktop workbench combining KUI components, Kense architectural monochrome,
//! Kar Rust SDK (`ChatStore`/`ChatSession`/`HttpChatFeed`/`ChatReplica`/`serve_mcp_tools`),
//! and Kantor Office editors.

#![forbid(unsafe_code)]

extern crate gpui_kit as gpui;

pub mod agent_space;
mod aster;
pub mod brief;
mod cargo_project;
mod cmake_project;
pub mod client_store;
pub mod coedit;
mod debugger;
mod dotnet_project;
mod engine;
pub mod hardware;
pub mod forge_devices_voice;
pub mod github_auth;
pub mod ide_ast;
pub mod ide_git_merge;
pub mod ide_highlight;
pub mod ide_index;
pub mod ide_keymap;
pub mod ide_layout;
mod ide_language;
mod ide_files;
mod ide_navigation;
pub mod ide_plugin_runtime;
pub mod ide_plugins;
mod ide_refactor;
mod ide_project;
pub mod ide_project_props;
mod launch_profiles;
mod ide_protocol;
mod ide_search;
pub mod ide_theme;
pub mod ide_visual_designer;
pub mod kar_bridge;
mod kremote;
pub mod markdown_doc;
pub mod mcp_office;
pub(crate) mod node_runtime;
mod onboarding_audio;
pub mod office_host;
pub mod prefs;
pub mod pty_terminal;
pub mod qr;
pub mod registry;
pub mod remote_link;
mod remote_web;
mod remote_windows;
mod test_explorer;
pub mod schedules;
pub mod studio_hub;
pub mod types;
pub mod turn_review;
pub mod ui_agent_space;
pub mod ui_agents;
pub mod ui_brief;
pub mod ui_browser;
pub mod ui_chat;
pub mod ui_files_gallery;
pub mod ui_git;
pub mod ui_github_issue;
pub mod ui_github_work;
pub mod ui_handoff_logs;
pub mod ui_inbox_tasks;
pub mod ui_motion;
pub mod ui_office;
mod ui_onboarding;
mod ui_onboarding_film;
pub mod ui_plugins;
pub mod ui_primitives;
pub mod ui_remote;
pub mod ui_schedules;
pub mod ui_settings;
pub mod ui_settings_panels;
pub mod ui_sidebar;
pub mod ui_terminal;
pub mod ui_usage;
pub mod workbench;
pub mod wps_office;

use std::path::PathBuf;

use docs_ui::DocsView;
use gpui::{prelude::*, *};
use kui::{
    ThemeMode,
    components::{
        ai_spark::{AiSpark, SparkStatus, SparkTone},
        badge::{Badge, BadgeTone},
        copy_button::CopyButton,
        input::Input,
        resizable_panels::{Pane, ResizablePanels},
        theme_switch::{ThemeChange, ThemeSwitch},
    },
    foundation::AccentPalette,
    primitives::control::UiLanguage,
};

use crate::ui_primitives::{
    FS_META, FS_READ, FS_UI, LH_UI, R_CARD, StudioPalette, macos_traffic_pad,
    render_kar_brand_lockup, render_office_chip, titlebar_row, ui_font,
};

pub const APP_NAME: &str = "Kwork";

struct SystemCodeFont(SharedString);
impl Global for SystemCodeFont {}

/// Tracks whether the desktop shell follows macOS's system Light/Dark setting or locks
/// AppKit's `NSAppearance` to an explicit Light/Dark choice so `NSVisualEffectView`
/// vibrancy always matches the active UI theme.
#[derive(Clone, Copy, Debug)]
pub struct FollowSystemAppearance(pub bool);
impl Global for FollowSystemAppearance {}

/// Global active IDE theme plugin (defaults to **Atom One Dark**).
#[derive(Clone, Debug)]
pub struct ActiveIdeTheme(pub ide_theme::IdeThemePlugin);
impl Default for ActiveIdeTheme {
    fn default() -> Self {
        Self(ide_theme::atom_one_dark())
    }
}
impl Global for ActiveIdeTheme {}

/// Tracks whether the desktop workbench is currently showing the IDE surface so global
/// `gpui_kit::component::Theme` and `kui::Theme` stay 100% synchronized with `ActiveIdeTheme`
/// (eliminating light-mode gutter/border/caret/popover bleed on dark IDE themes).
#[derive(Clone, Copy, Debug, Default)]
pub struct IdeModeActive(pub bool);
impl Global for IdeModeActive {}

/// Default bundled programming font family (SIL OFL 1.1, registered via `add_fonts`).
pub const BUNDLED_CODE_FONT: &str = "Fira Code";

/// Register bundled open-source **Fira Code** (SIL OFL 1.1) faces so `Fira Code` works
/// immediately as the default IDE & code font on every machine without manual installation.
fn register_bundled_fonts(cx: &App) {
    use std::borrow::Cow;
    let _ = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraCode-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraCode-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraCode-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraCode-Bold.ttf")),
    ]);
}

/// Initialize shared GPUI Kit, Kantor Office editors, and KUI foundation globals.
pub fn init_runtime_ui(cx: &mut App) {
    register_bundled_fonts(cx);
    kantor_ui::set_embedded_host(true);
    kantor_ui::i18n::set_lang(kantor_ui::i18n::Lang::Zh);
    sheets_engine::set_content_translator(kantor_ui::i18n::t);
    slides_engine::display_text::set_display_translator(kantor_ui::i18n::t);
    gpui_kit::init(cx);
    ide_highlight::ensure_grammars_registered();
    kantor_ui::widget_strings::init();
    kantor_ui::find_bar::init(cx);
    sheets_ui::init(cx);
    docs_ui::init(cx);
    slides_ui::init(cx);
    pdf_ui::init(cx);
    kui::init(cx);
    cx.set_global(kui::primitives::field::SingleLineFieldMetrics {
        height: ui_primitives::CTRL_H,
        radius: ui_primitives::R_CTRL,
        text_size: ui_primitives::FS_CONTROL,
        label_size: ui_primitives::FS_META,
    });
    ui_primitives::material::init_window_glass(cx);
    cx.set_global(ui_primitives::ActiveNamedTheme::default());
    cx.set_global(ActiveIdeTheme::default());
    cx.set_global(IdeModeActive::default());
    cx.set_global(ui_primitives::ActiveTypography::default());
    ui_chat::init_project_picker_keys(cx);
    workbench::init_palette_keys(cx);
    workbench::init_source_keys(cx);
    #[cfg(target_os = "macos")]
    cx.set_reduce_motion(
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
    );
    cx.set_global(UiLanguage::Chinese);
    cx.set_global(FollowSystemAppearance(true));
    apply_unified_theme(system_theme(cx.window_appearance()), cx);
}

pub(crate) fn system_theme(appearance: WindowAppearance) -> ThemeMode {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
    }
}

fn apply_ui_language(locale: ui_primitives::UiLocale, cx: &mut App) {
    let (kit, office) = match locale {
        ui_primitives::UiLocale::En => (UiLanguage::English, kantor_ui::i18n::Lang::En),
        ui_primitives::UiLocale::Zh => (UiLanguage::Chinese, kantor_ui::i18n::Lang::Zh),
    };
    cx.set_global(kit);
    kantor_ui::i18n::set_lang(office);
    kantor_ui::widget_strings::sync_locale();
    cx.refresh_windows();
}

/// Apply signature Kwrok monochrome OR any named `kantor_theme` palette + typography across KUI & Kantor.
pub fn apply_unified_theme(mode: ThemeMode, cx: &mut App) {
    let named = cx
        .try_global::<ui_primitives::ActiveNamedTheme>()
        .and_then(|g| g.0.clone());
    apply_palette_and_mode(mode, named, cx);
}

pub fn apply_ide_theme(theme_id: &str, store_dir: &std::path::Path, cx: &mut App) {
    let resolved = ide_theme::resolve_ide_theme(theme_id, store_dir);
    let hl = resolved.to_highlight_theme();
    let in_ide = cx.try_global::<IdeModeActive>().is_some_and(|g| g.0);
    let dark = resolved.dark;
    cx.set_global(ActiveIdeTheme(resolved.clone()));
    if in_ide {
        resolved.apply_to_gpui_theme(cx);
        cx.set_window_appearance(Some(if dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }));
    } else if kui::Theme::global(cx).mode == ThemeMode::Dark {
        gpui_kit::component::Theme::update(cx, |theme| {
            theme.highlight_theme = hl;
        });
    }
    cx.refresh_windows();
}

/// Synchronize global GPUI Kit + KUI runtime theme when entering or leaving IDE mode.
///
/// Entering IDE applies the full `ActiveIdeTheme` (e.g. Atom One Dark) to `gpui_kit::component::Theme`
/// (line numbers, indent guides, caret, selection, popovers, scrollbars) and `WindowAppearance`;
/// returning to Kwork cleanly restores the user's Kwork Light/Dark/Named theme.
pub fn sync_desktop_mode_theme(
    ide_active: bool,
    fallback_mode: ThemeMode,
    prefs: &prefs::DesktopPreferences,
    store_dir: &std::path::Path,
    cx: &mut App,
) {
    cx.set_global(IdeModeActive(ide_active));
    if ide_active {
        // Ensure typography/font overrides are synced first, then layer full IDE theme.
        apply_theme_and_typography(fallback_mode, prefs, cx);
        let resolved = ide_theme::resolve_ide_theme(&prefs.ide_theme_id, store_dir);
        let dark = resolved.dark;
        cx.set_global(ActiveIdeTheme(resolved.clone()));
        resolved.apply_to_gpui_theme(cx);
        cx.set_window_appearance(Some(if dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }));
        cx.refresh_windows();
    } else {
        apply_theme_and_typography(fallback_mode, prefs, cx);
    }
}

pub fn apply_theme_and_typography(
    fallback_mode: ThemeMode,
    prefs: &prefs::DesktopPreferences,
    cx: &mut App,
) {
    cx.set_global(ui_primitives::ActiveTypography {
        ui_delta_px: prefs.ui_font_scale.delta_px(),
        code_font_size: prefs.code_font_size.clamp(11.0, 18.0),
        code_font_family: prefs
            .code_font_family
            .as_deref()
            .and_then(|family| installed_code_font(family, cx)),
    });
    let resolved_palette = prefs
        .named_theme_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|id| {
            let tid = kantor_theme::catalog::ThemeId::parse(id);
            kantor_theme::catalog::resolve(&tid)
        });
    let effective_mode = match &resolved_palette {
        Some(p) => {
            if p.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        }
        None => fallback_mode,
    };
    cx.set_global(ui_primitives::ActiveNamedTheme(resolved_palette.clone()));
    apply_palette_and_mode(effective_mode, resolved_palette, cx);
}

fn installed_code_font(family: &str, cx: &App) -> Option<SharedString> {
    let trimmed = family.trim();
    if trimmed.eq_ignore_ascii_case(BUNDLED_CODE_FONT) {
        return Some(SharedString::from(BUNDLED_CODE_FONT));
    }
    kantor_ui::fonts::installed(cx)
        .iter()
        .find(|name| name.eq_ignore_ascii_case(trimmed))
        .map(|name| SharedString::from(name.clone()))
}

fn apply_palette_and_mode(
    mode: ThemeMode,
    named_palette: Option<kantor_theme::Palette>,
    cx: &mut App,
) {
    {
        let theme = kui::Theme::global_mut(cx);
        theme.set_mode(mode);
        theme.set_accent(AccentPalette::default());
    }

    cx.set_global(ui_primitives::ActiveNamedTheme(named_palette.clone()));
    let shell = ui_primitives::StudioPalette::get(cx);
    {
        let theme = kui::Theme::global_mut(cx);
        let colors = &mut theme.tokens.colors;
        colors.background = shell.surface;
        colors.surface = shell.card;
        colors.surface_muted = shell.soft;
        colors.foreground = shell.ink;
        colors.text_secondary = shell.text;
        colors.text_muted = shell.muted;
        colors.border = shell.line;
        colors.border_strong = shell.line_strong;
        colors.accent = shell.brand_action;
        colors.accent_foreground = shell.on_brand_action;
        colors.accent_subtle = shell.brand_action.opacity(0.15);
        colors.focus_outline = shell.brand_action;
    }

    let palette = named_palette.unwrap_or_else(|| {
        let rgb24 = |color: Hsla| u32::from(color.to_rgb()) >> 8;
        let colors = &kui::Theme::global(cx).tokens.colors;
        kantor_theme::Palette {
            dark: shell.dark,
            background: rgb24(shell.surface),
            dark_background: rgb24(shell.tray),
            lighter_background: rgb24(shell.card),
            foreground: rgb24(shell.ink),
            dark_foreground: rgb24(shell.text),
            accent: rgb24(shell.brand_action),
            selection: rgb24(shell.message_surface),
            muted: rgb24(shell.muted),
            red: rgb24(colors.danger),
            green: rgb24(colors.success),
            yellow: rgb24(colors.warning),
            blue: rgb24(shell.brand_action),
            magenta: if shell.dark { 0xc084fc } else { 0x7c3aed },
            cyan: if shell.dark { 0x2dd4bf } else { 0x0d9488 },
        }
    });
    kantor_ui::tokens::apply_palette(&palette, cx);
    kantor_ui::fonts::apply(None, cx);
    if !cx.has_global::<SystemCodeFont>() {
        cx.set_global(SystemCodeFont(SharedString::from(BUNDLED_CODE_FONT)));
    }
    let typography = cx.default_global::<ui_primitives::ActiveTypography>();
    let size = px(typography.code_font_size);
    let text_offset = typography.ui_delta_px;
    let mono = typography.code_font_family.clone()
        .unwrap_or_else(|| cx.global::<SystemCodeFont>().0.clone());
    let in_ide = cx.try_global::<IdeModeActive>().is_some_and(|g| g.0);
    let active_ide = cx
        .try_global::<ActiveIdeTheme>()
        .map(|g| g.0.clone())
        .unwrap_or_else(ide_theme::atom_one_dark);
    let effective_hl = if in_ide || shell.dark {
        active_ide.to_highlight_theme()
    } else {
        gpui_kit::component::highlighter::HighlightTheme::default_light()
    };
    gpui_kit::component::Theme::update(cx, |theme| {
        theme.mono_font_family = mono.clone();
        theme.mono_font_size = size;
        theme.highlight_theme = effective_hl;
    });
    let kui_theme = kui::Theme::global_mut(cx);
    kui_theme.text_size_offset = text_offset;
    kui_theme.code_typography = Some((mono, size));

    if in_ide {
        active_ide.apply_to_gpui_theme(cx);
        cx.set_window_appearance(Some(if active_ide.dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }));
        cx.refresh_windows();
        return;
    }

    // Sync AppKit's `NSAppearance` with the active theme (matching Grok Build's
    // `nativeTheme.themeSource`), so `NSVisualEffectMaterial::Sidebar` always renders
    // Light Aqua frost in Light mode and Dark Aqua frost in Dark mode even if macOS
    // system appearance is set to the opposite polarity.
    let follow_system = cx
        .try_global::<FollowSystemAppearance>()
        .is_some_and(|g| g.0)
        && cx
            .try_global::<ui_primitives::ActiveNamedTheme>()
            .and_then(|g| g.0.as_ref())
            .is_none();
    if follow_system {
        cx.set_window_appearance(None);
    } else {
        cx.set_window_appearance(Some(if shell.dark {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        }));
    }

    cx.refresh_windows();
}

/// Build the unified native macOS transparent-titlebar `WindowOptions` shared across windows.
pub fn studio_window_options(
    title: impl Into<SharedString>,
    window_size: Size<Pixels>,
    min_size: Size<Pixels>,
    cx: &App,
) -> WindowOptions {
    WindowOptions {
        app_id: Some("kar-desktop".into()),
        window_background: if ui_primitives::material::native_glass() {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            // Align the right edge of the three lights with AppKit's window-sharing pill.
            traffic_light_position: Some(point(
                px(12.),
                px(ui_primitives::MACOS_TITLEBAR_CENTER_Y - 7.),
            )),
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            window_size,
            cx,
        ))),
        window_min_size: Some(min_size),
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// Stage 1 integration smoke view: renders real KUI controls (`ResizablePanels`, `AiSpark`,
/// `ThemeSwitch`, `Badge`, `Input`, `CopyButton`, `pro_btn`) alongside a real Kantor `DocsView`
/// inside an edge-to-edge Kense monochrome shell, proving unified `gpui-pre 0.3.11` compatibility.
pub struct SmokeIntegrationView {
    panels: Entity<ResizablePanels>,
    spark: Entity<AiSpark>,
    theme_switch: Entity<ThemeSwitch>,
    badge: Entity<Badge>,
    input: Entity<Input>,
    copy_btn: Entity<CopyButton>,
    docs_view: Entity<DocsView>,
    clicks: usize,
}

impl SmokeIntegrationView {
    pub fn new(sample_docx: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spark = cx.new(|_| {
            AiSpark::new("smoke-ai-spark")
                .with_size(18.)
                .with_tone(SparkTone::Foreground)
                .with_status(SparkStatus::Idle)
        });
        let theme_switch = cx.new(|_| {
            ThemeSwitch::new("smoke-theme-switch")
                .with_icon_only(true)
                .with_compact(true)
        });
        cx.subscribe(&theme_switch, |_, _, ev: &ThemeChange, cx| {
            apply_unified_theme(ev.next, cx);
            cx.notify();
        })
        .detach();

        let badge = cx.new(|_| Badge::new("gpui-pre 0.3.11", BadgeTone::Success));
        let input = cx.new(|cx| {
            Input::new("smoke-kui-input", "新增段落内容", window, cx)
                .with_value("来自同窗 KUI 组件库的原生联动段落", window, cx)
                .with_placeholder("输入段落文本并写入右侧 Kantor Word 画布…", cx)
        });
        let copy_btn = cx.new(|_| {
            CopyButton::new(
                "smoke-copy-tree",
                "gpui-pre v0.3.11 (KUI + Kantor unified)",
                "复制依赖信息",
            )
            .with_compact(true)
        });
        let docs_view = cx.new(|cx| DocsView::new(sample_docx, window, cx));

        let weak_left = cx.weak_entity();
        let weak_right = cx.weak_entity();

        let panels = cx.new(|cx| {
            ResizablePanels::new(
                "smoke-split",
                "Kwork KUI + Kantor Split",
                vec![
                    Pane::new("kui-pane", "KUI Controls", 0.34, move |_, window, cx| {
                        weak_left
                            .upgrade()
                            .map(|e| e.update(cx, |this, cx| this.render_left_pane(window, cx)))
                            .unwrap_or_else(|| div().into_any_element())
                    })
                    .with_limits(300., Some(460.)),
                    Pane::new("kantor-pane", "Kantor DocsView", 0.66, move |_, window, cx| {
                        weak_right
                            .upgrade()
                            .map(|e| e.update(cx, |this, cx| this.render_right_pane(window, cx)))
                            .unwrap_or_else(|| div().into_any_element())
                    })
                    .with_limits(440., None),
                ],
                cx,
            )
        });

        Self {
            panels,
            spark,
            theme_switch,
            badge,
            input,
            copy_btn,
            docs_view,
            clicks: 0,
        }
    }

    fn render_left_pane(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = StudioPalette::get(cx);
        let para_count = self.docs_view.read(cx).agent_read(|doc, _| doc.len());

        div()
            .size_full()
            .bg(s.stage)
            .flex()
            .flex_col()
            .child(
                titlebar_row(window)
                    .pl(px(macos_traffic_pad(window)))
                    .pr(px(12.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .justify_between()
                    .child(render_kar_brand_lockup(&s, cx))
                    .child(self.theme_switch.clone()),
            )
            .child(
                div()
                    .px(px(16.))
                    .py(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .p(px(16.))
                            .rounded(px(R_CARD))
                            .bg(s.card)
                            .border_1()
                            .border_color(s.line)
                            .flex()
                            .flex_col()
                            .gap(px(12.))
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
                                            .gap(px(8.))
                                            .child(self.spark.clone())
                                            .child(
                                                div()
                                                    .text_size(px(FS_READ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(s.ink)
                                                    .child("同窗原生集成验证"),
                                            ),
                                    )
                                    .child(self.badge.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(FS_UI))
                                    .line_height(px(LH_UI))
                                    .text_color(s.text)
                                    .child(format!(
                                        "KUI 原生控件与 Kantor DocsView 共享同一 gpui-pre 0.3.11 实例。当前共 {para_count} 个段落，已联动 {} 次。",
                                        self.clicks
                                    )),
                            )
                            .child(self.input.clone())
                            .child(
                                div()
                                    .pt(px(2.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(self.copy_btn.clone())
                                    .child(
                                        ui_motion::primary_button(
                                            "smoke-insert-btn",
                                            "插入段落至 Word",
                                            &s,
                                        )
                                        .on_press(cx, |this, window, cx| {
                                            this.clicks += 1;
                                            let next = this.clicks;
                                            let custom =
                                                this.input.read(cx).value(cx).trim().to_owned();
                                            let text = if custom.is_empty() {
                                                format!("来自 KUI 控件的第 {next} 次同窗写入")
                                            } else {
                                                format!("{custom} (#{next})")
                                            };
                                            this.spark.update(cx, |sp, cx| {
                                                sp.set_status(SparkStatus::Done, cx);
                                            });
                                            this.badge.update(cx, |b, cx| {
                                                b.set(
                                                    format!("已写入 #{next}"),
                                                    BadgeTone::Success,
                                                    cx,
                                                );
                                            });
                                            this.docs_view.update(cx, |v, cx| {
                                                let _ = v.agent_edit(
                                                    "KUI 控件插入段落",
                                                    window,
                                                    cx,
                                                    |doc, sel| {
                                                        let items = vec![
                                                            docs_engine::agent::NewParagraph {
                                                                text,
                                                                style: None,
                                                                list: None,
                                                                level: 0,
                                                            },
                                                        ];
                                                        let after = doc.len().checked_sub(1);
                                                        let r = doc
                                                            .insert_paragraphs(after, &items, sel)
                                                            .map_err(anyhow::Error::msg)?;
                                                        let end =
                                                            doc.paragraph(r.end - 1).text.len();
                                                        Ok((
                                                            (),
                                                            docs_engine::Selection {
                                                                anchor:
                                                                    docs_engine::Position::new(
                                                                        r.start, 0,
                                                                    ),
                                                                head: docs_engine::Position::new(
                                                                    r.end - 1,
                                                                    end,
                                                                ),
                                                            },
                                                        ))
                                                    },
                                                );
                                            });
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_right_pane(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = StudioPalette::get(cx);
        div()
            .size_full()
            .bg(s.surface)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                titlebar_row(window)
                    .px(px(12.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .bg(s.stage)
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(render_office_chip(crate::types::OfficeKind::Word, &s))
                            .child(
                                div()
                                    .text_size(px(FS_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child("Kantor DocsView"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child("纯 Rust · 原生 GPUI"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.docs_view.clone()),
            )
            .into_any_element()
    }
}

impl Render for SmokeIntegrationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = StudioPalette::get(cx);
        div()
            .size_full()
            .bg(s.stage)
            .font_family(ui_font(cx))
            .text_color(s.ink)
            .children(kantor_ui::overlay::menu_shield(window))
            .child(self.panels.clone())
    }
}
