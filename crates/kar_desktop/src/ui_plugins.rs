//! Full-stage Kwork Plugin Marketplace (`插件市场`): browse curated skills & MCP plugins,
//! install/uninstall them cleanly to disk, inspect details, and manage installed capabilities.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use gpui::{prelude::*, *};
use kui::primitives::{
    editor::{Editor, InputMode},
    pro_icons::{ProIcon, pro_icon},
};
use serde_json::{Map, Value, json};

use crate::{
    kar_bridge::KarCommand,
    studio_hub::{InventoryTab, WorkspaceInventorySnapshot},
    ui_motion::{
        Tactile, icon_button_sm,
        selection::{Group, SelectionStrip},
        soft_button_sm, text_button_sm,
    },
    ui_primitives::{
        FS_META, FS_TAG, FS_TITLE, FS_UI, ICON_XS, LH_META, LH_UI, R_CARD, R_CTRL, R_PILL,
        SkillCardGlyph, StudioPalette, UiLocale, card_box, mono_font, tnum_features,
    },
    workbench::KarWorkbench,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginStageTab {
    #[default]
    Explore,
    Installed,
    Mcp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginCategory {
    #[default]
    All,
    DevTools,
    Productivity,
    DocsOffice,
    QualityTest,
    McpExtensions,
}

impl PluginCategory {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::DevTools,
        Self::Productivity,
        Self::DocsOffice,
        Self::QualityTest,
        Self::McpExtensions,
    ];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::All => loc.pick("全部", "All"),
            Self::DevTools => loc.pick("开发工具", "Developer"),
            Self::Productivity => loc.pick("效率协作", "Collaboration"),
            Self::DocsOffice => loc.pick("文档办公", "Docs & Office"),
            Self::QualityTest => loc.pick("测试与质量", "QA & Security"),
            Self::McpExtensions => loc.pick("MCP 扩展", "MCP Servers"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug)]
pub struct CatalogPlugin {
    pub id: &'static str,
    pub slug: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub tagline_zh: &'static str,
    pub tagline_en: &'static str,
    pub description_zh: &'static str,
    pub description_en: &'static str,
    pub category: PluginCategory,
    pub kind: PluginKind,
    pub author: &'static str,
    pub version: &'static str,
    pub skill_markdown: &'static str,
    pub mcp_command: Option<&'static str>,
    pub mcp_args: &'static [&'static str],
}

