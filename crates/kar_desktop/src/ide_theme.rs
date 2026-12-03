//! Authentic IDE themes & syntax highlight plugins (defaulting to **Atom One Dark**).
//!
//! Supports built-in curated themes plus user-installed JSON theme plugins loaded from
//! `<chat_dir>/plugins/themes/*.json`. Each theme drives BOTH the IDE surface ladder
//! (titlebar, activity rail, explorer, tabs, breadcrumbs, bottom dock, status bar,
//! layered dark shadows) AND `gpui_kit::component::highlighter::HighlightTheme`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{BoxShadow, Hsla, point, px, rgb, hsla};
use gpui_kit::component::highlighter::HighlightTheme;
use serde::{Deserialize, Serialize};

use crate::ui_primitives::StudioPalette;

pub const DEFAULT_IDE_THEME_ID: &str = "atom-one-dark";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeThemeSource {
    BuiltIn,
    UserPlugin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeSyntaxPalette {
    pub keyword: String,
    pub function: String,
    pub string: String,
    pub number: String,
    pub type_name: String,
    pub variable: String,
    pub property: String,
    pub operator: String,
    pub comment: String,
    pub attribute: String,
    pub constant: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeSurfaceHex {
    /// Primary editor canvas (`#282C34` for Atom One Dark).
    pub editor_bg: String,
    /// Explorer / sidebar / dock surface (`#21252B` for Atom One Dark).
    pub sidebar_bg: String,
    /// Titlebar / activity rail / recessed chrome (`#1E2227` for Atom One Dark).
    pub chrome_bg: String,
    /// Floating card / popover / active tab elevated surface (`#2C313A` for Atom One Dark).
    pub elevated_bg: String,
    /// Subtle row hover fill (`#2C313C`).
    pub hover_bg: String,
    /// Selected row / active tree item fill (`#323842`).
    pub selection_bg: String,
    /// Active editor line background (`#2C313C`).
    pub active_line_bg: String,
    /// Subtle 1px divider hairline (`#181A1F`).
    pub border: String,
    /// Slightly stronger focus/card hairline (`#3E4451`).
    pub border_strong: String,
    /// Tree vertical indent guide (`#3B4048`).
    pub indent_guide: String,
    /// Primary editor/UI ink (`#ABB2BF`).
    pub foreground: String,
    /// Bright emphasized foreground (`#D7DAE0`).
    pub foreground_bright: String,
    /// Muted labels & line numbers (`#5C6370`).
    pub muted: String,
    /// Faintest helper ink (`#4B5263`).
    pub faint: String,
    /// Primary accent (`#61AFEF`).
    pub accent: String,
    /// Text on accent fill (`#181A1F` or `#FFFFFF`).
    pub on_accent: String,
    /// Semantic git/diagnostic tones.
    pub added: String,
    pub modified: String,
    pub deleted: String,
}

/// Serializable theme plugin manifest (`<chat_dir>/plugins/themes/*.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeThemePlugin {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub dark: bool,
    pub surfaces: IdeSurfaceHex,
    pub syntax: IdeSyntaxPalette,
    #[serde(skip)]
    pub source: Option<PathBuf>,
}

impl IdeThemePlugin {
    pub fn source_kind(&self) -> IdeThemeSource {
        if self.source.is_some() {
            IdeThemeSource::UserPlugin
        } else {
            IdeThemeSource::BuiltIn
        }
    }

    pub fn swatches(&self) -> [Hsla; 6] {
        [
            parse_hex_hsla(&self.surfaces.editor_bg, 0x282C34),
            parse_hex_hsla(&self.syntax.keyword, 0xC678DD),
            parse_hex_hsla(&self.syntax.function, 0x61AFEF),
            parse_hex_hsla(&self.syntax.string, 0x98C379),
            parse_hex_hsla(&self.syntax.type_name, 0xE5C07B),
            parse_hex_hsla(&self.syntax.variable, 0xE06C75),
        ]
    }

    pub fn editor_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.editor_bg, 0x282C34)
    }

    pub fn sidebar_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.sidebar_bg, 0x21252B)
    }

    pub fn chrome_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.chrome_bg, 0x1E2227)
    }

    pub fn elevated_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.elevated_bg, 0x2C313A)
    }

    pub fn hover_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.hover_bg, 0x2C313C)
    }

    pub fn selection_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.selection_bg, 0x323842)
    }

    pub fn border(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.border, 0x181A1F)
    }

    pub fn border_strong(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.border_strong, 0x3E4451)
    }

    pub fn indent_guide(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.indent_guide, 0x3B4048)
    }

    pub fn foreground(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.foreground, 0xABB2BF)
    }

    pub fn foreground_bright(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.foreground_bright, 0xD7DAE0)
    }

    pub fn muted(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.muted, 0x5C6370)
    }

    pub fn faint(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.faint, 0x4B5263)
    }

    pub fn accent(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.accent, 0x61AFEF)
    }

    pub fn on_accent(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.on_accent, 0x181A1F)
    }

    pub fn added(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.added, 0x98C379)
    }

    pub fn modified(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.modified, 0xE5C07B)
    }

    pub fn deleted(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.deleted, 0xE06C75)
    }

    pub fn active_line_bg(&self) -> Hsla {
        parse_hex_hsla(&self.surfaces.active_line_bg, 0x2C313C)
    }

    pub fn caret_color(&self) -> Hsla {
        if self.id == DEFAULT_IDE_THEME_ID {
            parse_hex_hsla("#528BFF", 0x528BFF)
        } else {
            self.accent()
        }
    }

    /// Synchronize GPUI Kit (`Editor`, completion/search popovers, fold buttons, scrollbars,
    /// indent guides, line numbers, caret) and KUI theme tokens with this IDE theme so zero
    /// light-mode colors ever bleed onto dark IDE themes (or vice-versa).
    pub fn apply_to_gpui_theme(&self, cx: &mut gpui::App) {
        let mode = if self.dark {
            gpui_kit::component::ThemeMode::Dark
        } else {
            gpui_kit::component::ThemeMode::Light
        };
        let prev_mono = gpui_kit::component::Theme::global(cx).mono_font_family.clone();
        let prev_mono_size = gpui_kit::component::Theme::global(cx).mono_font_size;
        let prev_ui = gpui_kit::component::Theme::global(cx).font_family.clone();
        let prev_ui_size = gpui_kit::component::Theme::global(cx).font_size;
        let hl = self.to_highlight_theme();

        let editor_bg = self.editor_bg();
        let sidebar_bg = self.sidebar_bg();
        let chrome_bg = self.chrome_bg();
        let elevated_bg = self.elevated_bg();
        let hover_bg = self.hover_bg();
        let selection_bg = self.selection_bg();
        let border_strong = self.border_strong();
        let indent_guide = self.indent_guide();
        let fg = self.foreground();
        let bright = self.foreground_bright();
        let muted = self.muted();
        let faint = self.faint();
        let accent = self.accent();
        let on_accent = self.on_accent();
        let caret = self.caret_color();
        let added = self.added();
        let modified = self.modified();
        let deleted = self.deleted();

        // Sync KUI theme mode & core tokens so `Tactile`, `Editor` inputs, and `TreeView`
        // use matching elevation shadows and ink tones in IDE mode.
        {
            let kui_mode = if self.dark {
                kui::ThemeMode::Dark
            } else {
                kui::ThemeMode::Light
            };
            let kui_theme = kui::Theme::global_mut(cx);
            kui_theme.set_mode(kui_mode);
            let colors = &mut kui_theme.tokens.colors;
            colors.background = editor_bg;
            colors.surface = elevated_bg;
            colors.surface_muted = sidebar_bg;
            colors.foreground = bright;
            colors.text_secondary = fg;
            colors.text_muted = muted;
            colors.border = border_strong;
            colors.border_strong = border_strong;
            colors.accent = accent;
            colors.accent_foreground = on_accent;
            colors.accent_subtle = accent.opacity(0.16);
            colors.focus_outline = accent;
        }

        // Switch GPUI Kit base mode first, then paint every color token from the IDE theme.
        gpui_kit::component::Theme::change(mode, None, cx);
        gpui_kit::component::Theme::update(cx, |theme| {
            theme.font_family = prev_ui;
            theme.font_size = prev_ui_size;
            theme.mono_font_family = prev_mono;
            theme.mono_font_size = prev_mono_size;
            theme.highlight_theme = hl;
            theme.shadow = true;

            let k = &mut theme.colors;
            k.background = editor_bg;
            k.foreground = bright;
            // `gpui-base` draws code editor indent guides using `border.opacity(0.85)` —
            // pin `border` to the theme's subtle `indent_guide` tone so they never flash white.
            k.border = indent_guide;
            k.input = border_strong;
            k.ring = accent;
            k.caret = caret;
            k.selection = if self.dark {
                accent.opacity(0.28)
            } else {
                accent.opacity(0.22)
            };

            k.primary = accent;
            k.primary_hover = accent.opacity(0.88);
            k.primary_active = accent.opacity(0.76);
            k.primary_foreground = on_accent;

            k.secondary = elevated_bg;
            k.secondary_hover = hover_bg;
            k.secondary_active = selection_bg;
            k.secondary_foreground = fg;

            k.muted = sidebar_bg;
            // `gpui-base` draws code editor line numbers with `muted_foreground`.
            k.muted_foreground = muted;
            k.accent = hover_bg;
            k.accent_foreground = bright;
            k.popover = sidebar_bg;
            k.popover_foreground = bright;
            k.danger = deleted;
            k.success = added;
            k.warning = modified;
            k.info = accent;
            k.link = accent;

            k.title_bar = chrome_bg;
            k.title_bar_border = self.border();
            k.status_bar = chrome_bg;
            k.status_bar_border = self.border();
            k.tab_bar = sidebar_bg;
            k.tab = sidebar_bg;
            k.tab_active = editor_bg;
            k.tab_foreground = muted;
            k.tab_active_foreground = bright;

            k.list = sidebar_bg;
            k.list_head = chrome_bg;
            k.list_even = sidebar_bg;
            k.list_hover = hover_bg;
            k.list_active = selection_bg;
            k.list_active_border = accent;

            k.scrollbar = Hsla::transparent_black();
            k.scrollbar_thumb = faint.opacity(if self.dark { 0.72 } else { 0.45 });
            k.scrollbar_thumb_hover = muted.opacity(if self.dark { 0.88 } else { 0.65 });
            k.window_border = self.border();
        });
    }

    /// True layered dark-mode / light-mode elevation shadows without muddy grey washout.
    pub fn floating_shadow(&self) -> Vec<BoxShadow> {
        if self.dark {
            vec![
                BoxShadow {
                    color: hsla(0., 0., 0., 0.56),
                    offset: point(px(0.), px(14.)),
                    blur_radius: px(36.),
                    spread_radius: px(-8.),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0., 0., 0., 0.34),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(12.),
                    spread_radius: px(-2.),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(220., 0.2, 0.92, 0.05),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(0.),
                    spread_radius: px(0.),
                    inset: true,
                },
            ]
        } else {
            vec![
                BoxShadow {
                    color: hsla(0., 0., 0., 0.12),
                    offset: point(px(0.), px(10.)),
                    blur_radius: px(28.),
                    spread_radius: px(-6.),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0., 0., 0., 0.05),
                    offset: point(px(0.), px(2.)),
                    blur_radius: px(6.),
                    spread_radius: px(0.),
                    inset: false,
                },
            ]
        }
    }

    /// Derive a cohesive IDE `StudioPalette` so every IDE tool window (Explorer, Search,
    /// Outline, Problems, Debug, Test Explorer, Tabs, Menus) renders in exact theme harmony.
    pub fn studio_palette(&self, base: &StudioPalette) -> StudioPalette {
        let mut s = *base;
        let fg = self.foreground();
        let bright = self.foreground_bright();
        let accent = self.accent();
        s.dark = self.dark;
        s.stage = self.sidebar_bg();
        s.surface = self.editor_bg();
        s.tray = self.chrome_bg();
        s.card = self.elevated_bg();
        s.message_surface = self.selection_bg();
        s.sidebar_selected = self.selection_bg();
        s.sidebar_hover = self.hover_bg();
        s.soft = if self.dark {
            self.elevated_bg()
        } else {
            self.chrome_bg()
        };
        s.soft_hover = self.selection_bg();
        s.hover = if self.dark {
            fg.opacity(0.075)
        } else {
            fg.opacity(0.06)
        };
        s.active = if self.dark {
            accent.opacity(0.16)
        } else {
            accent.opacity(0.12)
        };
        s.line = self.border_strong().opacity(0.75);
        s.line_soft = self.border();
        s.line_strong = self.border_strong();
        s.ink = bright;
        s.text = fg;
        s.muted = self.muted();
        s.faint = self.faint();
        s.primary = accent;
        s.on_primary = self.on_accent();
        s.brand_action = accent;
        s.on_brand_action = self.on_accent();
        s
    }

    /// Convert into a `gpui_kit` Tree-sitter `HighlightTheme` so the source editor,
    /// line numbers, active line highlight, and gutter match the IDE theme pixel-for-pixel.
    pub fn to_highlight_theme(&self) -> Arc<HighlightTheme> {
        let appearance = if self.dark { "dark" } else { "light" };
        let invisible = format!("{}66", normalize_hex_6(&self.surfaces.faint, "#4B5263"));
        let err_bg = if self.dark { "#3C2227" } else { "#FDE8E8" };
        let warn_bg = if self.dark { "#3A3222" } else { "#FEF6DC" };
        let info_bg = if self.dark { "#203245" } else { "#E6F1FC" };
        let ok_bg = if self.dark { "#223426" } else { "#E8F7EC" };
        let mut syntax = serde_json::Map::new();
        let color_entry = |hex: &str, fb: &str| {
            let mut m = serde_json::Map::new();
            m.insert("color".into(), serde_json::Value::String(normalize_hex_6(hex, fb)));
            serde_json::Value::Object(m)
        };
        let italic_entry = |hex: &str, fb: &str| {
            let mut m = serde_json::Map::new();
            m.insert("color".into(), serde_json::Value::String(normalize_hex_6(hex, fb)));
            m.insert("font_style".into(), serde_json::Value::String("italic".into()));
            serde_json::Value::Object(m)
        };
        let bold_entry = |hex: &str, fb: &str| {
            let mut m = serde_json::Map::new();
            m.insert("color".into(), serde_json::Value::String(normalize_hex_6(hex, fb)));
            m.insert("font_weight".into(), serde_json::Value::Number(600.into()));
            serde_json::Value::Object(m)
        };
        for (k, v) in [
            ("attribute", color_entry(&self.syntax.attribute, "#D19A66")),
            ("boolean", color_entry(&self.syntax.constant, "#D19A66")),
            ("comment", italic_entry(&self.syntax.comment, "#5C6370")),
            ("comment.doc", italic_entry(&self.syntax.comment, "#5C6370")),
            ("constant", color_entry(&self.syntax.constant, "#D19A66")),
            ("constructor", color_entry(&self.syntax.type_name, "#E5C07B")),
            ("embedded", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("enum", color_entry(&self.syntax.type_name, "#E5C07B")),
            ("function", color_entry(&self.syntax.function, "#61AFEF")),
            ("hint", color_entry(&self.surfaces.muted, "#5C6370")),
            ("keyword", color_entry(&self.syntax.keyword, "#C678DD")),
            ("label", color_entry(&self.syntax.variable, "#E06C75")),
            ("link_text", color_entry(&self.syntax.function, "#61AFEF")),
            ("link_uri", italic_entry(&self.syntax.operator, "#56B6C2")),
            ("number", color_entry(&self.syntax.number, "#D19A66")),
            ("operator", color_entry(&self.syntax.operator, "#56B6C2")),
            ("preproc", color_entry(&self.syntax.keyword, "#C678DD")),
            ("primary", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("property", color_entry(&self.syntax.property, "#E06C75")),
            ("punctuation", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("punctuation.bracket", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("punctuation.delimiter", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("punctuation.list_marker", color_entry(&self.syntax.variable, "#E06C75")),
            ("punctuation.special", color_entry(&self.syntax.operator, "#56B6C2")),
            ("string", color_entry(&self.syntax.string, "#98C379")),
            ("string.escape", color_entry(&self.syntax.operator, "#56B6C2")),
            ("string.regex", color_entry(&self.syntax.operator, "#56B6C2")),
            ("string.special", color_entry(&self.syntax.constant, "#D19A66")),
            ("string.special.symbol", color_entry(&self.syntax.operator, "#56B6C2")),
            ("tag", color_entry(&self.syntax.variable, "#E06C75")),
            ("tag.doctype", color_entry(&self.syntax.keyword, "#C678DD")),
            ("text.code.span", color_entry(&self.syntax.string, "#98C379")),
            ("text.literal", color_entry(&self.syntax.string, "#98C379")),
            ("title", bold_entry(&self.syntax.variable, "#E06C75")),
            ("type", color_entry(&self.syntax.type_name, "#E5C07B")),
            ("variable", color_entry(&self.surfaces.foreground, "#ABB2BF")),
            ("variable.special", color_entry(&self.syntax.variable, "#E06C75")),
            ("variant", color_entry(&self.syntax.type_name, "#E5C07B")),
        ] {
            syntax.insert(k.into(), v);
        }
        syntax.insert("emphasis".into(), serde_json::json!({ "font_style": "italic" }));
        syntax.insert("emphasis.strong".into(), serde_json::json!({ "font_weight": 700 }));

        let mut style = serde_json::Map::new();
        for (k, v) in [
            ("editor.foreground", normalize_hex_6(&self.surfaces.foreground, "#ABB2BF")),
            ("editor.background", normalize_hex_6(&self.surfaces.editor_bg, "#282C34")),
            ("editor.active_line.background", normalize_hex_6(&self.surfaces.active_line_bg, "#2C313C")),
            ("editor.line_number", normalize_hex_6(&self.surfaces.muted, "#7F848E")),
            ("editor.active_line_number", normalize_hex_6(&self.surfaces.foreground_bright, "#E6ECF5")),
            ("editor.gutter.background", normalize_hex_6(&self.surfaces.editor_bg, "#282C34")),
            ("editor.invisible", invisible),
            ("conflict", normalize_hex_6(&self.surfaces.deleted, "#E06C75")),
            ("created", normalize_hex_6(&self.surfaces.added, "#98C379")),
            ("created.background", ok_bg.into()),
            ("deleted", normalize_hex_6(&self.surfaces.deleted, "#E06C75")),
            ("deleted.background", err_bg.into()),
            ("error", normalize_hex_6(&self.surfaces.deleted, "#E06C75")),
            ("error.background", err_bg.into()),
            ("error.border", normalize_hex_6(&self.surfaces.deleted, "#E06C75")),
            ("hidden", normalize_hex_6(&self.surfaces.muted, "#5C6370")),
            ("hint", normalize_hex_6(&self.syntax.keyword, "#C678DD")),
            ("hint.background", info_bg.into()),
            ("hint.border", normalize_hex_6(&self.syntax.keyword, "#C678DD")),
            ("info", normalize_hex_6(&self.surfaces.accent, "#61AFEF")),
            ("info.background", info_bg.into()),
            ("info.border", normalize_hex_6(&self.surfaces.accent, "#61AFEF")),
            ("modified", normalize_hex_6(&self.surfaces.modified, "#E5C07B")),
            ("modified.background", warn_bg.into()),
            ("predictive", normalize_hex_6(&self.surfaces.muted, "#5C6370")),
            ("success", normalize_hex_6(&self.surfaces.added, "#98C379")),
            ("success.background", ok_bg.into()),
            ("warning", normalize_hex_6(&self.surfaces.modified, "#E5C07B")),
            ("warning.background", warn_bg.into()),
            ("warning.border", normalize_hex_6(&self.surfaces.modified, "#E5C07B")),
        ] {
            style.insert(k.into(), serde_json::Value::String(v));
        }
        style.insert("syntax".into(), serde_json::Value::Object(syntax));
        let json = serde_json::json!({
            "name": self.name,
            "appearance": appearance,
            "style": serde_json::Value::Object(style),
        });
        serde_json::from_value::<HighlightTheme>(json)
            .map(Arc::new)
            .unwrap_or_else(|_| {
                if self.dark {
                    HighlightTheme::default_dark()
                } else {
                    HighlightTheme::default_light()
                }
            })
    }
}

pub fn atom_one_dark() -> IdeThemePlugin {
    IdeThemePlugin {
        id: DEFAULT_IDE_THEME_ID.into(),
        name: "Atom One Dark".into(),
        author: "Atom / Kwork".into(),
        description: "Classic Atom One Dark with layered #282C34 / #21252B surfaces and balanced syntax contrast.".into(),
        dark: true,
        surfaces: IdeSurfaceHex {
            editor_bg: "#282C34".into(),
            sidebar_bg: "#21252B".into(),
            chrome_bg: "#1E2227".into(),
            elevated_bg: "#2C313A".into(),
            hover_bg: "#2C313C".into(),
            selection_bg: "#323842".into(),
            active_line_bg: "#2C313C".into(),
            border: "#181A1F".into(),
            border_strong: "#3B4048".into(),
            indent_guide: "#343A46".into(),
            foreground: "#ABB2BF".into(),
            foreground_bright: "#E6ECF5".into(),
            muted: "#7F848E".into(),
            faint: "#4B5263".into(),
            accent: "#61AFEF".into(),
            on_accent: "#181A1F".into(),
            added: "#98C379".into(),
            modified: "#E5C07B".into(),
            deleted: "#E06C75".into(),
        },
        syntax: IdeSyntaxPalette {
            keyword: "#C678DD".into(),
            function: "#61AFEF".into(),
            string: "#98C379".into(),
            number: "#D19A66".into(),
            type_name: "#E5C07B".into(),
            variable: "#E06C75".into(),
            property: "#E06C75".into(),
            operator: "#56B6C2".into(),
            comment: "#5C6370".into(),
            attribute: "#D19A66".into(),
            constant: "#D19A66".into(),
        },
        source: None,
    }
}

pub fn builtin_ide_themes() -> Vec<IdeThemePlugin> {
    vec![
        atom_one_dark(),
        IdeThemePlugin {
            id: "visual-studio-dark".into(),
            name: "Visual Studio Dark+".into(),
            author: "Microsoft / Kwork".into(),
            description: "Crisp Visual Studio Dark+ palette tuned for .NET, C++, and Rust workflows.".into(),
            dark: true,
            surfaces: IdeSurfaceHex {
                editor_bg: "#1E1E1E".into(),
                sidebar_bg: "#252526".into(),
                chrome_bg: "#1B1B1C".into(),
                elevated_bg: "#2D2D30".into(),
                hover_bg: "#2A2D2E".into(),
                selection_bg: "#37373D".into(),
                active_line_bg: "#282828".into(),
                border: "#141414".into(),
                border_strong: "#3E3E42".into(),
                indent_guide: "#404040".into(),
                foreground: "#D4D4D4".into(),
                foreground_bright: "#F3F3F3".into(),
                muted: "#858585".into(),
                faint: "#5A5A5A".into(),
                accent: "#007ACC".into(),
                on_accent: "#FFFFFF".into(),
                added: "#81B88B".into(),
                modified: "#E2C08D".into(),
                deleted: "#F48771".into(),
            },
            syntax: IdeSyntaxPalette {
                keyword: "#569CD6".into(),
                function: "#DCDCAA".into(),
                string: "#CE9178".into(),
                number: "#B5CEA8".into(),
                type_name: "#4EC9B0".into(),
                variable: "#9CDCFE".into(),
                property: "#9CDCFE".into(),
                operator: "#D4D4D4".into(),
                comment: "#6A9955".into(),
                attribute: "#4EC9B0".into(),
                constant: "#4FC1FF".into(),
            },
            source: None,
        },
        IdeThemePlugin {
            id: "jetbrains-darcula".into(),
            name: "JetBrains Darcula".into(),
            author: "JetBrains / Kwork".into(),
            description: "Warm charcoal surfaces with iconic IntelliJ IDEA amber keywords and gold methods.".into(),
            dark: true,
            surfaces: IdeSurfaceHex {
                editor_bg: "#2B2B2B".into(),
                sidebar_bg: "#3C3F41".into(),
                chrome_bg: "#313335".into(),
                elevated_bg: "#45494A".into(),
                hover_bg: "#43474A".into(),
                selection_bg: "#214283".into(),
                active_line_bg: "#323232".into(),
                border: "#26282A".into(),
                border_strong: "#515658".into(),
                indent_guide: "#4B4E50".into(),
                foreground: "#A9B7C6".into(),
                foreground_bright: "#E8EDF2".into(),
                muted: "#808080".into(),
                faint: "#606366".into(),
                accent: "#4A88C7".into(),
                on_accent: "#FFFFFF".into(),
                added: "#629755".into(),
                modified: "#6897BB".into(),
                deleted: "#CC666E".into(),
            },
            syntax: IdeSyntaxPalette {
                keyword: "#CC7832".into(),
                function: "#FFC66D".into(),
                string: "#6A8759".into(),
                number: "#6897BB".into(),
                type_name: "#A9B7C6".into(),
                variable: "#9876AA".into(),
                property: "#9876AA".into(),
                operator: "#A9B7C6".into(),
                comment: "#808080".into(),
                attribute: "#BBB529".into(),
                constant: "#9876AA".into(),
            },
            source: None,
        },
        IdeThemePlugin {
            id: "tokyo-night".into(),
            name: "Tokyo Night".into(),
            author: "Enkia / Kwork".into(),
            description: "Deep midnight indigo canvas with luminous electric-blue and lavender syntax.".into(),
            dark: true,
            surfaces: IdeSurfaceHex {
                editor_bg: "#1A1B26".into(),
                sidebar_bg: "#16161E".into(),
                chrome_bg: "#13131A".into(),
                elevated_bg: "#24283B".into(),
                hover_bg: "#23273A".into(),
                selection_bg: "#2E3450".into(),
                active_line_bg: "#232637".into(),
                border: "#101014".into(),
                border_strong: "#363B54".into(),
                indent_guide: "#292E42".into(),
                foreground: "#C0CAF5".into(),
                foreground_bright: "#E1E7FF".into(),
                muted: "#787C99".into(),
                faint: "#414868".into(),
                accent: "#7AA2F7".into(),
                on_accent: "#15161E".into(),
                added: "#9ECE6A".into(),
                modified: "#E0AF68".into(),
                deleted: "#F7768E".into(),
            },
            syntax: IdeSyntaxPalette {
                keyword: "#BB9AF7".into(),
                function: "#7AA2F7".into(),
                string: "#9ECE6A".into(),
                number: "#FF9E64".into(),
                type_name: "#2AC3DE".into(),
                variable: "#F7768E".into(),
                property: "#73DACA".into(),
                operator: "#89DDFF".into(),
                comment: "#565F89".into(),
                attribute: "#E0AF68".into(),
                constant: "#FF9E64".into(),
            },
            source: None,
        },
        IdeThemePlugin {
            id: "github-dark".into(),
            name: "GitHub Dark".into(),
            author: "GitHub / Kwork".into(),
            description: "High-contrast obsidian slate paired with GitHub Primer syntax tokens.".into(),
            dark: true,
            surfaces: IdeSurfaceHex {
                editor_bg: "#0D1117".into(),
                sidebar_bg: "#161B22".into(),
                chrome_bg: "#0B0F14".into(),
                elevated_bg: "#21262D".into(),
                hover_bg: "#1F242C".into(),
                selection_bg: "#263348".into(),
                active_line_bg: "#161B22".into(),
                border: "#21262D".into(),
                border_strong: "#30363D".into(),
                indent_guide: "#21262D".into(),
                foreground: "#C9D1D9".into(),
                foreground_bright: "#F0F6FC".into(),
                muted: "#8B949E".into(),
                faint: "#484F58".into(),
                accent: "#58A6FF".into(),
                on_accent: "#0D1117".into(),
                added: "#3FB950".into(),
                modified: "#D29922".into(),
                deleted: "#F85149".into(),
            },
            syntax: IdeSyntaxPalette {
                keyword: "#FF7B72".into(),
                function: "#D2A8FF".into(),
                string: "#A5D6FF".into(),
                number: "#79C0FF".into(),
                type_name: "#FFA657".into(),
                variable: "#FFA657".into(),
                property: "#79C0FF".into(),
                operator: "#79C0FF".into(),
                comment: "#8B949E".into(),
                attribute: "#D2A8FF".into(),
                constant: "#79C0FF".into(),
            },
            source: None,
        },
        IdeThemePlugin {
            id: "atom-one-light".into(),
            name: "Atom One Light".into(),
            author: "Atom / Kwork".into(),
            description: "Bright studio paper companion to Atom One Dark with crisp daytime contrast.".into(),
            dark: false,
            surfaces: IdeSurfaceHex {
                editor_bg: "#FAFAFA".into(),
                sidebar_bg: "#EAEAEB".into(),
                chrome_bg: "#E5E5E6".into(),
                elevated_bg: "#FFFFFF".into(),
                hover_bg: "#E4E5E7".into(),
                selection_bg: "#DBE6FA".into(),
                active_line_bg: "#F0F0F1".into(),
                border: "#D8D8DA".into(),
                border_strong: "#C2C3C7".into(),
                indent_guide: "#DCDEE3".into(),
                foreground: "#383A42".into(),
                foreground_bright: "#1D1F24".into(),
                muted: "#696C77".into(),
                faint: "#A0A1A7".into(),
                accent: "#4078F2".into(),
                on_accent: "#FFFFFF".into(),
                added: "#50A14F".into(),
                modified: "#C18401".into(),
                deleted: "#E45649".into(),
            },
            syntax: IdeSyntaxPalette {
                keyword: "#A626A4".into(),
                function: "#4078F2".into(),
                string: "#50A14F".into(),
                number: "#986801".into(),
                type_name: "#C18401".into(),
                variable: "#E45649".into(),
                property: "#E45649".into(),
                operator: "#0184BC".into(),
                comment: "#A0A1A7".into(),
                attribute: "#986801".into(),
                constant: "#986801".into(),
            },
            source: None,
        },
    ]
}

pub fn user_theme_plugins_dir(store_dir: &Path) -> PathBuf {
    store_dir.join("plugins").join("themes")
}

/// Load custom user JSON theme plugins from `<store_dir>/plugins/themes/*.json`.
/// Malformed or unreadable files are safely skipped without panicking.
pub fn load_user_theme_plugins(store_dir: &Path) -> Vec<IdeThemePlugin> {
    let dir = user_theme_plugins_dir(store_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut loaded = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(mut plugin) = serde_json::from_str::<IdeThemePlugin>(&raw)
            && !plugin.id.trim().is_empty()
            && !plugin.name.trim().is_empty()
        {
            plugin.id = plugin.id.trim().to_owned();
            plugin.name = plugin.name.trim().to_owned();
            plugin.source = Some(path);
            loaded.push(plugin);
        }
    }
    loaded.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    loaded
}

/// Returns all available IDE themes: built-in themes followed by user JSON plugins
/// (with user plugins able to override a built-in theme by matching its `id`).
pub fn all_ide_themes(store_dir: &Path) -> Vec<IdeThemePlugin> {
    let mut list = builtin_ide_themes();
    for custom in load_user_theme_plugins(store_dir) {
        if let Some(existing) = list.iter_mut().find(|t| t.id.eq_ignore_ascii_case(&custom.id)) {
            *existing = custom;
        } else {
            list.push(custom);
        }
    }
    list
}

pub fn resolve_ide_theme(theme_id: &str, store_dir: &Path) -> IdeThemePlugin {
    let target = if theme_id.trim().is_empty() {
        DEFAULT_IDE_THEME_ID
    } else {
        theme_id.trim()
    };
    all_ide_themes(store_dir)
        .into_iter()
        .find(|t| t.id.eq_ignore_ascii_case(target))
        .unwrap_or_else(atom_one_dark)
}

/// Write a ready-to-edit custom theme plugin template into `<store_dir>/plugins/themes/`.
pub fn ensure_custom_theme_template(store_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = user_theme_plugins_dir(store_dir);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("custom-one-dark-pro.json");
    if !path.exists() {
        let mut template = atom_one_dark();
        template.id = "custom-one-dark-pro".into();
        template.name = "Custom One Dark Pro".into();
        template.author = "You".into();
        template.description = "Editable Kwork KDE theme plugin — tweak any hex color and reload plugins.".into();
        let json = serde_json::to_vec_pretty(&template)?;
        std::fs::write(&path, json)?;
    }
    Ok(path)
}

fn normalize_hex_6(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.len() == 6 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        format!("#{}", trimmed.to_ascii_uppercase())
    } else {
        fallback.to_owned()
    }
}

pub fn parse_hex_hsla(raw: &str, fallback: u32) -> Hsla {
    let trimmed = raw.trim().trim_start_matches('#');
    let value = if trimmed.len() == 6 {
        u32::from_str_radix(trimmed, 16).unwrap_or(fallback)
    } else {
        fallback
    };
    rgb(value).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_is_atom_one_dark_with_valid_highlight_theme() {
        let temp = tempfile::tempdir().unwrap();
        let theme = resolve_ide_theme("", temp.path());
        assert_eq!(theme.id, "atom-one-dark");
        assert!(theme.dark);
        assert_eq!(theme.surfaces.editor_bg, "#282C34");
        assert_eq!(theme.surfaces.sidebar_bg, "#21252B");
        assert_eq!(theme.syntax.keyword, "#C678DD");
        assert_eq!(theme.syntax.function, "#61AFEF");
        let hl = theme.to_highlight_theme();
        assert_eq!(hl.name, "Atom One Dark");
        assert!(hl.style.editor_background.is_some());
        assert!(hl.style.editor_active_line.is_some());
    }

    #[test]
    fn user_json_theme_plugins_load_override_and_survive_corrupt_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = user_theme_plugins_dir(temp.path());
        std::fs::create_dir_all(&dir).unwrap();
        // Corrupt JSON and empty-id JSON must be safely ignored.
        std::fs::write(dir.join("broken.json"), "{not valid json!!!").unwrap();
        std::fs::write(dir.join("empty.json"), r#"{"id":"","name":""}"#).unwrap();
        // Valid custom theme plugin + template roundtrip.
        let template_path = ensure_custom_theme_template(temp.path()).unwrap();
        assert!(template_path.is_file());
        let themes = all_ide_themes(temp.path());
        assert!(themes.iter().any(|t| t.id == "custom-one-dark-pro"));
        let resolved = resolve_ide_theme("custom-one-dark-pro", temp.path());
        assert_eq!(resolved.source_kind(), IdeThemeSource::UserPlugin);
        assert_eq!(resolved.to_highlight_theme().name, "Custom One Dark Pro");
        // Unknown theme safely falls back to Atom One Dark.
        assert_eq!(resolve_ide_theme("does-not-exist", temp.path()).id, "atom-one-dark");
    }

    #[test]
    fn hex_parser_rejects_malformed_inputs_gracefully() {
        assert_eq!(normalize_hex_6("#abcdef", "#000000"), "#ABCDEF");
        assert_eq!(normalize_hex_6("zzzzzz", "#282C34"), "#282C34");
        assert_eq!(normalize_hex_6("", "#282C34"), "#282C34");
        assert_eq!(parse_hex_hsla("not-hex", 0x282C34), Hsla::from(rgb(0x282C34)));
    }
}
