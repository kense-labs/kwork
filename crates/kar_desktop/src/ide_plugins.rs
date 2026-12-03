//! User-replaceable IDE plugins: Theme packs, Keymap packs, Icon packs, Font packs,
//! and toggleable Language / Toolchain extensions.

use std::collections::BTreeSet;
use std::path::Path;

use gpui::{Hsla, rgb};
use kui::primitives::pro_icons::ProIcon;
use serde::{Deserialize, Serialize};

use crate::ui_primitives::UiLocale;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeIconPack {
    #[default]
    AtomMaterial,
    VisualStudio,
    Monochrome,
}

impl IdeIconPack {
    pub const ALL: [Self; 3] = [Self::AtomMaterial, Self::VisualStudio, Self::Monochrome];

    pub fn id(self) -> &'static str {
        match self {
            Self::AtomMaterial => "atom_material",
            Self::VisualStudio => "visual_studio",
            Self::Monochrome => "monochrome",
        }
    }

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::AtomMaterial => loc.pick("Atom Material（默认）", "Atom Material (Default)"),
            Self::VisualStudio => "Visual Studio",
            Self::Monochrome => loc.pick("极简单色", "Kwork Monochrome"),
        }
    }

    /// Resolve a file's icon glyph and semantic color according to the active Icon Pack plugin.
    pub fn file_icon(self, path: &Path, is_dir: bool, is_open: bool, default_muted: Hsla) -> (ProIcon, Hsla) {
        if is_dir {
            let icon = if is_open {
                ProIcon::FolderOpen
            } else {
                ProIcon::Folder
            };
            let color = match self {
                Self::AtomMaterial => rgb(0x7F8C9B).into(),
                Self::VisualStudio => rgb(0xC5A368).into(),
                Self::Monochrome => default_muted,
            };
            return (icon, color);
        }

        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let glyph = match ext.as_str() {
            "rs" | "k" | "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "cs" | "ts" | "tsx"
            | "js" | "jsx" | "py" | "go" | "swift" | "java" | "kt" | "zig" | "sh" | "ps1" => {
                ProIcon::Code
            }
            "toml" | "json" | "yaml" | "yml" | "xml" | "csproj" | "sln" | "cmake" => {
                ProIcon::Sliders
            }
            "md" | "mdx" | "txt" | "rst" => ProIcon::Note,
            "lock" => ProIcon::Shield,
            _ if name == "cmakelists.txt" || name == "dockerfile" || name == "makefile" => {
                ProIcon::Sliders
            }
            _ => ProIcon::PageDoc,
        };

        if self == Self::Monochrome {
            return (glyph, default_muted);
        }

        let hex: Option<u32> = match self {
            Self::AtomMaterial => match ext.as_str() {
                "rs" => Some(0xE06C75),
                "k" => Some(0xC678DD),
                "cs" | "csproj" | "sln" => Some(0x98C379),
                "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "cmake" => Some(0x61AFEF),
                "ts" | "tsx" => Some(0x61AFEF),
                "js" | "jsx" | "json" | "toml" | "yaml" | "yml" => Some(0xE5C07B),
                "py" => Some(0x56B6C2),
                "md" | "mdx" => Some(0x56B6C2),
                "sh" | "bash" | "zsh" | "ps1" => Some(0x98C379),
                "lock" => Some(0x7F848E),
                _ if name == "cmakelists.txt" => Some(0x61AFEF),
                _ => None,
            },
            Self::VisualStudio => match ext.as_str() {
                "rs" => Some(0xDEA584),
                "k" => Some(0xC586C0),
                "cs" | "csproj" => Some(0x68A357),
                "sln" => Some(0xB180D7),
                "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "cmake" => Some(0x569CD6),
                "ts" | "tsx" => Some(0x569CD6),
                "js" | "jsx" | "json" | "toml" | "yaml" | "yml" => Some(0xDCDCAA),
                "py" => Some(0x4EC9B0),
                "md" | "mdx" => Some(0x9CDCFE),
                _ => None,
            },
            Self::Monochrome => None,
        };

        (glyph, hex.map(|h| Hsla::from(rgb(h))).unwrap_or(default_muted))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdeExtensionSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub category_zh: &'static str,
    pub category_en: &'static str,
    pub summary_zh: &'static str,
    pub summary_en: &'static str,
    pub icon: ProIcon,
}