pub const MARKETPLACE_CATALOG: &[CatalogPlugin] = &[
    CatalogPlugin {
        id: "kwork-github-workflow",
        slug: "github-workflow",
        name_zh: "GitHub 仓库与 PR 协作",
        name_en: "GitHub Workflow",
        tagline_zh: "规范化创建 Issue、审查 Pull Request、检查 CI 状态并生成变更摘要。",
        tagline_en: "Structured PR reviews, issue triage, CI inspection, and release summaries.",
        description_zh: "为智能体提供一套 GitHub 协作标准流程：读取 diff 与提交历史、核对 CI 检查结果、撰写清晰的 PR 描述与审阅意见，并在修改前后自动核对分支与远端状态。",
        description_en: "Equips agents with disciplined GitHub practices: diff inspection, CI status verification, clean PR descriptions, and branch safety checks.",
        category: PluginCategory::DevTools,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.2.0",
        skill_markdown: "---\nname: github-workflow\ndescription: Structured GitHub PR review, issue triage, branch hygiene, and release note workflow.\n---\n\n# GitHub Workflow\n\n1. Inspect `git status`, active branch, and remote tracking before opening or reviewing PRs.\n2. Summarize changes by user impact, verification evidence, and rollback risk.\n3. Verify CI status and address review feedback with focused, atomic commits.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-rust-engineering",
        slug: "rust-engineering",
        name_zh: "Rust & Cargo 工程专家",
        name_en: "Rust Engineering",
        tagline_zh: "严格遵循无 unsafe、零 Clippy 告警、最小扩散修改与全面单元测试规范。",
        tagline_en: "Zero-unsafe, clean Clippy, idiomatic ownership, and thorough unit tests.",
        description_zh: "适合 Rust 工作区开发：强调所有权与错误传播清晰、杜绝 unwrap 隐患、提交前运行 cargo clippy 与目标测试，优先复现问题再修复。",
        description_en: "Guides Rust crates toward idiomatic ownership, structured errors, clean cargo clippy passes, and reproducible regression tests.",
        category: PluginCategory::DevTools,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.1.0",
        skill_markdown: "---\nname: rust-engineering\ndescription: Idiomatic Rust engineering with zero clippy warnings, explicit errors, and targeted cargo tests.\n---\n\n# Rust Engineering\n\n1. Prefer explicit error propagation (`Result`) over `unwrap()` in production paths.\n2. Run `cargo clippy --locked` and targeted `cargo test --locked` after edits.\n3. Keep public APIs minimal, well-typed, and covered by unit + edge-case tests.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-chrome-devtools",
        slug: "chrome-devtools-audit",
        name_zh: "浏览器性能与网络排错",
        name_en: "Browser DevTools Audit",
        tagline_zh: "系统定位网页白屏、接口报错、布局抖动与 Core Web Vitals 瓶颈。",
        tagline_en: "Diagnose console errors, network failures, layout shifts, and page speed.",
        description_zh: "引导智能体按照控制台日志 -> 网络请求状态码 -> DOM 结构 -> 性能时间线的顺序快速定位 Web 应用故障，输出可复现根因与修复验证。",
        description_en: "Walks through console logs, network traces, DOM inspection, and LCP/CLS timing to isolate and fix frontend defects.",
        category: PluginCategory::DevTools,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.0.4",
        skill_markdown: "---\nname: chrome-devtools-audit\ndescription: Systematic frontend debugging across console logs, network requests, layout, and performance.\n---\n\n# Browser DevTools Audit\n\n1. Check console errors and failed network requests first.\n2. Inspect computed layout and viewport overflow at both desktop and compact widths.\n3. Verify fixes by reproducing the original user interaction end to end.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-git-release",
        slug: "git-release-craft",
        name_zh: "Git 提交与版本发布助手",
        name_en: "Git Release Craft",
        tagline_zh: "整理清晰变更日志、核对构建产物、管理语义化 Tag 与发布说明。",
        tagline_en: "Curated changelogs, release artifact verification, and SemVer tagging.",
        description_zh: "在版本发布前自动核查工作区干净度、构建产物完整性、版本号一致性与清晰的人类可读更新日志，避免误提交敏感文件。",
        description_en: "Audits working tree cleanliness, version consistency, build artifacts, and concise human-readable release notes before tagging.",
        category: PluginCategory::DevTools,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.0.2",
        skill_markdown: "---\nname: git-release-craft\ndescription: Release checklist for clean commits, SemVer tags, build verification, and changelogs.\n---\n\n# Git Release Craft\n\n1. Verify `git status` and `git diff --stat` contain no unintended artifacts or secrets.\n2. Group release notes into Highlights, Fixes, and Verification.\n3. Confirm release binaries/packages pass smoke checks before publishing.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-ui-critique",
        slug: "ui-design-critique",
        name_zh: "UI 视觉审美与无障碍审计",
        name_en: "UI Design & A11y Audit",
        tagline_zh: "检查留白、层次对比、深浅色一致性、交互反馈与键盘可达性。",
        tagline_en: "Review typography, spacing hierarchy, light/dark parity, and accessibility.",
        description_zh: "面向桌面端与 Web 界面打磨：消除装饰性噪音，统一字体层级与 1px 细线节奏，验证深浅主题对比度与窄屏自适应表现。",
        description_en: "Evaluates typography hierarchy, spacing rhythm, contrast in light and dark themes, focus indicators, and responsive breakpoints.",
        category: PluginCategory::QualityTest,
        kind: PluginKind::Skill,
        author: "Kwork Design",
        version: "1.3.0",
        skill_markdown: "---\nname: ui-design-critique\ndescription: Visual hierarchy, light/dark theme parity, typography, and accessibility UI audit.\n---\n\n# UI Design & A11y Audit\n\n1. Check visual hierarchy: primary actions stand out without unnecessary chrome or borders.\n2. Verify both Dark and Light themes for contrast, hairline clarity, and text truncation.\n3. Ensure keyboard focus, hover/active feedback, and aria labels are present on interactive controls.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-e2e-qa",
        slug: "e2e-regression-qa",
        name_zh: "端到端与对抗性回归测试",
        name_en: "E2E & Adversarial QA",
        tagline_zh: "构建边界输入、异常恢复、并发竞态与端到端闭环回归用例。",
        tagline_en: "Design edge-case, error-recovery, and end-to-end regression test suites.",
        description_zh: "督促每次功能变更都覆盖空值、超长多字节字符、权限拒绝、损坏持久化文件以及主流程端到端验证。",
        description_en: "Ensures every feature covers empty states, CJK/Unicode input, corrupted persistence recovery, and full end-to-end happy paths.",
        category: PluginCategory::QualityTest,
        kind: PluginKind::Skill,
        author: "Kwork QA",
        version: "1.1.0",
        skill_markdown: "---\nname: e2e-regression-qa\ndescription: Adversarial edge-case and end-to-end regression testing discipline.\n---\n\n# E2E & Adversarial QA\n\n1. Test both the happy path and hostile inputs (empty strings, Unicode/CJK, invalid JSON, path traversal).\n2. Verify persistence round-trips across reload and clean error states.\n3. Keep assertions deterministic and free of flaky sleeps.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-security-scan",
        slug: "security-secrets-scan",
        name_zh: "安全漏洞与凭据泄漏审计",
        name_en: "Security & Secrets Audit",
        tagline_zh: "排查硬编码密钥、路径穿越、命令注入与过宽文件权限问题。",
        tagline_en: "Detect hardcoded tokens, path traversal, command injection, and unsafe permissions.",
        description_zh: "在代码审查阶段重点检查 Token 脱敏、0600 私有凭据权限、用户输入校验以及外部进程参数注入防护。",
        description_en: "Audits token redaction, 0600 credential permissions, input sanitization, and subprocess argument safety.",
        category: PluginCategory::QualityTest,
        kind: PluginKind::Skill,
        author: "Kwork Security",
        version: "1.0.5",
        skill_markdown: "---\nname: security-secrets-scan\ndescription: Code review checklist for secret redaction, file permissions, and injection safety.\n---\n\n# Security & Secrets Audit\n\n1. Never log or commit access tokens, API keys, or private credentials.\n2. Persist local credential files with owner-only `0600` permissions.\n3. Validate all file slugs and external paths to block `..` traversal.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-office-writer",
        slug: "office-report-writer",
        name_zh: "文档、表格与汇报撰写",
        name_en: "Office Report Writer",
        tagline_zh: "结合 Kwork 内置办公套件产出结构清晰的方案文档、数据表与演示稿。",
        tagline_en: "Draft structured Word reports, Excel summaries, and presentation decks.",
        description_zh: "针对项目周报、季度复盘与方案书优化写作结构：结论先行、数据有据可查、去 AI 套话，并直接适配 Kwork Office 文档格式。",
        description_en: "Produces executive-ready reports, tabular metrics, and crisp slide outlines tailored to Kwork Office documents.",
        category: PluginCategory::DocsOffice,
        kind: PluginKind::Skill,
        author: "Kwork Office",
        version: "1.2.1",
        skill_markdown: "---\nname: office-report-writer\ndescription: Executive-ready document, spreadsheet, and slide writing workflow for Kwork Office.\n---\n\n# Office Report Writer\n\n1. Lead with the conclusion, key metrics, and decisions required.\n2. Keep copy concise, concrete, and free of filler clichés.\n3. Structure tables with consistent units and explicit owners/dates.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-rfc-arch",
        slug: "rfc-architecture-doc",
        name_zh: "第一性原理架构方案与 RFC",
        name_en: "First-Principles RFC",
        tagline_zh: "梳理核心问题、方案权衡、数据流、风险清单与分阶段落地计划。",
        tagline_en: "Write crisp RFCs with trade-off analysis, data flow, and phased rollout.",
        description_zh: "用第一性原理拆分复杂系统改造：明确目标与非目标、对比备选方案、列出不变量与回滚路径。",
        description_en: "Breaks down complex architectural changes into goals, non-goals, invariants, trade-offs, and rollback plans.",
        category: PluginCategory::DocsOffice,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.0.3",
        skill_markdown: "---\nname: rfc-architecture-doc\ndescription: First-principles technical RFC template covering goals, trade-offs, invariants, and rollout.\n---\n\n# First-Principles RFC\n\n1. State the exact problem, constraints, and non-goals upfront.\n2. Compare concrete alternatives with latency, complexity, and maintenance trade-offs.\n3. Define verification criteria and rollback steps before implementation.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-daily-ops",
        slug: "daily-briefing-ops",
        name_zh: "每日站会与团队协作汇总",
        name_en: "Team Daily Briefing",
        tagline_zh: "配合自动化任务定时汇总昨日进展、阻塞项与今日优先事项。",
        tagline_en: "Summarize recent commits, open blockers, and top priorities for daily syncs.",
        description_zh: "非常适合与左侧「自动化任务」配合：每天定时扫描项目提交、待处理 Issue 与未完成任务，生成一份 1 分钟可读的团队简报。",
        description_en: "Pairs with Automations to produce a 1-minute team briefing from recent commits, issues, and open tasks.",
        category: PluginCategory::Productivity,
        kind: PluginKind::Skill,
        author: "Kwork Official",
        version: "1.1.0",
        skill_markdown: "---\nname: daily-briefing-ops\ndescription: Concise daily team briefing summarizing shipped work, blockers, and next priorities.\n---\n\n# Team Daily Briefing\n\n1. Collect merged changes and active tasks from the last 24 hours.\n2. Highlight blockers needing human decisions at the top.\n3. Keep the entire briefing scannable in under 60 seconds.\n",
        mcp_command: None,
        mcp_args: &[],
    },
    CatalogPlugin {
        id: "kwork-mcp-context7",
        slug: "mcp-context7",
        name_zh: "Context7 实时开源文档",
        name_en: "Context7 Docs MCP",
        tagline_zh: "接入最新版开源库 API 文档与代码示例，避免过时接口幻觉。",
        tagline_en: "Fetch up-to-date library documentation and API examples via MCP.",
        description_zh: "通过标准 MCP 协议按需查询最新版本的开源框架与 SDK 文档（安装后写入 ~/.kwork/mcp_plugins.json 并生成技能说明）。",
        description_en: "Registers the Context7 MCP server (`npx -y @upstash/context7-mcp`) in `~/.kwork/mcp_plugins.json` alongside a companion skill guide.",
        category: PluginCategory::McpExtensions,
        kind: PluginKind::McpServer,
        author: "Upstash / MCP",
        version: "1.0.0",
        skill_markdown: "---\nname: mcp-context7\ndescription: Use Context7 MCP server to verify latest library APIs before writing integration code.\n---\n\n# Context7 Docs MCP\n\nMCP server configured at `~/.kwork/mcp_plugins.json` (`npx -y @upstash/context7-mcp`).\nResolve library IDs first, then fetch focused API docs for the exact version in `Cargo.toml` or `package.json`.\n",
        mcp_command: Some("npx"),
        mcp_args: &["-y", "@upstash/context7-mcp"],
    },
    CatalogPlugin {
        id: "kwork-mcp-fetch",
        slug: "mcp-web-fetch",
        name_zh: "网页内容抓取与 Markdown 提取",
        name_en: "Web Fetch MCP",
        tagline_zh: "将技术文档、博客与接口说明干净转换为结构化 Markdown 供智能体阅读。",
        tagline_en: "Convert web pages and technical documentation into clean Markdown via MCP.",
        description_zh: "注册官方 MCP Fetch 扩展，方便智能体稳定读取公开技术文档页面并抽取核心正文（安装后写入 ~/.kwork/mcp_plugins.json）。",
        description_en: "Registers the official MCP fetch server (`uvx mcp-server-fetch`) in `~/.kwork/mcp_plugins.json` for clean web-to-markdown reading.",
        category: PluginCategory::McpExtensions,
        kind: PluginKind::McpServer,
        author: "MCP Community",
        version: "1.0.0",
        skill_markdown: "---\nname: mcp-web-fetch\ndescription: Fetch public web documentation cleanly as Markdown using the MCP fetch server.\n---\n\n# Web Fetch MCP\n\nMCP server configured at `~/.kwork/mcp_plugins.json` (`uvx mcp-server-fetch`).\nUse to read technical documentation pages and extract concise Markdown excerpts.\n",
        mcp_command: Some("uvx"),
        mcp_args: &["mcp-server-fetch"],
    },
];

