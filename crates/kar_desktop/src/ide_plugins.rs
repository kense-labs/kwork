//! User-replaceable IDE plugins: Theme packs, Keymap packs, Icon packs, Font packs,
//! and toggleable Language / Toolchain extensions.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::{Hsla, rgb};
use kui::primitives::pro_icons::ProIcon;
use serde::{Deserialize, Serialize};

use crate::ide_index::PluginSnippetEntry;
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
        id: "lang.typescript",
        name: "TypeScript & JavaScript (tsserver LSP)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "TS/TSX/JS/JSX 语法高亮、typescript-language-server 自动补全、悬浮文档与重构。",
        summary_en: "TS/TSX/JS/JSX syntax, typescript-language-server IntelliSense, hover, and refactoring.",
        icon: ProIcon::Code,
    },
    IdeExtensionSpec {
        id: "lang.python",
        name: "Python (basedpyright LSP)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "Python 语法与缩进折叠、basedpyright 类型检查、语义补全与符号导航。",
        summary_en: "Python syntax, indent folding, basedpyright type checking, and semantic navigation.",
        icon: ProIcon::Code,
    },
    IdeExtensionSpec {
        id: "lang.go",
        name: "Go (gopls LSP)",
        version: "1.0.0",
        category_zh: "语言与调试",
        category_en: "Languages & Debug",
        summary_zh: "Go 语言 gopls 语义补全、调用层级、代码修复与格式化。",
        summary_en: "Go gopls semantic IntelliSense, call hierarchy, quick fixes, and formatting.",
        icon: ProIcon::Code,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSnippetSpec {
    pub prefix: String,
    pub body: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginKeybindingSpec {
    pub keystroke: String,
    pub action: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommandSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub shell_command: String,
    #[serde(default)]
    pub category: String,
    /// When set, invokes the owning plugin's `"command"` hook via the Persistent/Script Plugin Host
    /// instead of spawning a shell command.
    #[serde(default)]
    pub hook_command: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLanguageServerSpec {
    pub language_id: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Declarative IDE plugin manifest stored at `<chat_dir>/plugins/extensions/<id>/plugin.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdePluginManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_plugin_version")]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    /// Optional script entrypoint inside `<plugin_dir>/` executed by KDE's timeout-guarded runtime.
    #[serde(default)]
    pub entrypoint: Option<String>,
    /// Optional script interpreter (`"python3"`, `"node"`, `"sh"`). Auto-detected from extension if omitted.
    #[serde(default)]
    pub runtime: Option<String>,
    /// Execution mode: `"persistent"` keeps a long-lived newline-delimited JSON-RPC worker process
    /// warm across hooks (<2ms dispatch); `None` / `"oneshot"` spawns per-hook.
    #[serde(default)]
    pub mode: Option<String>,
    /// Subscribed lifecycle hooks (`"on_save"`, `"completions"`, `"diagnostics"`, `"command"`).
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<PluginSnippetSpec>,
    #[serde(default)]
    pub keybindings: Vec<PluginKeybindingSpec>,
    #[serde(default)]
    pub commands: Vec<PluginCommandSpec>,
    #[serde(default)]
    pub language_servers: Vec<PluginLanguageServerSpec>,
    #[serde(default)]
    pub icon_overrides: BTreeMap<String, String>,
}

fn default_plugin_version() -> String {
    "1.0.0".into()
}

pub fn extensions_dir(chat_dir: &Path) -> PathBuf {
    chat_dir.join("plugins").join("extensions")
}

/// Load all user-installed declarative IDE plugin manifests from `<chat_dir>/plugins/extensions/*/plugin.json`.
pub fn load_installed_manifests(chat_dir: &Path) -> Vec<IdePluginManifest> {
    let dir = extensions_dir(chat_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let manifest_path = if entry.path().is_dir() {
            entry.path().join("plugin.json")
        } else if entry.path().extension().and_then(|e| e.to_str()) == Some("json") {
            entry.path()
        } else {
            continue;
        };
        if let Ok(raw) = std::fs::read_to_string(&manifest_path)
            && let Ok(manifest) = serde_json::from_str::<IdePluginManifest>(&raw)
            && !manifest.id.trim().is_empty()
        {
            manifests.push(manifest);
        }
    }
    manifests.sort_by(|a, b| a.id.cmp(&b.id));
    manifests
}

/// Bundled curated installable IDE plugin packs users can install in one click.
pub fn bundled_plugin_catalog() -> Vec<IdePluginManifest> {
    vec![
        IdePluginManifest {
            id: "pack.rust_pro_snippets".into(),
            name: "Rust Pro Snippets & Cargo Actions".into(),
            version: "1.0.0".into(),
            author: "Kense Labs".into(),
            description: "Async Rust / Tokio / GPUI snippets + Clippy & Cargo audit commands.".into(),
            snippets: vec![
                PluginSnippetSpec {
                    prefix: "afn".into(),
                    body: "pub async fn ${1:name}(${2:&self}) -> anyhow::Result<${3:()}> {\n    ${0}\n    Ok(())\n}".into(),
                    description: "Async Result function".into(),
                    languages: vec!["rust".into()],
                },
                PluginSnippetSpec {
                    prefix: "derive".into(),
                    body: "#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]".into(),
                    description: "Serde + Debug derive macro".into(),
                    languages: vec!["rust".into()],
                },
                PluginSnippetSpec {
                    prefix: "tmod".into(),
                    body: "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn ${1:works}() {\n        ${0}\n    }\n}".into(),
                    description: "Rust test module".into(),
                    languages: vec!["rust".into()],
                },
            ],
            commands: vec![
                PluginCommandSpec {
                    id: "rust.clippy".into(),
                    title: "Cargo Clippy (All Targets)".into(),
                    shell_command: "cargo clippy --all-targets".into(),
                    category: "Rust".into(),
                    hook_command: None,
                },
                PluginCommandSpec {
                    id: "rust.fmt_check".into(),
                    title: "Cargo Fmt Check".into(),
                    shell_command: "cargo fmt --all -- --check".into(),
                    category: "Rust".into(),
                    hook_command: None,
                },
            ],
            ..Default::default()
        },
        IdePluginManifest {
            id: "pack.web_ts_kit".into(),
            name: "TypeScript & React Productivity Kit".into(),
            version: "1.0.0".into(),
            author: "Kense Labs".into(),
            description: "React/TS component snippets + TypeScript typecheck & dev commands.".into(),
            snippets: vec![
                PluginSnippetSpec {
                    prefix: "rfc".into(),
                    body: "export function ${1:Component}({ ${2:props} }: ${1:Component}Props) {\n  return (\n    <div>${0}</div>\n  );\n}".into(),
                    description: "React Function Component".into(),
                    languages: vec!["tsx".into(), "jsx".into(), "typescript".into()],
                },
                PluginSnippetSpec {
                    prefix: "ueff".into(),
                    body: "useEffect(() => {\n  ${0}\n}, [${1}]);".into(),
                    description: "React useEffect hook".into(),
                    languages: vec!["tsx".into(), "jsx".into(), "typescript".into()],
                },
            ],
            commands: vec![PluginCommandSpec {
                id: "ts.typecheck".into(),
                title: "TypeScript Typecheck (tsc --noEmit)".into(),
                shell_command: "npx tsc --noEmit".into(),
                category: "TypeScript".into(),
                hook_command: None,
            }],
            language_servers: vec![PluginLanguageServerSpec {
                language_id: "typescript".into(),
                extensions: vec!["ts".into(), "tsx".into(), "js".into(), "jsx".into()],
                command: "typescript-language-server".into(),
                args: vec!["--stdio".into()],
            }],
            ..Default::default()
        },
        IdePluginManifest {
            id: "pack.python_data_kit".into(),
            name: "Python & Pytest Toolkit".into(),
            version: "1.0.0".into(),
            author: "Kense Labs".into(),
            description: "Dataclass, pytest snippets + ruff/pytest workspace commands.".into(),
            snippets: vec![
                PluginSnippetSpec {
                    prefix: "dcls".into(),
                    body: "@dataclass\nclass ${1:Record}:\n    ${2:field}: ${3:str}".into(),
                    description: "Python @dataclass".into(),
                    languages: vec!["python".into()],
                },
                PluginSnippetSpec {
                    prefix: "ptest".into(),
                    body: "def test_${1:behavior}():\n    assert ${0:True}".into(),
                    description: "Pytest unit test".into(),
                    languages: vec!["python".into()],
                },
            ],
            commands: vec![
                PluginCommandSpec {
                    id: "py.pytest".into(),
                    title: "Run Pytest".into(),
                    shell_command: "pytest -q".into(),
                    category: "Python".into(),
                    hook_command: None,
                },
                PluginCommandSpec {
                    id: "py.ruff".into(),
                    title: "Lint with Ruff".into(),
                    shell_command: "ruff check .".into(),
                    category: "Python".into(),
                    hook_command: None,
                },
            ],
            ..Default::default()
        },
        IdePluginManifest {
            id: "pack.devops_commands".into(),
            name: "Git & DevOps Command Pack".into(),
            version: "1.0.0".into(),
            author: "Kense Labs".into(),
            description: "One-click workspace diagnostics, git graph, and Docker inspection commands.".into(),
            commands: vec![
                PluginCommandSpec {
                    id: "git.graph".into(),
                    title: "Git Log Graph (20 commits)".into(),
                    shell_command: "git log --oneline --graph --decorate -n 20".into(),
                    category: "Git".into(),
                    hook_command: None,
                },
                PluginCommandSpec {
                    id: "devops.disk".into(),
                    title: "Workspace Disk Usage Summary".into(),
                    shell_command: "du -sh * 2>/dev/null | sort -hr | head -n 15".into(),
                    category: "DevOps".into(),
                    hook_command: None,
                },
            ],
            ..Default::default()
        },
    ]
}

pub fn install_manifest(chat_dir: &Path, manifest: &IdePluginManifest) -> anyhow::Result<PathBuf> {
    let safe_id: String = manifest
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    let plugin_dir = extensions_dir(chat_dir).join(&safe_id);
    std::fs::create_dir_all(&plugin_dir)?;
    let path = plugin_dir.join("plugin.json");
    let json = serde_json::to_string_pretty(manifest)?;
    std::fs::write(&path, json)?;
    Ok(path)
}

pub fn uninstall_manifest(chat_dir: &Path, id: &str) -> anyhow::Result<()> {
    let dir = extensions_dir(chat_dir).join(id);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir)?;
    }
    let flat = extensions_dir(chat_dir).join(format!("{id}.json"));
    if flat.is_file() {
        std::fs::remove_file(&flat)?;
    }
    Ok(())
}

pub fn create_plugin_scaffold(chat_dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let sample = IdePluginManifest {
        id: id.into(),
        name: "My Custom KDE Plugin".into(),
        version: "0.1.0".into(),
        author: "User".into(),
        description: "Custom snippets, keybindings, and workspace commands for Kwork KDE.".into(),
        snippets: vec![PluginSnippetSpec {
            prefix: "todo".into(),
            body: "// TODO(${1:author}): ${0:description}".into(),
            description: "Structured TODO comment".into(),
            languages: vec!["rust".into(), "typescript".into(), "cpp".into(), "csharp".into()],
        }],
        keybindings: vec![PluginKeybindingSpec {
            keystroke: "cmd-alt-shift-p".into(),
            action: "toggle_profiler".into(),
        }],
        commands: vec![PluginCommandSpec {
            id: format!("{id}.hello"),
            title: "Run Custom Plugin Hello".into(),
            shell_command: "echo \"Hello from Kwork KDE Plugin\"".into(),
            category: "Custom".into(),
            hook_command: None,
        }],
        language_servers: vec![],
        icon_overrides: BTreeMap::new(),
        ..Default::default()
    };
    install_manifest(chat_dir, &sample)
}

/// Collect all active snippets (built-in + enabled installed plugin manifests).
pub fn collect_active_snippets(
    manifests: &[IdePluginManifest],
    disabled: &BTreeSet<String>,
) -> Vec<PluginSnippetEntry> {
    let mut out = crate::ide_index::builtin_snippets();
    for m in manifests {
        if !is_extension_enabled(disabled, &m.id) {
            continue;
        }
        for s in &m.snippets {
            out.push(PluginSnippetEntry {
                prefix: s.prefix.clone(),
                body: s.body.clone(),
                description: if s.description.is_empty() {
                    m.name.clone()
                } else {
                    s.description.clone()
                },
                languages: s.languages.clone(),
            });
        }
    }
    out
}

/// Collect all active custom commands contributed by enabled IDE plugins.
pub fn collect_active_commands(
    manifests: &[IdePluginManifest],
    disabled: &BTreeSet<String>,
) -> Vec<(String, PluginCommandSpec)> {
    let mut out = Vec::new();
    for m in manifests {
        if !is_extension_enabled(disabled, &m.id) {
            continue;
        }
        for cmd in &m.commands {
            out.push((m.name.clone(), cmd.clone()));
        }
    }
    out
}

/// Collect active plugin keybindings `(keystroke -> action_name)` for keymap resolution.
pub fn collect_active_keybindings(
    manifests: &[IdePluginManifest],
    disabled: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for m in manifests {
        if !is_extension_enabled(disabled, &m.id) {
            continue;
        }
        for kb in &m.keybindings {
            if !kb.keystroke.trim().is_empty() && !kb.action.trim().is_empty() {
                out.insert(
                    kb.keystroke.trim().to_ascii_lowercase(),
                    kb.action.trim().to_string(),
                );
            }
        }
    }
    out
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

    #[test]
    fn declarative_plugin_manifest_install_collect_disable_scaffold_and_uninstall() {
        let temp = tempfile::tempdir().unwrap();
        let chat_dir = temp.path();

        let catalog = bundled_plugin_catalog();
        assert!(catalog.len() >= 4, "Expected curated bundled plugin packs");
        let rust_pack = catalog[0].clone();
        install_manifest(chat_dir, &rust_pack).unwrap();

        let scaffold_path = create_plugin_scaffold(chat_dir, "my.custom.pack").unwrap();
        assert!(scaffold_path.is_file());

        let loaded = load_installed_manifests(chat_dir);
        assert_eq!(loaded.len(), 2);

        let disabled = BTreeSet::new();
        let snippets = collect_active_snippets(&loaded, &disabled);
        let commands = collect_active_commands(&loaded, &disabled);
        let bindings = collect_active_keybindings(&loaded, &disabled);
        assert!(!snippets.is_empty());
        assert!(!commands.is_empty());
        assert!(!bindings.is_empty());

        // Disabling plugins suppresses their snippets, commands, and keybindings immediately
        // while keeping built-in snippets available.
        let mut disabled_all = BTreeSet::new();
        for m in &loaded {
            disabled_all.insert(m.id.clone());
        }
        assert!(!collect_active_snippets(&loaded, &disabled_all).iter().any(|s| s.prefix == "todo"));
        assert!(collect_active_commands(&loaded, &disabled_all).is_empty());
        assert!(collect_active_keybindings(&loaded, &disabled_all).is_empty());

        // Uninstall cleans directory from disk.
        uninstall_manifest(chat_dir, "my.custom.pack").unwrap();
        let after = load_installed_manifests(chat_dir);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, rust_pack.id);
    }
}