pub const IDE_EXTENSIONS: &[IdeExtensionSpec] = &[
    IdeExtensionSpec {
        id: "lang.rust",
        name: "Rust & Cargo (rust-analyzer + LLDB)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "Rust 语法高亮、Cargo 目标选择、rust-analyzer 语义跳转、测试探索与 LLDB 断点调试。",
        summary_en: "Rust syntax, Cargo targets, rust-analyzer LSP, test explorer, and LLDB debugging.",
        icon: ProIcon::Code,
    },
    IdeExtensionSpec {
        id: "lang.cpp",
        name: "C / C++ & CMake (clangd)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "CMake 构建预设、clangd 语义补全与引用查询、CTest 测试发现。",
        summary_en: "CMake presets, clangd semantic navigation, and CTest test discovery.",
        icon: ProIcon::Bolt,
    },
    IdeExtensionSpec {
        id: "lang.dotnet",
        name: ".NET / C# & Managed Debug",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "Visual Studio .sln/.csproj 解决方案解析、dotnet test、托管断点调试与变量求值。",
        summary_en: "Visual Studio .sln/.csproj solutions, dotnet test, and managed debugging.",
        icon: ProIcon::Activity,
    },
    IdeExtensionSpec {
        id: "lang.klang",
        name: "K Language (tree-sitter-klang)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "K 语言内置语法高亮、工具链构建与测试集成。",
        summary_en: "Built-in K language highlighting, toolchain builds, and test integration.",
        icon: ProIcon::Sparkles,
    },
    IdeExtensionSpec {
        id: "tools.windows_ssh",
        name: "Windows SSH Remote Build",
        version: "1.0.0",
        category_zh: "远程构建",
        category_en: "Remote Build",
        summary_zh: "在 macOS 上通过 SSH 远程编译并回传 Windows 工程构建诊断。",
        summary_en: "Build Windows projects remotely over SSH directly from macOS.",
        icon: ProIcon::Terminal,
    },
    IdeExtensionSpec {
        id: "ui.git_decorations",
        name: "Git Tree Status & Diff Lens",
        version: "1.0.0",
        category_zh: "工作区增强",
        category_en: "Workspace",
        summary_zh: "在项目文件树中实时着色显示 Git 新增/修改/删除状态标记。",
        summary_en: "Color-coded Git added/modified/deleted badges right inside the file tree.",
        icon: ProIcon::GitBranch,
    },
];

pub fn is_extension_enabled(disabled: &BTreeSet<String>, id: &str) -> bool {
    !disabled.contains(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_pack_defaults_to_atom_material_and_tints_languages() {
        assert_eq!(IdeIconPack::default(), IdeIconPack::AtomMaterial);
        let muted: Hsla = rgb(0x7F848E).into();
        let (rs_icon, rs_color) =
            IdeIconPack::AtomMaterial.file_icon(Path::new("src/main.rs"), false, false, muted);
        assert_eq!(rs_icon, ProIcon::Code);
        assert_ne!(rs_color, muted);

        let (mono_icon, mono_color) =
            IdeIconPack::Monochrome.file_icon(Path::new("src/main.rs"), false, false, muted);
        assert_eq!(mono_icon, ProIcon::Code);
        assert_eq!(mono_color, muted);

        let (open_dir, _) =
            IdeIconPack::AtomMaterial.file_icon(Path::new("crates"), true, true, muted);
        assert_eq!(open_dir, ProIcon::FolderOpen);
    }

    #[test]
    fn extension_toggling_works_cleanly() {
        let mut disabled = BTreeSet::new();
        assert!(is_extension_enabled(&disabled, "lang.rust"));
        disabled.insert("lang.rust".into());
        assert!(!is_extension_enabled(&disabled, "lang.rust"));
        assert!(is_extension_enabled(&disabled, "lang.dotnet"));
    }
}