pub struct PluginMarketplaceState {
    pub tab: PluginStageTab,
    pub category: PluginCategory,
    pub search_editor: Entity<Editor>,
    pub selected_plugin_id: Option<String>,
}

impl PluginMarketplaceState {
    pub fn new(loc: UiLocale, window: &mut Window, cx: &mut App) -> Self {
        let search_editor = cx.new(|cx| {
            let mut ed = Editor::new(
                loc.pick("搜索插件、技能或 MCP 服务", "Search plugins, skills or MCP"),
                InputMode::Search,
                window,
                cx,
            );
            ed.font_size = FS_UI;
            ed.set_placeholder(loc.pick("搜索插件、技能或 MCP…", "Search plugins, skills, MCP…"));
            ed
        });
        Self {
            tab: PluginStageTab::Explore,
            category: PluginCategory::All,
            search_editor,
            selected_plugin_id: None,
        }
    }
}

pub fn managed_skills_root() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".agents/skills"))
}

pub fn managed_mcp_config_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".kwork/mcp_plugins.json"))
}

pub fn is_valid_plugin_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
}

fn read_mcp_config(path: &Path) -> Map<String, Value> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Map::new();
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.get("mcpServers").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn write_mcp_config(path: &Path, servers: &Map<String, Value>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let payload = json!({
        "mcpServers": Value::Object(servers.clone()),
    });
    let bytes = serde_json::to_vec_pretty(&payload)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

pub fn install_catalog_plugin(
    plugin: &CatalogPlugin,
    skills_root: &Path,
    mcp_config: &Path,
) -> Result<PathBuf> {
    if !is_valid_plugin_slug(plugin.slug) {
        bail!("非法的插件标识: {}", plugin.slug);
    }
    let skill_dir = skills_root.join(plugin.slug);
    std::fs::create_dir_all(&skill_dir)
        .with_context(|| format!("create {}", skill_dir.display()))?;
    let skill_md = skill_dir.join("SKILL.md");
    std::fs::write(&skill_md, plugin.skill_markdown)
        .with_context(|| format!("write {}", skill_md.display()))?;

    if plugin.kind == PluginKind::McpServer
        && let Some(cmd) = plugin.mcp_command
    {
        let mut servers = read_mcp_config(mcp_config);
        servers.insert(
            plugin.slug.to_owned(),
            json!({
                "command": cmd,
                "args": plugin.mcp_args,
                "enabled": true,
                "source": "kwork-marketplace",
                "version": plugin.version,
            }),
        );
        write_mcp_config(mcp_config, &servers)?;
    }

    Ok(skill_md)
}

pub fn uninstall_catalog_plugin(
    plugin: &CatalogPlugin,
    skills_root: &Path,
    mcp_config: &Path,
) -> Result<()> {
    if !is_valid_plugin_slug(plugin.slug) {
        bail!("非法的插件标识: {}", plugin.slug);
    }
    let skill_dir = skills_root.join(plugin.slug);
    if skill_dir.exists() {
        let canonical_root = skills_root
            .canonicalize()
            .unwrap_or_else(|_| skills_root.to_path_buf());
        let canonical_target = skill_dir
            .canonicalize()
            .unwrap_or_else(|_| skill_dir.clone());
        if !canonical_target.starts_with(&canonical_root) || canonical_target == canonical_root {
            bail!("安全拦截：拒绝删除非托管目录");
        }
        std::fs::remove_dir_all(&canonical_target)
            .with_context(|| format!("remove {}", canonical_target.display()))?;
    }

    if plugin.kind == PluginKind::McpServer && mcp_config.exists() {
        let mut servers = read_mcp_config(mcp_config);
        if servers.remove(plugin.slug).is_some() {
            write_mcp_config(mcp_config, &servers)?;
        }
    }
    Ok(())
}

pub fn is_plugin_installed(
    plugin: &CatalogPlugin,
    skills_root: Option<&Path>,
    mcp_config: Option<&Path>,
    inv: &WorkspaceInventorySnapshot,
) -> bool {
    let on_disk_skill = skills_root
        .is_some_and(|root| root.join(plugin.slug).join("SKILL.md").is_file());
    let on_disk_mcp = plugin.kind == PluginKind::McpServer
        && mcp_config.is_some_and(|cfg| read_mcp_config(cfg).contains_key(plugin.slug));
    let in_inventory = inv.skills.iter().any(|s| s.name == plugin.slug)
        || inv.mcp_servers.iter().any(|m| m.id == plugin.slug);
    on_disk_skill || on_disk_mcp || in_inventory
}

pub fn filter_catalog_plugins<'a>(
    category: PluginCategory,
    query: &str,
) -> Vec<&'a CatalogPlugin> {
    let q = query.trim().to_lowercase();
    MARKETPLACE_CATALOG
        .iter()
        .filter(|p| {
            if category != PluginCategory::All && p.category != category {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            p.slug.to_lowercase().contains(&q)
                || p.name_zh.to_lowercase().contains(&q)
                || p.name_en.to_lowercase().contains(&q)
                || p.tagline_zh.to_lowercase().contains(&q)
                || p.tagline_en.to_lowercase().contains(&q)
                || p.author.to_lowercase().contains(&q)
        })
        .collect()
}

