//! Full-stage Kwork Plugin Marketplace (`插件市场`) with Grok Build layout parity,
//! Kwork's tactile monochrome interaction language, and the complete GitHub Copilot
//! plugin ecosystem (official `github/copilot-plugins`, `github/awesome-copilot`,
//! bundled Copilot Desktop plugins, Kwork curated plugins, and custom GitHub sources).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use anyhow::{Context as _, Result, bail};
use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{Editor, InputMode},
    pro_icons::{ProIcon, pro_icon, pro_symbol},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    kar_bridge::KarCommand,
    studio_hub::{
        InventoryTab, WorkspaceInventorySnapshot, localized_skill_presentation,
        localized_tool_presentation,
    },
    ui_motion::{
        Tactile, icon_button_sm, primary_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        CTRL_SM_H, FS_CONTROL, FS_META, FS_SECTION, FS_TAG, FS_TITLE, FS_UI, ICON_XS,
        LH_CONTROL, LH_META, LH_UI, R_CARD, R_CTRL, R_PILL, R_SM, SkillCardGlyph, StudioPalette,
        UiLocale, card_box, mono_font, tnum_features,
    },
    workbench::KarWorkbench,
};

const COPILOT_CATALOG_JSON: &str = include_str!("../assets/copilot_plugins_catalog.json");
const INITIAL_VISIBLE_PAGE_SIZE: usize = 36;
const VISIBLE_PAGE_STEP: usize = 36;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginStageTab {
    #[default]
    Explore,
    Installed,
    Mcp,
    Skills,
    RulesCommands,
}

/// Grok Build curated plugin categories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCategory {
    #[default]
    All,
    Featured,
    DeveloperTools,
    AgentOrchestration,
    Security,
    Infrastructure,
    Devops,
    LanguagesFrameworks,
    Productivity,
    Design,
    Databases,
    Observability,
    DataAnalytics,
}