fn catalog_accent(ix: usize, s: &StudioPalette) -> Hsla {
    let tones = [
        s.pro.blue,
        s.pro.teal,
        s.pro.orange,
        s.pro.purple,
        s.pro.green,
        s.pro.cyan,
    ];
    tones[ix % tones.len()]
}

impl KarWorkbench {
    pub(crate) fn render_plugins_stage(
        &mut self,
        avail_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let s = StudioPalette::get(cx);
        let skills_root = managed_skills_root();
        let mcp_cfg = managed_mcp_config_path();
        let installed_catalog_count = MARKETPLACE_CATALOG
            .iter()
            .filter(|p| {
                is_plugin_installed(
                    p,
                    skills_root.as_deref(),
                    mcp_cfg.as_deref(),
                    &self.workspace_inventory,
                )
            })
            .count();
        let installed_total = self
            .workspace_inventory
            .skills
            .len()
            .max(installed_catalog_count);
        let mcp_total = self.workspace_inventory.mcp_servers.len();

        let toolbar_actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Tactile::soft("plugins-stage-refresh", &s)
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(5.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .ink(s.ink, s.ink)
                    .aria(loc.pick("刷新插件列表", "Refresh plugins"))
                    .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                    .child(loc.pick("刷新", "Refresh"))
                    .on_press(cx, |wb, _, cx| {
                        let rt = wb.active_or_selected_runtime_id().to_owned();
                        wb.bridge.send(KarCommand::ProbeWorkspaceInventory {
                            workspace: wb.effective_workspace_dir(),
                            runtime_id: rt,
                        });
                        wb.notify_toast(
                            wb.ui_locale
                                .pick("正在刷新已安装技能与 MCP 服务…", "Refreshing plugins & MCP…"),
                            cx,
                        );
                    }),
            )
            .child(
                Tactile::primary("plugins-stage-new-skill", &s)
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(5.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .aria(loc.pick("新建技能", "New skill"))
                    .child(pro_icon(ProIcon::Plus, ICON_XS, s.on_primary))
                    .child(loc.pick("新建技能", "New skill"))
                    .on_press(cx, |wb, _, cx| {
                        wb.plugin_marketplace.tab = PluginStageTab::Installed;
                        wb.agent_space_ui.skill_drawer_open = true;
                        cx.notify();
                    }),
            )
            .into_any_element();

        let toolbar = self.workspace_toolbar(
            loc.pick("插件市场", "Plugin Marketplace"),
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
                    format!(
                        "{}  {}",
                        loc.pick("探索市场", "Explore"),
                        MARKETPLACE_CATALOG.len()
                    ),
                ),
                (
                    PluginStageTab::Installed,
                    format!("{}  {installed_total}", loc.pick("已安装", "Installed")),
                ),
                (
                    PluginStageTab::Mcp,
                    format!("{}  {mcp_total}", loc.pick("MCP 服务", "MCP Servers")),
                ),
            ],
            self.plugin_marketplace.tab,
            &s,
            cx,
            |wb, tab, _, cx| {
                wb.plugin_marketplace.tab = tab;
                match tab {
                    PluginStageTab::Installed => wb.active_inventory_tab = InventoryTab::Skills,
                    PluginStageTab::Mcp => wb.active_inventory_tab = InventoryTab::McpServers,
                    PluginStageTab::Explore => {}
                }
                cx.notify();
            },
        );