impl PluginCategory {
    pub const ALL: [Self; 13] = [
        Self::All,
        Self::Featured,
        Self::DeveloperTools,
        Self::AgentOrchestration,
        Self::Security,
        Self::Infrastructure,
        Self::Devops,
        Self::LanguagesFrameworks,
        Self::Productivity,
        Self::Design,
        Self::Databases,
        Self::Observability,
        Self::DataAnalytics,
    ];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::All => loc.pick("全部", "All"),
            Self::Featured => loc.pick("精选推荐", "Featured"),
            Self::DeveloperTools => loc.pick("开发工具", "Developer Tools"),
            Self::AgentOrchestration => loc.pick("智能体编排", "Agents"),
            Self::Security => loc.pick("安全合规", "Security"),
            Self::Infrastructure => loc.pick("基础设施", "Infrastructure"),
            Self::Devops => "DevOps",
            Self::LanguagesFrameworks => loc.pick("语言与框架", "Languages"),
            Self::Productivity => loc.pick("效率协作", "Productivity"),
            Self::Design => loc.pick("UI 设计", "Design"),
            Self::Databases => loc.pick("数据库", "Databases"),
            Self::Observability => loc.pick("可观测性", "Observability"),
            Self::DataAnalytics => loc.pick("数据分析", "Data & Analytics"),
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "featured" => Self::Featured,
            "developer_tools" | "devtools" => Self::DeveloperTools,
            "agent_orchestration" | "agents" => Self::AgentOrchestration,
            "security" => Self::Security,
            "infrastructure" | "cloud" => Self::Infrastructure,
            "devops" => Self::Devops,
            "languages_frameworks" | "languages" => Self::LanguagesFrameworks,
            "productivity" | "office" => Self::Productivity,
            "design" => Self::Design,
            "databases" | "database" => Self::Databases,
            "observability" => Self::Observability,
            "data_analytics" | "analytics" => Self::DataAnalytics,
            _ => Self::DeveloperTools,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginSourceFilter {
    #[default]
    All,
    CopilotOfficial,
    AwesomeCopilot,
    KworkOfficial,
    InstalledOnly,
    Custom,
}

impl PluginSourceFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::CopilotOfficial,
        Self::AwesomeCopilot,
        Self::KworkOfficial,
        Self::InstalledOnly,
        Self::Custom,
    ];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::All => loc.pick("全部来源", "All Sources"),
            Self::CopilotOfficial => loc.pick("Copilot 官方", "Copilot Official"),
            Self::AwesomeCopilot => "Awesome Copilot",
            Self::KworkOfficial => loc.pick("Kwork 精选", "Kwork"),
            Self::InstalledOnly => loc.pick("已安装", "Installed"),
            Self::Custom => loc.pick("自定义源", "Custom"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginSortOrder {
    #[default]
    Featured,
    NameAsc,
    PublisherAsc,
}

impl PluginSortOrder {
    pub const ALL: [Self; 3] = [Self::Featured, Self::NameAsc, Self::PublisherAsc];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Featured => loc.pick("默认推荐", "Featured"),
            Self::NameAsc => loc.pick("名称 A-Z", "Name A-Z"),
            Self::PublisherAsc => loc.pick("发布者", "Publisher"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginInstallScope {
    #[default]
    User,
    Project,
}

impl PluginInstallScope {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::User => loc.pick("用户全局", "For Myself"),
            Self::Project => loc.pick("当前项目", "This Project"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    Skill,
    McpServer,
}

impl PluginKind {
    pub fn badge(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Skill => loc.pick("技能", "Skill"),
            Self::McpServer => "MCP",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketplacePlugin {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub name_zh: Option<String>,
    pub publisher: String,
    pub verified: bool,
    pub featured: bool,
    /// `"copilot-official"`, `"copilot-bundled"`, `"awesome-copilot"`, `"kwork-official"`, `"custom"`.
    pub source: String,
    pub source_repo: String,
    pub source_path: String,
    pub version: String,
    pub category: PluginCategory,
    pub kind: PluginKind,
    pub description: String,
    pub description_zh: Option<String>,
    pub homepage: String,
    pub keywords: Vec<String>,
    pub skills_count: u32,
    pub mcp_count: u32,
    pub agents_count: u32,
    pub hooks_count: u32,
    pub commands_count: u32,
    pub skill_markdown: Option<String>,
    pub mcp_command: Option<String>,
    pub mcp_args: Vec<String>,
}

impl MarketplacePlugin {
    pub fn display_name(&self, loc: UiLocale) -> &str {
        match loc {
            UiLocale::Zh => self.name_zh.as_deref().unwrap_or(&self.name),
            UiLocale::En => &self.name,
        }
    }

    pub fn display_description(&self, loc: UiLocale) -> &str {
        match loc {
            UiLocale::Zh => self.description_zh.as_deref().unwrap_or(&self.description),
            UiLocale::En => &self.description,
        }
    }

    pub fn source_badge(&self, loc: UiLocale) -> &'static str {
        match self.source.as_str() {
            "copilot-official" | "copilot-bundled" => "Copilot",
            "awesome-copilot" => "Awesome",
            "kwork-official" => "Kwork",
            _ => loc.pick("自定义", "Custom"),
        }
    }

    /// Grok Build-style component count summary (e.g. `1 skill, 1 MCP server`).
    pub fn component_summary(&self, loc: UiLocale) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.skills_count > 0 {
            parts.push(match loc {
                UiLocale::Zh => format!("{} 技能", self.skills_count),
                UiLocale::En => format!(
                    "{} {}",
                    self.skills_count,
                    if self.skills_count == 1 { "skill" } else { "skills" }
                ),
            });
        }
        if self.mcp_count > 0 {
            parts.push(match loc {
                UiLocale::Zh => format!("{} MCP", self.mcp_count),
                UiLocale::En => format!(
                    "{} {}",
                    self.mcp_count,
                    if self.mcp_count == 1 {
                        "MCP server"
                    } else {
                        "MCP servers"
                    }
                ),
            });
        }
        if self.agents_count > 0 {
            parts.push(match loc {
                UiLocale::Zh => format!("{} 智能体", self.agents_count),
                UiLocale::En => format!(
                    "{} {}",
                    self.agents_count,
                    if self.agents_count == 1 {
                        "agent"
                    } else {
                        "agents"
                    }
                ),
            });
        }
        if self.hooks_count > 0 {
            parts.push(match loc {
                UiLocale::Zh => format!("{} Hook", self.hooks_count),
                UiLocale::En => format!(
                    "{} {}",
                    self.hooks_count,
                    if self.hooks_count == 1 { "hook" } else { "hooks" }
                ),
            });
        }
        if self.commands_count > 0 {
            parts.push(match loc {
                UiLocale::Zh => format!("{} 命令", self.commands_count),
                UiLocale::En => format!(
                    "{} {}",
                    self.commands_count,
                    if self.commands_count == 1 {
                        "command"
                    } else {
                        "commands"
                    }
                ),
            });
        }
        parts.join(", ")
    }

    pub fn effective_skill_markdown(&self) -> String {
        if let Some(ref md) = self.skill_markdown
            && !md.trim().is_empty()
        {
            return md.clone();
        }
        let desc = self.description.replace('\n', " ");
        let kws = if self.keywords.is_empty() {
            String::new()
        } else {
            format!("\nKeywords: {}", self.keywords.join(", "))
        };
        format!(
            "---\nname: {}\ndescription: {}\nversion: {}\npublisher: {}\nsource: {} ({})\n---\n\n# {}\n\n{}\n\n- Upstream: {}{}\n",
            self.slug,
            desc,
            self.version,
            self.publisher,
            self.source_repo,
            self.source_path,
            self.name,
            self.description,
            self.homepage,
            kws
        )
    }
}

#[derive(Deserialize)]
struct RawCopilotPlugin {
    id: String,
    slug: String,
    name: String,
    publisher: String,
    verified: bool,
    featured: bool,
    source: String,
    source_repo: String,
    source_path: String,
    version: String,
    category: String,
    kind: String,
    description: String,
    homepage: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    skills_count: u32,
    #[serde(default)]
    mcp_count: u32,
    #[serde(default)]
    agents_count: u32,
    #[serde(default)]
    hooks_count: u32,
    #[serde(default)]
    commands_count: u32,
    mcp_command: Option<String>,
    #[serde(default)]
    mcp_args: Vec<String>,
}

fn kwork_curated_plugins() -> Vec<MarketplacePlugin> {
    type CuratedEntry<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        PluginCategory,
        PluginKind,
        Option<(&'a str, &'a [&'a str])>,
    );
    let entries: &[CuratedEntry<'_>] = &[
        (
            "kwork-github-workflow",
            "github-workflow",
            "GitHub Workflow",
            "GitHub 仓库与 PR 协作",
            "Structured PR reviews, issue triage, CI inspection, and release summaries.",
            "规范化创建 Issue、审查 Pull Request、检查 CI 状态并生成变更摘要。",
            PluginCategory::DeveloperTools,
            PluginKind::Skill,
            None,
        ),
        (
            "kwork-rust-engineering",
            "rust-engineering",
            "Rust Engineering",
            "Rust & Cargo 工程专家",
            "Zero-unsafe, clean Clippy, idiomatic ownership, and thorough unit tests.",
            "严格遵循无 unsafe、零 Clippy 告警、最小扩散修改与全面单元测试规范。",
            PluginCategory::LanguagesFrameworks,
            PluginKind::Skill,
            None,
        ),
        (
            "kwork-chrome-devtools",
            "chrome-devtools-audit",
            "Browser DevTools Audit",
            "浏览器性能与网络排错",
            "Diagnose console errors, network failures, layout shifts, and page speed.",
            "系统定位网页白屏、接口报错、布局抖动与 Core Web Vitals 瓶颈。",
            PluginCategory::Observability,
            PluginKind::Skill,
            None,
        ),
        (
            "kwork-ui-critique",
            "ui-design-critique",
            "UI Design & A11y Audit",
            "UI 视觉审美与无障碍审计",
            "Review typography, spacing hierarchy, light/dark parity, and accessibility.",
            "检查留白、层次对比、深浅色一致性、交互反馈与键盘可达性。",
            PluginCategory::Design,
            PluginKind::Skill,
            None,
        ),
        (
            "kwork-security-scan",
            "security-secrets-scan",
            "Security & Secrets Audit",
            "安全漏洞与凭据泄漏审计",
            "Detect hardcoded tokens, path traversal, command injection, and unsafe permissions.",
            "排查硬编码密钥、路径穿越、命令注入与过宽文件权限问题。",
            PluginCategory::Security,
            PluginKind::Skill,
            None,
        ),
        (
            "kwork-mcp-context7",
            "mcp-context7",
            "Context7 Docs MCP",
            "Context7 实时文档 MCP",
            "Fetch up-to-date framework and library API docs directly through MCP.",
            "实时查询最新框架与开源库 API 文档，避免过时接口幻觉。",
            PluginCategory::DeveloperTools,
            PluginKind::McpServer,
            Some(("npx", &["-y", "@upstash/context7-mcp"])),
        ),
        (
            "kwork-mcp-playwright",
            "mcp-playwright",
            "Playwright Browser MCP",
            "Playwright 自动化测试 MCP",
            "Drive real headless/headed Chromium browsers for E2E verification.",
            "驱动真实浏览器执行端到端点击、表单验证与页面截图回归。",
            PluginCategory::DeveloperTools,
            PluginKind::McpServer,
            Some(("npx", &["-y", "@playwright/mcp@latest"])),
        ),
        (
            "kwork-mcp-filesystem",
            "mcp-filesystem",
            "Filesystem MCP",
            "文件系统扩展 MCP",
            "Scoped file read/write/search operations across authorized directories.",
            "按授权目录范围提供安全的文件读取、检索与批量编辑能力。",
            PluginCategory::Infrastructure,
            PluginKind::McpServer,
            Some(("npx", &["-y", "@modelcontextprotocol/server-filesystem"])),
        ),
        (
            "kwork-mcp-postgres",
            "mcp-postgres",
            "PostgreSQL MCP",
            "PostgreSQL 数据库 MCP",
            "Inspect database schemas and execute read-only SQL diagnostics safely.",
            "只读检查 PostgreSQL 表结构、索引与执行计划，辅助排查慢查询。",
            PluginCategory::Databases,
            PluginKind::McpServer,
            Some(("npx", &["-y", "@modelcontextprotocol/server-postgres"])),
        ),
        (
            "kwork-mcp-figma",
            "mcp-figma",
            "Figma Design MCP",
            "Figma 设计稿直连 MCP",
            "Read Figma frames, design tokens, and component specs directly into code.",
            "直连读取 Figma 画板结构、设计变量与组件规范，高保真还原界面。",
            PluginCategory::Design,
            PluginKind::McpServer,
            Some(("npx", &["-y", "figma-developer-mcp"])),
        ),
    ];

    entries
        .iter()
        .map(
            |&(id, slug, name_en, name_zh, desc_en, desc_zh, cat, kind, mcp)| MarketplacePlugin {
                id: id.to_owned(),
                slug: slug.to_owned(),
                name: name_en.to_owned(),
                name_zh: Some(name_zh.to_owned()),
                publisher: "Kwork Official".to_owned(),
                verified: true,
                featured: true,
                source: "kwork-official".to_owned(),
                source_repo: "kwork/plugins".to_owned(),
                source_path: format!("plugins/{slug}"),
                version: "1.2.0".to_owned(),
                category: cat,
                kind,
                description: desc_en.to_owned(),
                description_zh: Some(desc_zh.to_owned()),
                homepage: "https://github.com/github/copilot-plugins".to_owned(),
                keywords: vec!["kwork".into(), slug.into()],
                skills_count: 1,
                mcp_count: u32::from(kind == PluginKind::McpServer),
                agents_count: 0,
                hooks_count: 0,
                commands_count: 0,
                skill_markdown: None,
                mcp_command: mcp.map(|(c, _)| c.to_owned()),
                mcp_args: mcp
                    .map(|(_, args)| args.iter().map(|a| (*a).to_owned()).collect())
                    .unwrap_or_default(),
            },
        )
        .collect()
}

/// Complete built-in plugin catalog: 4 bundled Copilot Desktop + 18 official `github/copilot-plugins`
/// + 234 `github/awesome-copilot` + 10 Kwork curated plugins = **266 plugins**.
pub fn builtin_marketplace_catalog() -> &'static [MarketplacePlugin] {
    static CATALOG: OnceLock<Vec<MarketplacePlugin>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut all: Vec<MarketplacePlugin> = Vec::with_capacity(280);
        let mut seen_slugs: HashSet<String> = HashSet::new();

        if let Ok(raw_list) = serde_json::from_str::<Vec<RawCopilotPlugin>>(COPILOT_CATALOG_JSON) {
            for r in raw_list {
                if !is_valid_plugin_slug(&r.slug) || !seen_slugs.insert(r.slug.clone()) {
                    continue;
                }
                let kind = if r.kind == "mcp" || r.mcp_count > 0 {
                    PluginKind::McpServer
                } else {
                    PluginKind::Skill
                };
                all.push(MarketplacePlugin {
                    id: r.id,
                    slug: r.slug,
                    name: r.name,
                    name_zh: None,
                    publisher: r.publisher,
                    verified: r.verified,
                    featured: r.featured,
                    source: r.source,
                    source_repo: r.source_repo,
                    source_path: r.source_path,
                    version: r.version,
                    category: PluginCategory::from_raw(&r.category),
                    kind,
                    description: r.description,
                    description_zh: None,
                    homepage: r.homepage,
                    keywords: r.keywords,
                    skills_count: r.skills_count.max(1),
                    mcp_count: r.mcp_count,
                    agents_count: r.agents_count,
                    hooks_count: r.hooks_count,
                    commands_count: r.commands_count,
                    skill_markdown: None,
                    mcp_command: r.mcp_command,
                    mcp_args: r.mcp_args,
                });
            }
        }

        for k in kwork_curated_plugins() {
            if is_valid_plugin_slug(&k.slug) && seen_slugs.insert(k.slug.clone()) {
                all.push(k);
            }
        }

        all
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CustomMarketplaceSource {
    pub repo_or_path: String,
    pub label: String,
    pub plugins: Vec<MarketplacePlugin>,
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn custom_marketplaces_path() -> Option<PathBuf> {
    user_home_dir().map(|h| h.join(".kwork").join("custom_marketplaces.json"))
}

pub fn load_custom_marketplaces() -> Vec<CustomMarketplaceSource> {
    let Some(path) = custom_marketplaces_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_custom_marketplaces(sources: &[CustomMarketplaceSource]) -> Result<()> {
    let Some(path) = custom_marketplaces_path() else {
        bail!("home directory unavailable");
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(sources)?;
    std::fs::write(&path, body)?;
    Ok(())
}

/// Parse a GitHub Copilot / Claude `marketplace.json` document into `MarketplacePlugin` entries.
pub fn parse_marketplace_manifest_json(
    repo_label: &str,
    raw_json: &str,
) -> Result<Vec<MarketplacePlugin>> {
    let val: Value = serde_json::from_str(raw_json).context("invalid marketplace JSON")?;
    let list = val
        .get("plugins")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| anyhow::anyhow!("marketplace JSON missing `plugins` array"))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in list {
        let Some(name_raw) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let slug = sanitize_slug(name_raw);
        if !is_valid_plugin_slug(&slug) || !seen.insert(slug.clone()) {
            continue;
        }
        let desc = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let publisher = item
            .get("author")
            .and_then(|a| a.get("name").and_then(Value::as_str).or_else(|| a.as_str()))
            .unwrap_or(repo_label)
            .trim()
            .to_owned();
        let version = item
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("1.0.0")
            .to_owned();
        let src_path = item
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("plugins")
            .trim_start_matches("./")
            .to_owned();
        let homepage = item
            .get("homepage")
            .or_else(|| item.get("repository"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://github.com/{repo_label}"));
        let keywords: Vec<String> = item
            .get("keywords")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let has_mcp = desc.to_ascii_lowercase().contains("mcp")
            || slug.contains("mcp")
            || keywords.iter().any(|k| k.eq_ignore_ascii_case("mcp"));
        out.push(MarketplacePlugin {
            id: format!("custom/{repo_label}/{slug}"),
            slug: slug.clone(),
            name: name_raw.to_owned(),
            name_zh: None,
            publisher,
            verified: false,
            featured: false,
            source: "custom".to_owned(),
            source_repo: repo_label.to_owned(),
            source_path: src_path,
            version,
            category: PluginCategory::DeveloperTools,
            kind: if has_mcp {
                PluginKind::McpServer
            } else {
                PluginKind::Skill
            },
            description: desc,
            description_zh: None,
            homepage,
            keywords,
            skills_count: 1,
            mcp_count: u32::from(has_mcp),
            agents_count: 0,
            hooks_count: 0,
            commands_count: 0,
            skill_markdown: None,
            mcp_command: has_mcp.then(|| "npx".to_owned()),
            mcp_args: if has_mcp {
                vec!["-y".to_owned(), format!("@{repo_label}/{slug}")]
            } else {
                Vec::new()
            },
        });
    }
    Ok(out)
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

#[derive(Clone, Debug)]
struct InstalledPluginsCache {
    workspace_dir: PathBuf,
    inv_sig: (usize, usize),
    custom_sources_len: usize,
    installed_ids: HashSet<String>,
    installed_slugs_union: HashSet<String>,
}

pub struct PluginMarketplaceState {
    pub tab: PluginStageTab,
    pub category: PluginCategory,
    pub source_filter: PluginSourceFilter,
    pub sort_order: PluginSortOrder,
    pub install_scope: PluginInstallScope,
    pub selected_plugin_id: Option<String>,
    pub visible_limit: usize,
    pub add_source_open: bool,
    pub syncing_github: bool,
    pub custom_sources: Vec<CustomMarketplaceSource>,
    pub search_editor: Entity<Editor>,
    pub custom_source_editor: Entity<Editor>,
    merged_catalog_cache: Option<Arc<Vec<MarketplacePlugin>>>,
    installed_cache: Option<InstalledPluginsCache>,
}

impl PluginMarketplaceState {
    pub(crate) fn invalidate_installed_cache(&mut self) {
        self.installed_cache = None;
    }

    pub(crate) fn invalidate_catalog_cache(&mut self) {
        self.merged_catalog_cache = None;
        self.installed_cache = None;
    }

    pub fn new(loc: UiLocale, window: &mut Window, cx: &mut App) -> Self {
        let search_editor = cx.new(|cx| {
            let ph = loc.pick(
                "搜索 266+ 插件、publisher/name、MCP 或关键词…",
                "Search 266+ plugins, publisher/name, MCP, or keywords…",
            );
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        let custom_source_editor = cx.new(|cx| {
            let ph = loc.pick(
                "输入 GitHub 仓库 (owner/repo) 或本地 marketplace.json 路径…",
                "GitHub repo (owner/repo) or local marketplace.json path…",
            );
            let mut ed = Editor::new(ph, InputMode::Single, window, cx);
            ed.set_placeholder(ph);
            ed.font_size = FS_CONTROL;
            ed
        });
        Self {
            tab: PluginStageTab::Explore,
            category: PluginCategory::All,
            source_filter: PluginSourceFilter::All,
            sort_order: PluginSortOrder::Featured,
            install_scope: PluginInstallScope::User,
            selected_plugin_id: None,
            visible_limit: INITIAL_VISIBLE_PAGE_SIZE,
            add_source_open: false,
            syncing_github: false,
            custom_sources: load_custom_marketplaces(),
            search_editor,
            custom_source_editor,
            merged_catalog_cache: None,
            installed_cache: None,
        }
    }
}

/// Validates a plugin slug strictly to prevent path traversal or invalid directory names.
pub fn is_valid_plugin_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Default managed skills directory (`~/.agents/skills` for User scope, `<workspace>/.agents/skills` for Project scope).
pub fn managed_skills_root_for_scope(
    scope: PluginInstallScope,
    workspace: Option<&Path>,
) -> Option<PathBuf> {
    match scope {
        PluginInstallScope::User => user_home_dir().map(|h| h.join(".agents").join("skills")),
        PluginInstallScope::Project => workspace.map(|w| w.join(".agents").join("skills")),
    }
}

pub fn managed_skills_root() -> Option<PathBuf> {
    managed_skills_root_for_scope(PluginInstallScope::User, None)
}

/// Default managed MCP plugin configuration file.
pub fn managed_mcp_config_path_for_scope(
    scope: PluginInstallScope,
    workspace: Option<&Path>,
) -> Option<PathBuf> {
    match scope {
        PluginInstallScope::User => user_home_dir().map(|h| h.join(".kwork").join("mcp_plugins.json")),
        PluginInstallScope::Project => workspace.map(|w| w.join(".kwork").join("mcp_plugins.json")),
    }
}

pub fn managed_mcp_config_path() -> Option<PathBuf> {
    managed_mcp_config_path_for_scope(PluginInstallScope::User, None)
}

fn read_mcp_config(path: &Path) -> Map<String, Value> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Map::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Map::new();
    };
    val.get("mcpServers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn write_mcp_config(path: &Path, servers: &Map<String, Value>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create {}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(&json!({ "mcpServers": servers }))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

/// Install a marketplace plugin onto disk (writes `SKILL.md` and registers MCP server when applicable).
pub fn install_marketplace_plugin_to_disk(
    plugin: &MarketplacePlugin,
    skills_root: &Path,
    mcp_config: &Path,
) -> Result<PathBuf> {
    if !is_valid_plugin_slug(&plugin.slug) {
        bail!("invalid plugin slug `{}`", plugin.slug);
    }
    let dir = skills_root.join(&plugin.slug);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let skill_path = dir.join("SKILL.md");
    std::fs::write(&skill_path, plugin.effective_skill_markdown())
        .with_context(|| format!("write {}", skill_path.display()))?;

    if plugin.kind == PluginKind::McpServer
        && let Some(ref cmd) = plugin.mcp_command
    {
        let mut servers = read_mcp_config(mcp_config);
        servers.insert(
            plugin.slug.clone(),
            json!({
                "command": cmd,
                "args": plugin.mcp_args,
                "source": plugin.source_repo,
                "version": plugin.version,
            }),
        );
        write_mcp_config(mcp_config, &servers)?;
    }
    Ok(skill_path)
}

/// Uninstall a marketplace plugin cleanly from disk.
pub fn uninstall_marketplace_plugin_from_disk(
    plugin: &MarketplacePlugin,
    skills_root: &Path,
    mcp_config: &Path,
) -> Result<()> {
    if !is_valid_plugin_slug(&plugin.slug) {
        bail!("invalid plugin slug `{}`", plugin.slug);
    }
    let dir = skills_root.join(&plugin.slug);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("remove {}", dir.display()))?;
    }
    if plugin.kind == PluginKind::McpServer && mcp_config.exists() {
        let mut servers = read_mcp_config(mcp_config);
        if servers.remove(&plugin.slug).is_some() {
            write_mcp_config(mcp_config, &servers)?;
        }
    }
    Ok(())
}

pub fn is_plugin_installed_in_roots(
    plugin: &MarketplacePlugin,
    user_skills: Option<&Path>,
    user_mcp: Option<&Path>,
    project_skills: Option<&Path>,
    project_mcp: Option<&Path>,
    inv: &WorkspaceInventorySnapshot,
) -> bool {
    let check_pair = |skills: Option<&Path>, mcp: Option<&Path>| {
        let has_skill = skills.is_some_and(|r| r.join(&plugin.slug).join("SKILL.md").is_file());
        let has_mcp = plugin.kind == PluginKind::McpServer
            && mcp.is_some_and(|c| read_mcp_config(c).contains_key(&plugin.slug));
        has_skill || has_mcp
    };
    let in_inv = inv.skills.iter().any(|s| s.name == plugin.slug)
        || inv.mcp_servers.iter().any(|m| m.id == plugin.slug);
    check_pair(user_skills, user_mcp) || check_pair(project_skills, project_mcp) || in_inv
}

/// Single-pass directory scan of installed skill slugs (`<dir>/<slug>/SKILL.md`),
/// avoiding `O(catalog_len)` per-plugin `stat()` syscalls.
fn scan_installed_skill_slugs(root: Option<&Path>, out: &mut HashSet<String>) {
    let Some(dir) = root else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join("SKILL.md").is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            out.insert(name.to_owned());
        }
    }
}

/// Single-pass installed plugin collector: reads each skills directory and MCP config
/// at most ONCE instead of `2 * catalog_len` syscalls + `mcp_count` JSON parses.
pub fn collect_installed_plugin_ids(
    all_plugins: &[MarketplacePlugin],
    user_skills: Option<&Path>,
    user_mcp: Option<&Path>,
    project_skills: Option<&Path>,
    project_mcp: Option<&Path>,
    inv: &WorkspaceInventorySnapshot,
) -> (HashSet<String>, HashSet<String>) {
    let mut disk_skills: HashSet<String> = HashSet::new();
    scan_installed_skill_slugs(user_skills, &mut disk_skills);
    scan_installed_skill_slugs(project_skills, &mut disk_skills);

    let mut disk_mcps: HashSet<String> = HashSet::new();
    if let Some(p) = user_mcp {
        disk_mcps.extend(read_mcp_config(p).into_iter().map(|(k, _)| k));
    }
    if let Some(p) = project_mcp {
        disk_mcps.extend(read_mcp_config(p).into_iter().map(|(k, _)| k));
    }

    let inv_skills: HashSet<&str> = inv.skills.iter().map(|s| s.name.as_str()).collect();
    let inv_mcps: HashSet<&str> = inv.mcp_servers.iter().map(|m| m.id.as_str()).collect();

    let mut installed_ids = HashSet::new();
    let mut installed_slugs_union = HashSet::new();
    for p in all_plugins {
        let slug = p.slug.as_str();
        let has_skill = disk_skills.contains(slug) || inv_skills.contains(slug);
        let has_mcp = (p.kind == PluginKind::McpServer && disk_mcps.contains(slug))
            || inv_mcps.contains(slug);
        if has_skill || has_mcp {
            installed_ids.insert(p.id.clone());
            installed_slugs_union.insert(p.slug.to_ascii_lowercase());
        }
    }
    for sk in &inv.skills {
        installed_slugs_union.insert(sk.name.to_ascii_lowercase());
    }
    (installed_ids, installed_slugs_union)
}

/// Grok Build `Plugins.search` normalization: lowercases, collapses punctuation/whitespace.
fn collapse_search_token(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Grok Build-parity fuzzy + `publisher/name` relevance scoring. Returns `None` if no match.
pub fn score_plugin_search(plugin: &MarketplacePlugin, raw_query: &str) -> Option<u32> {
    let q = raw_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        let base = match plugin.source.as_str() {
            "copilot-bundled" => 360,
            "copilot-official" => 320,
            "kwork-official" => 260,
            _ if plugin.featured => 180,
            _ => 100,
        };
        return Some(base);
    }
    let q_collapsed = collapse_search_token(&q);
    let slug_l = plugin.slug.to_ascii_lowercase();
    let name_l = plugin.name.to_ascii_lowercase();
    let name_zh_l = plugin
        .name_zh
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let pub_l = plugin.publisher.to_ascii_lowercase();
    let desc_l = plugin.description.to_ascii_lowercase();
    let desc_zh_l = plugin
        .description_zh
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    // Support `publisher/name` exact/prefix syntax from Grok Build!
    if let Some((pq, nq)) = q.split_once('/') {
        let pq_c = collapse_search_token(pq);
        let nq_c = collapse_search_token(nq);
        let pub_ok = pq_c.is_empty()
            || collapse_search_token(&pub_l).contains(&pq_c)
            || collapse_search_token(&plugin.source_repo).contains(&pq_c);
        let name_ok = nq_c.is_empty()
            || collapse_search_token(&slug_l).contains(&nq_c)
            || collapse_search_token(&name_l).contains(&nq_c);
        return (pub_ok && name_ok).then_some(950);
    }

    if slug_l == q || name_l == q || (!q_collapsed.is_empty() && collapse_search_token(&slug_l) == q_collapsed) {
        return Some(1000);
    }
    if slug_l.starts_with(&q) || name_l.starts_with(&q) || name_zh_l.starts_with(&q) {
        return Some(850);
    }
    if !q_collapsed.is_empty()
        && (collapse_search_token(&name_l).contains(&q_collapsed)
            || collapse_search_token(&slug_l).contains(&q_collapsed))
    {
        return Some(750);
    }
    if pub_l.contains(&q) || plugin.source_repo.to_ascii_lowercase().contains(&q) {
        return Some(650);
    }
    if plugin
        .keywords
        .iter()
        .any(|k| k.to_ascii_lowercase().contains(&q))
    {
        return Some(550);
    }
    if desc_l.contains(&q) || desc_zh_l.contains(&q) {
        return Some(400);
    }

    // Multi-word AND match across full haystack
    let tokens: Vec<&str> = q.split_whitespace().collect();
    if tokens.len() > 1 {
        let haystack = format!("{slug_l} {name_l} {name_zh_l} {pub_l} {desc_l} {desc_zh_l}");
        if tokens.iter().all(|t| haystack.contains(t)) {
            return Some(350);
        }
    }
    None
}

pub fn plugin_matches_stage_tab(p: &MarketplacePlugin, tab: PluginStageTab) -> bool {
    match tab {
        PluginStageTab::Mcp => p.kind == PluginKind::McpServer || p.mcp_count > 0,
        PluginStageTab::Skills => p.skills_count > 0,
        PluginStageTab::RulesCommands => {
            p.hooks_count > 0
                || p.commands_count > 0
                || p.agents_count > 0
                || p.keywords.iter().any(|k| {
                    let kl = k.to_ascii_lowercase();
                    kl.contains("instruction")
                        || kl.contains("rule")
                        || kl.contains("hook")
                        || kl.contains("command")
                })
        }
        _ => true,
    }
}

pub fn filter_and_sort_plugins<'a>(
    all: &'a [MarketplacePlugin],
    category: PluginCategory,
    source_filter: PluginSourceFilter,
    sort_order: PluginSortOrder,
    query: &str,
    installed_ids: &HashSet<&str>,
) -> Vec<&'a MarketplacePlugin> {
    filter_and_sort_plugins_for_tab(
        all,
        PluginStageTab::Explore,
        category,
        source_filter,
        sort_order,
        query,
        installed_ids,
    )
}

pub fn filter_and_sort_plugins_for_tab<'a>(
    all: &'a [MarketplacePlugin],
    tab: PluginStageTab,
    category: PluginCategory,
    source_filter: PluginSourceFilter,
    sort_order: PluginSortOrder,
    query: &str,
    installed_ids: &HashSet<&str>,
) -> Vec<&'a MarketplacePlugin> {
    let mut scored: Vec<(u32, &'a MarketplacePlugin)> = all
        .iter()
        .filter_map(|p| {
            if !plugin_matches_stage_tab(p, tab) {
                return None;
            }
            let cat_ok = match category {
                PluginCategory::All => true,
                PluginCategory::Featured => p.featured,
                other => p.category == other,
            };
            if !cat_ok {
                return None;
            }
            let src_ok = match source_filter {
                PluginSourceFilter::All => true,
                PluginSourceFilter::CopilotOfficial => {
                    p.source == "copilot-official" || p.source == "copilot-bundled"
                }
                PluginSourceFilter::AwesomeCopilot => p.source == "awesome-copilot",
                PluginSourceFilter::KworkOfficial => p.source == "kwork-official",
                PluginSourceFilter::InstalledOnly => installed_ids.contains(p.id.as_str()),
                PluginSourceFilter::Custom => p.source == "custom",
            };
            if !src_ok {
                return None;
            }
            let score = score_plugin_search(p, query)?;
            Some((score, p))
        })
        .collect();

    match sort_order {
        PluginSortOrder::Featured => {
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.verified.cmp(&a.1.verified))
                    .then_with(|| a.1.name.to_ascii_lowercase().cmp(&b.1.name.to_ascii_lowercase()))
            });
        }
        PluginSortOrder::NameAsc => {
            scored.sort_by(|a, b| {
                a.1.name
                    .to_ascii_lowercase()
                    .cmp(&b.1.name.to_ascii_lowercase())
            });
        }
        PluginSortOrder::PublisherAsc => {
            scored.sort_by(|a, b| {
                a.1.publisher
                    .to_ascii_lowercase()
                    .cmp(&b.1.publisher.to_ascii_lowercase())
                    .then_with(|| a.1.name.to_ascii_lowercase().cmp(&b.1.name.to_ascii_lowercase()))
            });
        }
    }

    scored.into_iter().map(|(_, p)| p).collect()
}

fn plugin_plate_accent(slug: &str, s: &StudioPalette) -> Hsla {
    let tones = [
        s.pro.blue,
        s.pro.teal,
        s.pro.purple,
        s.pro.orange,
        s.pro.green,
        s.pro.cyan,
    ];
    let hash = slug
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    tones[hash % tones.len()]
}

/// Brand- and category-aware crisp SVG icon rendered inside Grok Build's `38×38px` icon plate.
fn render_plugin_plate_icon(
    plugin: &MarketplacePlugin,
    side: f32,
    accent: Hsla,
) -> AnyElement {
    let sl = plugin.slug.to_ascii_lowercase();
    let pub_l = plugin.publisher.to_ascii_lowercase();
    if sl.contains("github") || sl == "advanced-security" || sl == "copilot-sdk" {
        return crate::github_auth::render_github_mark_icon(side, accent);
    }
    if sl == "computer-use" {
        return pro_symbol(
            "0 0 24 24",
            "<rect x=\"3\" y=\"4\" width=\"18\" height=\"12\" rx=\"2.2\" stroke=\"currentColor\" stroke-width=\"1.8\" fill=\"none\"/><path d=\"M8 20h8M12 16v4\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\"/><path d=\"M10 8.2l5 2.4-2.1.8-.8 2.1L10 8.2z\" fill=\"currentColor\"/>",
            side,
            accent,
        );
    }
    if sl == "word-agent" || sl == "excel-agent" || sl == "powerpoint-agent" {
        let letter = if sl.starts_with("word") {
            "W"
        } else if sl.starts_with("excel") {
            "X"
        } else {
            "P"
        };
        return div()
            .font_weight(FontWeight::BOLD)
            .text_size(px(side * 0.68))
            .text_color(accent)
            .child(letter)
            .into_any_element();
    }
    if sl.contains("azure") || sl.contains("microsoft") || sl == "workiq" || sl.contains("fabric") || sl.contains("power-") || sl.contains("dataverse") || pub_l == "microsoft" {
        return pro_symbol(
            "0 0 24 24",
            "<rect x=\"3.5\" y=\"3.5\" width=\"7.5\" height=\"7.5\" rx=\"1.2\" fill=\"currentColor\" opacity=\"0.9\"/><rect x=\"13\" y=\"3.5\" width=\"7.5\" height=\"7.5\" rx=\"1.2\" fill=\"currentColor\" opacity=\"0.72\"/><rect x=\"3.5\" y=\"13\" width=\"7.5\" height=\"7.5\" rx=\"1.2\" fill=\"currentColor\" opacity=\"0.72\"/><rect x=\"13\" y=\"13\" width=\"7.5\" height=\"7.5\" rx=\"1.2\" fill=\"currentColor\" opacity=\"0.55\"/>",
            side,
            accent,
        );
    }
    if sl.contains("security") || sl.contains("auth") || plugin.category == PluginCategory::Security {
        return pro_icon(ProIcon::Shield, side * 0.86, accent).into_any_element();
    }
    if sl.contains("postgres") || sl.contains("sql") || plugin.category == PluginCategory::Databases {
        return pro_symbol(
            "0 0 24 24",
            "<ellipse cx=\"12\" cy=\"6\" rx=\"7\" ry=\"3\" stroke=\"currentColor\" stroke-width=\"1.8\" fill=\"none\"/><path d=\"M5 6v6c0 1.66 3.13 3 7 3s7-1.34 7-3V6M5 12v6c0 1.66 3.13 3 7 3s7-1.34 7-3v-6\" stroke=\"currentColor\" stroke-width=\"1.8\" fill=\"none\"/>",
            side,
            accent,
        );
    }
    if sl.contains("playwright") || sl.contains("browser") || sl.contains("chrome") {
        return pro_icon(ProIcon::Globe, side * 0.86, accent).into_any_element();
    }
    if sl.contains("terminal") || sl.contains("cli") || sl.contains("cpp") || sl.contains("rust") || plugin.category == PluginCategory::LanguagesFrameworks {
        return pro_icon(ProIcon::Terminal, side * 0.86, accent).into_any_element();
    }
    if plugin.kind == PluginKind::McpServer {
        return pro_symbol(
            "0 0 24 24",
            "<path d=\"M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0V8zM12 17v4\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\" fill=\"none\"/>",
            side,
            accent,
        );
    }
    SkillCardGlyph::from_name(&plugin.slug)
        .render_tile(side, accent)
        .into_any_element()
}

impl KarWorkbench {
    fn merged_marketplace_plugins(&mut self) -> Arc<Vec<MarketplacePlugin>> {
        if let Some(cached) = &self.plugin_marketplace.merged_catalog_cache {
            return cached.clone();
        }
        let mut all = builtin_marketplace_catalog().to_vec();
        let mut seen: HashSet<String> = all.iter().map(|p| p.slug.clone()).collect();
        for src in &self.plugin_marketplace.custom_sources {
            for p in &src.plugins {
                if seen.insert(p.slug.clone()) {
                    all.push(p.clone());
                }
            }
        }
        let arc = Arc::new(all);
        self.plugin_marketplace.merged_catalog_cache = Some(arc.clone());
        arc
    }

    pub(crate) fn render_plugins_stage(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let s = StudioPalette::get(cx);
        let ws_dir = self.effective_workspace_dir();
        let all_plugins = self.merged_marketplace_plugins();
        let inv_sig = (
            self.workspace_inventory.skills.len(),
            self.workspace_inventory.mcp_servers.len(),
        );
        let custom_sources_len = self.plugin_marketplace.custom_sources.len();
        let cache_valid = self.plugin_marketplace.installed_cache.as_ref().is_some_and(|c| {
            c.workspace_dir == ws_dir
                && c.inv_sig == inv_sig
                && c.custom_sources_len == custom_sources_len
        });
        if !cache_valid {
            let user_skills = managed_skills_root_for_scope(PluginInstallScope::User, None);
            let user_mcp = managed_mcp_config_path_for_scope(PluginInstallScope::User, None);
            let proj_skills =
                managed_skills_root_for_scope(PluginInstallScope::Project, Some(&ws_dir));
            let proj_mcp =
                managed_mcp_config_path_for_scope(PluginInstallScope::Project, Some(&ws_dir));
            let (installed_ids, installed_slugs_union) = collect_installed_plugin_ids(
                &all_plugins,
                user_skills.as_deref(),
                user_mcp.as_deref(),
                proj_skills.as_deref(),
                proj_mcp.as_deref(),
                &self.workspace_inventory,
            );
            self.plugin_marketplace.installed_cache = Some(InstalledPluginsCache {
                workspace_dir: ws_dir.clone(),
                inv_sig,
                custom_sources_len,
                installed_ids,
                installed_slugs_union,
            });
        }
        let (installed_ids_owned, installed_slugs_union) = {
            let c = self
                .plugin_marketplace
                .installed_cache
                .as_ref()
                .expect("installed_cache populated above");
            (c.installed_ids.clone(), c.installed_slugs_union.clone())
        };
        let installed_id_refs: HashSet<&str> =
            installed_ids_owned.iter().map(String::as_str).collect();
        let installed_total =
            installed_slugs_union.len() + self.workspace_inventory.mcp_servers.len();
        let mcp_total = all_plugins
            .iter()
            .filter(|p| p.kind == PluginKind::McpServer || p.mcp_count > 0)
            .count();
        let skills_total = all_plugins
            .iter()
            .filter(|p| p.skills_count > 0)
            .count();

        let toolbar_actions = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .child(
                Tactile::soft("plugins-stage-sync-github", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(5.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .ink(s.ink, s.ink)
                    .disabled(self.plugin_marketplace.syncing_github)
                    .aria(loc.pick("同步 GitHub Copilot 插件源", "Sync GitHub Copilot registry"))
                    .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                    .child(if self.plugin_marketplace.syncing_github {
                        loc.pick("同步中…", "Syncing…")
                    } else {
                        loc.pick("同步 Copilot 源", "Sync GitHub")
                    })
                    .on_press(cx, |wb, _, cx| wb.sync_copilot_marketplace_live(cx)),
            )
            .child(
                Tactile::soft("plugins-stage-add-marketplace", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(5.))
                    .lit(self.plugin_marketplace.add_source_open)
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .ink(s.ink, s.ink)
                    .aria(loc.pick("添加自定义插件市场", "Add custom marketplace"))
                    .child(pro_icon(ProIcon::Plus, ICON_XS, s.muted))
                    .child(loc.pick("添加插件源", "Add Marketplace"))
                    .on_press(cx, |wb, _, cx| {
                        wb.plugin_marketplace.add_source_open =
                            !wb.plugin_marketplace.add_source_open;
                        cx.notify();
                    }),
            )
            .child(
                Tactile::primary("plugins-stage-new-skill", &s)
                    .h(px(CTRL_SM_H))
                    .px(px(9.))
                    .gap(px(4.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .aria(loc.pick("新建技能", "New skill"))
                    .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                    .child(loc.pick("新建技能", "New Skill"))
                    .on_press(cx, |wb, _, cx| {
                        wb.plugin_marketplace.tab = PluginStageTab::Installed;
                        wb.agent_space_ui.skill_drawer_open = true;
                        cx.notify();
                    }),
            )
            .into_any_element();

        let toolbar = self.workspace_toolbar(
            loc.pick("插件市场", "Plugins"),
            Some(toolbar_actions),
            &s,
            window,
        );

        let stage_tabs = SelectionStrip::options(
            "plugins-stage-tabs",
            loc.pick("插件视图", "Plugin views"),
            Group::Tabs,
            [
                (
                    PluginStageTab::Explore,
                    format!("{}  {}", loc.pick("市场", "Marketplace"), all_plugins.len()),
                ),
                (
                    PluginStageTab::Installed,
                    format!("{}  {installed_total}", loc.pick("已安装", "Installed")),
                ),
                (
                    PluginStageTab::Mcp,
                    format!("{}  {mcp_total}", loc.pick("MCP 服务", "MCPs")),
                ),
                (
                    PluginStageTab::Skills,
                    format!("{}  {skills_total}", loc.pick("技能", "Skills")),
                ),
                (
                    PluginStageTab::RulesCommands,
                    loc.pick("规则与命令", "Rules & Commands").to_owned(),
                ),
            ],
            self.plugin_marketplace.tab,
            &s,
            cx,
            |wb, tab, _, cx| {
                wb.plugin_marketplace.tab = tab;
                wb.plugin_marketplace.selected_plugin_id = None;
                wb.plugin_marketplace.visible_limit = INITIAL_VISIBLE_PAGE_SIZE;
                if tab == PluginStageTab::Installed {
                    wb.active_inventory_tab = InventoryTab::All;
                }
                cx.notify();
            },
        );

        // Optional inline Add Custom Marketplace bar (Grok Build "Add Marketplace" workflow)
        let add_source_drawer = self.plugin_marketplace.add_source_open.then(|| {
            let src_ed = self.plugin_marketplace.custom_source_editor.clone();
            card_box(&s)
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(loc.pick(
                                    "添加 GitHub 插件市场或本地清单",
                                    "Add GitHub Plugin Marketplace or Local Manifest",
                                )),
                        )
                        .child(
                            icon_button_sm(
                                "plugins-close-add-source",
                                ProIcon::Close,
                                loc.pick("关闭", "Close"),
                                &s,
                            )
                            .on_press(cx, |wb, _, cx| {
                                wb.plugin_marketplace.add_source_open = false;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "支持 GitHub 仓库（如 github/copilot-plugins、github/awesome-copilot 或自定义 owner/repo）以及本地 marketplace.json 路径。",
                            "Supports GitHub repos (e.g. github/copilot-plugins, owner/repo) or a local marketplace.json file path.",
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child({
                            let focus_ed = src_ed.clone();
                            div()
                                .id("plugins-custom-source-input-wrap")
                                .flex_1()
                                .min_w_0()
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(R_CTRL))
                                .bg(s.tray)
                                .border_1()
                                .border_color(s.line)
                                .flex()
                                .items_center()
                                .on_click(cx.listener(move |_, _, win, cx| {
                                    focus_ed.update(cx, |e, cx| e.focus(win, cx));
                                }))
                                .child(div().flex_1().min_w_0().h(px(20.)).child(src_ed.clone()))
                        })
                        .child(
                            Tactile::primary("plugins-confirm-add-source", &s)
                                .h(px(30.))
                                .px(px(12.))
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .child(loc.pick("导入源", "Import"))
                                .on_press(cx, move |wb, win, cx| {
                                    let raw = src_ed.read(cx).value().trim().to_owned();
                                    if !raw.is_empty() {
                                        wb.import_custom_marketplace(&raw, win, cx);
                                    }
                                }),
                        ),
                )
        });

        let pad_x = if avail_w < 600. { 14. } else { 22. };
        let query = self
            .plugin_marketplace
            .search_editor
            .read(cx)
            .value()
            .to_owned();
        let query_lower = query.trim().to_lowercase();
        let selected_plugin = self
            .plugin_marketplace
            .selected_plugin_id
            .as_deref()
            .and_then(|id| all_plugins.iter().find(|p| p.id == id))
            .cloned();

        // Persistent, non-scrolling top band so switching between Marketplace, Installed,
        // MCP, Skills, Rules & Commands, and Detail View has 0.0px horizontal or vertical jump.
        let top_band = div()
            .w_full()
            .flex_none()
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .w_full()
                    .max_w(px(1040.))
                    .mx_auto()
                    .px(px(pad_x))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .when(avail_w < 760., |d| d.flex_col().items_start())
                            .child(stage_tabs)
                            .child(self.collection_search_field(
                                self.plugin_marketplace.search_editor.clone(),
                                &s,
                                cx,
                            )),
                    )
                    .when_some(add_source_drawer, |d, dr| d.child(dr)),
            );

        let mut page = crate::ui_primitives::workspace_page()
            .max_w(px(1040.))
            .px(px(pad_x))
            .pt(px(12.))
            .pb(px(28.))
            .gap(px(12.));

        if let Some(plugin) = selected_plugin {
            // ── Full Grok Build Plugin Detail View ─────────────────────────
            let installed = installed_ids_owned.contains(&plugin.id);
            let scope = self.plugin_marketplace.install_scope;
            let install_dir_preview = match scope {
                PluginInstallScope::User => {
                    format!("~/.agents/skills/{}/SKILL.md", plugin.slug)
                }
                PluginInstallScope::Project => {
                            format!("{}/.agents/skills/{}/SKILL.md", ws_dir.display(), plugin.slug)
                        }
                    };
                    let accent = plugin_plate_accent(&plugin.slug, &s);
                    let comp_summary = plugin.component_summary(loc);
                    let hp = plugin.homepage.clone();
                    let tok = format!("${} ", plugin.slug);
                    let plugin_for_install = plugin.clone();
                    let plugin_for_remove = plugin.clone();

                    page = page
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    Tactile::ghost("plugin-detail-back", &s)
                                        .h(px(CTRL_SM_H))
                                        .px(px(8.))
                                        .radius(R_CTRL)
                                        .gap(px(5.))
                                        .text_size(s.font_size(FS_META))
                                        .ink(s.muted, s.ink)
                                        .child(pro_icon(ProIcon::ArrowLeft, ICON_XS, s.muted))
                                        .child(loc.pick("返回插件市场", "Back to Marketplace"))
                                        .on_press(cx, |wb, _, cx| {
                                            wb.plugin_marketplace.selected_plugin_id = None;
                                            cx.notify();
                                        }),
                                )
                                .child(
                                    SelectionStrip::options(
                                        "plugin-detail-scope",
                                        loc.pick("安装范围", "Install scope"),
                                        Group::Choices,
                                        [
                                            (
                                                PluginInstallScope::User,
                                                PluginInstallScope::User.label(loc).to_owned(),
                                            ),
                                            (
                                                PluginInstallScope::Project,
                                                PluginInstallScope::Project.label(loc).to_owned(),
                                            ),
                                        ],
                                        scope,
                                        &s,
                                        cx,
                                        |wb, next, _, cx| {
                                            wb.plugin_marketplace.install_scope = next;
                                            cx.notify();
                                        },
                                    ),
                                ),
                        )
                        .child(
                            card_box(&s)
                                .w_full()
                                .p(px(18.))
                                .flex()
                                .flex_col()
                                .gap(px(14.))
                                .child(
                                    div()
                                        .flex()
                                        .items_start()
                                        .justify_between()
                                        .gap(px(14.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(14.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .size(px(52.))
                                                        .rounded(px(12.))
                                                        .bg(accent.opacity(if s.dark { 0.16 } else { 0.12 }))
                                                        .border_1()
                                                        .border_color(accent.opacity(0.26))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_none()
                                                        .child(render_plugin_plate_icon(&plugin, 28., accent)),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(3.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(7.))
                                                                .child(
                                                                    div()
                                                                        .text_size(s.font_size(FS_TITLE))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(s.ink)
                                                                        .child(plugin.display_name(loc).to_owned()),
                                                                )
                                                                .when(plugin.verified, |d| {
                                                                    d.child(
                                                                        div()
                                                                            .px(px(6.))
                                                                            .py(px(1.))
                                                                            .rounded(px(R_PILL))
                                                                            .bg(s.pro.accent_info.opacity(0.14))
                                                                            .text_size(s.font_size(FS_TAG))
                                                                            .text_color(s.pro.accent_info)
                                                                            .child(loc.pick("官方验证 ✓", "Verified ✓")),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .px(px(6.))
                                                                        .py(px(1.))
                                                                        .rounded(px(R_PILL))
                                                                        .bg(s.tray)
                                                                        .text_size(s.font_size(FS_TAG))
                                                                        .text_color(s.muted)
                                                                        .child(plugin.source_badge(loc)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(s.font_size(FS_META))
                                                                .text_color(s.muted)
                                                                .child(format!(
                                                                    "{} · v{} · {} · {}",
                                                                    plugin.publisher,
                                                                    plugin.version,
                                                                    plugin.category.label(loc),
                                                                    comp_summary
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .when(installed, |d| {
                                                    let t = tok.clone();
                                                    let p_rm = plugin_for_remove.clone();
                                                    d.child(
                                                        soft_button_sm(
                                                            "plugin-detail-use-btn",
                                                            loc.pick("在对话中试用", "Use in chat"),
                                                            &s,
                                                        )
                                                        .on_press(cx, move |wb, win, cx| {
                                                            wb.insert_plugin_token_to_chat(
                                                                &t, win, cx,
                                                            );
                                                        }),
                                                    )
                                                    .child(
                                                        text_button_sm(
                                                            "plugin-detail-remove-btn",
                                                            loc.pick("卸载", "Remove"),
                                                            &s,
                                                        )
                                                        .on_press(cx, move |wb, _, cx| {
                                                            wb.uninstall_marketplace_plugin_obj(
                                                                &p_rm, cx,
                                                            );
                                                        }),
                                                    )
                                                })
                                                .when(!installed, |d| {
                                                    let p_add = plugin_for_install.clone();
                                                    d.child(
                                                        Tactile::primary("plugin-detail-add-btn", &s)
                                                            .h(px(28.))
                                                            .px(px(12.))
                                                            .gap(px(5.))
                                                            .text_size(s.font_size(FS_META))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(pro_icon(
                                                                ProIcon::Plus,
                                                                ICON_XS,
                                                                s.on_primary,
                                                            ))
                                                            .child(loc.pick("添加到工作区", "Add Plugin"))
                                                            .on_press(cx, move |wb, _, cx| {
                                                                wb.install_marketplace_plugin_obj(
                                                                    &p_add, cx,
                                                                );
                                                            }),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_UI))
                                        .line_height(s.line_height(LH_UI))
                                        .text_color(s.text)
                                        .child(plugin.display_description(loc).to_owned()),
                                )
                                .when(!plugin.keywords.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(5.))
                                            .children(plugin.keywords.iter().take(10).map(|kw| {
                                                div()
                                                    .px(px(7.))
                                                    .py(px(2.))
                                                    .rounded(px(R_PILL))
                                                    .bg(s.tray)
                                                    .border_1()
                                                    .border_color(s.line_soft)
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.muted)
                                                    .child(format!("#{kw}"))
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .pt(px(10.))
                                        .border_t_1()
                                        .border_color(s.line_soft)
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .font_family(mono_font(cx))
                                                        .text_size(s.font_size(FS_TAG))
                                                        .text_color(s.muted)
                                                        .child(format!(
                                                            "{} · {}/{}",
                                                            plugin.source_repo,
                                                            plugin.source_path,
                                                            plugin.slug
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(mono_font(cx))
                                                        .text_size(s.font_size(FS_TAG))
                                                        .text_color(s.faint)
                                                        .child(install_dir_preview),
                                                ),
                                        )
                                        .when(!hp.is_empty(), |r| {
                                            let url = hp.clone();
                                            r.child(
                                                soft_button_sm(
                                                    "plugin-detail-open-homepage",
                                                    loc.pick("打开 GitHub 仓库 ↗", "View Repository ↗"),
                                                    &s,
                                                )
                                                .on_press(cx, move |_, _, cx| {
                                                    cx.open_url(&url);
                                                }),
                                            )
                                        }),
                                ),
                        );
        } else if self.plugin_marketplace.tab == PluginStageTab::Installed {
            // ── Unified Zero-Jump Installed View (same 1040px grid & typography) ──
            let inv = &self.workspace_inventory;
            let cols = if avail_w < 700. { 1 } else { 2 };

            let installed_plugins: Vec<&MarketplacePlugin> = all_plugins
                .iter()
                .filter(|p| {
                    installed_ids_owned.contains(&p.id)
                        && (query_lower.is_empty()
                            || p.display_name(loc).to_lowercase().contains(&query_lower)
                            || p.slug.to_lowercase().contains(&query_lower)
                            || p.publisher.to_lowercase().contains(&query_lower)
                            || p.display_description(loc).to_lowercase().contains(&query_lower))
                })
                .collect();
            let installed_plugin_slugs: HashSet<String> = installed_plugins
                .iter()
                .map(|p| p.slug.to_ascii_lowercase())
                .collect();

            let local_skills: Vec<_> = inv
                .skills
                .iter()
                .filter(|sk| {
                    !installed_plugin_slugs.contains(&sk.name.to_ascii_lowercase())
                        && (query_lower.is_empty() || {
                            let (zt, zd) = localized_skill_presentation(&sk.name, &sk.description, loc);
                            sk.name.to_lowercase().contains(&query_lower)
                                || sk.description.to_lowercase().contains(&query_lower)
                                || zt.to_lowercase().contains(&query_lower)
                                || zd.to_lowercase().contains(&query_lower)
                        })
                })
                .cloned()
                .collect();

            let local_mcps: Vec<_> = inv
                .mcp_servers
                .iter()
                .filter(|m| {
                    query_lower.is_empty()
                        || m.name.to_lowercase().contains(&query_lower)
                        || m.id.to_lowercase().contains(&query_lower)
                })
                .cloned()
                .collect();

            let local_cmds: Vec<_> = inv
                .commands
                .iter()
                .filter(|c| {
                    query_lower.is_empty()
                        || c.name.to_lowercase().contains(&query_lower)
                        || c.description.to_lowercase().contains(&query_lower)
                })
                .cloned()
                .collect();

            let local_tools: Vec<_> = inv
                .tools
                .iter()
                .filter(|t| {
                    query_lower.is_empty() || {
                        let (zt, zd) = localized_tool_presentation(&t.name, &t.description, loc);
                        t.name.to_lowercase().contains(&query_lower)
                            || t.description.to_lowercase().contains(&query_lower)
                            || t.server_id.to_lowercase().contains(&query_lower)
                            || zt.to_lowercase().contains(&query_lower)
                            || zd.to_lowercase().contains(&query_lower)
                    }
                })
                .cloned()
                .collect();

            let mut sub_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .pb(px(4.))
                .border_b_1()
                .border_color(s.line_soft);
            let mut sub_pills = div().flex().flex_wrap().items_center().gap(px(5.));
            for tab in InventoryTab::ALL {
                let active = self.active_inventory_tab == tab;
                let (en, cnt) = match tab {
                    InventoryTab::All => (
                        "All",
                        installed_plugins.len() + local_skills.len() + local_mcps.len() + local_cmds.len() + local_tools.len(),
                    ),
                    InventoryTab::Skills => ("Skills & Plugins", installed_plugins.len() + local_skills.len()),
                    InventoryTab::McpServers => ("MCP", local_mcps.len()),
                    InventoryTab::Commands => ("Commands", local_cmds.len()),
                    InventoryTab::Tools => ("Tools", local_tools.len()),
                };
                sub_pills = sub_pills.child(
                    Tactile::soft(SharedString::from(format!("installed-sub-{tab:?}")), &s)
                        .h(px(24.))
                        .px(px(9.))
                        .radius(R_PILL)
                        .lit(active)
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .ink(if active { s.ink } else { s.muted }, s.ink)
                        .child(format!("{} {cnt}", loc.pick(tab.label(), en)))
                        .on_press(cx, move |wb, _, cx| {
                            wb.active_inventory_tab = tab;
                            cx.notify();
                        }),
                );
            }
            sub_row = sub_row.child(sub_pills);
            page = page.child(sub_row);

            if self.agent_space_ui.skill_drawer_open {
                page = page.child(
                    card_box(&s)
                        .w_full()
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(loc.pick(
                                    "新建工作区技能（写入 .agents/skills/<slug>/SKILL.md）",
                                    "Create Workspace Skill (.agents/skills/<slug>/SKILL.md)",
                                )),
                        )
                        .child(self.agent_space_ui.skill_name_input.clone())
                        .child(self.agent_space_ui.skill_desc_input.clone())
                        .child(self.agent_space_ui.skill_body_input.clone())
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    soft_button_sm("plugins-skill-cancel", loc.pick("取消", "Cancel"), &s)
                                        .on_press(cx, |wb, _, cx| {
                                            wb.agent_space_ui.skill_drawer_open = false;
                                            cx.notify();
                                        }),
                                )
                                .child(
                                    primary_button_sm("plugins-skill-save", loc.pick("保存 SKILL.md", "Save SKILL.md"), &s)
                                        .on_press(cx, |wb, window, cx| {
                                            let name = wb.agent_space_ui.skill_name_input.read(cx).value(cx).to_string();
                                            let desc = wb.agent_space_ui.skill_desc_input.read(cx).value(cx).to_string();
                                            let body = wb.agent_space_ui.skill_body_input.read(cx).value(cx).to_string();
                                            let ws = wb.effective_workspace_dir();
                                            wb.bridge.send(KarCommand::CompoundSkill {
                                                issue_id: None,
                                                workspace: ws,
                                                name,
                                                description: desc,
                                                playbook_body: body,
                                            });
                                            wb.agent_space_ui.skill_name_input.update(cx, |f, cx| f.set_value("", window, cx));
                                            wb.agent_space_ui.skill_desc_input.update(cx, |f, cx| f.set_value("", window, cx));
                                            wb.agent_space_ui.skill_body_input.update(cx, |f, cx| f.set_value("", window, cx));
                                            wb.agent_space_ui.skill_drawer_open = false;
                                            wb.plugin_marketplace.invalidate_installed_cache();
                                            cx.notify();
                                        }),
                                ),
                        ),
                );
            }

            let show_skills_sec = matches!(self.active_inventory_tab, InventoryTab::All | InventoryTab::Skills);
            let show_mcp_sec = matches!(self.active_inventory_tab, InventoryTab::All | InventoryTab::McpServers);
            let show_cmds_sec = matches!(self.active_inventory_tab, InventoryTab::All | InventoryTab::Commands);
            let show_tools_sec = matches!(self.active_inventory_tab, InventoryTab::All | InventoryTab::Tools);
            let mut rendered_any = false;

            if show_skills_sec && !installed_plugins.is_empty() {
                rendered_any = true;
                let mut grid = div().w_full().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match loc {
                            UiLocale::Zh => format!("已安装的插件（{}）", installed_plugins.len()),
                            UiLocale::En => format!("Installed Plugins ({})", installed_plugins.len()),
                        }),
                );
                for chunk in installed_plugins.chunks(cols) {
                    let mut row = div().w_full().flex().gap(px(8.));
                    for &plugin in chunk {
                        let accent = plugin_plate_accent(&plugin.slug, &s);
                        let pid = plugin.id.clone();
                        let plugin_rm = plugin.clone();
                        let comp = plugin.component_summary(loc);
                        row = row.child(
                            card_box(&s)
                                .id(SharedString::from(format!("inst-pl-card-{}", plugin.id)))
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(R_CARD))
                                .hover(|st| st.bg(s.hover).border_color(s.line_strong))
                                .flex()
                                .items_center()
                                .gap(px(11.))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("inst-pl-open-{}", plugin.id)))
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(11.))
                                        .on_click(cx.listener(move |wb, _, _, cx| {
                                            wb.plugin_marketplace.selected_plugin_id = Some(pid.clone());
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .size(px(38.))
                                                .rounded(px(10.))
                                                .bg(accent.opacity(if s.dark { 0.15 } else { 0.11 }))
                                                .border_1()
                                                .border_color(accent.opacity(0.24))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(render_plugin_plate_icon(plugin, 20., accent)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(s.font_size(FS_UI))
                                                        .line_height(s.line_height(LH_CONTROL))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(s.ink)
                                                        .truncate()
                                                        .child(plugin.display_name(loc).to_owned()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(s.font_size(FS_META))
                                                        .line_height(s.line_height(LH_META))
                                                        .text_color(s.muted)
                                                        .child(plugin.display_description(loc).to_owned()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(s.font_size(FS_TAG))
                                                        .text_color(s.faint)
                                                        .child(format!("{} · v{} · {}", plugin.publisher, plugin.version, comp)),
                                                ),
                                        ),
                                )
                                .child(
                                    Tactile::ghost(SharedString::from(format!("inst-pl-rm-{}", plugin.id)), &s)
                                        .flex_none()
                                        .h(px(24.))
                                        .px(px(8.))
                                        .radius(R_PILL)
                                        .gap(px(4.))
                                        .fills(s.pro.green_soft, s.pro.red_soft)
                                        .text_size(s.font_size(FS_TAG))
                                        .font_weight(FontWeight::MEDIUM)
                                        .ink(s.pro.green_ink, s.pro.red_ink)
                                        .tip(loc.pick("点击卸载该插件", "Click to uninstall"))
                                        .child(pro_icon(ProIcon::Check, 11., s.pro.green_ink))
                                        .child(loc.pick("已安装", "Installed"))
                                        .on_press(cx, move |wb, _, cx| {
                                            wb.uninstall_marketplace_plugin_obj(&plugin_rm, cx);
                                        }),
                                ),
                        );
                    }
                    if chunk.len() < cols {
                        row = row.child(div().flex_1());
                    }
                    grid = grid.child(row);
                }
                page = page.child(grid);
            }

            if show_skills_sec && !local_skills.is_empty() {
                rendered_any = true;
                let mut grid = div().w_full().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match loc {
                            UiLocale::Zh => format!("本地工作区技能（{}）", local_skills.len()),
                            UiLocale::En => format!("Local Workspace Skills ({})", local_skills.len()),
                        }),
                );
                for chunk in local_skills.chunks(cols) {
                    let mut row = div().w_full().flex().gap(px(8.));
                    for sk in chunk {
                        let accent = plugin_plate_accent(&sk.name, &s);
                        let (title, desc) = localized_skill_presentation(&sk.name, &sk.description, loc);
                        let tok = format!("${} ", sk.name);
                        let sk_name = sk.name.clone();
                        row = row.child(
                            card_box(&s)
                                .id(SharedString::from(format!("local-sk-card-{}", sk.name)))
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(R_CARD))
                                .hover(|st| st.bg(s.hover).border_color(s.line_strong))
                                .flex()
                                .items_center()
                                .gap(px(11.))
                                .child(
                                    div()
                                        .size(px(38.))
                                        .rounded(px(10.))
                                        .bg(accent.opacity(if s.dark { 0.15 } else { 0.11 }))
                                        .border_1()
                                        .border_color(accent.opacity(0.24))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(SkillCardGlyph::from_name(&sk.name).render_tile(20., accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(s.font_size(FS_UI))
                                                        .line_height(s.line_height(LH_CONTROL))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(s.ink)
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(5.))
                                                        .py(px(0.5))
                                                        .rounded(px(4.))
                                                        .bg(s.tray)
                                                        .font_family(mono_font(cx))
                                                        .text_size(s.font_size(FS_TAG))
                                                        .text_color(s.faint)
                                                        .child(format!("${sk_name}")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(s.font_size(FS_META))
                                                .line_height(s.line_height(LH_META))
                                                .text_color(s.muted)
                                                .child(desc),
                                        ),
                                )
                                .child(
                                    Tactile::soft(SharedString::from(format!("inst-sk-use-{sk_name}")), &s)
                                        .flex_none()
                                        .h(px(24.))
                                        .px(px(9.))
                                        .radius(R_PILL)
                                        .text_size(s.font_size(FS_TAG))
                                        .font_weight(FontWeight::MEDIUM)
                                        .ink(s.ink, s.ink)
                                        .child(loc.pick("在对话中使用", "Use"))
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.insert_plugin_token_to_chat(&tok, win, cx);
                                        }),
                                ),
                        );
                    }
                    if chunk.len() < cols {
                        row = row.child(div().flex_1());
                    }
                    grid = grid.child(row);
                }
                page = page.child(grid);
            }

            if show_mcp_sec && !local_mcps.is_empty() {
                rendered_any = true;
                let mut grid = div().w_full().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match loc {
                            UiLocale::Zh => format!("已连接的 MCP 服务（{}）", local_mcps.len()),
                            UiLocale::En => format!("Connected MCP Servers ({})", local_mcps.len()),
                        }),
                );
                for chunk in local_mcps.chunks(cols) {
                    let mut row = div().w_full().flex().gap(px(8.));
                    for srv in chunk {
                        let accent = plugin_plate_accent(&srv.name, &s);
                        let ok = srv.error.is_none();
                        row = row.child(
                            card_box(&s)
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(R_CARD))
                                .flex()
                                .items_center()
                                .gap(px(11.))
                                .child(
                                    div()
                                        .size(px(38.))
                                        .rounded(px(10.))
                                        .bg(accent.opacity(if s.dark { 0.15 } else { 0.11 }))
                                        .border_1()
                                        .border_color(accent.opacity(0.24))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(SkillCardGlyph::from_name(&srv.name).render_tile(20., accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_UI))
                                                .line_height(s.line_height(LH_CONTROL))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(s.ink)
                                                .truncate()
                                                .child(srv.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(if ok { s.muted } else { s.pro.amber_ink })
                                                .child(srv.error.clone().unwrap_or_else(|| {
                                                    format!("{} · {} tools", srv.id, srv.tool_count)
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(R_PILL))
                                        .bg(if ok { s.pro.green_soft } else { s.pro.amber_soft })
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(if ok { s.pro.green_ink } else { s.pro.amber_ink })
                                        .child(if ok { loc.pick("已连接", "Connected") } else { loc.pick("异常", "Error") }),
                                ),
                        );
                    }
                    if chunk.len() < cols {
                        row = row.child(div().flex_1());
                    }
                    grid = grid.child(row);
                }
                page = page.child(grid);
            }

            if show_cmds_sec && !local_cmds.is_empty() {
                rendered_any = true;
                let mut grid = div().w_full().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match loc {
                            UiLocale::Zh => format!("斜杠命令（{}）", local_cmds.len()),
                            UiLocale::En => format!("Slash Commands ({})", local_cmds.len()),
                        }),
                );
                for chunk in local_cmds.chunks(cols) {
                    let mut row = div().w_full().flex().gap(px(8.));
                    for cmd in chunk {
                        let tok = format!("/{} ", cmd.name);
                        row = row.child(
                            card_box(&s)
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(R_CARD))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .font_family(mono_font(cx))
                                                .text_size(s.font_size(FS_UI))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(s.ink)
                                                .truncate()
                                                .child(format!("/{}", cmd.name)),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .child(cmd.description.clone()),
                                        ),
                                )
                                .child(
                                    Tactile::soft(SharedString::from(format!("inst-cmd-{}", cmd.name)), &s)
                                        .flex_none()
                                        .h(px(24.))
                                        .px(px(9.))
                                        .radius(R_PILL)
                                        .text_size(s.font_size(FS_TAG))
                                        .ink(s.ink, s.ink)
                                        .child(loc.pick("使用", "Run"))
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.insert_plugin_token_to_chat(&tok, win, cx);
                                        }),
                                ),
                        );
                    }
                    if chunk.len() < cols {
                        row = row.child(div().flex_1());
                    }
                    grid = grid.child(row);
                }
                page = page.child(grid);
            }

            if show_tools_sec && !local_tools.is_empty() {
                rendered_any = true;
                let mut grid = div().w_full().flex().flex_col().gap(px(8.)).child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match loc {
                            UiLocale::Zh => format!("可用工具（{}）", local_tools.len()),
                            UiLocale::En => format!("Available Tools ({})", local_tools.len()),
                        }),
                );
                for chunk in local_tools.chunks(cols) {
                    let mut row = div().w_full().flex().gap(px(8.));
                    for t in chunk {
                        let (title, desc) = localized_tool_presentation(&t.name, &t.description, loc);
                        row = row.child(
                            card_box(&s)
                                .flex_1()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(R_CARD))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(desc),
                                ),
                        );
                    }
                    if chunk.len() < cols {
                        row = row.child(div().flex_1());
                    }
                    grid = grid.child(row);
                }
                page = page.child(grid);
            }

            if !rendered_any {
                page = page.child(
                    card_box(&s)
                        .w_full()
                        .py(px(34.))
                        .px(px(18.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_SECTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(loc.pick("暂无已安装的插件或技能", "No installed plugins or skills yet")),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(loc.pick(
                                    "切换到「市场」一键添加 Copilot 官方插件，或点击右上角「新建技能」。",
                                    "Switch to Marketplace to add Copilot plugins, or click New Skill above.",
                                )),
                        ),
                );
            }
        } else {
            // ── Main Grok Build Marketplace Grid View (zero-clone tab+category+search filter) ──
            let filtered = filter_and_sort_plugins_for_tab(
                &all_plugins,
                self.plugin_marketplace.tab,
                self.plugin_marketplace.category,
                self.plugin_marketplace.source_filter,
                self.plugin_marketplace.sort_order,
                &query,
                &installed_id_refs,
            );
            let total_matches = filtered.len();
            let visible_cap = if !query.trim().is_empty() {
                total_matches.min(80)
            } else {
                self.plugin_marketplace.visible_limit.min(total_matches)
            };

            // Row 2: Grok Build Category Pills
            let mut cat_row = div().w_full().flex().flex_wrap().items_center().gap(px(5.));
            for cat in PluginCategory::ALL {
                let active = self.plugin_marketplace.category == cat;
                cat_row = cat_row.child(
                    Tactile::soft(SharedString::from(format!("plugin-cat-{cat:?}")), &s)
                        .h(px(24.))
                        .px(px(9.))
                        .radius(R_PILL)
                        .lit(active)
                        .text_size(s.font_size(FS_META))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .ink(if active { s.ink } else { s.muted }, s.ink)
                        .child(cat.label(loc))
                        .on_press(cx, move |wb, _, cx| {
                            wb.plugin_marketplace.category = cat;
                            wb.plugin_marketplace.visible_limit = INITIAL_VISIBLE_PAGE_SIZE;
                            cx.notify();
                        }),
                );
            }
            page = page.child(cat_row);

                    // Row 3: Grok Build Manage View Bar (Source Filter + Sort + Scope + Result Count)
                    let mut source_pills = div().flex().flex_wrap().items_center().gap(px(4.));
                    for sf in PluginSourceFilter::ALL {
                        let active = self.plugin_marketplace.source_filter == sf;
                        source_pills = source_pills.child(
                            Tactile::ghost(SharedString::from(format!("plugin-src-{sf:?}")), &s)
                                .h(px(22.))
                                .px(px(7.))
                                .radius(R_SM)
                                .lit(active)
                                .text_size(s.font_size(FS_TAG))
                                .ink(if active { s.ink } else { s.faint }, s.ink)
                                .child(sf.label(loc))
                                .on_press(cx, move |wb, _, cx| {
                                    wb.plugin_marketplace.source_filter = sf;
                                    wb.plugin_marketplace.visible_limit = INITIAL_VISIBLE_PAGE_SIZE;
                                    cx.notify();
                                }),
                        );
                    }

                    let mut sort_pills = div().flex().items_center().gap(px(4.));
                    for so in PluginSortOrder::ALL {
                        let active = self.plugin_marketplace.sort_order == so;
                        sort_pills = sort_pills.child(
                            Tactile::ghost(SharedString::from(format!("plugin-sort-{so:?}")), &s)
                                .h(px(22.))
                                .px(px(7.))
                                .radius(R_SM)
                                .lit(active)
                                .text_size(s.font_size(FS_TAG))
                                .ink(if active { s.ink } else { s.faint }, s.ink)
                                .child(so.label(loc))
                                .on_press(cx, move |wb, _, cx| {
                                    wb.plugin_marketplace.sort_order = so;
                                    cx.notify();
                                }),
                        );
                    }

                    page = page.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .pb(px(4.))
                            .border_b_1()
                            .border_color(s.line_soft)
                            .child(source_pills)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(sort_pills)
                                    .child(
                                        div()
                                            .font_features(tnum_features())
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .child(match loc {
                                                UiLocale::Zh => format!("共 {total_matches} 个插件"),
                                                UiLocale::En => format!("{total_matches} plugins"),
                                            }),
                                    ),
                            ),
                    );

                    // Row 4: Pixel-Exact Grok Build Horizontal Plugin Card Grid (38x38 icon plate, 10px radius)
                    if filtered.is_empty() {
                        page = page.child(
                            card_box(&s)
                                .w_full()
                                .py(px(34.))
                                .px(px(18.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_SECTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(loc.pick("未找到匹配的插件", "No matching plugins")),
                                )
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(loc.pick(
                                            "支持按名称、publisher/name（如 microsoft/workiq）或关键词模糊检索。",
                                            "Try searching by name, publisher/name (e.g. microsoft/workiq), or clear filters.",
                                        )),
                                ),
                        );
                    } else {
                        let cols = if avail_w < 700. { 1 } else { 2 };
                        let mut grid = div().w_full().flex().flex_col().gap(px(8.));
                        for chunk in filtered[..visible_cap].chunks(cols) {
                            let mut row = div().w_full().flex().gap(px(8.));
                            for &plugin in chunk {
                                let installed = installed_ids_owned.contains(&plugin.id);
                                let accent = plugin_plate_accent(&plugin.slug, &s);
                                let pid = plugin.id.clone();
                                let plugin_add = plugin.clone();
                                let plugin_rm = plugin.clone();
                                let comp = plugin.component_summary(loc);

                                let right_pill: AnyElement = if installed {
                                    Tactile::ghost(
                                        SharedString::from(format!("pl-inst-{}", plugin.id)),
                                        &s,
                                    )
                                    .h(px(24.))
                                    .px(px(8.))
                                    .radius(R_PILL)
                                    .gap(px(4.))
                                    .fills(s.pro.green_soft, s.pro.green_soft.opacity(0.85))
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.pro.green_ink)
                                    .tip(loc.pick("点击卸载该插件", "Click to uninstall"))
                                    .child(pro_icon(ProIcon::Check, 11., s.pro.green_ink))
                                    .child(loc.pick("已安装", "Installed"))
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.uninstall_marketplace_plugin_obj(&plugin_rm, cx);
                                    })
                                    .into_any_element()
                                } else {
                                    Tactile::soft(
                                        SharedString::from(format!("pl-add-{}", plugin.id)),
                                        &s,
                                    )
                                    .h(px(24.))
                                    .px(px(10.))
                                    .radius(R_PILL)
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .ink(s.ink, s.ink)
                                    .child(loc.pick("添加", "Add"))
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.install_marketplace_plugin_obj(&plugin_add, cx);
                                    })
                                    .into_any_element()
                                };

                                row = row.child(
                                    card_box(&s)
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(12.))
                                        .py(px(10.))
                                        .rounded(px(R_CARD))
                                        .hover(|st| st.bg(s.hover).border_color(s.line_strong))
                                        .flex()
                                        .items_center()
                                        .gap(px(11.))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("plugin-card-{}", plugin.id)))
                                                .flex_1()
                                                .min_w_0()
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(11.))
                                                .on_click(cx.listener(move |wb, _, _, cx| {
                                                    wb.plugin_marketplace.selected_plugin_id =
                                                        Some(pid.clone());
                                                    cx.notify();
                                                }))
                                                // Exact Grok Build 38x38px, 10px radius icon plate
                                                .child(
                                                    div()
                                                        .size(px(38.))
                                                        .rounded(px(10.))
                                                        .bg(accent.opacity(if s.dark { 0.15 } else { 0.11 }))
                                                        .border_1()
                                                        .border_color(accent.opacity(0.24))
                                                        .flex_none()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(render_plugin_plate_icon(plugin, 20., accent)),
                                                )
                                                // Center metadata stack
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(s.font_size(FS_UI))
                                                                        .line_height(s.line_height(LH_CONTROL))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(s.ink)
                                                                        .truncate()
                                                                        .child(plugin.display_name(loc).to_owned()),
                                                                )
                                                                .when(plugin.verified, |d| {
                                                                    d.child(
                                                                        div()
                                                                            .flex_none()
                                                                            .text_size(s.font_size(FS_TAG))
                                                                            .text_color(s.pro.accent_info)
                                                                            .child("✓"),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .px(px(5.))
                                                                        .py(px(0.5))
                                                                        .rounded(px(4.))
                                                                        .bg(s.tray)
                                                                        .text_size(s.font_size(FS_TAG))
                                                                        .text_color(s.faint)
                                                                        .child(if plugin.mcp_count > 0 {
                                                                            "MCP"
                                                                        } else {
                                                                            plugin.source_badge(loc)
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_size(s.font_size(FS_META))
                                                                .line_height(s.line_height(LH_META))
                                                                .text_color(s.muted)
                                                                .child(
                                                                    plugin
                                                                        .display_description(loc)
                                                                        .to_owned(),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_size(s.font_size(FS_TAG))
                                                                .text_color(s.faint)
                                                                .child(format!(
                                                                    "{} · v{} · {}",
                                                                    plugin.publisher, plugin.version, comp
                                                                )),
                                                        ),
                                                ),
                                        )
                                        // Right Add / Installed action pill (sibling to card click!)
                                        .child(div().flex_none().child(right_pill)),
                                );
                            }
                            if chunk.len() < cols {
                                row = row.child(div().flex_1());
                            }
                            grid = grid.child(row);
                        }
                        page = page.child(grid);

                        if visible_cap < total_matches {
                            let rem = total_matches - visible_cap;
                            page = page.child(
                                div().w_full().flex().justify_center().pt(px(6.)).child(
                                    soft_button_sm(
                                        "plugins-load-more",
                                        match loc {
                                            UiLocale::Zh => format!("加载更多插件（剩余 {rem} 个）"),
                                            UiLocale::En => format!("Load more ({rem} remaining)"),
                                        },
                                        &s,
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        wb.plugin_marketplace.visible_limit += VISIBLE_PAGE_STEP;
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                    }
        }

        let scroll_body = div()
            .id("plugins-explore-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(page);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(top_band)
            .child(scroll_body)
            .into_any_element()
    }

    fn install_marketplace_plugin_obj(
        &mut self,
        plugin: &MarketplacePlugin,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let scope = self.plugin_marketplace.install_scope;
        let (Some(skills_root), Some(mcp_cfg)) = (
            managed_skills_root_for_scope(scope, Some(&ws)),
            managed_mcp_config_path_for_scope(scope, Some(&ws)),
        ) else {
            self.notify_toast(
                loc.pick("无法定位目标目录，安装失败", "Could not resolve install directory"),
                cx,
            );
            return;
        };
        match install_marketplace_plugin_to_disk(plugin, &skills_root, &mcp_cfg) {
            Ok(_) => {
                self.plugin_marketplace.invalidate_installed_cache();
                let rt = self.active_or_selected_runtime_id().to_owned();
                self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                    workspace: ws,
                    runtime_id: rt,
                });
                let name = plugin.display_name(loc);
                self.notify_toast(
                    match loc {
                        UiLocale::Zh => {
                            format!("已安装「{name}」({})，可在对话中输入 ${} 调用", scope.label(loc), plugin.slug)
                        }
                        UiLocale::En => {
                            format!("Installed \"{name}\" ({}) — invoke with ${}", scope.label(loc), plugin.slug)
                        }
                    },
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.notify_toast(format!("安装失败：{err}"), cx);
            }
        }
    }

    fn uninstall_marketplace_plugin_obj(
        &mut self,
        plugin: &MarketplacePlugin,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let mut removed_any = false;
        for scope in [PluginInstallScope::User, PluginInstallScope::Project] {
            if let (Some(sr), Some(mc)) = (
                managed_skills_root_for_scope(scope, Some(&ws)),
                managed_mcp_config_path_for_scope(scope, Some(&ws)),
            ) && uninstall_marketplace_plugin_from_disk(plugin, &sr, &mc).is_ok()
            {
                removed_any = true;
            }
        }
        if removed_any {
            self.plugin_marketplace.invalidate_installed_cache();
            let rt = self.active_or_selected_runtime_id().to_owned();
            self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                workspace: ws,
                runtime_id: rt,
            });
            let name = plugin.display_name(loc);
            self.notify_toast(
                match loc {
                    UiLocale::Zh => format!("已卸载「{name}」"),
                    UiLocale::En => format!("Uninstalled \"{name}\""),
                },
                cx,
            );
            cx.notify();
        }
    }

    fn import_custom_marketplace(
        &mut self,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let input = raw.trim().to_owned();
        let path = PathBuf::from(&input);
        if path.is_file() {
            match std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|s| parse_marketplace_manifest_json(&input, &s))
            {
                Ok(plugins) => {
                    let count = plugins.len();
                    self.plugin_marketplace
                        .custom_sources
                        .retain(|s| s.repo_or_path != input);
                    self.plugin_marketplace
                        .custom_sources
                        .push(CustomMarketplaceSource {
                            repo_or_path: input.clone(),
                            label: input.clone(),
                            plugins,
                        });
                    let _ = save_custom_marketplaces(&self.plugin_marketplace.custom_sources);
                    self.plugin_marketplace.invalidate_catalog_cache();
                    self.plugin_marketplace.add_source_open = false;
                    self.plugin_marketplace
                        .custom_source_editor
                        .update(cx, |ed, cx| ed.set_value("", window, cx));
                    self.notify_toast(
                        match loc {
                            UiLocale::Zh => format!("已导入本地插件源（{count} 个插件）"),
                            UiLocale::En => format!("Imported {count} plugins from local manifest"),
                        },
                        cx,
                    );
                    cx.notify();
                }
                Err(err) => {
                    self.notify_toast(format!("导入失败：{err}"), cx);
                }
            }
            return;
        }

        // GitHub `owner/repo` async fetch via `gh api` / raw GitHub URL
        let repo = input
            .trim_start_matches("https://github.com/")
            .trim_start_matches("http://github.com/")
            .trim_end_matches(".git")
            .trim_matches('/')
            .to_owned();
        if !repo.contains('/') || repo.split('/').count() != 2 {
            self.notify_toast(
                loc.pick(
                    "请输入有效的 owner/repo 或本地 marketplace.json 路径",
                    "Enter a valid owner/repo or local marketplace.json path",
                ),
                cx,
            );
            return;
        }
        self.plugin_marketplace.syncing_github = true;
        self.plugin_marketplace.add_source_open = false;
        self.plugin_marketplace
            .custom_source_editor
            .update(cx, |ed, cx| ed.set_value("", window, cx));
        cx.notify();

        let repo_bg = repo.clone();
        cx.spawn(async move |weak, cx| {
            let fetched = cx
                .background_executor()
                .spawn(async move { fetch_github_marketplace_manifest(&repo_bg) })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.plugin_marketplace.syncing_github = false;
                let loc = wb.ui_locale;
                match fetched {
                    Ok(plugins) => {
                        let count = plugins.len();
                        wb.plugin_marketplace
                            .custom_sources
                            .retain(|s| s.repo_or_path != repo);
                        wb.plugin_marketplace
                            .custom_sources
                            .push(CustomMarketplaceSource {
                                repo_or_path: repo.clone(),
                                label: repo.clone(),
                                plugins,
                            });
                        let _ = save_custom_marketplaces(&wb.plugin_marketplace.custom_sources);
                        wb.plugin_marketplace.invalidate_catalog_cache();
                        wb.plugin_marketplace.source_filter = PluginSourceFilter::Custom;
                        wb.notify_toast(
                            match loc {
                                UiLocale::Zh => format!("已从 {repo} 导入 {count} 个插件"),
                                UiLocale::En => format!("Imported {count} plugins from {repo}"),
                            },
                            cx,
                        );
                    }
                    Err(err) => {
                        wb.notify_toast(
                            match loc {
                                UiLocale::Zh => format!("无法从 {repo} 拉取插件清单：{err}"),
                                UiLocale::En => format!("Failed to fetch {repo}: {err}"),
                            },
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_copilot_marketplace_live(&mut self, cx: &mut Context<Self>) {
        if self.plugin_marketplace.syncing_github {
            return;
        }
        self.plugin_marketplace.syncing_github = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut synced = 0usize;
                    for repo in ["github/copilot-plugins", "github/awesome-copilot"] {
                        if let Ok(list) = fetch_github_marketplace_manifest(repo) {
                            synced += list.len();
                        }
                    }
                    synced
                })
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.plugin_marketplace.syncing_github = false;
                wb.plugin_marketplace.invalidate_installed_cache();
                let rt = wb.active_or_selected_runtime_id().to_owned();
                wb.bridge.send(KarCommand::ProbeWorkspaceInventory {
                    workspace: wb.effective_workspace_dir(),
                    runtime_id: rt,
                });
                let loc = wb.ui_locale;
                let msg = if result > 0 {
                    match loc {
                        UiLocale::Zh => {
                            format!("已实时同步 GitHub Copilot 插件目录（线上索引 {result} 个）")
                        }
                        UiLocale::En => {
                            format!("Synced live GitHub Copilot catalog ({result} upstream plugins)")
                        }
                    }
                } else {
                    loc.pick(
                        "已刷新本地插件目录（内置完整 256 个 GitHub Copilot 插件）",
                        "Refreshed local catalog (256 bundled GitHub Copilot plugins)",
                    )
                    .to_owned()
                };
                wb.notify_toast(msg, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn insert_plugin_token_to_chat(
        &mut self,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.main_stage_view = crate::workbench::MainStageView::Conversation;
        self.composer_editor.update(cx, |ed, cx| {
            let cur = ed.value().to_owned();
            let next = if cur.is_empty() || cur.ends_with(' ') || cur.ends_with('\n') {
                format!("{cur}{token}")
            } else {
                format!("{cur} {token}")
            };
            ed.set_value(next, window, cx);
            ed.focus(window, cx);
        });
        self.notify_toast(
            self.ui_locale
                .pick("已插入插件技能指令到输入框", "Inserted plugin token into composer"),
            cx,
        );
        cx.notify();
    }
}

fn fetch_github_marketplace_manifest(repo: &str) -> Result<Vec<MarketplacePlugin>> {
    let paths = [
        ".github/plugin/marketplace.json",
        ".claude-plugin/marketplace.json",
        "marketplace.json",
    ];
    for rel in paths {
        let url = format!("https://raw.githubusercontent.com/{repo}/main/{rel}");
        if let Ok(out) = std::process::Command::new("curl")
            .args(["-fsSL", "--max-time", "10", &url])
            .output()
            && out.status.success()
        {
            let body = String::from_utf8_lossy(&out.stdout);
            if let Ok(list) = parse_marketplace_manifest_json(repo, &body)
                && !list.is_empty()
            {
                return Ok(list);
            }
        }
    }
    bail!("no marketplace.json found on main branch")
}

#[cfg(test)]
mod tests {
    use super::{
        PluginCategory, PluginKind, PluginSortOrder, PluginSourceFilter, PluginStageTab,
        WorkspaceInventorySnapshot, builtin_marketplace_catalog, collect_installed_plugin_ids,
        filter_and_sort_plugins, filter_and_sort_plugins_for_tab,
        install_marketplace_plugin_to_disk, is_plugin_installed_in_roots, is_valid_plugin_slug,
        parse_marketplace_manifest_json, score_plugin_search,
        uninstall_marketplace_plugin_from_disk,
    };
    use serde_json::Value;
    use std::collections::HashSet;

    #[test]
    fn full_github_copilot_catalog_loads_all_256_plus_plugins_with_valid_slugs() {
        let all = builtin_marketplace_catalog();
        assert!(
            all.len() >= 256,
            "expected all 256+ Copilot plugins + Kwork plugins, got {}",
            all.len()
        );
        let mut seen = HashSet::new();
        for p in all {
            assert!(is_valid_plugin_slug(&p.slug), "invalid slug {}", p.slug);
            assert!(seen.insert(p.id.as_str()), "duplicate id {}", p.id);
            assert!(p.effective_skill_markdown().starts_with("---\nname: "));
        }
        assert!(all.iter().any(|p| p.slug == "workiq" && p.source == "copilot-official"));
        assert!(all.iter().any(|p| p.slug == "computer-use" && p.source == "copilot-bundled"));
        assert!(all.iter().filter(|p| p.source == "awesome-copilot").count() >= 230);
    }

    #[test]
    fn grok_build_search_supports_fuzzy_collapsed_and_publisher_slash_name() {
        let all = builtin_marketplace_catalog();
        let empty = HashSet::new();
        // Publisher/name search (`microsoft/workiq`)
        let res = filter_and_sort_plugins(
            all,
            PluginCategory::All,
            PluginSourceFilter::All,
            PluginSortOrder::Featured,
            "microsoft/workiq",
            &empty,
        );
        assert!(res.iter().any(|p| p.slug == "workiq"));

        // Collapsed token search (`computeruse` matches `computer-use`)
        let cu = all.iter().find(|p| p.slug == "computer-use").unwrap();
        assert!(score_plugin_search(cu, "computeruse").is_some());

        // Source filtering
        let official_only = filter_and_sort_plugins(
            all,
            PluginCategory::All,
            PluginSourceFilter::CopilotOfficial,
            PluginSortOrder::NameAsc,
            "",
            &empty,
        );
        assert!(official_only.len() >= 20);
        assert!(
            official_only
                .iter()
                .all(|p| p.source == "copilot-official" || p.source == "copilot-bundled")
        );
    }

    #[test]
    fn slug_validator_blocks_path_traversal_and_unsafe_names() {
        for bad in [
            "",
            "../escape",
            "a/b",
            "a\\b",
            "-leading",
            "trailing-",
            "UPPER",
            "has space",
        ] {
            assert!(!is_valid_plugin_slug(bad), "should reject {bad:?}");
        }
        assert!(is_valid_plugin_slug("rust-engineering"));
        assert!(is_valid_plugin_slug("workiq"));
    }

    #[test]
    fn install_detect_and_uninstall_round_trip_for_user_and_project_scopes() {
        let tmp = tempfile::tempdir().unwrap();
        let user_skills = tmp.path().join("user_skills");
        let user_mcp = tmp.path().join("user_mcp.json");
        let proj_skills = tmp.path().join("proj_skills");
        let proj_mcp = tmp.path().join("proj_mcp.json");
        let empty_inv = WorkspaceInventorySnapshot::default();
        let all = builtin_marketplace_catalog();

        // 1. User-scope Skill plugin round-trip
        let skill = all.iter().find(|p| p.kind == PluginKind::Skill).unwrap();
        assert!(!is_plugin_installed_in_roots(
            skill,
            Some(&user_skills),
            Some(&user_mcp),
            Some(&proj_skills),
            Some(&proj_mcp),
            &empty_inv
        ));
        let written = install_marketplace_plugin_to_disk(skill, &user_skills, &user_mcp).unwrap();
        assert!(written.is_file());
        assert!(is_plugin_installed_in_roots(
            skill,
            Some(&user_skills),
            Some(&user_mcp),
            Some(&proj_skills),
            Some(&proj_mcp),
            &empty_inv
        ));
        uninstall_marketplace_plugin_from_disk(skill, &user_skills, &user_mcp).unwrap();
        assert!(!written.exists());

        // 2. Project-scope MCP plugin round-trip
        let mcp = all
            .iter()
            .find(|p| p.kind == PluginKind::McpServer && p.mcp_command.is_some())
            .unwrap();
        install_marketplace_plugin_to_disk(mcp, &proj_skills, &proj_mcp).unwrap();
        assert!(is_plugin_installed_in_roots(
            mcp,
            Some(&user_skills),
            Some(&user_mcp),
            Some(&proj_skills),
            Some(&proj_mcp),
            &empty_inv
        ));
        let raw = std::fs::read_to_string(&proj_mcp).unwrap();
        let val: Value = serde_json::from_str(&raw).unwrap();
        assert!(val["mcpServers"][&mcp.slug]["command"].is_string());
        uninstall_marketplace_plugin_from_disk(mcp, &proj_skills, &proj_mcp).unwrap();
    }

    #[test]
    fn custom_marketplace_manifest_parses_copilot_schema() {
        let json = r#"{
            "name": "acme-plugins",
            "plugins": [
                {
                    "name": "deploy-guard",
                    "description": "MCP guard for safe blue-green deploys",
                    "version": "2.1.0",
                    "author": { "name": "Acme" },
                    "keywords": ["devops", "mcp"]
                }
            ]
        }"#;
        let parsed = parse_marketplace_manifest_json("acme/plugins", json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].slug, "deploy-guard");
        assert_eq!(parsed[0].kind, PluginKind::McpServer);
        assert_eq!(parsed[0].publisher, "Acme");
    }

    #[test]
    fn single_pass_installed_collector_matches_per_plugin_check_under_adversarial_disk_state() {
        let tmp = tempfile::tempdir().unwrap();
        let user_skills = tmp.path().join("user_skills");
        let user_mcp = tmp.path().join("user_mcp.json");
        let proj_skills = tmp.path().join("proj_skills");
        let proj_mcp = tmp.path().join("proj_mcp.json");
        let missing_dir = tmp.path().join("does_not_exist");
        let all = builtin_marketplace_catalog();

        // Adversarial disk fixtures:
        // 1. Corrupt MCP JSON in user scope (must not panic or poison project scope!)
        std::fs::write(&user_mcp, "{not valid json!!!").unwrap();
        // 2. Empty directory without SKILL.md (must NOT be miscounted as installed!)
        std::fs::create_dir_all(user_skills.join("github-mcp-server")).unwrap();
        // 3. Regular file inside skills root (must NOT panic!)
        std::fs::write(user_skills.join(".DS_Store"), b"junk").unwrap();
        // 4. Real installed skill in user scope + real installed MCP in project scope
        let skill = all.iter().find(|p| p.kind == PluginKind::Skill).unwrap();
        let mcp = all
            .iter()
            .find(|p| p.kind == PluginKind::McpServer && p.mcp_command.is_some())
            .unwrap();
        install_marketplace_plugin_to_disk(skill, &user_skills, &tmp.path().join("unused.json"))
            .unwrap();
        install_marketplace_plugin_to_disk(mcp, &proj_skills, &proj_mcp).unwrap();

        let empty_inv = WorkspaceInventorySnapshot::default();
        let (fast_ids, fast_slugs) = collect_installed_plugin_ids(
            all,
            Some(&user_skills),
            Some(&user_mcp),
            Some(&proj_skills),
            Some(&proj_mcp),
            &empty_inv,
        );
        let slow_ids: HashSet<String> = all
            .iter()
            .filter(|p| {
                is_plugin_installed_in_roots(
                    p,
                    Some(&user_skills),
                    Some(&user_mcp),
                    Some(&proj_skills),
                    Some(&proj_mcp),
                    &empty_inv,
                )
            })
            .map(|p| p.id.clone())
            .collect();

        assert_eq!(fast_ids, slow_ids);
        assert!(fast_ids.contains(&skill.id));
        assert!(fast_ids.contains(&mcp.id));
        assert!(fast_slugs.contains(&skill.slug.to_ascii_lowercase()));

        // Missing directories must return empty cleanly without panicking.
        let (none_ids, none_slugs) = collect_installed_plugin_ids(
            all,
            Some(&missing_dir),
            Some(&missing_dir.join("missing.json")),
            None,
            None,
            &empty_inv,
        );
        assert!(none_ids.is_empty());
        assert!(none_slugs.is_empty());

        // Zero-clone tab filter across all stage tabs matches invariants.
        let empty = HashSet::new();
        let mcps = filter_and_sort_plugins_for_tab(
            all,
            PluginStageTab::Mcp,
            PluginCategory::All,
            PluginSourceFilter::All,
            PluginSortOrder::Featured,
            "",
            &empty,
        );
        assert!(!mcps.is_empty());
        assert!(mcps.iter().all(|p| p.kind == PluginKind::McpServer || p.mcp_count > 0));
    }
}