        let body: AnyElement = match self.plugin_marketplace.tab {
            PluginStageTab::Explore => {
                let query = self
                    .plugin_marketplace
                    .search_editor
                    .read(cx)
                    .value()
                    .to_owned();
                let filtered = filter_catalog_plugins(self.plugin_marketplace.category, &query);
                let selected_plugin = self
                    .plugin_marketplace
                    .selected_plugin_id
                    .as_deref()
                    .and_then(|id| MARKETPLACE_CATALOG.iter().find(|p| p.id == id));

                let mut page = crate::ui_primitives::workspace_page()
                    .px(px(if avail_w < 600. { 16. } else { 28. }))
                    .pt(px(16.))
                    .pb(px(32.))
                    .gap(px(16.));

                // Top header bar: Tabs + Search
                page = page.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .when(avail_w < 740., |d| d.flex_col().items_start())
                        .child(stage_tabs)
                        .child(self.collection_search_field(
                            self.plugin_marketplace.search_editor.clone(),
                            &s,
                            cx,
                        )),
                );

                // Category filter row
                let mut cat_row = div().w_full().flex().flex_wrap().items_center().gap(px(6.));
                for cat in PluginCategory::ALL {
                    let active = self.plugin_marketplace.category == cat;
                    cat_row = cat_row.child(
                        Tactile::soft(
                            SharedString::from(format!("plugin-cat-{cat:?}")),
                            &s,
                        )
                        .h(px(28.))
                        .px(px(11.))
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
                            cx.notify();
                        }),
                    );
                }
                page = page.child(cat_row);

                // Optional selected plugin detail inspector card
                if let Some(plugin) = selected_plugin {
                    let installed = is_plugin_installed(
                        plugin,
                        skills_root.as_deref(),
                        mcp_cfg.as_deref(),
                        &self.workspace_inventory,
                    );
                    let slug_token = format!("${} ", plugin.slug);
                    let mcp_cmd_line = plugin.mcp_command.map(|cmd| {
                        if plugin.mcp_args.is_empty() {
                            cmd.to_owned()
                        } else {
                            format!("{cmd} {}", plugin.mcp_args.join(" "))
                        }
                    });
                    page = page.child(
                        card_box(&s)
                            .w_full()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .min_w_0()
                                            .child(
                                                SkillCardGlyph::from_name(plugin.slug)
                                                    .render_tile(34., s.ink),
                                            )
                                            .child(
                                                div()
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
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(s.ink)
                                                                    .child(loc.pick(
                                                                        plugin.name_zh,
                                                                        plugin.name_en,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(6.))
                                                                    .py(px(1.))
                                                                    .rounded(px(R_PILL))
                                                                    .bg(s.tray)
                                                                    .font_family(mono_font(cx))
                                                                    .text_size(s.font_size(FS_TAG))
                                                                    .text_color(s.muted)
                                                                    .child(format!(
                                                                        "${} · v{}",
                                                                        plugin.slug, plugin.version
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(s.font_size(FS_META))
                                                            .text_color(s.muted)
                                                            .child(format!(
                                                                "{} · {}",
                                                                plugin.author,
                                                                plugin.category.label(loc)
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        icon_button_sm(
                                            "plugin-detail-close",
                                            ProIcon::Close,
                                            loc.pick("关闭详情", "Close details"),
                                            &s,
                                        )
                                        .on_press(cx, |wb, _, cx| {
                                            wb.plugin_marketplace.selected_plugin_id = None;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_UI))
                                    .line_height(s.line_height(LH_UI))
                                    .text_color(s.text)
                                    .child(loc.pick(plugin.description_zh, plugin.description_en)),
                            )
                            .when_some(mcp_cmd_line, |card, cmd| {
                                card.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(7.))
                                        .rounded(px(R_CTRL))
                                        .bg(s.tray)
                                        .border_1()
                                        .border_color(s.line_soft)
                                        .font_family(mono_font(cx))
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.ink)
                                        .child(cmd),
                                )
                            })
                            .child(
                                div()
                                    .pt(px(6.))
                                    .border_t_1()
                                    .border_color(s.line_soft)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .font_family(mono_font(cx))
                                            .text_size(s.font_size(FS_TAG))
                                            .text_color(s.faint)
                                            .truncate()
                                            .child(format!("~/.agents/skills/{}/SKILL.md", plugin.slug)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .when(installed, |row| {
                                                let tok = slug_token.clone();
                                                row.child(
                                                    soft_button_sm(
                                                        "plugin-detail-use",
                                                        loc.pick("插入到对话", "Use in chat"),
                                                        &s,
                                                    )
                                                    .on_press(cx, move |wb, win, cx| {
                                                        wb.insert_plugin_token_to_chat(&tok, win, cx);
                                                    }),
                                                )
                                                .child(
                                                    text_button_sm(
                                                        "plugin-detail-uninstall",
                                                        loc.pick("卸载", "Uninstall"),
                                                        &s,
                                                    )
                                                    .on_press(cx, move |wb, _, cx| {
                                                        wb.uninstall_marketplace_plugin(plugin, cx);
                                                    }),
                                                )
                                            })
                                            .when(!installed, |row| {
                                                row.child(
                                                    Tactile::primary("plugin-detail-install", &s)
                                                        .h(px(28.))
                                                        .px(px(11.))
                                                        .gap(px(5.))
                                                        .text_size(s.font_size(FS_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .aria(loc.pick("一键安装", "Install"))
                                                        .child(pro_icon(
                                                            ProIcon::Download,
                                                            ICON_XS,
                                                            s.on_primary,
                                                        ))
                                                        .child(loc.pick("一键安装", "Install"))
                                                        .on_press(cx, move |wb, _, cx| {
                                                            wb.install_marketplace_plugin(
                                                                plugin, cx,
                                                            );
                                                        }),
                                                )
                                            }),
                                    ),
                            ),
                    );
                }

                // Responsive 2-column marketplace catalog grid
                if filtered.is_empty() {
                    page = page.child(
                        card_box(&s)
                            .w_full()
                            .py(px(36.))
                            .px(px(20.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TITLE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(loc.pick("未找到匹配的插件", "No matching plugins")),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(loc.pick(
                                        "试试切换分类或输入其他关键词，也可以点击右上角「新建技能」自定义。",
                                        "Try another keyword or category, or create a custom SKILL.md.",
                                    )),
                            ),
                    );
                } else {
                    let cols = if avail_w < 720. { 1 } else { 2 };
                    let mut grid = div().w_full().flex().flex_col().gap(px(10.));
                    for (row_ix, chunk) in filtered.chunks(cols).enumerate() {
                        let mut row = div().w_full().flex().gap(px(10.));
                        for (col_ix, &plugin) in chunk.iter().enumerate() {
                            let ix = row_ix * cols + col_ix;
                            let installed = is_plugin_installed(
                                plugin,
                                skills_root.as_deref(),
                                mcp_cfg.as_deref(),
                                &self.workspace_inventory,
                            );
                            let selected = self
                                .plugin_marketplace
                                .selected_plugin_id
                                .as_deref()
                                == Some(plugin.id);
                            let accent = catalog_accent(ix, &s);
                            let pid = plugin.id;
                            let tok = format!("${} ", plugin.slug);

                            let action_btn: AnyElement = if installed {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        soft_button_sm(
                                            SharedString::from(format!("plugin-use-{}", plugin.id)),
                                            loc.pick("使用", "Use"),
                                            &s,
                                        )
                                        .on_press(cx, move |wb, win, cx| {
                                            wb.insert_plugin_token_to_chat(&tok, win, cx);
                                        }),
                                    )
                                    .child(
                                        text_button_sm(
                                            SharedString::from(format!("plugin-rm-{}", plugin.id)),
                                            loc.pick("卸载", "Remove"),
                                            &s,
                                        )
                                        .on_press(cx, move |wb, _, cx| {
                                            wb.uninstall_marketplace_plugin(plugin, cx);
                                        }),
                                    )
                                    .into_any_element()
                            } else {
                                soft_button_sm(
                                    SharedString::from(format!("plugin-add-{}", plugin.id)),
                                    loc.pick("安装", "Install"),
                                    &s,
                                )
                                .on_press(cx, move |wb, _, cx| {
                                    wb.install_marketplace_plugin(plugin, cx);
                                })
                                .into_any_element()
                            };

                            row = row.child(
                                card_box(&s)
                                    .id(SharedString::from(format!("plugin-card-{}", plugin.id)))
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(14.))
                                    .rounded(px(R_CARD))
                                    .border_color(if selected { s.line_strong } else { s.line })
                                    .cursor_pointer()
                                    .hover(|st| st.bg(s.hover).border_color(s.line_strong))
                                    .on_click(cx.listener(move |wb, _, _, cx| {
                                        if wb.plugin_marketplace.selected_plugin_id.as_deref()
                                            == Some(pid)
                                        {
                                            wb.plugin_marketplace.selected_plugin_id = None;
                                        } else {
                                            wb.plugin_marketplace.selected_plugin_id =
                                                Some(pid.to_owned());
                                        }
                                        cx.notify();
                                    }))
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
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
                                                            .gap(px(10.))
                                                            .min_w_0()
                                                            .child(
                                                                SkillCardGlyph::from_name(
                                                                    plugin.slug,
                                                                )
                                                                .render_tile(32., accent),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(1.5))
                                                                    .child(
                                                                        div()
                                                                            .text_size(
                                                                                s.font_size(FS_UI),
                                                                            )
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(s.ink)
                                                                            .truncate()
                                                                            .child(loc.pick(
                                                                                plugin.name_zh,
                                                                                plugin.name_en,
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(
                                                                                s.font_size(FS_TAG),
                                                                            )
                                                                            .text_color(s.faint)
                                                                            .truncate()
                                                                            .child(format!(
                                                                                "{} · v{}",
                                                                                plugin.author,
                                                                                plugin.version
                                                                            )),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .when(installed, |d| {
                                                                d.child(
                                                                    div()
                                                                        .px(px(6.))
                                                                        .py(px(1.5))
                                                                        .rounded(px(R_PILL))
                                                                        .bg(s.pro.green_soft)
                                                                        .text_size(
                                                                            s.font_size(FS_TAG),
                                                                        )
                                                                        .text_color(s.pro.green_ink)
                                                                        .child(loc.pick(
                                                                            "已安装",
                                                                            "Installed",
                                                                        )),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .px(px(6.))
                                                                    .py(px(1.5))
                                                                    .rounded(px(R_PILL))
                                                                    .bg(s.tray)
                                                                    .text_size(s.font_size(FS_TAG))
                                                                    .text_color(s.muted)
                                                                    .child(plugin.kind.badge(loc)),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .line_clamp(2)
                                                    .text_size(s.font_size(FS_META))
                                                    .line_height(s.line_height(LH_META))
                                                    .text_color(s.muted)
                                                    .child(loc.pick(
                                                        plugin.tagline_zh,
                                                        plugin.tagline_en,
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .pt(px(8.))
                                            .border_t_1()
                                            .border_color(s.line_soft)
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .font_family(mono_font(cx))
                                                    .font_features(tnum_features())
                                                    .text_size(s.font_size(FS_TAG))
                                                    .text_color(s.faint)
                                                    .truncate()
                                                    .child(format!("${}", plugin.slug)),
                                            )
                                            .child(action_btn),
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

                div()
                    .id("plugins-explore-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(page)
                    .into_any_element()
            }
            PluginStageTab::Installed | PluginStageTab::Mcp => {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(if avail_w < 600. { 16. } else { 28. }))
                            .pt(px(14.))
                            .pb(px(4.))
                            .flex_none()
                            .child(stage_tabs),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_skills_mcp_panel(&s, window, cx)),
                    )
                    .into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }

    fn install_marketplace_plugin(&mut self, plugin: &'static CatalogPlugin, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        let (Some(skills_root), Some(mcp_cfg)) = (managed_skills_root(), managed_mcp_config_path())
        else {
            self.notify_toast(
                loc.pick("无法定位用户目录，安装失败", "Could not resolve home directory"),
                cx,
            );
            return;
        };
        match install_catalog_plugin(plugin, &skills_root, &mcp_cfg) {
            Ok(_) => {
                let rt = self.active_or_selected_runtime_id().to_owned();
                self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                    workspace: self.effective_workspace_dir(),
                    runtime_id: rt,
                });
                let name = loc.pick(plugin.name_zh, plugin.name_en);
                self.notify_toast(
                    match loc {
                        UiLocale::Zh => format!("已安装「{name}」，可在对话中输入 ${} 调用", plugin.slug),
                        UiLocale::En => format!("Installed \"{name}\" — invoke with ${}", plugin.slug),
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

    fn uninstall_marketplace_plugin(
        &mut self,
        plugin: &'static CatalogPlugin,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        let (Some(skills_root), Some(mcp_cfg)) = (managed_skills_root(), managed_mcp_config_path())
        else {
            return;
        };
        match uninstall_catalog_plugin(plugin, &skills_root, &mcp_cfg) {
            Ok(()) => {
                let rt = self.active_or_selected_runtime_id().to_owned();
                self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                    workspace: self.effective_workspace_dir(),
                    runtime_id: rt,
                });
                let name = loc.pick(plugin.name_zh, plugin.name_en);
                self.notify_toast(
                    match loc {
                        UiLocale::Zh => format!("已卸载「{name}」"),
                        UiLocale::En => format!("Uninstalled \"{name}\""),
                    },
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.notify_toast(format!("卸载失败：{err}"), cx);
            }
        }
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
            self.ui_locale.pick("已插入插件技能指令到输入框", "Inserted skill token into composer"),
            cx,
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MARKETPLACE_CATALOG, PluginCategory, PluginKind, WorkspaceInventorySnapshot,
        filter_catalog_plugins, install_catalog_plugin, is_plugin_installed, is_valid_plugin_slug,
        uninstall_catalog_plugin,
    };
    use serde_json::Value;

    #[test]
    fn catalog_slugs_are_unique_valid_and_searchable() {
        let mut seen = std::collections::HashSet::new();
        for p in MARKETPLACE_CATALOG {
            assert!(is_valid_plugin_slug(p.slug), "invalid slug {}", p.slug);
            assert!(seen.insert(p.id), "duplicate id {}", p.id);
            assert!(p.skill_markdown.starts_with("---\nname: "));
        }
        assert!(filter_catalog_plugins(PluginCategory::All, "").len() >= 10);
        assert!(
            filter_catalog_plugins(PluginCategory::DevTools, "rust")
                .iter()
                .any(|p| p.slug == "rust-engineering")
        );
        assert!(
            filter_catalog_plugins(PluginCategory::McpExtensions, "context7")
                .iter()
                .any(|p| p.kind == PluginKind::McpServer)
        );
        assert!(filter_catalog_plugins(PluginCategory::DocsOffice, "nonexistent-xyz").is_empty());
    }

    #[test]
    fn slug_validator_blocks_path_traversal_and_unsafe_names() {
        for bad in ["", "../escape", "a/b", "a\\b", "-leading", "trailing-", "UPPER", "has space"] {
            assert!(!is_valid_plugin_slug(bad), "should reject {bad:?}");
        }
        assert!(is_valid_plugin_slug("rust-engineering"));
        assert!(is_valid_plugin_slug("mcp-context7"));
    }

    #[test]
    fn install_detect_and_uninstall_round_trip_for_skill_and_mcp_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let skills_root = tmp.path().join("skills");
        let mcp_cfg = tmp.path().join("mcp_plugins.json");
        let empty_inv = WorkspaceInventorySnapshot::default();

        // 1. Skill plugin round-trip
        let skill = MARKETPLACE_CATALOG
            .iter()
            .find(|p| p.kind == PluginKind::Skill)
            .unwrap();
        assert!(!is_plugin_installed(skill, Some(&skills_root), Some(&mcp_cfg), &empty_inv));
        let written = install_catalog_plugin(skill, &skills_root, &mcp_cfg).unwrap();
        assert!(written.is_file());
        assert!(is_plugin_installed(skill, Some(&skills_root), Some(&mcp_cfg), &empty_inv));
        uninstall_catalog_plugin(skill, &skills_root, &mcp_cfg).unwrap();
        assert!(!written.exists());
        assert!(!is_plugin_installed(skill, Some(&skills_root), Some(&mcp_cfg), &empty_inv));

        // 2. MCP server plugin round-trip
        let mcp = MARKETPLACE_CATALOG
            .iter()
            .find(|p| p.kind == PluginKind::McpServer)
            .unwrap();
        install_catalog_plugin(mcp, &skills_root, &mcp_cfg).unwrap();
        assert!(is_plugin_installed(mcp, Some(&skills_root), Some(&mcp_cfg), &empty_inv));
        let raw = std::fs::read_to_string(&mcp_cfg).unwrap();
        let val: Value = serde_json::from_str(&raw).unwrap();
        assert!(val["mcpServers"][mcp.slug]["command"].is_string());

        uninstall_catalog_plugin(mcp, &skills_root, &mcp_cfg).unwrap();
        assert!(!is_plugin_installed(mcp, Some(&skills_root), Some(&mcp_cfg), &empty_inv));
        let raw_after = std::fs::read_to_string(&mcp_cfg).unwrap();
        let val_after: Value = serde_json::from_str(&raw_after).unwrap();
        assert!(val_after["mcpServers"].get(mcp.slug).is_none());
    }
}
