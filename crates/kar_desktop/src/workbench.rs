//! The one window: architectural shell geometry (`AppShell` inset sheets), application state,
//! KUI Command Palette (`⌘K`), and everything a person can do in Kar Desktop.
//!
//! Rendering lives in the `ui_*` modules. This file owns the state those modules draw and the
//! actions they trigger, and talks to Kar strictly through [`KarBridgeHandle`].

mod aster_plan;
mod build_tasks;
pub(crate) mod database;
mod file_explorer;
mod debug;
mod ide_plugins_panel;
mod ide_session;
mod ide_surface;
mod commands;
mod chat_goal;
mod hardware;
mod klang;
mod language;
mod navigation;
mod problems;
pub(crate) mod profiler;
pub(crate) mod project_props;
pub(crate) mod visual_designer;
mod refactor;
mod search;
pub(crate) use hardware::speech_suffix;
pub(crate) use build_tasks::SourceLocation;
pub(crate) use source::editor_text;
mod slash_actions;
mod planning;
mod resize;
mod read_receipts;
mod provider_sign_in;
mod source;
mod test_explorer;
mod windows_build;
pub(crate) use source::init_source_keys;
use resize::{Divider, PaneDrag, Span};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{prelude::*, *};
use kar::{
    ApprovalMode,
    chat::{Item, TurnStatus},
};
use kui::{
    ThemeMode,
    components::{
        branch_graph::BranchGraph,
        code_block::CodeBlock,
        code_suggestion::PatchReview,
        confirm_morph::{ConfirmMorph, ConfirmRequest, Intent as ConfirmIntent},
        copy_button::CopyButton,
        dialog::Dialog,
        file_dropzone::FileDropzone,
        glass_segmented::{GlassSegmentChanged, GlassSegmentOption, GlassSegmented},
        hold_to_confirm::HoldToConfirm,
        input::Input,
        json_viewer::JsonViewer,
        log_stream::LogStream,
        presence_stack::{PresencePerson, PresenceSize, PresenceStack, PresenceStatus},
        pro_chrome::{pro_presence, pro_view_transition_fill},
        tree_view::{TreeActivated, TreeNode, TreeView},
    },
    primitives::{
        disclosure::SurfaceEvent,
        editor::{EditEvent, Editor, EditorShortcutEvent, InputMode},
        family::Slide,
        pro_icons::{ProIcon, pro_icon},
    },
};
use uuid::Uuid;

use crate::{
    brief::{BriefBlock, BriefInventory, KarBrief, build_showcase_kui_brief},
    client_store::{ClientReducer, TurnCapture},
    coedit::{
        CoEditService, DemoCoEditEngine, DemoEditorMutation, FenceMutationPayload, LiveTargetState,
        RevisionFenceLedger, ScenarioKey, SubmissionOutcome, UserResolutionChoice,
    },
    kar_bridge::{ChatCreateFailure, KarBridgeEvent, KarBridgeHandle, KarCommand, LocalChatDestination, ProjectedChatState},
    office_host::{OfficeEditorView, OfficeTab, clean_doc_para_text, materialize_coedit_demo_files},
    prefs::{DesktopMode, SidebarMode},
    remote_link::{PeerRole, QueueCopyError, RemoteAction, RemoteExtendedSnapshot, RemoteHostTelemetry, now_epoch_ms},
    schedules::{ScheduleCadence, ScheduleRegistry, ScheduledTask, workflow},
    studio_hub::{
        DiagLevel, DiagLogRing, DiffHunkData, GitWorkspaceSnapshot, GlobalSearchHit, InventoryTab,
        ProjectRegistry, TerminalRunRecord, UsageAnalyticsSnapshot, WorkspaceFilePreview,
        WorkspaceInventorySnapshot, WorkspaceTreeItem,
    },
    studio_window_options,
    types::{
        ChatAccessMode, ChatListEntry, ChatPendingAttention, FeedConnectionState, OfficeKind,
        PendingPromptAttempt, ProviderAvailability, ProviderStatusInfo, SelectionLocator,
        SelectionTarget, runtime_display_name, strip_selection_envelope,
    },
    ui_brief::BriefWidgetCache,
    ui_motion::{
        DismissFn, MenuPlacement, ToastState, icon_button_sm, render_toast,
    },
    ui_primitives::{
        CTRL_SM_H, TITLEBAR_EDGE_INSET, titlebar_center_y, DOC_MIN_W, FS_META, FS_READ, FS_TAG, FS_UI, ICON_SM, LH_META, LH_UI,
        R_CTRL, R_MODAL, SHEET_GUTTER, SIDEBAR_RAIL_W, SIDEBAR_W, StudioPalette, TERMINAL_MIN_H,
        UiLocale, clean_display_doc_name, render_kbd, ui_font,
    },
    ui_settings::SettingsTab,
};

const PALETTE_KEY_CONTEXT: &str = "KarCommandPalette";
actions!(kar_palette, [NextPaletteOption, PreviousPaletteOption]);

pub(crate) fn init_palette_keys(cx: &mut App) {
    let context = Some(PALETTE_KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", NextPaletteOption, context),
        KeyBinding::new("down", NextPaletteOption, context),
        KeyBinding::new("shift-tab", PreviousPaletteOption, context),
        KeyBinding::new("up", PreviousPaletteOption, context),
    ]);
}

/// Share of the work area the conversation keeps when a document sits beside it.
const SPLIT_DEFAULT: f32 = 0.43;
/// The conversation's share when the document is given most of the room.
const SPLIT_WIDE: f32 = 0.34;
const SPLIT_MIN: f32 = 0.28;
const SPLIT_MAX: f32 = 0.68;
/// Narrowest the conversation sheet is allowed to get when comfortable room exists.
const CHAT_MIN_W: f32 = 360.0;
/// Viewport width below which entering Split automatically collapses the navigation rail.
const AUTO_COLLAPSE_RAIL_WIDTH: f32 = 1040.0;
const COMPACT_WORKSPACE_WIDTH: f32 = 700.;
/// Seconds for the rail and the document pane to settle after opening or closing.
const SHELL_SETTLE: f32 = 0.28;
/// A press this recent on a menu's trigger closed the menu; it must not reopen it.

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DockTabKey {
    Browser,
    GitWorkbench,
    Files,
    Terminal,
    Office(u64),
    CodeFile(PathBuf),
}

#[derive(Clone, Debug)]
pub struct DockTabDrag {
    pub key: DockTabKey,
    pub press_mouse_x: f32,
    pub current_mouse_x: f32,
    pub origin_slot_x: f32,
    pub tab_stride: f32,
    pub max_x: f32,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceLayoutMode {
    /// The conversation alone.
    ChatFocus,
    /// The conversation with a document beside it.
    Split,
    /// The document given most of the room, the conversation alongside.
    CanvasWide,
}

/// Active surface in the Unified Right-Pane Workspace Dock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RightPaneSurface {
    #[default]
    Office,
    Browser,
    GitWorkbench,
    Files,
    Terminal,
    CodeFile(PathBuf),
}

/// Active sub-view inside the Right-Dock `变更` surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GitSubMode {
    #[default]
    Changes,
    Graph,
    PullRequests,
    Issues,
}

/// Primary stage surface inside the floating sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MainStageView {
    #[default]
    Conversation,
    AgentSpace,
    TasksInbox,
    Automations,
    Plugins,
    Issues,
    PullRequests,
    OfficeGallery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkspaceLocation {
    Draft(PathBuf),
    Thread(Uuid),
    Live(String),
    AgentSpace,
    Inbox,
    Automations,
    Plugins,
    Issues,
    PullRequests,
    Documents,
    Demo,
}

// The command worker publishes NavigationStarted just before applying this request.
// Mode changes queued by earlier clicks must not replace the current draft.
struct PendingNavigation {
    request: Uuid,
    destination: LocalChatDestination,
    started: bool,
}

pub(crate) struct PendingChatCreation {
    request: Uuid,
    goal_draft: Option<(PathBuf, String)>,
}

/// Scope filter for the KUI `AgentInboxBoard` + `AgentTasks` stage screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InboxScopeFilter {
    #[default]
    All,
    Waiting,
    Running,
    Done,
}

/// Target entity for the unified Rename modal (`⌘` / click tab / right-click sidebar).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    Chat(Uuid),
    OfficeTab(u64),
    WorkspaceFile(PathBuf),
    ProjectFolder { project_id: String, root: PathBuf },
    NewProjectSection { project_id: String, root: PathBuf },
}

/// Snapshot of the sidebar project folder currently targeted by its right-click menu.
#[derive(Clone, Debug)]
pub(crate) struct FolderContextMenuTarget {
    pub(crate) key: Uuid,
    pub(crate) folder_id: String,
    pub(crate) root: PathBuf,
    pub(crate) name: String,
    pub(crate) unarchived_chat_ids: Vec<Uuid>,
    pub(crate) can_remove: bool,
}

/// The menus of the window. At most one is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    ComposerAdd,
    ComposerSkills,
    ComposerApproval,
    ComposerEffort,
    ComposerWorkspaceMode,
    SettingsEffort,
    ComposerAgent,
    ComposerProject,
    ContextUsage,
    GitBranch,
    DetailsBranch,
    ComposerBranch,
    GitMore,
    SidebarFilter,
    SidebarMore,
    ProjectFolderActions(Uuid),
    ThreadActions(Uuid),
    SidebarDocActions(u64),
    OfficeTabActions(u64),
    IdeFileActions,
    IdeMenuFile,
    IdeMenuEdit,
    IdeMenuView,
    IdeMenuBuild,
    IdeMenuDebug,
    IdeMenuTest,
    IdeBuildConfig,
    IdeLayoutPreset,
    IdeStatusKeymap,
    IdeStatusTheme,
    IdeStatusLanguage,
    IdeTabActions(usize),
    DetailsOpenIn,
    DetailsScripts,
    ChatMore,
    DocAdd,
    DocMore,
    BrowserViewport,
    BrowserMore,
    BrowserTabActions(u64),
    TurnActions(Uuid),
    TerminalPresets,
    TerminalContext,
}

impl Menu {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::ComposerAdd => "menu-composer-add",
            Self::ComposerSkills => "menu-composer-skills",
            Self::ComposerEffort => "menu-composer-effort",
            Self::ComposerApproval => "menu-composer-approval",
            Self::ComposerWorkspaceMode => "menu-composer-workspace-mode",
            Self::SettingsEffort => "menu-settings-effort",
            Self::ComposerAgent => "menu-composer-agent",
            Self::ContextUsage => "menu-context-usage",
            Self::ComposerProject => "menu-composer-project",
            Self::GitBranch => "menu-git-branch",
            Self::DetailsBranch => "menu-details-branch",
            Self::ComposerBranch => "menu-composer-branch",
            Self::GitMore => "menu-git-more",
            Self::SidebarFilter => "menu-sidebar-filter",
            Self::SidebarMore => "menu-sidebar-more",
            Self::ProjectFolderActions(_) => "menu-sidebar-project-folder",
            Self::ThreadActions(_) => "menu-sidebar-thread-actions",
            Self::SidebarDocActions(_) => "menu-sidebar-doc-actions",
            Self::OfficeTabActions(_) => "menu-office-tab-actions",
            Self::IdeFileActions => "menu-ide-file-actions",
            Self::IdeMenuFile => "menu-ide-file",
            Self::IdeMenuEdit => "menu-ide-edit",
            Self::IdeMenuView => "menu-ide-view",
            Self::IdeMenuBuild => "menu-ide-build",
            Self::IdeMenuDebug => "menu-ide-debug",
            Self::IdeMenuTest => "menu-ide-test",
            Self::IdeBuildConfig => "menu-ide-build-config",
            Self::IdeLayoutPreset => "menu-ide-layout-preset",
            Self::IdeStatusKeymap => "menu-ide-status-keymap",
            Self::IdeStatusTheme => "menu-ide-status-theme",
            Self::IdeStatusLanguage => "menu-ide-status-language",
            Self::IdeTabActions(_) => "menu-ide-tab-actions",
            Self::DetailsOpenIn => "menu-details-open-in",
            Self::DetailsScripts => "menu-details-scripts",
            Self::ChatMore => "menu-chat-more",
            Self::DocAdd => "menu-doc-add",
            Self::DocMore => "menu-doc-more",
            Self::BrowserViewport => "menu-browser-viewport",
            Self::BrowserMore => "menu-browser-more",
            Self::BrowserTabActions(_) => "menu-browser-tab-actions",
            Self::TurnActions(_) => "menu-turn-actions",
            Self::TerminalPresets => "menu-terminal-presets",
            Self::TerminalContext => "menu-terminal-context",
        }
    }
}

fn attachment_tray_labels(locale: UiLocale) -> (&'static str, &'static str) {
    (
        locale.pick("打开文档或添加附件", "Open documents or attach files"),
        locale.pick(
            "Office 文档将在画布中打开。其他文件添加到当前草稿。",
            "Office documents open in the canvas. Other files attach to this draft.",
        ),
    )
}

fn normalize_renamed_doc_filename(trimmed: &str, orig_ext: &str) -> String {
    if orig_ext.is_empty() {
        return trimmed.to_owned();
    }
    let want_suffix = format!(".{}", orig_ext.to_ascii_lowercase());
    if trimmed.to_ascii_lowercase().ends_with(&want_suffix) {
        trimmed.to_owned()
    } else if orig_ext.eq_ignore_ascii_case("md")
        && (trimmed.to_ascii_lowercase().ends_with(".markdown")
            || trimmed.to_ascii_lowercase().ends_with(".mdx"))
    {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.{orig_ext}")
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct AgentChoice {
    runtime: String,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DraftLocation {
    Project(PathBuf),
    Chat(Uuid),
    Remote(String, Option<Uuid>),
    Demo,
}

impl DraftLocation {
    fn for_mode(mode: &ChatAccessMode, project: &Path) -> Self {
        match mode {
            ChatAccessMode::NoneSelected => Self::Project(project.into()),
            ChatAccessMode::DemoShowcase => Self::Demo,
            ChatAccessMode::RemoteController { url, chat_id, .. }
            | ChatAccessMode::HttpReadOnly { url, chat_id } => Self::Remote(url.clone(), *chat_id),
            ChatAccessMode::WriteController { chat_id }
            | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
            | ChatAccessMode::ArchivedReadOnly { chat_id, .. } => Self::Chat(*chat_id),
        }
    }
}

struct ComposerDrafts {
    location: DraftLocation,
    saved: BTreeMap<DraftLocation, QueuedPrompt>,
}

impl QueuedPrompt {
    fn prepend(&mut self, recovered: QueuedPrompt) {
        let mut text = match (&self.target, &recovered.target) {
            (Some(current), Some(prior)) if current != prior => prior.compose_prompt(&recovered.text),
            _ => recovered.text,
        };
        if !text.is_empty() && !self.text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&self.text);
        self.text = text;
        if self.target.is_none() {
            self.target = recovered.target;
        }
        for path in recovered.attachments {
            if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
    }
}

impl ComposerDrafts {
    fn new(project: PathBuf) -> Self {
        Self { location: DraftLocation::Project(project), saved: BTreeMap::new() }
    }

    fn switch(&mut self, next: DraftLocation, take_current: impl FnOnce() -> QueuedPrompt) -> Option<QueuedPrompt> {
        if self.location == next { return None; }
        let current = take_current();
        let previous = std::mem::replace(&mut self.location, next);
        if !current.text.is_empty() || current.target.is_some() || !current.attachments.is_empty() {
            self.saved.insert(previous, current);
        }
        Some(self.saved.remove(&self.location).unwrap_or_default())
    }
}

/// A message queued while a chat is starting or while an active turn is still running.
#[derive(Clone, Debug)]
pub struct QueuedPrompt {
    pub id: Uuid,
    pub text: String,
    pub target: Option<SelectionTarget>,
    pub attachments: Vec<PathBuf>,
}

impl Default for QueuedPrompt {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            text: String::new(),
            target: None,
            attachments: Vec::new(),
        }
    }
}

/// Floating Codex-style selection toolbar (`添加到对话 | 复制`) anchored above highlighted chat text.
#[derive(Clone, Debug)]
pub struct ChatSelectionPopover {
    pub text: String,
    pub anchor: Point<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Warning,
    Error,
}

/// What a notice is about. A newer fact about the same thing replaces the notice; facts
/// about other things leave it alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTopic {
    /// The agent chosen for new chats cannot run.
    Agent,
    /// The live connection to a chat.
    Connection,
    /// Something that just went wrong.
    Event,
}

/// Where the button on a notice leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeAction {
    None,
    /// Open the agents sheet, where what is missing can be put right.
    ShowAgents,
    ChooseProject,
}

/// Something the person should know and may be able to act on, shown above the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub topic: NoticeTopic,
    pub tone: NoticeTone,
    pub title: String,
    pub detail: String,
    pub action: NoticeAction,
}

#[derive(Clone, Debug)]
pub struct WorkbenchConfig {
    pub chat_dir: PathBuf,
    pub workspace_dir: PathBuf,
    pub docs_dir: PathBuf,
    pub open_files: Vec<PathBuf>,
    pub subscribe_http: Option<String>,
    pub start_demo_chat: bool,
    pub start_brief_demo: bool,
    pub start_coedit_demo: bool,
    pub initial_coedit_scenario: Option<ScenarioKey>,
    pub dark_mode: bool,
    pub light_mode: bool,
    /// Reopen the most recent chat on launch instead of the blank start screen.
    pub open_latest_chat: bool,
    /// Resume the last selected local chat during an ordinary launch.
    pub resume_last_chat: bool,
    pub open_remote_sheet: bool,
    pub open_schedules_sheet: bool,
    pub open_context_popover: bool,
    pub open_git_tab: bool,
    pub open_skills_sheet: bool,
    pub open_usage_sheet: bool,
    pub open_handoff_sheet: bool,
    pub open_side_question: bool,
    pub open_logs_sheet: bool,
    pub sidebar_repo_files: bool,
    pub open_terminal_tab: bool,
    pub open_bottom_terminal: bool,
    pub hide_details_card: bool,
    pub lang_en: bool,
    pub lang_zh: bool,
    pub initial_terminal_cmd: Option<String>,
    pub open_git_graph: bool,
    pub open_tasks_inbox: bool,
    pub open_automations: bool,
    pub open_plugins: bool,
    pub open_plugins_installed: bool,
    pub open_issues: bool,
    pub open_prs: bool,
    pub initial_github_repo: Option<String>,
    pub open_office_gallery: bool,
    pub open_browser_tab: bool,
    pub initial_browser_url: Option<String>,
    pub open_issue_sheet: bool,
    pub start_sidebar_rail: bool,
}

impl Default for WorkbenchConfig {
    fn default() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        // Finder launches an app bundle with "/" as its working directory.
        let bundled = cfg!(target_os = "macos")
            && std::env::current_exe().is_ok_and(|exe| {
                exe.ends_with("Contents/MacOS/Kwork") || exe.ends_with("Contents/MacOS/Kwrok")
            });
        let bundle_data = bundled.then(std::env::home_dir).flatten().map(|home| {
            let kwork_dir = home.join("Library/Application Support/Kwork");
            let legacy_dir = home.join("Library/Application Support/Kwrok");
            if !kwork_dir.join(".kar-desktop-chats").exists()
                && legacy_dir.join(".kar-desktop-chats").exists()
            {
                let _ = std::fs::rename(&legacy_dir, &kwork_dir);
            }
            if kwork_dir.exists() || !legacy_dir.exists() {
                kwork_dir
            } else {
                legacy_dir
            }
        });
        let state_dir = bundle_data.as_ref().unwrap_or(&cwd);
        let chat_dir = std::env::var_os("KAR_CHAT_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| state_dir.join(".kar-desktop-chats"));
        Self {
            chat_dir,
            workspace_dir: if cwd == std::path::Path::new("/") && bundle_data.is_some() {
                state_dir.join("Workspace")
            } else {
                cwd.clone()
            },
            docs_dir: state_dir.join(".kar-desktop-docs"),
            open_files: Vec::new(),
            subscribe_http: None,
            start_demo_chat: false,
            start_brief_demo: false,
            start_coedit_demo: false,
            initial_coedit_scenario: None,
            dark_mode: false,
            light_mode: false,
            open_latest_chat: false,
            resume_last_chat: true,
            open_remote_sheet: false,
            open_schedules_sheet: false,
            open_context_popover: false,
            open_git_tab: false,
            open_skills_sheet: false,
            open_usage_sheet: false,
            open_handoff_sheet: false,
            open_side_question: false,
            open_logs_sheet: false,
            sidebar_repo_files: false,
            open_terminal_tab: false,
            open_bottom_terminal: false,
            hide_details_card: false,
            lang_en: false,
            lang_zh: false,
            initial_terminal_cmd: None,
            open_git_graph: false,
            open_tasks_inbox: false,
            open_automations: false,
            open_plugins: false,
            open_plugins_installed: false,
            open_issues: false,
            open_prs: false,
            initial_github_repo: None,
            open_office_gallery: false,
            open_browser_tab: false,
            initial_browser_url: None,
            open_issue_sheet: false,
            start_sidebar_rail: false,
        }
    }
}

pub struct KarWorkbench {
    pub config: WorkbenchConfig,
    pub bridge: KarBridgeHandle,
    pub theme_mode: ThemeMode,
    follow_system_appearance: bool,
    pub ui_locale: UiLocale,
    pub focus_handle: FocusHandle,

    // ── Shell geometry & T3 Code Panel States ───────────────────────────────
    previous_window_width: f32,
    restore_sidebar_after_wide: bool,
    restore_sidebar_after_browser_full: bool,
    restore_sidebar_after_resize: bool,
    drawer_return_focus: Option<(MainStageView, FocusHandle)>,
    pub sidebar_open: bool,
    pub sidebar_mode: SidebarMode,
    pub(crate) sidebar_last_visible_mode: SidebarMode,
    navigation: Vec<WorkspaceLocation>,
    navigation_index: usize,
    pub sidebar_filter: String,
    pub settled_chats: BTreeSet<Uuid>,
    pub(crate) hosted_writer: Option<Uuid>,
    pub(crate) sidebar_metadata: BTreeMap<Uuid, crate::kar_bridge::SidebarMetadata>,
    pub settled_shelf_open: bool,
    pub thread_details_open: bool,
    pub(crate) thread_details_margin_available: bool,
    pub(crate) details_subagents_expanded: bool,
    pub(crate) details_tasks_expanded: bool,
    pub(crate) details_goals_expanded: bool,
    pub bottom_terminal_open: bool,
    pub bottom_terminal_h: f32,
    pub(crate) bottom_terminal_anim: Slide,
    pub(crate) dragging_terminal: bool,
    pub(crate) terminal_drag_anchor: Option<(f32, f32)>,
    pub expanded_turn_changes: BTreeMap<Uuid, bool>,
    pub layout_mode: WorkspaceLayoutMode,
    /// The conversation's share of the work area in `Split`, as last set by the person.
    pub split_ratio: f32,
    pane_drag: Option<PaneDrag>,
    pub(crate) sidebar_focus: FocusHandle,
    sidebar_divider_focus: FocusHandle,
    doc_divider_focus: FocusHandle,
    /// Rail width in px, sprung so collapsing and expanding glide.
    pub(crate) sidebar_anim: Slide,
    sidebar_width: f32,
    /// Conversation share of an open split, including animated divider adjustments.
    pub(crate) split_anim: Slide,
    /// Fraction of the open document pane currently revealed.
    dock_reveal: Slide,
    /// Smooth 0.0 -> 1.0 transition between Split and Full-Width Browser (`SHELL_SETTLE`).
    pub(crate) browser_full_anim: Slide,
    pub(crate) browser_full_animated_target: bool,
    /// Whether the conversation list and its titlebar controls are currently drawn.
    sidebar_details_visible: bool,
    /// Continuous 0..=1 sidebar expansion progress for smooth titlebar interpolation.
    sidebar_expand_progress: f32,
    /// Current inline sidebar width, excluding a narrow-window drawer.
    pub(crate) inline_sidebar_width: f32,
    /// Command ID currently being recorded in Settings → Keybindings, if any.
    pub(crate) recording_keybinding_cmd: Option<&'static str>,
    /// True while the Chat Find bar editor has active IME composition.
    pub(crate) chat_find_composing: std::cell::Cell<bool>,
    pub(crate) sidebar_show_search: bool,
    /// Latched constant `WKWebView` & chat/stage layout widths during animated sidebar/dock
    /// transitions so neither WebKit nor CoreText/Markdown reflows mid-flight at 120 Hz.
    browser_slide_pinned_w: Option<f32>,
    chat_slide_pinned_w: Option<f32>,
    /// Per-path `std::fs::canonicalize` memoization eliminating per-frame `realpath()` syscalls.
    canonical_path_cache: std::cell::RefCell<std::collections::HashMap<PathBuf, PathBuf>>,

    // ── Overlays ────────────────────────────────────────────────────────────
    pub open_menu: Option<Menu>,
    pub(crate) menu_cursor_anchor: Option<Point<Pixels>>,
    pub(crate) folder_context_menu_target: Option<FolderContextMenuTarget>,
    pub(crate) folder_section_submenu_open: bool,
    pub(crate) dock_tab_order: Vec<DockTabKey>,
    pub(crate) dock_tab_drag: Option<DockTabDrag>,
    pub(crate) hovered_dock_tab: Option<DockTabKey>,
    pub(crate) quota_refreshed_at: BTreeMap<String, Instant>,
    pub(crate) right_menu_was_occluding: bool,
    pub(crate) right_menu_hold_until: Option<Instant>,
    pub render_frame_count: u64,
    /// The menu a press outside just closed, and when.
    pub command_palette_open: bool,
    palette_return_focus: Option<FocusHandle>,
    pub(crate) cmd_query_editor: Entity<Editor>,
    pub(crate) cmd_query: String,
    pub(crate) cmd_selected_ix: usize,
    cmd_scroll: ScrollHandle,
    reveal_cmd_selection: bool,
    pub provider_sheet_open: bool,
    pub agents_show_uninstalled: Option<bool>,
    pub(crate) toast: Option<ToastState>,
    toast_timer: Option<Task<()>>,
    pub(crate) notice: Option<Notice>,
    pub(crate) notice_open: bool,

    // ── KUI components that keep their own state ────────────────────────────
    pub(crate) sidebar_search: Entity<Editor>,
    pub(crate) inbox_search: Entity<Editor>,
    pub(crate) documents_search: Entity<Editor>,
    pub(crate) coedit_segmented: Entity<GlassSegmented>,
    pub(crate) coedit_dismiss_morph: Entity<ConfirmMorph>,
    pub(crate) composer_editor: Entity<Editor>,
    pub(crate) question_draft: Option<(
        kar::Cursor,
        Entity<crate::ui_chat::questions::QuestionDraft>,
    )>,
    pub(crate) http_dialog: Entity<Dialog>,
    pub(crate) http_url_input: Entity<Input>,
    pub(crate) goal_dialog: Entity<Dialog>,
    goal_dialog_owner: Option<DraftLocation>,
    goal_pending: BTreeSet<Uuid>,
    goal_form_baseline: String,
    pub(crate) goal_input: Entity<Input>,
    goal_budget_input: Entity<Input>,
    pub(crate) rename_dialog: Entity<Dialog>,
    pub(crate) rename_input: Entity<Input>,
    pub(crate) branch_dialog: Entity<Dialog>,
    pub(crate) branch_input: Entity<Input>,
    pub(crate) branch_workspace: Option<PathBuf>,
    pub(crate) rename_target: Option<RenameTarget>,
    pub(crate) quick_edit_dialog: Entity<Dialog>,
    pub(crate) quick_edit_primary: Entity<Input>,
    pub(crate) quick_edit_secondary: Entity<Input>,
    pub(crate) coedit_manual_editor: Entity<Editor>,

    // ── Agents and chats ────────────────────────────────────────────────────
    /// Agent that new chats start with. An open chat keeps the agent it was created with.
    pub selected_runtime: String,
    /// Specific model id chosen for new chats (`None` uses the agent's default model).
    pub selected_model: Option<String>,
    /// The person chose `selected_runtime`; do not swap it for another ready agent.

    /// True while `kar::orientation::orient` is probing CLI agents in the background.
    pub(crate) providers_probing: bool,
    pub(crate) provider_accounts_checked: bool,
    /// What new chats do when the agent needs permission.
    pub approval_mode: ApprovalMode,
    /// Reasoning effort requested for new chats when the agent supports it.
    pub reasoning_effort: Option<String>,
    pub providers: Vec<ProviderStatusInfo>,
    pub registry_catalog: Vec<crate::registry::CatalogEntry>,
    pub registry_installed: Vec<crate::registry::Installed>,
    pub(crate) installing_agents: std::collections::HashSet<String>,
    pub chat_list: Vec<ChatListEntry>,
    read_receipts: read_receipts::ThreadReadReceipts,
    opened_unread_reply: Option<(Uuid, u64)>,
    pub(crate) pending_delete_chat: Option<(Uuid, Instant)>,
    pending_navigation: Option<PendingNavigation>,
    pub(crate) creating_chat: Option<PendingChatCreation>,
    pub access_mode: ChatAccessMode,
    pub connection_state: FeedConnectionState,
    pub projected: ProjectedChatState,
    session_commands: Option<(Uuid, Vec<crate::studio_hub::SlashCommandItem>)>,
    pub turn_targets: BTreeMap<Uuid, SelectionTarget>,
    pub prompt_attempts: BTreeMap<Uuid, PendingPromptAttempt>,
    pub active_http_server_url: Option<String>,
    /// Typed on the start screen or queued while an active turn is still running.
    drafts: ComposerDrafts,
    pub(crate) queued_prompts: std::collections::VecDeque<QueuedPrompt>,
    pub(crate) queued_messages_expanded: bool,
    /// Completed goals dismissed once the user starts a subsequent non-goal task.
    pub(crate) dismissed_completed_goals: std::collections::HashMap<Uuid, (String, Option<u64>)>,
    /// Pointer-down origin inside the chat timeline, used to anchor the Codex-style selection bar.
    pub(crate) chat_selection_drag_start: Option<Point<Pixels>>,
    /// Active floating selection action bar (`添加到对话 | 复制`) over highlighted chat text.
    pub(crate) chat_selection_popover: Option<ChatSelectionPopover>,
    slash: commands::SlashPicker,
    planning: planning::Planning,
    aster_planning: aster_plan::AsterPlanning,
    /// Local files/images queued as attachments on the next prompt.
    pub(crate) pending_attachments: Vec<PathBuf>,
    /// External file paths currently hovering over the chat pane during a drag-and-drop gesture.
    pub(crate) chat_file_drag_over: Option<Vec<PathBuf>>,
    /// Pending approval/question request keys already submitted to the runtime,
    /// preventing double-clicks or auto-approve races from hitting `request is unknown or already answered`.
    pub(crate) submitted_request_ids: std::collections::HashSet<String>,

    // ── The conversation on screen ──────────────────────────────────────────
    pub(crate) copy_buttons: BTreeMap<Uuid, Entity<CopyButton>>,
    /// Folded parts of the conversation the reader opened or closed by hand, by turn and
    /// item index.
    pub(crate) part_open: BTreeMap<(Uuid, usize), bool>,
    /// Loaded git checkpoint diffs keyed by `(chat_id, turn_index)`.
    pub(crate) turn_review: Option<crate::turn_review::FileReview>,
    /// The one tool call whose input and output are showing.
    pub(crate) tool_detail: Option<(Uuid, usize)>,
    pub chat_scroll: ScrollHandle,
    pub(crate) chat_follow_paused: bool,
    pub(crate) turn_navigation: crate::ui_chat::turn_navigation::TurnNavigation,

    // ── Documents ───────────────────────────────────────────────────────────
    pub office_tabs: Vec<OfficeTab>,
    pub active_office_tab: Option<usize>,
    next_tab_id: u64,
    /// The document selection the next message is about.
    pub pinned_target: Option<SelectionTarget>,

    // ── Co-editing sample & live Revision Fence ledger ──────────────────────
    pub coedit_engine: Box<dyn CoEditService>,
    pub coedit_panel_open: bool,
    pub active_coedit_scenario: ScenarioKey,
    pub coedit_demo_dir: Option<PathBuf>,
    pub coedit_feedback: Option<String>,
    pub fence_ledger: RevisionFenceLedger,

    // ── ToWork-inspired Client Store, Interactive Briefs, Remote Link & Schedules ─
    pub client_reducer: ClientReducer,
    pub active_briefs: Vec<KarBrief>,
    pub(crate) brief_widgets: BriefWidgetCache,
    pub remote_sheet_open: bool,
    pub(crate) remote_tab_connect: bool,
    pub remote_telemetry: RemoteHostTelemetry,
    pub agent_space: crate::agent_space::AgentSpaceState,
    pub agent_space_ui: crate::ui_agent_space::AgentSpaceUiState,
    pub remote_infra: crate::agent_space::RemoteInfraSnapshot,
    pub remote_infra_ui: crate::ui_remote::RemoteInfraUiState,
    pub(crate) remote_mode_segmented: Entity<GlassSegmented>,
    pub(crate) remote_connect_url_input: Entity<Input>,
    pub(crate) kremote_invite_input: Entity<Input>,
    pub(crate) remote_connect_code_input: Entity<Input>,
    pub(crate) remote_device_name_input: Entity<Input>,
    pub(crate) remote_requested_role: PeerRole,
    pub(crate) remote_pair_pending: bool,
    pub(crate) remote_code_copied_at: Option<(String, bool, Instant)>,
    pub schedules_sheet_open: bool,
    pub(crate) schedule_creator_open: bool,
    pub schedule_registry: ScheduleRegistry,
    schedule_refresh_ms: u64,
    pub(crate) schedule_workspace: Option<PathBuf>,
    pub(crate) schedule_loaded: bool,
    pub(crate) schedule_error: Option<String>,
    pub(crate) editing_schedule_revision: Option<u64>,
    pub(crate) schedule_pending_runs: BTreeMap<Uuid, (Uuid, bool)>,
    pub(crate) schedule_save_pending: bool,
    pub(crate) schedule_title_input: Entity<Input>,
    pub(crate) schedule_prompt_input: Entity<Input>,
    pub(crate) schedule_draft_cadence: ScheduleCadence,
    pub(crate) schedule_bind_active_doc: bool,
    pub(crate) expanded_schedule_history: BTreeSet<String>,
    pub(crate) automation_stage_tab: crate::ui_schedules::AutomationStageTab,
    pub(crate) automation_meta_store: crate::schedules::AutomationsMetaStore,
    pub(crate) automation_draft_trigger: crate::schedules::AutomationTriggerKind,
    pub(crate) automation_draft_governance: crate::schedules::AutomationGovernance,
    pub(crate) automation_draft_outcome: crate::schedules::AutomationOutcome,
    pub(crate) automation_draft_max_subagents: u32,
    pub(crate) automation_draft_timeout_min: u32,

    // ── Unified Settings, Projects, Worktrees, Right Dock & Terminal ────────
    pub(crate) overlay_return_focus: Option<FocusHandle>,
    pub settings_open: bool,
    pub active_settings_tab: SettingsTab,
    pub project_registry: ProjectRegistry,
    pub new_chat_use_worktree: bool,
    pub right_surface: RightPaneSurface,
    pub browser_tab_open: bool,
    pub browser: crate::ui_browser::BrowserHost,
    pub git_tab_open: bool,
    pub(crate) files_tab_open: bool,
    pub(crate) terminal_tab_open: bool,
    pub(crate) committing_workspaces: BTreeSet<PathBuf>,
    pub git_sub_mode: GitSubMode,
    pub(crate) git_staged_limit: usize,
    pub(crate) git_unstaged_limit: usize,
    pub expanded_git_diff_file: Option<(PathBuf, bool)>,
    pub inline_git_diffs: BTreeMap<(PathBuf, bool), Vec<DiffHunkData>>,
    panel_workspace: PathBuf,
    git_drafts: BTreeMap<PathBuf, String>,
    pub(crate) generating_commits: BTreeMap<PathBuf, String>,
    pub git_snapshot: GitWorkspaceSnapshot,
    pub(crate) git_branch_graph: Option<Entity<BranchGraph>>,
    pub(crate) git_commit_input: Entity<Input>,
    pub open_code_tabs: BTreeMap<PathBuf, WorkspaceFilePreview>,
    pub code_tab_order: Vec<PathBuf>,
    source_documents: BTreeMap<source::SourceKey, source::SourceDocument>,
    other_code_workspaces: BTreeMap<PathBuf, source::WorkspaceCodeTabs>,
    pending_source_navigation: Option<SourceLocation>,
    pending_source_reads: BTreeMap<PathBuf, source::PendingSourceRead>,
    language_servers: BTreeMap<(PathBuf, crate::ide_language::Language), language::LanguageState>,
    language_auto_attempted: BTreeSet<(PathBuf, crate::ide_language::Language)>,
    pub(crate) workspace_index: Arc<crate::ide_index::WorkspaceIndex>,
    workspace_index_task: Option<Task<()>>,
    pub(crate) ide_plugin_manifests: Vec<crate::ide_plugins::IdePluginManifest>,
    pub(crate) signature_help: Option<language::SignatureHelpPopup>,
    signature_help_task: Option<Task<()>>,
    pub(crate) inlay_hints: BTreeMap<source::SourceKey, Vec<language::InlayHintBadge>>,
    inlay_hints_task: Option<Task<()>>,
    pub(crate) workspace_symbol_modal_open: bool,
    pub(crate) workspace_symbol_query: String,
    pub(crate) workspace_symbol_editor: Option<Entity<Editor>>,
    pub(crate) workspace_symbol_selected: usize,
    pub(crate) workspace_symbol_lsp_results: Vec<crate::ide_index::WorkspaceSymbol>,
    pub(crate) workspace_symbol_scroll: ScrollHandle,
    pub(crate) workspace_symbol_cached: Vec<(crate::ide_index::WorkspaceSymbol, bool)>,
    pub(crate) workspace_symbol_cache_key: (String, u64, usize),
    pub(crate) workspace_symbol_reveal: bool,
    workspace_symbol_task: Option<Task<()>>,
    pub(crate) resolved_conflict_files: BTreeSet<PathBuf>,
    pub(crate) pending_stage_after_save: BTreeSet<(PathBuf, PathBuf)>,
    pub(crate) pending_quick_fix_path: Option<PathBuf>,
    pub(crate) code_block_cache: BTreeMap<String, Entity<CodeBlock>>,
    pub(crate) patch_review_cache: RefCell<BTreeMap<String, Entity<PatchReview>>>,
    pub(crate) tool_json_viewers: RefCell<BTreeMap<String, Entity<JsonViewer>>>,
    pub workspace_tree: Vec<WorkspaceTreeItem>,
    pub(crate) workspace_tree_view: Option<Entity<TreeView>>,
    pub tree_show_hidden: bool,
    pub terminal_runs: Vec<TerminalRunRecord>,
    pub(crate) build_task_diagnostics: BTreeMap<Uuid, build_tasks::BuildTaskDiagnostics>,
    pub(crate) reveal_build_task: bool,
    debugger: debug::DebugWorkbench,
    pub(crate) profiler: profiler::ProfilerWorkbench,
    pub(crate) project_props: project_props::ProjectPropsWorkbench,
    pub(crate) database: database::DatabaseWorkbench,
    pub(crate) visual_designer: visual_designer::VisualDesignerWorkbench,
    pub(crate) macro_expansion_modal: Option<(String, String)>,
    pub(crate) coverage_report: Option<crate::ide_git_merge::CoverageReport>,
    pub(crate) live_unit_testing: bool,
    pub(crate) commit_graph: Vec<crate::ide_git_merge::CommitGraphRow>,
    pub(crate) commit_graph_workspace: Option<PathBuf>,
    pub(crate) commit_graph_loading: bool,
    pub(crate) commit_graph_task: Option<Task<()>>,
    pub(crate) lsp_restart_attempts: std::collections::HashMap<(PathBuf, crate::ide_language::Language), (u8, std::time::Instant)>,
    pub(crate) plugin_runtime_logs: Vec<crate::ide_plugin_runtime::PluginExecutionLog>,
    pub(crate) change_sig_open: bool,
    pub(crate) change_sig_decl_path: Option<PathBuf>,
    pub(crate) change_sig_original: Option<crate::ide_refactor::FunctionSignature>,
    pub(crate) change_sig_name_input: Option<Entity<Editor>>,
    pub(crate) change_sig_params_input: Option<Entity<Editor>>,
    desktop_mode: DesktopMode,
    ide_surface: ide_surface::IdeSurface,
    test_explorer: test_explorer::TestExplorer,
    windows_build_form: Option<windows_build::WindowsBuildForm>,
    pub(crate) terminal_cmd_input: Entity<Input>,
    pub skills_sheet_open: bool,
    pub workspace_inventory: WorkspaceInventorySnapshot,
    pub active_inventory_tab: InventoryTab,
    pub(crate) skills_search_editor: Entity<Editor>,
    pub skills_filter_query: String,
    pub expanded_skill_name: Option<String>,
    pub expanded_tool_schema: Option<String>,
    pub usage_sheet_open: bool,
    pub usage_analytics: UsageAnalyticsSnapshot,
    pub handoff_sheet_open: bool,
    pub handoff_receipt: Option<(Uuid, Box<kar::chat::Handoff>)>,
    pub handoff_target_runtime: String,
    pub handoff_budget_kb: usize,
    pub(crate) handoff_note_input: Entity<Input>,
    pub side_question_open: bool,
    pub(crate) side_question_input: Entity<Input>,
    pub(crate) side_question_request: Option<Uuid>,
    pub side_question_pending: bool,
    pub side_question_last_reply: Option<(String, String)>,
    pub(crate) side_question_capability: Option<(Uuid,String)>,
    pub github_issue_sheet: crate::ui_github_issue::GitHubIssueSheetState,
    pub logs_sheet_open: bool,
    pub diag_logs: DiagLogRing,
    pub(crate) log_stream_revision: Option<u64>,
    pub(crate) log_stream_widget: Option<Entity<LogStream>>,
    pub global_search_hits: Vec<GlobalSearchHit>,
    pub start_dropzone_open: bool,
    pub(crate) file_dropzone: Entity<FileDropzone>,
    pub(crate) presence_stack: Option<Entity<PresenceStack>>,
    pub(crate) rollback_hold_buttons: RefCell<BTreeMap<(Uuid, Uuid, bool), Entity<HoldToConfirm>>>,
    /// Deferred reversible chat deletion `(chat_id, chat_title, started_at)`.
    pub(crate) deferred_delete_chat: Option<(Uuid, String, Instant)>,
    /// Live model-suggested follow-up prompt from `kar::PromptSuggestions`.
    pub live_prompt_suggestion: Option<kar::PromptSuggestion>,
    /// Primary stage surface (`Conversation` | `TasksInbox` | `OfficeGallery`).
    pub main_stage_view: MainStageView,
    pub inbox_scope: InboxScopeFilter,
    pub usage_by_project: bool,
    pub usage_period_days: u32,
    pub selected_skill_inspector: Option<String>,
    pub plugin_marketplace: crate::ui_plugins::PluginMarketplaceState,
    pub github_work: crate::ui_github_work::GitHubWorkState,

    // ── GitHub Account Sign-In & Profile State ──────────────────────────────
    pub github_auth_status: crate::github_auth::GitHubAuthStatus,
    pub github_gh_cli_available: bool,
    pub github_sync_agent_space: bool,
    pub github_avatar_image: Option<std::sync::Arc<gpui::Image>>,
    pub github_token_panel_open: bool,
    pub github_token_input: Entity<kui::components::password_field::PasswordField>,
    /// Read-only status of whether the signed-in user has starred `kense-labs/kwork`.
    pub github_kwork_starred: Option<bool>,
    pub github_kwork_starring: bool,

    // ── Complete Preferences, PTY, Voice, Forge, Devices & Search ───────────
    pub prefs: crate::prefs::DesktopPreferences,
    pub active_pty: Option<std::sync::Arc<crate::pty_terminal::InteractivePtySession>>,
    pub terminal_surface: Entity<crate::ui_terminal::TerminalSurface>,
    pub pty_focus: FocusHandle,
    pub pty_needs_focus: bool,
    pub detected_dev_ports: Vec<u16>,
    pub active_voice_rec: Option<crate::hardware::Recording>,
    voice_capture_id: Option<Uuid>,
    voice_drafts: BTreeMap<Uuid, hardware::DictationDraft>,
    hardware_owners: BTreeMap<Uuid,DraftLocation>,
    migrating_voice_keys: BTreeMap<Uuid, String>,
    held_voice_key: Option<String>,
    pub(crate) microphone_name: Option<String>,
    pub voice_env: crate::hardware::VoiceState,
    pub installed_editors: Vec<crate::forge_devices_voice::InstalledEditor>,
    pub forge_prs: Vec<crate::forge_devices_voice::ForgePullRequest>,
    pub forge_issues: Vec<crate::forge_devices_voice::ForgeIssue>,
    pub forge_error: Option<String>,
    pub forge_create_pr_open: bool,
    pub(crate) forge_workspace: Option<PathBuf>,
    pub(crate) forge_pending: Option<Uuid>,
    forge_last_operation: Option<(String,Uuid)>,
    pub(crate) forge_draft_epoch: usize,
    pub devices: crate::hardware::DeviceState,
    pub external_transcripts: Vec<crate::forge_devices_voice::ExternalTranscriptCandidate>,
    pub storage_breakdown: Option<crate::forge_devices_voice::StorageUsageSummary>,
    pub managed_worktrees: Vec<crate::forge_devices_voice::ManagedWorktreeItem>,
    pub desktop_update_report: Option<crate::forge_devices_voice::DesktopAppUpdateReport>,
    pub agent_update_statuses: BTreeMap<String, (String, bool)>,
    pub(crate) onboarding: crate::ui_onboarding::Onboarding,
    pub(crate) provider_sign_in: provider_sign_in::ProviderSignIn,
    pub editing_schedule_id: Option<String>,
    pub chat_search_open: bool,
    pub chat_search_query: String,
    pub chat_search_match_ix: usize,
    pub quit_pending_since: Option<Instant>,
    pub pending_confirm_action: Option<(String, Instant)>,
    pub(crate) caffeinate_guard: crate::forge_devices_voice::CaffeinateGuard,
}

/// Inline syntax highlight for composer slash commands matching Grok Build (`--cursor-yellow`):
/// highlights leading `/goal` and `/plan` tokens in warm amber-yellow (`#F69F16` Dark / `#AA6300` Light).
fn build_composer_run_styler() -> kui::primitives::editor::RunStyler {
    std::rc::Rc::new(|text: &str, base: &TextRun| {
        let Some(range) = crate::ui_primitives::leading_amber_command_range(text) else {
            return vec![base.clone()];
        };
        let dark = base.color.l > 0.5;
        let amber = crate::ui_primitives::grok_amber(dark);
        let mut runs = Vec::with_capacity(3);
        if range.start > 0 {
            let mut prefix = base.clone();
            prefix.len = range.start;
            runs.push(prefix);
        }
        let mut cmd = base.clone();
        cmd.len = range.end - range.start;
        cmd.color = amber;
        runs.push(cmd);
        if range.end < text.len() {
            let mut rest = base.clone();
            rest.len = text.len() - range.end;
            runs.push(rest);
        }
        runs
    })
}

impl KarWorkbench {
    pub fn new(config: WorkbenchConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_onboarding(config, Default::default(), window, cx)
    }

    pub(crate) fn new_with_onboarding(
        mut config: WorkbenchConfig,
        onboarding: crate::ui_onboarding::Onboarding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        config.workspace_dir = crate::studio_hub::normalize_project_path(&config.workspace_dir);
        config.resume_last_chat &= config.subscribe_http.is_none()
            && !config.start_demo_chat && !config.start_brief_demo && !config.start_coedit_demo
            && !config.open_tasks_inbox && !config.open_automations && !config.open_plugins
            && !config.open_issues && !config.open_prs
            && !config.open_office_gallery
            && !config.open_browser_tab && config.initial_browser_url.is_none()
            && config.open_files.is_empty() && config.initial_terminal_cmd.is_none();

        let loaded_prefs = crate::prefs::DesktopPreferences::load(&config.chat_dir);
        let override_mode = match (config.dark_mode, config.light_mode) {
            (true, _) => Some(ThemeMode::Dark),
            (_, true) => Some(ThemeMode::Light),
            _ => match crate::client_store::desktop_preference(&config.chat_dir, "appearance")
                .as_deref()
            {
                Some("dark") => Some(ThemeMode::Dark),
                Some("light") => Some(ThemeMode::Light),
                _ => None,
            },
        };
        let theme_mode =
            override_mode.unwrap_or_else(|| crate::system_theme(cx.window_appearance()));
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.held_voice_key.take().is_some() && this.active_voice_rec.is_some() {
                this.toggle_voice_dictation(window,cx);
            }
            cx.notify();
        }).detach();
        cx.observe_window_appearance(window, |this, window, cx| {
            if this.follow_system_appearance {
                this.theme_mode = crate::system_theme(window.appearance());
                crate::sync_desktop_mode_theme(
                    this.ide_active(),
                    this.theme_mode,
                    &this.prefs,
                    &this.config.chat_dir,
                    cx,
                );
                this.refresh_browser_floating_popup(cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_bounds(window, |_, _, cx| {
            cx.notify();
        })
        .detach();
        cx.set_global(crate::FollowSystemAppearance(override_mode.is_none()));
        crate::sync_desktop_mode_theme(
            loaded_prefs.desktop_mode == DesktopMode::Ide,
            theme_mode,
            &loaded_prefs,
            &config.chat_dir,
            cx,
        );

        let bridge =
            KarBridgeHandle::spawn(config.chat_dir.clone(), config.workspace_dir.clone());

        let initial_layout = if !config.open_files.is_empty()
            || config.start_coedit_demo
            || config.open_browser_tab
            || config.initial_browser_url.is_some()
            || config.open_git_tab
            || config.sidebar_repo_files
            || config.open_terminal_tab
        {
            WorkspaceLayoutMode::Split
        } else {
            WorkspaceLayoutMode::ChatFocus
        };
        let initial_width = f32::from(window.viewport_size().width);
        let (sidebar_width, split_ratio) = resize::initial_sizes(&config);
        let default_sidebar_open = initial_width >= COMPACT_WORKSPACE_WIDTH
            && (initial_layout == WorkspaceLayoutMode::ChatFocus
                || initial_width >= AUTO_COLLAPSE_RAIL_WIDTH);
        let initial_sidebar_mode = if config.start_sidebar_rail {
            SidebarMode::Rail
        } else {
            match loaded_prefs.effective_sidebar_mode(default_sidebar_open) {
                SidebarMode::Hidden => SidebarMode::Rail,
                mode => mode,
            }
        };
        let initial_sidebar_open = initial_sidebar_mode.is_visible();
        let initial_sidebar_w = match initial_sidebar_mode {
            SidebarMode::Expanded => sidebar_width,
            SidebarMode::Rail => SIDEBAR_RAIL_W,
            SidebarMode::Hidden => 0.,
        };
        let initial_last_visible_mode = if initial_sidebar_mode == SidebarMode::Rail {
            SidebarMode::Rail
        } else {
            SidebarMode::Expanded
        };
        let initial_scenario = config
            .initial_coedit_scenario
            .unwrap_or(ScenarioKey::WordSameParagraph);

        let ui_locale = if config.lang_en
            || (!config.lang_zh
                && crate::client_store::desktop_preference(&config.chat_dir, "language").as_deref()
                    == Some("en"))
        {
            UiLocale::En
        } else {
            UiLocale::Zh
        };

        crate::apply_ui_language(ui_locale, cx);
        let sidebar_search = cx.new(|cx| {
            let mut ed = Editor::new(
                ui_locale.pick("搜索对话", "Search threads"),
                InputMode::Search,
                window,
                cx,
            );
            ed.set_placeholder(ui_locale.pick("搜索", "Search"));
            ed.font_size = FS_UI;
            ed
        });
        cx.subscribe_in(
            &sidebar_search,
            window,
            |this, editor, event: &EditEvent, window, cx| match event {
                EditEvent::Changed => {
                    this.sidebar_filter = editor.read(cx).value().to_owned();
                    cx.notify();
                }
                EditEvent::Escape if editor.read(cx).value().is_empty() => {
                    this.sidebar_show_search = false;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
                EditEvent::Escape => {
                    editor.update(cx, |ed, cx| ed.set_value("", window, cx));
                }
                _ => {}
            },
        )
        .detach();

        let mut collection_search = |label: &'static str| {
            let editor = cx.new(|cx| {
                let mut ed = Editor::new(label, InputMode::Search, window, cx);
                ed.set_placeholder(label);
                ed.font_size = FS_UI;
                ed
            });
            cx.subscribe(&editor, |_, _, event: &EditEvent, cx| {
                if matches!(event, EditEvent::Changed) {
                    cx.notify();
                }
            })
            .detach();
            editor
        };
        let inbox_search = collection_search(ui_locale.pick("搜索收件箱", "Search inbox"));
        let documents_search = collection_search(ui_locale.pick("搜索文档", "Search documents"));
        let cmd_query_editor = cx.new(|cx| {
            let mut ed = Editor::new("命令面板搜索", InputMode::Search, window, cx);
            ed.set_placeholder(ui_locale.pick("搜索命令、文件和对话…", "Search commands, files, and threads…"));
            ed.font_size = FS_UI;
            ed
        });
        cx.subscribe_in(
            &cmd_query_editor,
            window,
            |this, ed, ev: &EditEvent, window, cx| match ev {
                EditEvent::Changed => {
                    this.cmd_query = ed.read(cx).value().to_owned();
                    this.cmd_selected_ix = 0;
                    this.cmd_scroll.set_offset(point(px(0.), px(0.)));
                    this.global_search_hits.clear();
                    let q = this.cmd_query.trim().to_owned();
                    if this.ide_active() && q.starts_with('#') {
                        let sym_q = q.trim_start_matches('#').trim();
                        this.global_search_hits = this
                            .workspace_index
                            .search_symbols(sym_q, 16)
                            .into_iter()
                            .map(|sym| GlobalSearchHit::FileContent {
                                rel_path: sym.rel_path,
                                line: sym.line + 1,
                                snippet: format!("[{}] {}", sym.kind.short_badge(), sym.signature),
                            })
                            .collect();
                    } else {
                        if this.ide_active() && !q.is_empty() {
                            this.global_search_hits = this
                                .workspace_index
                                .search_files(&q, 12)
                                .into_iter()
                                .map(|rel_path| GlobalSearchHit::FilePath { rel_path })
                                .collect();
                        }
                        if q.chars().count() >= 2 {
                            this.bridge.send(KarCommand::GlobalSearch {
                                workspace: this.effective_workspace_dir(),
                                query: q,
                                files_only: this.ide_active(),
                            });
                        }
                    }
                    cx.notify();
                }
                EditEvent::Submitted => {
                    this.confirm_selected_palette_item(window, cx);
                }
                EditEvent::Escape => {
                    this.close_command_palette(window, cx);
                }
                _ => {}
            },
        )
        .detach();

        let coedit_segmented = cx.new(|cx| {
            GlassSegmented::new(
                "示例场景",
                vec![
                    GlassSegmentOption::new(ScenarioKey::WordSameParagraph.as_str(), "Word"),
                    GlassSegmentOption::new(ScenarioKey::ExcelSameCellConflict.as_str(), "Excel"),
                    GlassSegmentOption::new(ScenarioKey::PptMoveAndText.as_str(), "PPT"),
                ],
                cx,
            )
            .with_compact(true)
            .with_width(180.)
            .with_value(initial_scenario.as_str())
        });
        cx.subscribe_in(
            &coedit_segmented,
            window,
            |this, _, ev: &GlassSegmentChanged, window, cx| {
                let sc = scenario_for_key(ev.0.as_ref());
                this.switch_coedit_scenario(sc, window, cx);
            },
        )
        .detach();

        let coedit_dismiss_morph = cx.new(|cx| {
            ConfirmMorph::new("coedit-dismiss-morph", "放弃这次修改", "确定放弃？", window, cx)
                .with_compact(true)
                .with_labels("放弃", "已放弃")
        });
        cx.subscribe_in(
            &coedit_dismiss_morph,
            window,
            |this, morph, ev: &ConfirmRequest, window, cx| {
                let ticket = ev.ticket;
                morph.update(cx, |m, cx| m.complete(ticket, true, cx));
                if ev.intent == ConfirmIntent::Delete {
                    let sc = this.active_coedit_scenario;
                    if let Some(op_id) = this
                        .coedit_engine
                        .proposals()
                        .iter()
                        .find(|p| p.scenario == sc)
                        .map(|p| p.operation_id)
                    {
                        this.submit_coedit_choice(
                            op_id,
                            UserResolutionChoice::DismissDeletedTarget,
                            window,
                            cx,
                        );
                    }
                }
            },
        )
        .detach();

        let composer_editor = cx.new(|cx| {
            let mut ed = Editor::new("消息", InputMode::InlineMulti, window, cx);
            ed.set_placeholder(ui_locale.pick(
                PLACEHOLDER_NEW_CHAT_ZH,
                PLACEHOLDER_NEW_CHAT_EN,
            ));
            ed.font_size = FS_READ;
            ed.set_command_submit(true);
            ed.set_run_styler(build_composer_run_styler());
            ed
        });
        cx.subscribe_in(
            &composer_editor,
            window,
            |this, _, ev: &EditEvent, window, cx| match ev {
                EditEvent::Changed => {
                    this.slash.edited();
                    if this.composer_editor.read(cx).value() == "/"
                        && this.workspace_inventory.commands_for(
                            &this.effective_workspace_dir(), this.active_or_selected_runtime_id(),
                        ).is_none()
                    {
                        this.bridge.send(KarCommand::ProbeWorkspaceInventory {
                            workspace: this.effective_workspace_dir(),
                            runtime_id: this.active_or_selected_runtime_id().to_owned(),
                        });
                    }
                    cx.notify();
                }
                EditEvent::Blurred => { this.slash.close(); cx.notify(); }
                EditEvent::Focused => cx.notify(),
                EditEvent::Submitted => this.submit_composer_prompt(window, cx),
                EditEvent::Escape => this.close_menu(cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(
            &composer_editor,
            window,
            |this, _, _: &EditorShortcutEvent, window, cx| {
                this.submit_composer_prompt(window, cx);
            },
        )
        .detach();

        let coedit_manual_editor = cx.new(|cx| {
            let mut ed = Editor::new("合并后的值", InputMode::Single, window, cx);
            ed.set_placeholder("合并后的值");
            ed.font_size = FS_UI;
            ed.set_value("142000", window, cx);
            ed
        });
        cx.subscribe_in(
            &coedit_manual_editor,
            window,
            |this, _, ev: &EditEvent, window, cx| {
                if *ev == EditEvent::Submitted {
                    let sc = this.active_coedit_scenario;
                    if let Some(prop) = this
                        .coedit_engine
                        .proposals()
                        .iter()
                        .find(|p| p.scenario == sc)
                    {
                        let op_id = prop.operation_id;
                        let val = this.coedit_manual_editor.read(cx).value().trim().to_owned();
                        this.submit_coedit_choice(
                            op_id,
                            UserResolutionChoice::ManualMerge { merged_value: val },
                            window,
                            cx,
                        );
                    }
                }
            },
        )
        .detach();

        let http_url_input = cx.new(|cx| {
            let initial = config
                .subscribe_http
                .clone()
                .unwrap_or_else(|| "http://127.0.0.1:18090".into());
            Input::new("kar-http-url-input", "链接", window, cx)
                .with_value(initial, window, cx)
                .with_placeholder("http://127.0.0.1:18090", cx)
        });
        let url_field_for_dialog = http_url_input.clone();
        let http_dialog = cx.new(|cx| {
            Dialog::new("kar-http-dialog", "打开共享链接", "打开共享链接", cx)
                .without_trigger()
                .with_description("粘贴别人共享的对话链接。你会实时看到对话内容，但不能发送消息。")
                .with_body(move |_, _| div().w_full().py_1().child(url_field_for_dialog.clone()))
                .with_cancel("取消")
                .with_confirm("打开")
        });
        cx.subscribe_in(
            &http_dialog,
            window,
            |this, _, ev: &SurfaceEvent, _, cx| {
                if *ev == SurfaceEvent::Confirmed {
                    let url = this.http_url_input.read(cx).value(cx).trim().to_owned();
                    if !url.is_empty() {
                        this.bridge.send(KarCommand::ConnectHttpFeed { url });
                    }
                }
            },
        )
        .detach();

        let goal_input = cx.new(|cx| {
            Input::new("kar-goal-input", ui_locale.pick("对话目标", "Chat goal"), window, cx)
                .with_placeholder(ui_locale.pick("输入可验证的目标", "Enter a verifiable objective"), cx)
        });
        let goal_budget_input = cx.new(|cx| {
            Input::new("kar-goal-budget", ui_locale.pick("Token 预算", "Token budget"), window, cx)
                .with_placeholder(ui_locale.pick("可选，输入 token 数", "Optional token limit"), cx)
        });
        let goal_field_for_dialog = goal_input.clone();
        let goal_owner = cx.weak_entity();
        let goal_dialog = cx.new(|cx| {
            Dialog::new("kar-goal-dialog", ui_locale.pick("对话目标", "Chat goal"), ui_locale.pick("对话目标", "Chat goal"), cx)
                .without_trigger()
                .with_body(move |_, cx| Self::goal_dialog_body(&goal_owner, goal_field_for_dialog.clone(), cx))
                .with_cancel(ui_locale.pick("取消", "Cancel"))
                .with_confirm(ui_locale.pick("保存目标", "Save goal"))
        });
        cx.subscribe_in(
            &goal_dialog,
            window,
            |this, _, ev: &SurfaceEvent, win, cx| {
                if *ev == SurfaceEvent::Confirmed {
                    this.confirm_chat_goal(win, cx);
                }
            },
        )
        .detach();

        let rename_input = cx.new(|cx| {
            Input::new("kar-rename-chat-input", "名称", window, cx)
                .with_placeholder("输入新的名称", cx)
        });
        let rename_field_for_dialog = rename_input.clone();
        let rename_dialog = cx.new(|cx| {
            Dialog::new("kar-rename-chat-dialog", "重命名", "重命名", cx)
                .without_trigger()
                .with_description("输入新的名称并按回车保存；文稿会自动保留原有格式后缀。")
                .with_body(move |_, _| div().w_full().py_1().child(rename_field_for_dialog.clone()))
                .with_cancel("取消")
                .with_confirm("保存")
        });
        cx.subscribe_in(
            &rename_dialog,
            window,
            |this, _, ev: &SurfaceEvent, win, cx| {
                gpui_kit::base::TextSelection::end(win, cx);
                if *ev == SurfaceEvent::Confirmed
                    && let Some(target) = this.rename_target.take()
                {
                    let title = this.rename_input.read(cx).value(cx).trim().to_owned();
                    if !title.is_empty() {
                        this.apply_rename_target(target, &title, win, cx);
                    }
                }
            },
        )
        .detach();

        for (field, dialog) in [(&rename_input, rename_dialog.clone()), (&goal_input, goal_dialog.clone()), (&goal_budget_input, goal_dialog.clone())] {
            let editor = field.read(cx).editor();
            cx.subscribe_in(&editor, window, move |this, _, event: &EditEvent, window, cx| {
                if !dialog.read(cx).is_open() { return; }
                match event {
                    EditEvent::Submitted => dialog.update(cx, |d, cx| {
                        d.set_open(false, window, cx);
                        cx.emit(SurfaceEvent::Confirmed);
                    }),
                    EditEvent::Escape => {
                        dialog.update(cx, |d, cx| d.set_open(false, window, cx));
                        this.composer_editor.update(cx, |editor, cx| editor.focus(window, cx));
                    }
                    _ => {}
                }
            }).detach();
        }

        let branch_input = cx.new(|cx| {
            Input::new("branch-name", "分支名称", window, cx)
                .with_placeholder("例如 feat/search", cx)
        });
        let branch_field = branch_input.clone();
        let branch_dialog = cx.new(|cx| {
            Dialog::new("kar-create-branch", "新建分支", "新建分支", cx)
                .without_trigger()
                .with_body(move |_, _| div().w_full().child(branch_field.clone()))
                .with_cancel("取消")
                .with_confirm("创建并切换")
        });
        cx.subscribe_in(&branch_dialog, window, |this, _, ev: &SurfaceEvent, window, cx| {
            if *ev == SurfaceEvent::Confirmed && let Some(ws) = this.branch_workspace.clone() {
                let name = this.branch_input.read(cx).value(cx).trim().to_owned();
                if name.is_empty() {
                    this.branch_input.update(cx, |field, cx| field.set_error("请输入分支名称", cx));
                    this.branch_dialog.update(cx, |dialog, cx| dialog.set_open(true, window, cx));
                } else {
                    this.bridge.send(KarCommand::GitSwitchBranch { workspace: ws, branch: name, create: true });
                    this.branch_workspace = None;
                }
            }
        }).detach();

        let quick_edit_primary = cx.new(|cx| {
            Input::new("kar-quick-edit-primary", "新内容", window, cx)
                .with_placeholder("文字、数值，或 =SUM(…) 这样的公式", cx)
        });
        let quick_edit_secondary = cx.new(|cx| {
            Input::new("kar-quick-edit-secondary", "位置", window, cx)
                .with_placeholder("段落序号、单元格（如 B4）或坐标（如 5.2,3.8）", cx)
        });
        let qe1 = quick_edit_primary.clone();
        let qe2 = quick_edit_secondary.clone();
        let quick_edit_dialog = cx.new(|cx| {
            Dialog::new("kar-quick-edit-dialog", "按位置修改", "按位置修改", cx)
                .without_trigger()
                .with_description(
                    "直接指定要改的地方：Word 填段落序号，Excel 填单元格，PPT 填对象的 x,y 坐标（厘米）。",
                )
                .with_body(move |_, _| {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .py_1()
                        .child(qe1.clone())
                        .child(qe2.clone())
                })
                .with_cancel("取消")
                .with_confirm("修改")
        });
        cx.subscribe_in(
            &quick_edit_dialog,
            window,
            |this, _, ev: &SurfaceEvent, window, cx| {
                if *ev == SurfaceEvent::Confirmed {
                    this.apply_quick_edit_from_dialog(window, cx);
                }
            },
        )
        .detach();

        let kremote_invite_input = Self::kremote_invite_field(ui_locale, window, cx);
        let remote_mode_segmented = Self::remote_mode_selector(ui_locale, false, cx);
        let [
            remote_connect_url_input,
            remote_connect_code_input,
            remote_device_name_input,
        ] = Self::remote_fields(
            ui_locale,
            [
                config.subscribe_http.clone().unwrap_or_default(),
                String::new(),
                ui_locale.pick("本机", "This computer").to_owned(),
            ],
            window,
            cx,
        );

        let schedule_title_input = cx.new(|cx| {
            Input::new(
                "kar-sched-title",
                ui_locale.pick("任务标题", "Task name"),
                window,
                cx,
            )
            .with_placeholder(
                ui_locale.pick(
                    "例如：每日早九点核对预算表并生成 KUI 简报",
                    "Name this task",
                ),
                cx,
            )
        });
        let schedule_prompt_input = cx.new(|cx| {
            Input::new(
                "kar-sched-prompt",
                ui_locale.pick("智能体执行指令", "Instructions"),
                window,
                cx,
            )
            .with_placeholder(
                ui_locale.pick(
                    "描述定时触发时智能体要检查、汇总或生成的具体内容…",
                    "What should the agent do?",
                ),
                cx,
            )
        });

        let git_commit_input = cx.new(|cx| {
            Input::new("kar-git-commit-input", "提交说明", window, cx)
                .with_compact_bar(32.)
                .with_placeholder("描述本次更改…", cx)
        });

        cx.subscribe(&git_commit_input.read(cx).editor(), |_, _, ev: &EditEvent, cx| {
            if *ev == EditEvent::Changed { cx.notify(); }
        }).detach();

        let skills_search_editor = cx.new(|cx| {
            let mut ed = Editor::new("检索技能与工具", InputMode::Search, window, cx);
            ed.set_placeholder(ui_locale.pick("筛选技能、MCP、指令…", "Search skills and tools…"));
            ed.font_size = FS_META;
            ed
        });
        cx.subscribe(&skills_search_editor, |this, ed, ev: &EditEvent, cx| {
            if matches!(ev, EditEvent::Changed | EditEvent::Escape) {
                this.skills_filter_query = ed.read(cx).value().to_owned();
                cx.notify();
            }
        })
        .detach();

        let handoff_note_input = cx.new(|cx| {
            Input::new(
                "kar-handoff-note-input",
                ui_locale.pick("交办说明", "Handoff note (optional)"),
                window,
                cx,
            )
            .with_placeholder(
                ui_locale.pick(
                    "可选：告诉新智能体接手后优先做什么…",
                    "What should the next agent do first?",
                ),
                cx,
            )
        });

        let side_question_input = cx.new(|cx| {
            Input::new(
                "kar-side-question-input",
                ui_locale.pick("旁路问题", "Your question"),
                window,
                cx,
            )
            .with_placeholder(
                ui_locale.pick(
                    "例如：刚才我们约定的预算字段名是什么？",
                    "Ask about this conversation…",
                ),
                cx,
            )
        });

        let mut github_issue_sheet = crate::ui_github_issue::GitHubIssueSheetState::new(
            config.open_issue_sheet,
            ui_locale,
            window,
            cx,
        );
        if config.open_issue_sheet {
            github_issue_sheet.detected_workspace_repo =
                crate::ui_github_issue::detect_workspace_github_repo(&config.workspace_dir);
        }

        let (label, description) = attachment_tray_labels(ui_locale);
        let file_dropzone = cx.new(|cx| {
            FileDropzone::new(label, 32 * 1024 * 1024, 8, cx).with_description(description)
        });
        let mut dropped_paths = BTreeMap::new();
        cx.subscribe_in(
            &file_dropzone,
            window,
            move |this, dz, ev: &kui::components::file_dropzone::FileEvent, window, cx| {
                if let kui::components::file_dropzone::FileEvent::Removed(ticket) = ev
                    && let Some(path) = dropped_paths.remove(ticket)
                {
                    this.pending_attachments
                        .retain(|attachment| attachment != &path);
                    for draft in this.drafts.saved.values_mut() {
                        draft.attachments.retain(|attachment| attachment != &path);
                    }
                    cx.notify();
                    return;
                }
                if let kui::components::file_dropzone::FileEvent::Upload { ticket, file } = ev {
                    let ticket = *ticket;
                    let safe_name = Path::new(&file.name)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "attachment.bin".into());
                    let out_dir = this
                        .config
                        .docs_dir
                        .join("dropped")
                        .join(Uuid::new_v4().to_string());
                    let dest = out_dir.join(&safe_name);
                    if std::fs::create_dir_all(&out_dir)
                        .and_then(|_| std::fs::write(&dest, file.bytes.as_ref()))
                        .is_ok()
                    {
                        dz.update(cx, |d, cx| {
                            d.report(
                                ticket,
                                kui::components::file_dropzone::UploadState::Uploaded,
                                cx,
                            );
                        });
                        if OfficeKind::for_path(&dest).is_some() {
                            this.open_office_file_tab(dest, false, None, window, cx);
                        } else if !this.pending_attachments.contains(&dest) {
                            dropped_paths.insert(ticket, dest.clone());
                            this.pending_attachments.push(dest);
                            this.notify_toast(format!("已添加附件「{safe_name}」"), cx);
                        }
                    } else {
                        dz.update(cx, |d, cx| {
                            d.report(
                                ticket,
                                kui::components::file_dropzone::UploadState::Failed(
                                    "写入临时文件失败".into(),
                                ),
                                cx,
                            );
                        });
                    }
                    cx.notify();
                }
            },
        )
        .detach();

        let terminal_cmd_input = cx.new(|cx| {
            Input::new("kar-terminal-cmd-input", "终端命令", window, cx)
                .with_compact_bar(30.)
                .with_placeholder("", cx)
        });

        let terminal_editor = terminal_cmd_input.read(cx).editor();
        terminal_editor.update(cx, |editor, _| editor.inherit_font_size = true);
        cx.subscribe_in(
            &terminal_editor,
            window,
            |this, _, event: &EditEvent, window, cx| match event {
                EditEvent::Submitted => this.submit_terminal_input(window, cx),
                EditEvent::Changed => cx.notify(),
                _ => {}
            },
        )
        .detach();

        let terminal_surface = cx.new(|cx| crate::ui_terminal::TerminalSurface::new(window, cx));
        let pty_focus = terminal_surface.read(cx).focus_handle.clone();
        cx.subscribe_in(
            &terminal_surface,
            window,
            |this, _, event: &crate::ui_terminal::TerminalSurfaceEvent, window, cx| match event {
                crate::ui_terminal::TerminalSurfaceEvent::ViewportReady(rows, cols) => {
                    let (rows, cols) = (*rows, *cols);
                    cx.defer_in(window, move |wb, _, cx| {
                        wb.ensure_interactive_pty_with_size(rows, cols, cx);
                    });
                }
                crate::ui_terminal::TerminalSurfaceEvent::OpenUrl(url) => {
                    this.open_url_in_browser(url, false, window, cx);
                }
                crate::ui_terminal::TerminalSurfaceEvent::AskAi(selection) => {
                    let q = format!("请分析以下终端输出：\n```\n{selection}\n```");
                    this.fill_starter_prompt(&q, window, cx);
                }
                crate::ui_terminal::TerminalSurfaceEvent::Toast(msg) => {
                    this.notify_toast(msg.clone(), cx);
                }
                crate::ui_terminal::TerminalSurfaceEvent::FocusRequested => {
                    this.blur_active_browser_webview();
                }
                crate::ui_terminal::TerminalSurfaceEvent::ContextMenuRequested(pos) => {
                    this.blur_active_browser_webview();
                    this.open_context_menu_at(Menu::TerminalContext, *pos, window, cx);
                }
            },
        )
        .detach();

        let agent_choice =
            crate::client_store::desktop_preference(&config.chat_dir, "agent-choice")
                .and_then(|s| serde_json::from_str::<AgentChoice>(&s).ok())
                .filter(|choice| !choice.runtime.trim().is_empty());
        let approval_mode =
            crate::client_store::desktop_preference(&config.chat_dir, "new-chat-approvals")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(ApprovalMode::Host);
        let new_chat_use_worktree =
            crate::client_store::desktop_preference(&config.chat_dir, "new-chat-worktree")
                .as_deref()
                == Some("true");
        let read_receipts = read_receipts::ThreadReadReceipts::load(&config.chat_dir, now_epoch_ms());
        let client_reducer = ClientReducer::new(&config.chat_dir);
        let fence_ledger = RevisionFenceLedger::load(&config.docs_dir);
        let schedule_registry = ScheduleRegistry::default();
        let project_registry =
            ProjectRegistry::load_or_seed(&config.chat_dir, &config.workspace_dir);
        let initial_briefs = if config.start_brief_demo {
            vec![build_showcase_kui_brief(None)]
        } else {
            Vec::new()
        };
        let browser = crate::ui_browser::BrowserHost::new(window, cx);
        let initial_browser_open = config.open_browser_tab || config.initial_browser_url.is_some();
        let initial_right_surface = if initial_browser_open {
            RightPaneSurface::Browser
        } else if config.open_terminal_tab {
            RightPaneSurface::Terminal
        } else if config.sidebar_repo_files {
            RightPaneSurface::Files
        } else if config.open_git_tab {
            RightPaneSurface::GitWorkbench
        } else {
            RightPaneSurface::Office
        };
        let (initial_settings_open, initial_settings_tab) = if config.open_usage_sheet {
            (true, SettingsTab::Usage)
        } else if config.open_schedules_sheet {
            (true, SettingsTab::Schedules)
        } else if config.open_remote_sheet {
            (true, SettingsTab::Remote)
        } else if config.open_logs_sheet {
            (true, SettingsTab::Logs)
        } else {
            (false, SettingsTab::General)
        };
        let initial_git_sub_mode = if config.open_git_graph {
            GitSubMode::Graph
        } else {
            GitSubMode::Changes
        };

        let mut navigation = vec![WorkspaceLocation::Draft(config.workspace_dir.clone())];
        if config.open_tasks_inbox {
            navigation.push(WorkspaceLocation::Inbox);
        } else if config.open_automations {
            navigation.push(WorkspaceLocation::Automations);
        } else if config.open_plugins {
            navigation.push(WorkspaceLocation::Plugins);
        } else if config.open_issues {
            navigation.push(WorkspaceLocation::Issues);
        } else if config.open_prs {
            navigation.push(WorkspaceLocation::PullRequests);
        } else if config.open_office_gallery {
            navigation.push(WorkspaceLocation::Documents);
        }
        let agent_space = crate::agent_space::AgentSpaceState::load_or_default(&config.chat_dir);
        let agent_space_ui = crate::ui_agent_space::AgentSpaceUiState::new(window, cx);
        let remote_infra_ui = crate::ui_remote::RemoteInfraUiState::new(window, cx);
        let mut plugin_marketplace =
            crate::ui_plugins::PluginMarketplaceState::new(ui_locale, window, cx);
        if config.open_plugins_installed {
            plugin_marketplace.tab = crate::ui_plugins::PluginStageTab::Installed;
        }
        let mut github_work = crate::ui_github_work::GitHubWorkState::new(
            &config.workspace_dir,
            ui_locale,
            window,
            cx,
        );
        if let Some(repo) = config
            .initial_github_repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            github_work.set_explicit_repo(repo, window, cx);
        }
        let persisted_github = crate::github_auth::load_persisted_account(&config.chat_dir);
        let initial_github_avatar = crate::github_auth::load_cached_avatar(&config.chat_dir)
            .map(crate::github_auth::CachedAvatarPayload::into_gpui_image);
        let initial_github_status = match persisted_github.profile {
            Some(profile) => crate::github_auth::GitHubAuthStatus::SignedIn(profile),
            None => crate::github_auth::GitHubAuthStatus::SignedOut,
        };
        let github_token_input = cx.new(|cx| {
            kui::components::password_field::PasswordField::new(
                "github-account-pat",
                ui_locale.pick("GitHub Personal Access Token", "GitHub Personal Access Token"),
                window,
                cx,
            )
            .with_placeholder("ghp_… / github_pat_…", cx)
        });
        bridge.send(KarCommand::SyncAgentSpaceSnapshot(Box::new(
            agent_space.clone(),
        )));
        if !onboarding.requires_github() {
            bridge.send(KarCommand::GitHubAccount(
                crate::kar_bridge::GitHubAccountAction::StartupCheck,
            ));
        }

        let mut this = Self {
            config: config.clone(),
            bridge: bridge.clone(),
            theme_mode,
            follow_system_appearance: override_mode.is_none(),
            ui_locale,
            focus_handle: cx.focus_handle(),
            previous_window_width: f32::from(window.viewport_size().width),
            restore_sidebar_after_wide: false,
            restore_sidebar_after_browser_full: false,
            restore_sidebar_after_resize: false,
            drawer_return_focus: None,
            sidebar_open: initial_sidebar_open,
            sidebar_mode: initial_sidebar_mode,
            sidebar_last_visible_mode: initial_last_visible_mode,
            navigation_index: navigation.len() - 1,
            navigation,
            sidebar_filter: String::new(),
            settled_chats: loaded_prefs.settled_chats.clone(),
            sidebar_metadata: BTreeMap::new(),
            hosted_writer: None,
            settled_shelf_open: false,
            thread_details_open: false,
            thread_details_margin_available: false,
            details_subagents_expanded: false,
            details_tasks_expanded: false,
            details_goals_expanded: false,
            bottom_terminal_open: config.open_bottom_terminal || loaded_prefs.bottom_terminal_open,
            bottom_terminal_h: loaded_prefs.bottom_terminal_h.clamp(TERMINAL_MIN_H, 680.),
            bottom_terminal_anim: Slide::new(
                if config.open_bottom_terminal || loaded_prefs.bottom_terminal_open {
                    loaded_prefs.bottom_terminal_h.clamp(TERMINAL_MIN_H, 680.)
                } else {
                    0.
                },
            ),
            dragging_terminal: false,
            terminal_drag_anchor: None,
            expanded_turn_changes: BTreeMap::new(),
            layout_mode: initial_layout,
            split_ratio,
            pane_drag: None,
            sidebar_focus: cx.focus_handle(),
            sidebar_divider_focus: cx.focus_handle().tab_stop(true),
            doc_divider_focus: cx.focus_handle().tab_stop(true),
            sidebar_anim: Slide::new(initial_sidebar_w),
            sidebar_width,
            split_anim: Slide::new(split_ratio),
            dock_reveal: Slide::new(if initial_layout == WorkspaceLayoutMode::ChatFocus { 0. } else { 1. }),
            browser_full_anim: Slide::new(0.),
            browser_full_animated_target: false,
            sidebar_details_visible: initial_sidebar_mode.is_expanded(),
            sidebar_expand_progress: if initial_sidebar_mode.is_expanded() { 1. } else { 0. },
            inline_sidebar_width: initial_sidebar_w,
            recording_keybinding_cmd: None,
            chat_find_composing: std::cell::Cell::new(false),
            sidebar_show_search: false,
            browser_slide_pinned_w: None,
            chat_slide_pinned_w: None,
            canonical_path_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            open_menu: config.open_context_popover.then_some(Menu::ContextUsage),
            menu_cursor_anchor: None,
            folder_context_menu_target: None,
            folder_section_submenu_open: false,
            dock_tab_order: Vec::new(),
            dock_tab_drag: None,
            hovered_dock_tab: None,
            quota_refreshed_at: BTreeMap::new(),
            right_menu_was_occluding: false,
            right_menu_hold_until: None,
            render_frame_count: 0,
            palette_return_focus: None,
            command_palette_open: false,
            cmd_query_editor,
            cmd_query: String::new(),
            cmd_selected_ix: 0,
            cmd_scroll: ScrollHandle::new(),
            reveal_cmd_selection: false,
            provider_sheet_open: false,
            agents_show_uninstalled: None,
            toast: None,
            toast_timer: None,
            notice: None,
            notice_open: false,
            sidebar_search,
            inbox_search,
            documents_search,
            coedit_segmented,
            coedit_dismiss_morph,
            composer_editor,
            question_draft: None,
            http_dialog,
            http_url_input,
            goal_dialog,
            goal_dialog_owner: None,
            goal_pending: BTreeSet::new(),
            goal_form_baseline: String::new(),
            goal_input,
            goal_budget_input,
            rename_dialog,
            rename_input,
            branch_input,
            branch_dialog,
            branch_workspace: None,
            rename_target: None,
            quick_edit_dialog,
            quick_edit_primary,
            quick_edit_secondary,
            coedit_manual_editor,
            selected_runtime: agent_choice
                .as_ref()
                .map_or_else(|| crate::aster::ID.into(), |c| c.runtime.clone()),
            selected_model: agent_choice.as_ref().and_then(|c| c.model.clone()),
            providers_probing: true,
            provider_accounts_checked: false,
            approval_mode,
            reasoning_effort: agent_choice.and_then(|c| c.effort),
            providers: Vec::new(),
            registry_catalog: vec![], registry_installed: vec![],
            installing_agents: std::collections::HashSet::new(),
            chat_list: Vec::new(),
            read_receipts,
            opened_unread_reply: None,
            pending_delete_chat: None,
            pending_navigation: None,
            creating_chat: None,
            access_mode: ChatAccessMode::NoneSelected,
            connection_state: FeedConnectionState::Idle,
            projected: ProjectedChatState::default(),
            session_commands: None,
            turn_targets: BTreeMap::new(),
            prompt_attempts: BTreeMap::new(),
            active_http_server_url: None,
            drafts: ComposerDrafts::new(config.workspace_dir.clone()),
            queued_prompts: std::collections::VecDeque::new(),
            queued_messages_expanded: true,
            dismissed_completed_goals: std::collections::HashMap::new(),
            chat_selection_drag_start: None,
            chat_selection_popover: None,
            slash: commands::SlashPicker::default(),
            planning: planning::Planning::default(),
            aster_planning: Default::default(),
            pending_attachments: Vec::new(),
            chat_file_drag_over: None,
            submitted_request_ids: std::collections::HashSet::new(),
            copy_buttons: BTreeMap::new(),
            part_open: BTreeMap::new(),
            turn_review: None,
            tool_detail: None,
            chat_scroll: ScrollHandle::new(),
            chat_follow_paused: false,
            turn_navigation: Default::default(),
            office_tabs: Vec::new(),
            active_office_tab: None,
            next_tab_id: 1,
            pinned_target: None,
            coedit_engine: Box::new(DemoCoEditEngine::new()),
            coedit_panel_open: false,
            active_coedit_scenario: initial_scenario,
            coedit_demo_dir: None,
            coedit_feedback: None,
            fence_ledger,
            client_reducer,
            active_briefs: initial_briefs,
            brief_widgets: BriefWidgetCache::default(),
            remote_sheet_open: config.open_remote_sheet,
            remote_tab_connect: false,
            kremote_invite_input,
            remote_telemetry: RemoteHostTelemetry::default(),
            agent_space,
            agent_space_ui,
            remote_infra: crate::agent_space::RemoteInfraSnapshot::default(),
            remote_infra_ui,
            remote_mode_segmented,
            remote_connect_url_input,
            remote_connect_code_input,
            remote_device_name_input,
            remote_requested_role: PeerRole::Controller,
            remote_pair_pending: false,
            remote_code_copied_at: None,
            schedules_sheet_open: config.open_schedules_sheet,
            schedule_creator_open: false,
            schedule_registry,
            schedule_refresh_ms: 0,
            schedule_workspace: None,
            schedule_loaded: false,
            schedule_error: None,
            editing_schedule_revision: None,
            schedule_pending_runs: BTreeMap::new(),
            schedule_save_pending: false,
            schedule_title_input,
            schedule_prompt_input,
            schedule_draft_cadence: ScheduleCadence::DailyNineAm,
            schedule_bind_active_doc: false,
            expanded_schedule_history: BTreeSet::new(),
            automation_stage_tab: crate::ui_schedules::AutomationStageTab::All,
            automation_meta_store: crate::schedules::AutomationsMetaStore::load_default(),
            automation_draft_trigger: crate::schedules::AutomationTriggerKind::Schedule,
            automation_draft_governance: crate::schedules::AutomationGovernance::Autopilot,
            automation_draft_outcome: crate::schedules::AutomationOutcome::DiagnosticReport,
            automation_draft_max_subagents: 3,
            automation_draft_timeout_min: 30,
            overlay_return_focus: None,
            settings_open: initial_settings_open,
            active_settings_tab: initial_settings_tab,
            project_registry,
            new_chat_use_worktree,
            right_surface: initial_right_surface,
            browser_tab_open: initial_browser_open,
            browser,
            git_tab_open: config.open_git_tab,
            files_tab_open: config.sidebar_repo_files,
            terminal_tab_open: config.open_terminal_tab,
            committing_workspaces: BTreeSet::new(),
            git_sub_mode: initial_git_sub_mode,
            git_staged_limit: 32,
            git_unstaged_limit: 32,
            expanded_git_diff_file: None,
            inline_git_diffs: BTreeMap::new(),
            panel_workspace: config.workspace_dir.clone(),
            git_drafts: BTreeMap::new(),
            generating_commits: BTreeMap::new(),
            git_snapshot: if config.start_demo_chat || config.start_brief_demo {
                crate::studio_hub::demo_git_snapshot()
            } else {
                GitWorkspaceSnapshot::default()
            },
            git_branch_graph: None,
            git_commit_input,
            open_code_tabs: BTreeMap::new(),
            code_tab_order: Vec::new(),
            source_documents: BTreeMap::new(),
            other_code_workspaces: BTreeMap::new(),
            pending_source_navigation: None,
            pending_source_reads: BTreeMap::new(),
            language_servers: BTreeMap::new(),
            language_auto_attempted: BTreeSet::new(),
            workspace_index: Arc::new(crate::ide_index::WorkspaceIndex::default()),
            workspace_index_task: None,
            ide_plugin_manifests: crate::ide_plugins::load_installed_manifests(&config.chat_dir),
            signature_help: None,
            signature_help_task: None,
            inlay_hints: BTreeMap::new(),
            inlay_hints_task: None,
            workspace_symbol_modal_open: false,
            workspace_symbol_query: String::new(),
            workspace_symbol_editor: None,
            workspace_symbol_selected: 0,
            workspace_symbol_lsp_results: Vec::new(),
            workspace_symbol_scroll: ScrollHandle::new(),
            workspace_symbol_cached: Vec::new(),
            workspace_symbol_cache_key: (String::new(), u64::MAX, usize::MAX),
            workspace_symbol_reveal: false,
            workspace_symbol_task: None,
            resolved_conflict_files: BTreeSet::new(),
            pending_stage_after_save: BTreeSet::new(),
            pending_quick_fix_path: None,
            code_block_cache: BTreeMap::new(),
            patch_review_cache: RefCell::default(),
            tool_json_viewers: RefCell::default(),
            workspace_tree: Vec::new(),
            workspace_tree_view: None,
            tree_show_hidden: loaded_prefs.tree_show_hidden,
            terminal_runs: Vec::new(),
            build_task_diagnostics: BTreeMap::new(),
            reveal_build_task: false,
            debugger: debug::DebugWorkbench::default(),
            profiler: profiler::ProfilerWorkbench::default(),
            project_props: project_props::ProjectPropsWorkbench::default(),
            database: database::DatabaseWorkbench::default(),
            visual_designer: visual_designer::VisualDesignerWorkbench::default(),
            macro_expansion_modal: None,
            coverage_report: None,
            live_unit_testing: false,
            commit_graph: Vec::new(),
            commit_graph_workspace: None,
            commit_graph_loading: false,
            commit_graph_task: None,
            lsp_restart_attempts: std::collections::HashMap::new(),
            plugin_runtime_logs: Vec::new(),
            change_sig_open: false,
            change_sig_decl_path: None,
            change_sig_original: None,
            change_sig_name_input: None,
            change_sig_params_input: None,
            desktop_mode: DesktopMode::Kwork,
            ide_surface: ide_surface::IdeSurface::default(),
            test_explorer: test_explorer::TestExplorer::default(),
            windows_build_form: None,
            terminal_cmd_input,
            skills_sheet_open: config.open_skills_sheet,
            workspace_inventory: crate::studio_hub::seed_local_workspace_inventory(
                &config.workspace_dir,
                "codex",
            ),
            active_inventory_tab: InventoryTab::All,
            skills_search_editor,
            skills_filter_query: String::new(),
            expanded_skill_name: None,
            expanded_tool_schema: None,
            usage_sheet_open: config.open_usage_sheet,
            usage_analytics: UsageAnalyticsSnapshot::default(),
            handoff_sheet_open: config.open_handoff_sheet,
            handoff_receipt: None,
            handoff_target_runtime: "claude".into(),
            handoff_budget_kb: 64,
            handoff_note_input,
            side_question_open: false,
            side_question_input,
            side_question_pending: false,
            side_question_last_reply: None,
            side_question_capability: None,
            side_question_request: None,
            github_issue_sheet,
            logs_sheet_open: config.open_logs_sheet,
            diag_logs: DiagLogRing::default(),
            log_stream_widget: None,
            log_stream_revision: None,
            global_search_hits: Vec::new(),
            start_dropzone_open: false,
            file_dropzone,
            presence_stack: None,
            rollback_hold_buttons: RefCell::default(),
            deferred_delete_chat: None,
            live_prompt_suggestion: None,
            main_stage_view: if config.open_tasks_inbox {
                MainStageView::TasksInbox
            } else if config.open_automations {
                MainStageView::Automations
            } else if config.open_plugins {
                MainStageView::Plugins
            } else if config.open_issues {
                MainStageView::Issues
            } else if config.open_prs {
                MainStageView::PullRequests
            } else if config.open_office_gallery {
                MainStageView::OfficeGallery
            } else {
                MainStageView::Conversation
            },
            inbox_scope: InboxScopeFilter::All,
            usage_by_project: false,
            usage_period_days: 28,
            selected_skill_inspector: None,
            plugin_marketplace,
            github_work,
            github_auth_status: initial_github_status,
            github_gh_cli_available: false,
            github_sync_agent_space: persisted_github.sync_to_agent_space,
            github_avatar_image: initial_github_avatar,
            github_token_panel_open: false,
            github_token_input,
            github_kwork_starred: None,
            github_kwork_starring: false,
            prefs: loaded_prefs,
            active_pty: None,
            terminal_surface,
            pty_focus,
            pty_needs_focus: false,
            detected_dev_ports: Vec::new(),
            active_voice_rec: None,
            voice_capture_id: None,
            voice_drafts: BTreeMap::new(),
            hardware_owners: Default::default(),
            migrating_voice_keys: Default::default(),
            held_voice_key: None,
            microphone_name: None,
            voice_env: Default::default(),
            installed_editors: Vec::new(),
            forge_prs: Vec::new(),
            forge_issues: Vec::new(),
            forge_error: None,
            forge_create_pr_open: false,
            forge_workspace:None, forge_pending:None, forge_last_operation:None, forge_draft_epoch:0,
            devices: Default::default(),
            external_transcripts: Vec::new(),
            storage_breakdown: None,
            managed_worktrees: Vec::new(),
            desktop_update_report: None,
            agent_update_statuses: BTreeMap::new(),
            onboarding,
            provider_sign_in: Default::default(),
            editing_schedule_id: None,
            chat_search_open: false,
            chat_search_query: String::new(),
            chat_search_match_ix: 0,
            quit_pending_since: None,
            pending_confirm_action: None,
            caffeinate_guard: crate::forge_devices_voice::CaffeinateGuard::new(),
        };

        if this.prefs.desktop_mode == DesktopMode::Ide {
            this.set_desktop_mode(DesktopMode::Ide, window, cx);
        }
        this.refresh_workspace_index(cx);
        if config.open_office_gallery {
            this.bridge.send(KarCommand::RefreshWorkspaceTree {
                workspace: config.workspace_dir.clone(),
                show_hidden: this.tree_show_hidden,
            });
        }

        if initial_settings_open {
            this.select_settings_tab(initial_settings_tab, cx);
        }

        if !config.open_latest_chat && let Some(command) = this.config.initial_terminal_cmd.take() {
            this.run_terminal_command_str(command, window, cx);
        }

        for path in &config.open_files {
            this.open_local_file(path.clone(), window, cx);
        }

        if let Some(url) = this.config.initial_browser_url.take() {
            this.open_url_in_browser(&url, false, window, cx);
        } else if config.open_browser_tab && this.detected_dev_ports.is_empty() {
            this.detected_dev_ports = crate::forge_devices_voice::probe_local_dev_ports(&[]);
        }

        if config.open_issues {
            this.refresh_github_issues_stage(cx);
        } else if config.open_prs {
            this.refresh_github_prs_stage(cx);
        }

        if let Some(url) = &config.subscribe_http {
            this.bridge
                .send(KarCommand::ConnectHttpFeed { url: url.clone() });
        } else if config.start_demo_chat {
            this.request_navigation(LocalChatDestination::Demo, cx);
        } else if config.start_brief_demo {
            this.access_mode = ChatAccessMode::DemoShowcase;
            this.projected.is_demo = true;
            this.projected.can_steer = true;
            this.projected.context_usage = Some(kar::ContextUsage {
                tokens: Some(37_900),
                context_window: Some(200_000),
                percent: Some(18.95),
            });
            this.sync_client_projection(&this.projected.clone());
        }

        if config.open_remote_sheet && (config.start_demo_chat || config.start_brief_demo) {
            this.bridge.send(KarCommand::StartHttpServer {
                chat_id: Uuid::nil(),
                listen_addr: "127.0.0.1:0".into(),
            });
        }

        if config.start_coedit_demo {
            this.enter_coedit_demo_workshop(window, cx);
            if let Some(sc) = config.initial_coedit_scenario {
                this.switch_coedit_scenario(sc, window, cx);
            }
        }

        // Background ticker (checks due `ScheduledTask`s, deferred chat deletions, and idle browser tab hibernation off the hot path)
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(1200)).await;
                let keep_going = weak.update_in(cx, |this, window, cx| {
                    this.poll_due_schedules(cx);
                    this.poll_deferred_delete_chat(cx);
                    if this.browser.hibernate_idle_background_tabs(
                        Duration::from_secs(crate::ui_browser::IDLE_TAB_HIBERNATE_SECS),
                    ) > 0
                    {
                        this.browser.flush_retired_images(window);
                    }
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        let quit_tx = bridge.tx.clone();
        cx.on_app_quit(move |this, cx| {
            this.checkpoint_ide_session(cx);
            let quit_tx = quit_tx.clone();
            async move {
                let _ = quit_tx.send(KarCommand::Shutdown).await;
                quit_tx.closed().await;
            }
        }).detach();
        let weak_close = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak_close.update(cx, |this, cx| {
                if !this.confirm_close_source_workbench(false, window, cx) {
                    return false;
                }
                this.checkpoint_ide_session(cx);
                this.teardown_browser_floating_popup(cx);
                true
            }).unwrap_or(true)
        });
        cx.on_release(|this, cx| {
            this.teardown_browser_floating_popup(cx);
            this.bridge.send(KarCommand::Shutdown);
        })
        .detach();

        let rx = bridge.rx;
        cx.spawn_in(window, async move |weak, cx| {
            while let Ok(ev) = rx.recv().await {
                let ok = weak.update_in(cx, |this, window, cx| {
                    this.on_bridge_event(ev, window, cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        this.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        this
    }

    // ── Shell ───────────────────────────────────────────────────────────────

    fn split_target(&self, mode: WorkspaceLayoutMode) -> f32 {
        match mode {
            WorkspaceLayoutMode::ChatFocus => 1.0,
            WorkspaceLayoutMode::Split => self.split_ratio.clamp(SPLIT_MIN, SPLIT_MAX),
            WorkspaceLayoutMode::CanvasWide => SPLIT_WIDE,
        }
    }

    pub fn set_layout_mode(&mut self, mode: WorkspaceLayoutMode, cx: &mut Context<Self>) {
        if self.layout_mode != mode {
            let narrow = self.previous_window_width < AUTO_COLLAPSE_RAIL_WIDTH;
            if mode == WorkspaceLayoutMode::CanvasWide && self.sidebar_open {
                self.set_sidebar_open(false, cx);
                self.restore_sidebar_after_wide = true;
            } else if self.layout_mode == WorkspaceLayoutMode::CanvasWide
                && std::mem::take(&mut self.restore_sidebar_after_wide)
                && (mode == WorkspaceLayoutMode::ChatFocus || !narrow)
            {
                self.set_sidebar_open(true, cx);
            } else if mode == WorkspaceLayoutMode::Split && narrow {
                self.set_sidebar_open(false, cx);
            }
            if mode != WorkspaceLayoutMode::ChatFocus {
                let target = self.split_target(mode);
                if self.dock_reveal.value(cx) <= 0.001 {
                    self.split_anim.reset(target);
                } else {
                    self.split_anim.duration(target, SHELL_SETTLE, cx);
                }
            }
            self.layout_mode = mode;
            self.browser_slide_pinned_w = None;
            self.chat_slide_pinned_w = None;
            let visible = mode != WorkspaceLayoutMode::ChatFocus;
            self.dock_reveal.duration(f32::from(visible), SHELL_SETTLE, cx);
            cx.notify();
        }
    }

    pub(crate) fn ensure_split_visible(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            if self.sidebar_open
                && f32::from(window.viewport_size().width) < AUTO_COLLAPSE_RAIL_WIDTH
            {
                self.set_sidebar_open(false, cx);
            }
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
    }

    pub(crate) fn has_active_workbench_drag(&self) -> bool {
        self.dragging_terminal
            || self.browser.dragging_devtools
            || self.browser.tab_drag.is_some()
            || self.dock_tab_drag.is_some()
    }

    pub(crate) fn finish_all_workbench_drags(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if self.dragging_terminal {
            self.dragging_terminal = false;
            self.terminal_drag_anchor = None;
            self.prefs.bottom_terminal_h = self.bottom_terminal_h;
            self.save_prefs();
            changed = true;
        }
        if self.browser.dragging_devtools {
            self.browser.dragging_devtools = false;
            self.browser.devtools_drag_anchor = None;
            changed = true;
        }
        if self.browser.tab_drag.is_some() {
            self.finish_browser_tab_drag(cx);
            changed = true;
        }
        if self.dock_tab_drag.is_some() {
            self.finish_dock_tab_drag(cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
        changed
    }

    fn capture_workbench_drag(&self, cx: &mut Context<Self>) -> AnyElement {
        let moved = cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            if ev.pressed_button != Some(MouseButton::Left) {
                this.finish_all_workbench_drags(cx);
                return;
            }
            if this.dragging_terminal
                && let Some((start_y, start_h)) = this.terminal_drag_anchor
            {
                let dy = start_y - f32::from(ev.position.y);
                let max_h =
                    (f32::from(window.viewport_size().height) - 180.).max(TERMINAL_MIN_H);
                let next_h = (start_h + dy).clamp(TERMINAL_MIN_H, max_h);
                this.bottom_terminal_h = next_h;
                this.bottom_terminal_anim.reset(next_h);
                cx.notify();
            }
            if this.browser.dragging_devtools
                && let Some((start_y, start_h)) = this.browser.devtools_drag_anchor
            {
                let dy = start_y - f32::from(ev.position.y);
                let max_h = (f32::from(window.viewport_size().height) - 220.)
                    .clamp(crate::ui_browser::DEVTOOLS_MIN_H, crate::ui_browser::DEVTOOLS_MAX_H);
                this.browser.devtools_height =
                    (start_h + dy).clamp(crate::ui_browser::DEVTOOLS_MIN_H, max_h);
                cx.notify();
            }
            if this.browser.tab_drag.is_some() {
                this.update_browser_tab_drag(f32::from(ev.position.x), cx);
            }
            if this.dock_tab_drag.is_some() {
                this.update_dock_tab_drag(f32::from(ev.position.x), cx);
            }
        });
        let up = cx.listener(|this, _: &MouseUpEvent, _, cx| {
            this.finish_all_workbench_drags(cx);
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() {
                        moved(e, w, cx);
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        up(e, w, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
        .into_any_element()
    }

    /// Show or hide the document pane beside the conversation.
    pub fn toggle_document_pane(&mut self, cx: &mut Context<Self>) {
        if self.browser.full_stage {
            self.set_browser_full_stage(false, cx);
        }
        let next = if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            WorkspaceLayoutMode::Split
        } else {
            WorkspaceLayoutMode::ChatFocus
        };
        self.set_layout_mode(next, cx);
    }

    /// Every right-dock surface (`Browser`, `Office`, `CodeFile`, `GitWorkbench`, `Files`, `Terminal`)
    /// supports unified 120fps full-width widescreen mode (`全宽xx <-> 恢复分栏`) so switching dock
    /// tabs never abruptly drops full-width mode or leaks the collapsed left sidebar.
    pub fn right_surface_supports_full_stage(&self) -> bool {
        true
    }

    /// Smoothly transition the right dock (Browser, Office document, or Code editor) between
    /// Split (`false`) and Full-Width (`true`), collapsing an Expanded Left Sidebar on enter
    /// (preserving Mini Icon Rail `86pt`) and restoring it on exit at 120fps (`SHELL_SETTLE`).
    pub fn set_browser_full_stage(&mut self, full: bool, cx: &mut Context<Self>) {
        let _ = self.exit_browser_video_fullscreen(cx);
        if self.browser.full_stage == full && self.browser_full_animated_target == full {
            return;
        }
        self.browser_slide_pinned_w = None;
        self.chat_slide_pinned_w = None;
        if full {
            // Preserve the ultra-slim Mini Icon Rail (`72pt`) so users can watch widescreen
            // browser content while still monitoring live agent spinners & `?` alerts on the left.
            if self.sidebar_mode == SidebarMode::Expanded {
                self.set_sidebar_mode(SidebarMode::Rail, cx);
                self.restore_sidebar_after_browser_full = true;
            }
            if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
                self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
            }
            self.browser.full_stage = true;
            self.browser_full_animated_target = true;
            self.browser_full_anim.duration(1.0, SHELL_SETTLE, cx);
        } else {
            self.browser.full_stage = false;
            self.browser_full_animated_target = false;
            self.browser_full_anim.duration(0.0, SHELL_SETTLE, cx);
            let narrow = self.previous_window_width < AUTO_COLLAPSE_RAIL_WIDTH;
            if std::mem::take(&mut self.restore_sidebar_after_browser_full) && !narrow {
                self.set_sidebar_mode(SidebarMode::Expanded, cx);
            }
        }
        cx.notify();
    }

    pub fn toggle_browser_full_stage(&mut self, cx: &mut Context<Self>) {
        let next = !self.browser.full_stage;
        self.set_browser_full_stage(next, cx);
    }

    pub fn toggle_thread_details(&mut self, cx: &mut Context<Self>) {
        self.thread_details_open = !self.thread_details_open;
        self.config.hide_details_card = false;
        // An explicit peek in the compact title bar is local to this layout.
        if self.thread_details_margin_available {
            self.prefs.thread_details_open = self.thread_details_open;
            self.save_prefs();
        }
        if !self.thread_details_open {
            self.dismiss_thread_details_menu();
        }
        cx.notify();
    }

    pub(crate) fn set_thread_details_space(&mut self, available: bool) {
        if self.thread_details_margin_available != available {
            self.thread_details_margin_available = available;
            self.thread_details_open = available && !self.config.hide_details_card && self.prefs.thread_details_open;
            self.dismiss_thread_details_menu();
        }
    }

    fn dismiss_thread_details_menu(&mut self) {
        if matches!(self.open_menu, Some(Menu::DetailsBranch | Menu::DetailsOpenIn | Menu::DetailsScripts)) {
            self.open_menu = None;
        }
    }

    pub fn set_bottom_terminal_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open && !self.ide_active() && self.right_surface == RightPaneSurface::Terminal && self.layout_mode != WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::ChatFocus, cx);
        }
        if open {
            self.pty_needs_focus = true;
        }
        if self.bottom_terminal_open != open {
            self.bottom_terminal_open = open;
            if self.ide_active() {
                self.prefs.ide_panel_open = open;
            } else {
                self.prefs.bottom_terminal_open = open;
            }
            self.save_prefs();
            self.bottom_terminal_anim.duration(
                if open { self.bottom_terminal_h } else { 0. },
                0.22,
                cx,
            );
            cx.notify();
        }
    }

    pub fn toggle_bottom_terminal(&mut self, cx: &mut Context<Self>) {
        self.set_bottom_terminal_open(!self.bottom_terminal_open, cx);
    }

    pub fn toggle_settle_chat(&mut self, chat_id: Uuid, cx: &mut Context<Self>) {
        let settled = !self.settled_chats.contains(&chat_id);
        self.bridge.send(KarCommand::UpdateSidebar { chat_id, action: crate::kar_bridge::SidebarAction::Settle(settled) });
        cx.notify();
    }

    pub fn composer_placeholder_for_mode(&self, mode: &ChatAccessMode) -> &'static str {
        let loc = self.ui_locale;
        match mode {
            ChatAccessMode::NoneSelected => loc.pick(PLACEHOLDER_NEW_CHAT_ZH, PLACEHOLDER_NEW_CHAT_EN),
            ChatAccessMode::WriteController { .. } => loc.pick("继续追问…","Ask a follow-up…"),
            ChatAccessMode::RemoteController { role, .. } => {
                if role.can_mutate() {
                    loc.pick(PLACEHOLDER_REMOTE_CTRL, "Ask remote agent anything…")
                } else {
                    loc.pick(PLACEHOLDER_SHARED, "Read-only live shared thread")
                }
            }
            ChatAccessMode::DemoShowcase => {
                loc.pick(PLACEHOLDER_NEW_CHAT_ZH, PLACEHOLDER_NEW_CHAT_EN)
            }
            ChatAccessMode::LocalReadOnlySubscriber { .. } => {
                loc.pick(PLACEHOLDER_ELSEWHERE, "Active in another window (live read-only)")
            }
            ChatAccessMode::ArchivedReadOnly { .. } => {
                loc.pick(PLACEHOLDER_ARCHIVED, "Archived read-only thread")
            }
            ChatAccessMode::HttpReadOnly { .. } => {
                loc.pick(PLACEHOLDER_SHARED, "Read-only live shared thread")
            }
        }
    }

    pub fn save_prefs(&self) {
        self.prefs.save_async(&self.config.chat_dir);
    }

    /// Memoized `std::fs::canonicalize` eliminating repeated `realpath()` syscalls in hot render loops.
    pub(crate) fn cached_canonical_path(&self, path: &Path) -> PathBuf {
        if let Some(hit) = self.canonical_path_cache.borrow().get(path) {
            return hit.clone();
        }
        let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let mut cache = self.canonical_path_cache.borrow_mut();
        if cache.len() >= 512 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), resolved.clone());
        resolved
    }

    pub(crate) fn forge_operation(&mut self,key:&str) -> Uuid {
        let id=self.forge_last_operation.as_ref().filter(|(k,_)|k==key).map(|(_,id)|*id).unwrap_or_else(Uuid::new_v4);
        self.forge_last_operation=Some((key.to_owned(),id));
        self.forge_pending=Some(id);
        id
    }

    pub fn confirm_or_run(
        &mut self,
        key: impl Into<String>,
        required: bool,
        hint: impl Into<String>,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        let key = key.into();
        if !required {
            self.pending_confirm_action = None;
            action(self, cx);
            return;
        }
        if let Some((prev_key, at)) = &self.pending_confirm_action
            && prev_key == &key
            && at.elapsed().as_secs_f32() < 5.0
        {
            self.pending_confirm_action = None;
            action(self, cx);
        } else {
            self.pending_confirm_action = Some((key, Instant::now()));
            self.notify_toast(hint.into(), cx);
        }
    }

    pub fn open_workspace_in_preferred_editor(
        &mut self,
        target: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.bridge.send(KarCommand::OpenEditor {
            workspace: self.effective_workspace_dir(), target,
            preferred: self.prefs.preferred_external_editor.clone(),
        });
        cx.notify();
    }

    pub(crate) fn follows_system_appearance(&self) -> bool {
        self.follow_system_appearance
    }

    pub(crate) fn set_follow_system_appearance(&mut self, cx: &mut Context<Self>) {
        self.follow_system_appearance = true;
        cx.set_global(crate::FollowSystemAppearance(true));
        // Clear any explicit NSAppearance override first so `cx.window_appearance()`
        // reports the true macOS system appearance immediately.
        cx.set_window_appearance(None);
        self.theme_mode = crate::system_theme(cx.window_appearance());
        let _ = crate::client_store::write_desktop_preference(
            &self.config.chat_dir,
            "appearance",
            "system",
        );
        crate::apply_theme_and_typography(self.theme_mode, &self.prefs, cx);
        self.refresh_browser_floating_popup(cx);
        cx.notify();
    }

    pub(crate) fn select_appearance(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.follow_system_appearance = false;
        cx.set_global(crate::FollowSystemAppearance(false));
        self.theme_mode = mode;
        let _ = crate::client_store::write_desktop_preference(
            &self.config.chat_dir,
            "appearance",
            if mode == ThemeMode::Dark {
                "dark"
            } else {
                "light"
            },
        );
        crate::apply_theme_and_typography(mode, &self.prefs, cx);
        self.refresh_browser_floating_popup(cx);
        cx.notify();
    }

    pub fn toggle_ui_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui_locale = self.ui_locale.toggle();
        crate::apply_ui_language(self.ui_locale, cx);
        let _ = crate::client_store::write_desktop_preference(
            &self.config.chat_dir,
            "language",
            self.ui_locale.pick("zh", "en"),
        );
        let loc = self.ui_locale;
        let (label, description) = attachment_tray_labels(loc);
        self.file_dropzone
            .update(cx, |tray, cx| tray.set_labels(label, description, cx));
        for (input, label, hint) in [
            (
                &self.schedule_title_input,
                loc.pick("任务标题", "Task name"),
                loc.pick(
                    "例如：每日早九点核对预算表并生成 KUI 简报",
                    "Name this task",
                ),
            ),
            (
                &self.schedule_prompt_input,
                loc.pick("智能体执行指令", "Instructions"),
                loc.pick(
                    "描述定时触发时智能体要检查、汇总或生成的具体内容…",
                    "What should the agent do?",
                ),
            ),
            (
                &self.side_question_input,
                loc.pick("旁路问题", "Your question"),
                loc.pick(
                    "例如：刚才我们约定的预算字段名是什么？",
                    "Ask about this conversation…",
                ),
            ),
            (
                &self.handoff_note_input,
                loc.pick("交办说明", "Handoff note (optional)"),
                loc.pick(
                    "可选：告诉新智能体接手后优先做什么…",
                    "What should the next agent do first?",
                ),
            ),
            (
                &self.github_issue_sheet.title_input,
                loc.pick("问题标题", "Issue title"),
                loc.pick(
                    "简要概括遇到的问题现象或功能建议…",
                    "Summarize the bug or feature request…",
                ),
            ),
            (
                &self.github_issue_sheet.repo_input,
                loc.pick("目标 GitHub 仓库", "Target GitHub repository"),
                "owner/repo",
            ),
        ] {
            input.update(cx, |field, cx| field.set_label_and_hint(label, hint, cx));
        }
        self.log_stream_revision = None;
        self.log_stream_widget = None;
        if self.settings_open && self.active_settings_tab == SettingsTab::Usage {
            self.bridge.send(KarCommand::RefreshUsageAnalytics { providers: self.providers.clone() });
        }
        let search_ph = self.ui_locale.pick("搜索", "Search");
        self.sidebar_search.update(cx, |ed, cx| {
            ed.set_label(self.ui_locale.pick("搜索对话", "Search threads"));
            ed.set_placeholder(search_ph);
            cx.notify();
        });
        self.localize_ide_search(cx);
        for (editor, placeholder) in [
            (
                &self.skills_search_editor,
                self.ui_locale.pick("筛选技能、MCP、指令…", "Search skills and tools…"),
            ),
            (
                &self.cmd_query_editor,
                self.ui_locale.pick(
                    "搜索命令、文件和对话…",
                    "Search commands, files, and threads…",
                ),
            ),
            (
                &self.inbox_search,
                self.ui_locale.pick("搜索收件箱", "Search inbox"),
            ),
            (
                &self.documents_search,
                self.ui_locale.pick("搜索文档", "Search documents"),
            ),
        ] {
            editor.update(cx, |ed, cx| {
                ed.set_placeholder(placeholder);
                cx.notify();
            });
        }
        self.sync_plan_placeholder(cx);
        let invite = self.kremote_invite_input.read(cx).value(cx).to_string();
        self.kremote_invite_input = Self::kremote_invite_field(self.ui_locale, window, cx);
        self.kremote_invite_input.update(cx, |input, cx| input.set_value(invite, window, cx));
        self.remote_mode_segmented =
            Self::remote_mode_selector(self.ui_locale, self.remote_tab_connect, cx);
        let values = [
            &self.remote_connect_url_input,
            &self.remote_connect_code_input,
            &self.remote_device_name_input,
        ]
        .map(|input| input.read(cx).value(cx).to_string());
        [
            self.remote_connect_url_input,
            self.remote_connect_code_input,
            self.remote_device_name_input,
        ] = Self::remote_fields(self.ui_locale, values, window, cx);
        cx.notify();
    }

    /// Give the document most of the room, or put the divider back where it was.
    pub fn toggle_wide_document(&mut self, cx: &mut Context<Self>) {
        let next = if self.layout_mode == WorkspaceLayoutMode::CanvasWide {
            WorkspaceLayoutMode::Split
        } else {
            WorkspaceLayoutMode::CanvasWide
        };
        self.set_layout_mode(next, cx);
    }

    pub(crate) fn collection_search_field(
        &self,
        editor: Entity<Editor>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let target = editor.clone();
        div()
            .id(("collection-search", editor.entity_id()))
            .flex_1()
            .min_w(px(140.))
            .h(px(30.))
            .px(px(9.))
            .gap(px(7.))
            .border_1()
            .border_color(s.line)
            .rounded(px(R_CTRL))
            .flex()
            .items_center()
            .child(pro_icon(ProIcon::Search, 13.5, s.muted))
            .child(div().flex_1().min_w_0().h(px(20.)).child(editor))
            .on_click(
                cx.listener(move |_, _, win, cx| target.update(cx, |ed, cx| ed.focus(win, cx))),
            )
    }

    pub(crate) fn dismiss_compact_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.previous_window_width < COMPACT_WORKSPACE_WIDTH && self.sidebar_mode.is_expanded() {
            self.set_sidebar_open(false, cx);
        }
    }

    pub fn is_sidebar_rail(&self) -> bool {
        self.sidebar_mode.is_rail()
    }

    pub(crate) fn workspace_titlebar_inset(&self, window: &Window) -> f32 {
        (self.workspace_titlebar_leading_edge(window) - self.inline_sidebar_width).max(20.)
    }

    pub(crate) fn workspace_titlebar_leading_edge(&self, window: &Window) -> f32 {
        let expanded_edge = crate::ui_primitives::macos_traffic_pad(window);
        // Leave room for the expand button, the mode label, and the gap after the picker.
        let rail_edge = self.rail_titlebar_start(window) + 112.;
        let t = self.sidebar_expand_progress.clamp(0., 1.);
        rail_edge + (expanded_edge - rail_edge) * t
    }

    fn rail_titlebar_start(&self, window: &Window) -> f32 {
        crate::ui_primitives::macos_traffic_pad(window)
            .max(SIDEBAR_RAIL_W + crate::ui_primitives::TITLEBAR_EDGE_INSET)
    }

    pub fn set_sidebar_mode(&mut self, mode: SidebarMode, cx: &mut Context<Self>) {
        let compact = self.previous_window_width < COMPACT_WORKSPACE_WIDTH;
        let effective = if mode == SidebarMode::Hidden { SidebarMode::Rail } else { mode };
        if self.sidebar_mode == effective && self.sidebar_open == effective.is_visible() {
            return;
        }
        if !compact {
            self.restore_sidebar_after_resize = false;
        }
        self.restore_sidebar_after_wide = false;
        self.restore_sidebar_after_browser_full = false;
        self.sidebar_mode = effective;
        self.sidebar_open = effective.is_visible();
        self.browser_slide_pinned_w = None;
        self.chat_slide_pinned_w = None;
        if effective != SidebarMode::Hidden {
            self.sidebar_last_visible_mode = effective;
        }
        let target_w = match effective {
            SidebarMode::Expanded => {
                if compact {
                    SIDEBAR_W
                } else {
                    let dock_open = self.layout_mode != WorkspaceLayoutMode::ChatFocus;
                    let limit = resize::sidebar_max(
                        self.previous_window_width.max(COMPACT_WORKSPACE_WIDTH),
                        dock_open,
                    );
                    self.sidebar_width.min(limit)
                }
            }
            SidebarMode::Rail => SIDEBAR_RAIL_W,
            SidebarMode::Hidden => 0.,
        };
        self.sidebar_anim.duration(target_w, SHELL_SETTLE, cx);
        if self.is_browser_video_fullscreen() {
            if effective == SidebarMode::Expanded {
                let _ = self.exit_browser_video_fullscreen(cx);
            } else {
                let inset = self.browser_video_fullscreen_left_inset();
                if let Some(tab) = self.browser.active_tab()
                    && let Some(ref wv) = tab.webview
                {
                    wv.set_fullscreen_immediate_with_origin_and_inset(true, None, inset);
                }
            }
        }
        cx.notify();
    }

    pub fn set_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.set_sidebar_mode(if open { SidebarMode::Expanded } else { SidebarMode::Rail }, cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = self.sidebar_mode.next_cycle();
        self.restore_sidebar_after_resize = false;
        self.close_menu(cx);
        self.prefs.sidebar_mode = Some(next);
        self.prefs.sidebar_open = Some(next.is_visible());
        self.save_prefs();
        self.set_sidebar_mode(next, cx);
    }

    // ── Menus, dialogs, toasts, notices ─────────────────────────────────────

    /// Open a menu, or close it if it is the one already open.
    pub fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu_cursor_anchor = None;
        self.folder_section_submenu_open = false;
        self.folder_context_menu_target = None;
        self.open_menu = (self.open_menu != Some(menu)).then_some(menu);
        if self.open_menu.is_some() {
            self.dismiss_active_editor_popovers(cx);
        }
        if self.open_menu != self.browser.popup_active_menu {
            self.dismiss_browser_floating_popup();
        }
        cx.notify();
    }

    /// Window-aware menu toggle that immediately presents Browser dropdowns in Kwork's native
    /// borderless `WindowKind::PopUp` child panel above live `WKWebView` (zero video freeze!).
    pub fn toggle_menu_in_window(
        &mut self,
        menu: Menu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_cursor_anchor = None;
        self.folder_section_submenu_open = false;
        self.folder_context_menu_target = None;
        if self.open_menu == Some(menu) {
            self.open_menu = None;
            self.dismiss_browser_floating_popup();
        } else {
            self.dismiss_active_editor_popovers(cx);
            self.open_menu = Some(menu);
            if self.menu_uses_browser_floating_popup(menu) {
                self.present_browser_floating_popup(menu, window, cx);
            } else {
                self.dismiss_browser_floating_popup();
            }
        }
        cx.notify();
    }

    /// Open a right-click context menu positioned directly at the pointer coordinates `pos`.
    pub fn open_context_menu_at(
        &mut self,
        menu: Menu,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_active_editor_popovers(cx);
        self.menu_cursor_anchor = Some(pos);
        self.folder_section_submenu_open = false;
        if !matches!(menu, Menu::ProjectFolderActions(_)) {
            self.folder_context_menu_target = None;
        }
        self.open_menu = Some(menu);
        if self.menu_uses_browser_floating_popup(menu) {
            self.present_browser_floating_popup(menu, window, cx);
        } else {
            self.dismiss_browser_floating_popup();
        }
        cx.notify();
    }

    pub(crate) fn open_folder_context_menu(
        &mut self,
        target: FolderContextMenuTarget,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = Menu::ProjectFolderActions(target.key);
        self.folder_context_menu_target = Some(target);
        self.folder_section_submenu_open = false;
        self.open_context_menu_at(menu, pos, window, cx);
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        let had_popup = self.browser.popup_active_menu.is_some()
            || self.browser.popup_guard.is_some();
        self.menu_cursor_anchor = None;
        self.folder_section_submenu_open = false;
        self.folder_context_menu_target = None;
        self.dismiss_browser_floating_popup();
        if self.open_menu.take().is_some() || had_popup {
            cx.notify();
        }
    }

    /// A press landed outside `menu` while it was open.
    pub(crate) fn dismiss_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        if self.open_menu == Some(menu) {
            self.open_menu = None;
            self.menu_cursor_anchor = None;
            self.folder_section_submenu_open = false;
            self.folder_context_menu_target = None;
            self.dismiss_browser_floating_popup();
            cx.notify();
        }
    }

    pub(crate) fn render_menu(
        &self,
        menu: Menu,
        placement: MenuPlacement,
        dimensions: impl Into<crate::ui_motion::MenuSize>,
        rows: Vec<AnyElement>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_menu == Some(menu);
        let weak = cx.weak_entity();
        let on_dismiss: DismissFn = Rc::new(move |_, cx| {
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |this, cx| this.dismiss_menu(menu, cx));
            }
        });
        let modal_open = self.settings_open
            || self.handoff_sheet_open
            || self.side_question_open
            || self.github_issue_sheet.open
            || self.command_palette_open;
        let priority = if modal_open { 125 } else { 110 };
        crate::ui_motion::menu_popup_with_priority(
            menu.id(),
            open,
            placement,
            dimensions,
            rows,
            on_dismiss,
            priority,
            s,
        )
    }

    pub(crate) fn render_menu_at_cursor(
        &self,
        menu: Menu,
        fallback_placement: MenuPlacement,
        dimensions: impl Into<crate::ui_motion::MenuSize>,
        rows: Vec<AnyElement>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_menu_with_submenu_at_cursor(menu, fallback_placement, dimensions, rows, None, s, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_menu_with_submenu_at_cursor(
        &self,
        menu: Menu,
        fallback_placement: MenuPlacement,
        dimensions: impl Into<crate::ui_motion::MenuSize>,
        rows: Vec<AnyElement>,
        submenu: Option<(f32, f32, Vec<AnyElement>)>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(pos) = self.menu_cursor_anchor {
            let open = self.open_menu == Some(menu);
            let weak = cx.weak_entity();
            let on_dismiss: DismissFn = Rc::new(move |_, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, cx| this.dismiss_menu(menu, cx));
                }
            });
            return crate::ui_motion::menu_popup_with_submenu_at_point(
                menu.id(),
                open,
                pos,
                dimensions,
                rows,
                submenu,
                on_dismiss,
                s,
            );
        }
        self.render_menu(menu, fallback_placement, dimensions, rows, s, cx)
    }

    pub(crate) fn refresh_active_provider_quota_if_stale(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let rt_id = self.active_or_selected_runtime_id().to_owned();
        let supported = matches!(
            rt_id.as_str(),
            "codex" | "claude" | "grok" | "antigravity" | "factory" | "kimi"
        );
        if !supported {
            return;
        }
        let stale = force
            || self
                .quota_refreshed_at
                .get(&rt_id)
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        if !stale {
            return;
        }
        self.quota_refreshed_at.insert(rt_id.clone(), Instant::now());
        if let Some(prov) = self.providers.iter_mut().find(|p| p.id == rt_id)
            && !matches!(prov.quota_state, crate::types::ProviderQuotaState::Available { .. })
        {
            prov.quota_state = crate::types::ProviderQuotaState::Loading;
        }
        self.bridge.send(KarCommand::RefreshProviderQuota { runtime_id: rt_id });
        cx.notify();
    }

    pub(crate) fn sync_dock_tab_order(&mut self) {
        let mut live: Vec<DockTabKey> = Vec::new();
        if self.browser_tab_open || self.right_surface == RightPaneSurface::Browser {
            live.push(DockTabKey::Browser);
        }
        if self.git_tab_open || self.right_surface == RightPaneSurface::GitWorkbench {
            live.push(DockTabKey::GitWorkbench);
        }
        if self.files_tab_open || self.right_surface == RightPaneSurface::Files {
            live.push(DockTabKey::Files);
        }
        if self.terminal_tab_open || self.right_surface == RightPaneSurface::Terminal {
            live.push(DockTabKey::Terminal);
        }
        for tab in &self.office_tabs {
            live.push(DockTabKey::Office(tab.id));
        }
        for path in &self.code_tab_order {
            live.push(DockTabKey::CodeFile(path.clone()));
        }
        self.dock_tab_order.retain(|k| live.contains(k));
        for k in live {
            if !self.dock_tab_order.contains(&k) {
                self.dock_tab_order.push(k);
            }
        }
    }

    pub fn update_dock_tab_drag(&mut self, mouse_x: f32, cx: &mut Context<Self>) {
        let tab_count = self.dock_tab_order.len();
        let Some(mut drag) = self.dock_tab_drag.clone() else {
            return;
        };
        drag.current_mouse_x = mouse_x;
        let dx = drag.current_mouse_x - drag.press_mouse_x;
        if !drag.active {
            if dx.abs() < 4.5 || tab_count <= 1 {
                self.dock_tab_drag = Some(drag);
                return;
            }
            drag.active = true;
            self.close_menu(cx);
        }
        let stride = drag.tab_stride.max(1.0);
        let max_x = ((tab_count.saturating_sub(1)) as f32) * stride;
        drag.max_x = max_x;
        let drag_x = (drag.origin_slot_x + dx).clamp(0.0, max_x);
        let target_idx = ((drag_x + stride * 0.5) / stride)
            .floor()
            .clamp(0.0, (tab_count.saturating_sub(1)) as f32) as usize;
        if let Some(cur_idx) = self.dock_tab_order.iter().position(|k| k == &drag.key)
            && cur_idx != target_idx
        {
            let moved = self.dock_tab_order.remove(cur_idx);
            self.dock_tab_order.insert(target_idx, moved);
        }
        self.dock_tab_drag = Some(drag);
        cx.notify();
    }

    pub fn finish_dock_tab_drag(&mut self, cx: &mut Context<Self>) {
        if self.dock_tab_drag.take().is_some() {
            cx.notify();
        }
    }

    fn any_dialog_open(&self, cx: &App) -> bool {
        self.http_dialog.read(cx).is_open()
            || self.goal_dialog.read(cx).is_open()
            || self.quick_edit_dialog.read(cx).is_open()
            || self.rename_dialog.read(cx).is_open()
            || self.branch_dialog.read(cx).is_open()
    }

    /// Root capture guard for `gpui-base`'s window-level `TextSelectionLayer`.
    ///
    /// Upstream `TextSelectionLayer` only ends active drag selection on bubble-phase
    /// `MouseUpEvent` and does not verify `pressed_button == Some(MouseButton::Left)` on
    /// `MouseMoveEvent`. Any modal/dialog/menu/input widget that calls `cx.stop_propagation()`
    /// on click/release (such as `kense-kui`'s `Dialog` panel in rename dialogs) or any native
    /// `WKWebView` that consumes `MouseUp` would otherwise leave `is_selecting == true`, causing
    /// plain mouse movement over chat to box-select text.
    fn render_text_selection_capture_guard(&self, cx: &App) -> AnyElement {
        let suppress_for_overlay = self.any_dialog_open(cx)
            || self.open_menu.is_some()
            || self.command_palette_open
            || self.settings_open
            || self.handoff_sheet_open
            || self.side_question_open
            || self.provider_sheet_open
            || self.remote_sheet_open
            || self.schedules_sheet_open
            || self.skills_sheet_open
            || self.usage_sheet_open
            || self.github_issue_sheet.open;
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                    if phase.capture()
                        && ev.button == MouseButton::Left
                        && suppress_for_overlay
                    {
                        gpui_kit::component::GlobalState::suppress_text_selection(cx);
                    }
                });
                window.on_mouse_event(|ev: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() && ev.pressed_button != Some(MouseButton::Left) {
                        gpui_kit::base::TextSelection::end(window, cx);
                    }
                });
                window.on_mouse_event(|ev: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() && ev.button == MouseButton::Left {
                        gpui_kit::base::TextSelection::end(window, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
        .into_any_element()
    }

    pub(crate) fn open_rename_chat_dialog(
        &mut self,
        chat_id: Uuid,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.rename_target = Some(RenameTarget::Chat(chat_id));
        self.rename_input
            .update(cx, |inp, cx| inp.set_value(current_title.to_owned(), window, cx));
        self.rename_dialog.update(cx, |d, cx| {
            d.set_copy(
                "重命名",
                "输入新的名称并按回车保存；文稿会自动保留原有格式后缀。",
                "保存",
                cx,
            );
            d.set_open(true, window, cx);
        });
        self.rename_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub(crate) fn open_edit_project_folder_dialog(
        &mut self,
        project_id: String,
        root: PathBuf,
        current_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        self.close_menu(cx);
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.rename_target = Some(RenameTarget::ProjectFolder { project_id, root });
        self.rename_input
            .update(cx, |inp, cx| inp.set_value(current_name.to_owned(), window, cx));
        self.rename_dialog.update(cx, |d, cx| {
            d.set_copy(
                loc.pick("编辑项目", "Edit project"),
                loc.pick(
                    "修改此项目在侧边栏中的显示名称，不会修改磁盘上的实际文件夹路径。",
                    "Update how this project appears in the sidebar without changing its disk path.",
                ),
                loc.pick("保存", "Save"),
                cx,
            );
            d.set_open(true, window, cx);
        });
        self.rename_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub(crate) fn open_new_project_section_dialog(
        &mut self,
        project_id: String,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loc = self.ui_locale;
        self.close_menu(cx);
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.rename_target = Some(RenameTarget::NewProjectSection { project_id, root });
        self.rename_input
            .update(cx, |inp, cx| inp.set_value(String::new(), window, cx));
        self.rename_dialog.update(cx, |d, cx| {
            d.set_copy(
                loc.pick("新建分区", "New section"),
                loc.pick(
                    "输入分区名称并按回车，用于将侧边栏中的项目文件夹归类整理。",
                    "Enter a section name to group project folders in the sidebar.",
                ),
                loc.pick("创建", "Create"),
                cx,
            );
            d.set_open(true, window, cx);
        });
        self.rename_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub fn open_rename_office_tab_dialog(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.office_tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        if tab.is_demo {
            self.notify_warning(
                self.ui_locale.pick(
                    "协同演练文档不支持直接改名，请使用另存为",
                    "Sample demo tabs cannot be renamed directly",
                ),
                cx,
            );
            return;
        }
        let raw_name = clean_display_doc_name(&tab.doc_name(cx));
        let stem = Path::new(&raw_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&raw_name)
            .to_owned();
        self.close_menu(cx);
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.rename_target = Some(RenameTarget::OfficeTab(tab_id));
        self.rename_input
            .update(cx, |inp, cx| inp.set_value(stem, window, cx));
        self.rename_dialog.update(cx, |d, cx| {
            d.set_copy(
                "重命名",
                "输入新的名称并按回车保存；文稿会自动保留原有格式后缀。",
                "保存",
                cx,
            );
            d.set_open(true, window, cx);
        });
        self.rename_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub fn open_rename_workspace_file_dialog(
        &mut self,
        abs_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(open_tab_id) = self
            .office_tabs
            .iter()
            .find(|t| !t.is_demo && t.path(cx).as_deref() == Some(abs_path.as_path()))
            .map(|t| t.id)
        {
            self.open_rename_office_tab_dialog(open_tab_id, window, cx);
            return;
        }
        let stem = abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名文档")
            .to_owned();
        self.close_menu(cx);
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.rename_target = Some(RenameTarget::WorkspaceFile(abs_path));
        self.rename_input
            .update(cx, |inp, cx| inp.set_value(stem, window, cx));
        self.rename_dialog.update(cx, |d, cx| {
            d.set_copy(
                "重命名",
                "输入新的名称并按回车保存；文稿会自动保留原有格式后缀。",
                "保存",
                cx,
            );
            d.set_open(true, window, cx);
        });
        self.rename_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub fn rename_office_tab_direct(
        &mut self,
        tab_id: u64,
        new_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let Some(idx) = self.office_tabs.iter().position(|t| t.id == tab_id) else {
            return Err("未找到目标文稿标签页".into());
        };
        let tab = self.office_tabs[idx].clone();
        if tab.is_demo {
            return Err("协同演练文档不支持直接改名".into());
        }
        let trimmed = new_name.trim();
        if trimmed.is_empty()
            || trimmed == "."
            || trimmed == ".."
            || trimmed.contains(['/', '\\', '\0'])
        {
            return Err("请输入合法的文稿名称（不能包含路径分隔符）".into());
        }
        let orig_ext = tab
            .path(cx)
            .and_then(|p| p.extension().map(|e| e.to_string_lossy().into_owned()))
            .unwrap_or_else(|| tab.kind.default_extension().to_owned());
        let final_filename = normalize_renamed_doc_filename(trimmed, &orig_ext);

        if let Some(old_path) = tab.path(cx) {
            let new_path = old_path.with_file_name(&final_filename);
            if new_path == old_path {
                return Ok(final_filename);
            }
            if new_path.exists() {
                return Err(format!("同名文件 `{final_filename}` 已存在，请换一个名称"));
            }
            if tab.is_dirty(cx) {
                tab.save_copy_to(&new_path, window, cx)
                    .map_err(|e| format!("保存重命名后的文稿失败：{e:#}"))?;
                let _ = std::fs::remove_file(&old_path);
            } else {
                std::fs::rename(&old_path, &new_path)
                    .map_err(|e| format!("重命名文件失败：{e}"))?;
            }
            if let OfficeEditorView::Markdown(ref e) = tab.view {
                e.update(cx, |v, cx| v.rebind_path(new_path.clone(), cx));
            } else if let Ok(reopened) =
                OfficeTab::open_file(tab_id, new_path.clone(), false, None, window, cx)
            {
                self.office_tabs[idx] = reopened;
            }
            if let Some(ref mut pinned) = self.pinned_target
                && pinned.tab_id == tab_id
            {
                pinned.doc_name.clone_from(&final_filename);
                pinned.file_path = Some(new_path);
            }
            let ws = self.effective_workspace_dir();
            self.bridge.send(KarCommand::RefreshWorkspaceTree {
                workspace: ws,
                show_hidden: self.tree_show_hidden,
            });
        } else {
            tab.set_untitled_name(final_filename.clone(), cx);
            if let Some(ref mut pinned) = self.pinned_target
                && pinned.tab_id == tab_id
            {
                pinned.doc_name.clone_from(&final_filename);
            }
        }
        cx.notify();
        Ok(final_filename)
    }

    fn apply_rename_target(
        &mut self,
        target: RenameTarget,
        raw_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            RenameTarget::Chat(chat_id) => {
                self.bridge.send(KarCommand::RenameChat {
                    chat_id,
                    title: raw_title.to_owned(),
                });
            }
            RenameTarget::OfficeTab(tab_id) => {
                match self.rename_office_tab_direct(tab_id, raw_title, window, cx) {
                    Ok(final_name) => {
                        self.notify_toast(format!("文稿已重命名为 {final_name}"), cx);
                    }
                    Err(err) => self.notify_warning(err, cx),
                }
            }
            RenameTarget::WorkspaceFile(old_path) => {
                let trimmed = raw_title.trim();
                if trimmed.is_empty()
                    || trimmed == "."
                    || trimmed == ".."
                    || trimmed.contains(['/', '\\', '\0'])
                {
                    self.notify_warning("请输入合法的文件名（不能包含路径分隔符）", cx);
                    return;
                }
                let orig_ext = old_path
                    .extension()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let final_filename = normalize_renamed_doc_filename(trimmed, &orig_ext);
                let new_path = old_path.with_file_name(&final_filename);
                if new_path == old_path {
                    return;
                }
                if new_path.exists() {
                    self.notify_warning(
                        format!("同名文件 `{final_filename}` 已存在，请换一个名称"),
                        cx,
                    );
                    return;
                }
                match std::fs::rename(&old_path, &new_path) {
                    Ok(()) => {
                        let ws = self.effective_workspace_dir();
                        self.bridge.send(KarCommand::RefreshWorkspaceTree {
                            workspace: ws,
                            show_hidden: self.tree_show_hidden,
                        });
                        self.notify_toast(format!("已重命名为 {final_filename}"), cx);
                    }
                    Err(err) => self.notify_warning(format!("重命名失败：{err}"), cx),
                }
            }
            RenameTarget::ProjectFolder { project_id, root } => {
                let trimmed = raw_title.trim();
                if self.project_registry.rename_project(&project_id, &root, trimmed) {
                    let _ = self.project_registry.save(&self.config.chat_dir);
                    self.notify_toast(
                        format!(
                            "{} {trimmed}",
                            self.ui_locale.pick("项目名称已更新为", "Project renamed to")
                        ),
                        cx,
                    );
                }
            }
            RenameTarget::NewProjectSection { project_id, root } => {
                let trimmed = raw_title.trim();
                if !trimmed.is_empty() {
                    self.project_registry
                        .set_project_section(&project_id, &root, Some(trimmed));
                    let _ = self.project_registry.save(&self.config.chat_dir);
                    self.notify_toast(
                        format!(
                            "{}「{trimmed}」",
                            self.ui_locale.pick("已移动到分区", "Moved to section")
                        ),
                        cx,
                    );
                }
            }
        }
    }

    /// Briefly confirm something that worked.
    pub fn notify_toast(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(msg, false, cx);
    }

    /// Briefly say that something did not work.
    pub fn notify_warning(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(msg, true, cx);
    }

    pub fn show_toast(
        &mut self,
        msg: impl Into<SharedString>,
        warning: bool,
        cx: &mut Context<Self>,
    ) {
        if !warning && !self.prefs.in_app_notifications {
            return;
        }
        let state = ToastState::new(msg, warning);
        let life = state.life();
        self.toast = Some(state);
        // Schedule a lightweight wake-up right before fade-out and on expiry instead of
        // spinning 120 FPS animation frames across the entire static toast plateau.
        let fade_wait = life.saturating_sub(Duration::from_millis(280));
        self.toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(fade_wait).await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_executor()
                .timer(Duration::from_millis(320))
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.toast.as_ref().is_some_and(ToastState::expired) {
                    wb.toast = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn show_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        self.notice_open = true;
        cx.notify();
    }

    /// Hide the notice if it is about `topic`. The words stay until it has folded away.
    pub(crate) fn clear_notice(&mut self, topic: NoticeTopic, cx: &mut Context<Self>) {
        if self.notice_open && self.notice.as_ref().is_some_and(|n| n.topic == topic) {
            self.notice_open = false;
            cx.notify();
        }
    }

    pub(crate) fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice_open {
            self.notice_open = false;
            cx.notify();
        }
    }

    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette_open {
            self.close_command_palette(window, cx);
        } else {
            let origin = if self.settings_open
                || self.handoff_sheet_open
                || self.side_question_open
                || self.github_issue_sheet.open
            {
                self.overlay_return_focus.clone()
            } else {
                window.focused(cx)
            };
            self.close_all_overlays(cx);
            self.palette_return_focus = origin;
            self.command_palette_open = true;
            if self.ide_active() && self.workspace_index.files.is_empty() {
                self.refresh_workspace_index(cx);
            }
            self.cmd_query.clear();
            self.global_search_hits.clear();
            self.cmd_selected_ix = 0;
            self.cmd_scroll.set_offset(point(px(0.), px(0.)));
            let placeholder = if self.ide_active() {
                self.ui_locale.pick("搜索命令和本地文件…", "Search commands and local files…")
            } else {
                self.ui_locale.pick("搜索命令、文件和对话…", "Search commands, files, and threads…")
            };
            self.cmd_query_editor.update(cx, |ed, cx| {
                ed.set_placeholder(placeholder);
                ed.set_value("", window, cx);
                ed.focus(window, cx);
            });
            cx.notify();
        }
    }

    fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette_open {
            self.command_palette_open = false;
            self.palette_return_focus
                .take()
                .as_ref()
                .unwrap_or(&self.focus_handle)
                .focus(window, cx);
            cx.notify();
        }
    }

    fn accept_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette_open = false;
        self.palette_return_focus = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn toggle_provider_sheet(&mut self, cx: &mut Context<Self>) {
        self.toggle_settings(SettingsTab::Agents, cx);
    }

    fn filtered_palette_items(&self) -> Vec<&'static PaletteItem> {
        let q = self.cmd_query.trim().to_lowercase();
        if q.starts_with('#') {
            return Vec::new();
        }
        PALETTE_ITEMS
            .iter()
            .filter(|item|item.id!="side_question" || self.supports_side_question())
            .filter(|item| !matches!(item.id,
                "ide_search" | "ide_outline" | "ide_references" | "ide_symbol_rename" | "ide_problems" | "ide_format" |
                "ide_new_file" | "ide_new_folder" | "ide_rename_entry" |
                "ide_workspace_symbols" | "ide_call_hierarchy" | "ide_type_hierarchy" |
                "ide_type_definition" | "ide_implementation" | "ide_quick_fix" |
                "ide_extract_variable" | "ide_extract_function" | "ide_organize_imports" |
                "ide_inline_variable" | "ide_move_type_to_file" | "ide_change_signature" |
                "ide_add_cursor_above" | "ide_add_cursor_below" |
                "ide_expand_selection" | "ide_shrink_selection" |
                "ide_attach_process" | "ide_set_next_stmt" | "ide_hot_reload" |
                "ide_database" | "ide_live_tests" | "ide_load_coverage" | "ide_new_script_plugin" |
                "ide_expand_macro" | "ide_visual_designer" | "ide_dotnet_hot_reload" | "ide_new_persistent_plugin" |
                "ide_select_next_occ" | "ide_select_all_occ" | "ide_toggle_minimap" |
                "ide_toggle_inlay_hints" | "ide_unfold_all" | "ide_profiler" |
                "ide_project_props" | "ide_right_dock" | "ide_layout_vs" |
                "ide_layout_dual" | "ide_layout_modern" | "ide_layout_zen" |
                "ide_new_window" | "ide_run_to_cursor" |
                "ts_language" | "python_language" | "go_language"
            ) || self.ide_active())
            .filter(|item| item.id != "ide_rename_entry" || self.can_rename_ide_selection())
            .filter(|item| !self.ide_active() || matches!(item.id,
                "pick_workspace" | "save_doc" | "files_dock" | "git_workbench" | "terminal_dock" | "ide_search" |
                "ide_outline" | "ide_references" | "ide_symbol_rename" | "ide_problems" | "ide_format" | "ide_new_file" | "ide_new_folder" | "ide_rename_entry" |
                "ide_workspace_symbols" | "ide_call_hierarchy" | "ide_type_hierarchy" |
                "ide_type_definition" | "ide_implementation" | "ide_quick_fix" |
                "ide_extract_variable" | "ide_extract_function" | "ide_organize_imports" |
                "ide_inline_variable" | "ide_move_type_to_file" | "ide_change_signature" |
                "ide_add_cursor_above" | "ide_add_cursor_below" |
                "ide_expand_selection" | "ide_shrink_selection" |
                "ide_attach_process" | "ide_set_next_stmt" | "ide_hot_reload" |
                "ide_database" | "ide_live_tests" | "ide_load_coverage" | "ide_new_script_plugin" |
                "ide_expand_macro" | "ide_visual_designer" | "ide_dotnet_hot_reload" | "ide_new_persistent_plugin" |
                "ide_select_next_occ" | "ide_select_all_occ" | "ide_toggle_minimap" |
                "ide_toggle_inlay_hints" | "ide_unfold_all" | "ide_profiler" |
                "ide_project_props" | "ide_right_dock" | "ide_layout_vs" |
                "ide_layout_dual" | "ide_layout_modern" | "ide_layout_zen" |
                "ide_new_window" | "ide_run_to_cursor" |
                "build_project" | "debug_start" | "launch_profiles" | "test_explorer" | "toggle_theme" | "open_settings" |
                "cargo_check" | "cargo_build" | "cargo_test" | "cargo_targets" | "cargo_run" |
                "cmake_targets" | "cmake_build" | "cmake_test" | "cmake_run" |
                "dotnet_projects" | "dotnet_build" | "dotnet_test" | "dotnet_run" |
                "rust_language" | "cpp_language" | "csharp_language" | "k_language" |
                "ts_language" | "python_language" | "go_language" |
                "k_entry" | "k_check" | "k_build" | "k_run" | "k_run_native" | "k_test"
            ))
            .filter(|item| {
                item.label.to_lowercase().contains(&q)
                    || item.label_en.to_lowercase().contains(&q)
                    || item.section.to_lowercase().contains(&q)
                    || item.keywords.to_lowercase().contains(&q)
            })
            .collect()
    }

    fn filtered_plugin_palette_commands(&self) -> Vec<(String, crate::ide_plugins::PluginCommandSpec)> {
        if !self.ide_active() {
            return Vec::new();
        }
        let q = self.cmd_query.trim().to_lowercase();
        if q.starts_with('#') {
            return Vec::new();
        }
        crate::ide_plugins::collect_active_commands(
            &self.ide_plugin_manifests,
            &self.prefs.ide_disabled_plugins,
        )
        .into_iter()
        .filter(|(plugin_name, cmd)| {
            q.is_empty()
                || cmd.title.to_lowercase().contains(&q)
                || cmd.id.to_lowercase().contains(&q)
                || cmd.shell_command.to_lowercase().contains(&q)
                || plugin_name.to_lowercase().contains(&q)
        })
        .collect()
    }

    fn can_prompt_from_palette(&self) -> bool {
        !self.ide_active() && (self.access_mode.is_writable() || matches!(self.access_mode, ChatAccessMode::NoneSelected))
    }

    fn confirm_selected_palette_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.filtered_palette_items();
        let plugin_cmds = self.filtered_plugin_palette_commands();
        let trimmed = self.cmd_query.trim().to_owned();
        let searching = !trimmed.is_empty();
        let has_ask = searching && self.can_prompt_from_palette();
        let shown_hits: Vec<GlobalSearchHit> = if searching {
            self.global_search_hits.iter().take(12).cloned().collect()
        } else {
            Vec::new()
        };
        let total = items.len() + plugin_cmds.len() + shown_hits.len() + usize::from(has_ask);
        if total == 0 {
            self.close_command_palette(window, cx);
            return;
        }
        let ix = self.cmd_selected_ix.min(total - 1);
        self.accept_command_palette(window, cx);
        if ix < items.len() {
            let cmd_id = items[ix].id;
            self.execute_command_id(cmd_id, window, cx);
        } else if ix < items.len() + plugin_cmds.len() {
            let cmd = plugin_cmds[ix - items.len()].1.clone();
            self.execute_plugin_palette_command(&cmd, window, cx);
        } else if ix < items.len() + plugin_cmds.len() + shown_hits.len() {
            let hit = &shown_hits[ix - items.len() - plugin_cmds.len()];
            match hit {
                GlobalSearchHit::FilePath { rel_path } => {
                    self.open_workspace_any_file(rel_path.clone(), window, cx);
                }
                GlobalSearchHit::FileContent { rel_path, line, .. } => {
                    self.open_palette_content_match(rel_path.clone(), *line, window, cx);
                }
                GlobalSearchHit::ChatMessage { chat_id, .. } => {
                    self.open_chat(*chat_id, window, cx);
                }
            }
        } else if has_ask {
            self.fill_starter_prompt(&trimmed, window, cx);
            self.submit_composer_prompt(window, cx);
        }
        cx.notify();
    }

    fn execute_plugin_palette_command(
        &mut self,
        cmd: &crate::ide_plugins::PluginCommandSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(hook_cmd) = cmd.hook_command.as_deref() {
            if let Some(plugin_id) = self
                .ide_plugin_manifests
                .iter()
                .find(|m| m.commands.iter().any(|c| c.id == cmd.id))
                .map(|m| m.id.clone())
            {
                self.run_plugin_hook_command(plugin_id, hook_cmd.to_string(), cx);
                return;
            }
        }
        if !cmd.shell_command.trim().is_empty() {
            self.show_ide_terminal(cx);
            self.run_terminal_command_str(cmd.shell_command.clone(), window, cx);
        }
    }

    fn execute_command_id(&mut self, cmd_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match cmd_id {
            "new_chat" => self.start_new_chat(window, cx),
            "tasks_inbox" => self.open_tasks_inbox_stage(cx),
            "office_gallery" => self.open_office_gallery_stage(cx),
            "bind_selection" => self.bind_active_selection_to_chat(window, cx),
            "pick_workspace" => self.pick_workspace(window, cx),
            "ide_search" => self.open_ide_search(window, cx),
            "ide_outline" => self.open_code_navigation(crate::ide_navigation::NavigationMode::Outline, cx),
            "ide_references" => self.open_code_navigation(crate::ide_navigation::NavigationMode::References, cx),
            "ide_symbol_rename" => self.open_symbol_rename(window, cx),
            "ide_problems" => self.open_ide_problems(cx),
            "ide_format" => self.format_ide_source(window, cx),
            "ide_new_file" => self.open_ide_create_entry(crate::ide_files::EntryKind::File, window, cx),
            "ide_new_folder" => self.open_ide_create_entry(crate::ide_files::EntryKind::Directory, window, cx),
            "ide_rename_entry" => self.open_ide_rename_entry(window, cx),
            "ide_workspace_symbols" => self.open_workspace_symbols_modal(window, cx),
            "ide_call_hierarchy" => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(crate::ide_navigation::NavigationMode::CallHierarchyIncoming, cx);
            }
            "ide_type_hierarchy" => {
                self.ide_surface.plugins_open = false;
                self.open_code_navigation(crate::ide_navigation::NavigationMode::TypeHierarchy, cx);
            }
            "ide_type_definition" => {
                self.go_to_lsp_navigation_target("textDocument/typeDefinition", window, cx);
            }
            "ide_implementation" => {
                self.go_to_lsp_navigation_target("textDocument/implementation", window, cx);
            }
            "ide_quick_fix" => self.trigger_code_actions_active_source(window, cx),
            "ide_extract_variable" => {
                self.ide_extract_variable(window, cx);
            }
            "ide_extract_function" => {
                self.ide_extract_function(window, cx);
            }
            "ide_organize_imports" => {
                self.ide_organize_imports(window, cx);
            }
            "ide_inline_variable" => {
                self.ide_inline_variable(window, cx);
            }
            "ide_move_type_to_file" => {
                self.ide_move_type_to_file(window, cx);
            }
            "ide_change_signature" => {
                self.open_change_signature_modal(window, cx);
            }
            "ide_add_cursor_above" => {
                self.add_cursor_vertical(true, cx);
            }
            "ide_add_cursor_below" => {
                self.add_cursor_vertical(false, cx);
            }
            "ide_expand_selection" => {
                self.ast_expand_active_selection(cx);
            }
            "ide_shrink_selection" => {
                self.ast_shrink_active_selection(cx);
            }
            "ide_attach_process" => {
                self.open_attach_to_process(window, cx);
            }
            "ide_set_next_stmt" => {
                self.debug_set_next_statement(cx);
            }
            "ide_hot_reload" => {
                self.toggle_hot_reload(cx);
            }
            "ide_database" => {
                self.focus_ide_tool_window(crate::ide_layout::IdeToolWindowId::Database, window, cx);
            }
            "ide_live_tests" => {
                self.toggle_live_unit_testing(cx);
            }
            "ide_load_coverage" => {
                self.refresh_workspace_coverage(cx);
            }
            "ide_new_script_plugin" => {
                self.create_programmable_plugin_and_reload(cx);
            }
            "ide_new_persistent_plugin" => {
                self.create_persistent_plugin_and_reload(cx);
            }
            "ide_expand_macro" => {
                self.expand_macro_active_source(window, cx);
            }
            "ide_visual_designer" => {
                self.focus_ide_tool_window(
                    crate::ide_layout::IdeToolWindowId::VisualDesigner,
                    window,
                    cx,
                );
            }
            "ide_dotnet_hot_reload" => {
                self.start_dotnet_inprocess_hot_reload(window, cx);
            }
            "ide_select_next_occ" => {
                self.select_next_occurrence(cx);
            }
            "ide_select_all_occ" => {
                self.select_all_occurrences(cx);
            }
            "ide_toggle_minimap" => {
                self.prefs.ide_minimap = !self.prefs.ide_minimap;
                self.save_prefs();
            }
            "ide_toggle_inlay_hints" => {
                self.prefs.ide_inlay_hints = !self.prefs.ide_inlay_hints;
                if !self.prefs.ide_inlay_hints {
                    self.inlay_hints.clear();
                } else {
                    self.refresh_inlay_hints_active(cx);
                }
                self.save_prefs();
            }
            "ide_unfold_all" => self.unfold_all_active_source(window, cx),
            "ide_profiler" => {
                self.focus_ide_tool_window(crate::ide_layout::IdeToolWindowId::Profiler, window, cx);
            }
            "ide_project_props" => {
                self.focus_ide_tool_window(
                    crate::ide_layout::IdeToolWindowId::ProjectProperties,
                    window,
                    cx,
                );
            }
            "ide_right_dock" => self.toggle_ide_right_dock(cx),
            "ide_layout_vs" => {
                self.apply_ide_layout_preset(crate::ide_layout::IdeLayoutPreset::VisualStudio, cx);
            }
            "ide_layout_dual" => {
                self.apply_ide_layout_preset(crate::ide_layout::IdeLayoutPreset::DualSide, cx);
            }
            "ide_layout_modern" => {
                self.apply_ide_layout_preset(crate::ide_layout::IdeLayoutPreset::ModernDefault, cx);
            }
            "ide_layout_zen" => {
                self.apply_ide_layout_preset(crate::ide_layout::IdeLayoutPreset::ZenFocus, cx);
            }
            "ide_new_window" => self.open_new_ide_window(cx),
            "ide_run_to_cursor" => self.debug_run_to_cursor(cx),
            "ts_language" => self.toggle_language(crate::ide_language::Language::TypeScript, cx),
            "python_language" => self.toggle_language(crate::ide_language::Language::Python, cx),
            "go_language" => self.toggle_language(crate::ide_language::Language::Go, cx),
            "pick_attachment" => self.pick_attachments(window, cx),
            "open_file" => self.pick_documents(window, cx),
            "save_doc" => {
                if let Some(path) = self.active_source_path() {
                    self.save_workspace_source(&path, cx);
                } else {
                    self.save_active_document(window, cx);
                }
            }
            "save_as_doc" => self.prompt_save_as_active_document(window, cx),
            "new_docx" => self.open_blank_office_tab(OfficeKind::Word, window, cx),
            "new_xlsx" => self.open_blank_office_tab(OfficeKind::Excel, window, cx),
            "new_pptx" => self.open_blank_office_tab(OfficeKind::Ppt, window, cx),
            "new_md" => self.open_blank_office_tab(OfficeKind::Markdown, window, cx),
            "toggle_docs" => self.toggle_document_pane(cx),
            "toggle_wide" => self.toggle_wide_document(cx),
            "toggle_sidebar" => self.toggle_sidebar(cx),
            "toggle_theme" => {
                self.select_appearance(self.theme_mode.toggle(), cx);
            }
            "open_settings" => self.open_settings(SettingsTab::General, cx),
            "provider_health" => self.open_settings(SettingsTab::Agents, cx),
            "remote_pair" => self.open_settings(SettingsTab::Remote, cx),
            "schedules" => self.open_settings(SettingsTab::Schedules, cx),
            "git_workbench" => self.open_git_workbench_tab(cx),
            "browser_dock" => self.open_browser_dock_tab(cx),
            "files_dock" => self.open_files_dock_tab(cx),
            "terminal_dock" => self.open_terminal_dock_tab(cx),
            "cargo_check" => self.start_cargo_task(build_tasks::CargoTask::Check, cx),
            "cargo_build" => self.start_cargo_task(build_tasks::CargoTask::Build, cx),
            "cargo_test" => self.start_cargo_task(build_tasks::CargoTask::Test, cx),
            "cargo_run" => self.run_cargo_target(cx),
            "cargo_targets" => self.open_cargo_targets(cx),
            "cmake_targets" => self.open_cmake_targets(cx),
            "cmake_build" => self.build_cmake(false, cx),
            "build_project" => self.build_selected_workspace(cx),
            "test_explorer" => self.open_test_explorer(window, cx),
            "cmake_test" => self.build_cmake(true, cx),
            "dotnet_projects" => self.open_dotnet_projects(cx),
            "windows_build" => self.open_windows_build(window, cx),
            "dotnet_build" => self.build_dotnet(false, cx),
            "dotnet_test" => self.build_dotnet(true, cx),
            "dotnet_run" => self.run_dotnet_project(cx),
            "csharp_language" => self.toggle_language(crate::ide_language::Language::Csharp, cx),
            "cmake_run" => self.run_cmake_target(cx),
            "debug_start" => self.debug_or_continue(cx),
            "launch_profiles" => self.open_launch_profiles(window, cx),
            "rust_language" => self.toggle_language(crate::ide_language::Language::Rust, cx),
            "cpp_language" => self.toggle_language(crate::ide_language::Language::Cpp, cx),
            "k_language" => self.toggle_language(crate::ide_language::Language::K, cx),
            "k_entry" => self.select_k_entry(cx),
            "k_check" => self.start_k_task(klang::KTask::Check, cx),
            "k_build" => self.start_k_task(klang::KTask::Build, cx),
            "k_run" => self.start_k_task(klang::KTask::Run, cx),
            "k_run_native" => self.start_k_task(klang::KTask::RunNative, cx),
            "k_test" => self.start_k_task(klang::KTask::Test, cx),
            "usage_analytics" => self.open_settings(SettingsTab::Usage, cx),
            "handoff_chat" => self.toggle_handoff_sheet(cx),
            "side_question" => self.toggle_side_question_sheet(cx),
            "logs_stream" => self.open_settings(SettingsTab::Logs, cx),
            "github_issue" => self.open_github_issue_sheet(
                crate::ui_github_issue::IssueTargetMode::KworkProduct,
                window,
                cx,
            ),
            "insert_brief" => self.insert_showcase_brief(cx),
            "context_inspector" => {
                self.toggle_menu(Menu::ContextUsage, cx);
            }
            "start_http" => self.start_sharing(cx),
            "http_sub" => self.open_shared_link_dialog(window, cx),
            "second_win" => self.open_subscriber_second_window(cx),
            "open_docx" => { self.open_working_sample("sample_minutes.docx", window, cx); }
            "open_xlsx" => { self.open_working_sample("sample_formulas.xlsx", window, cx); }
            "open_pptx" => { self.open_working_sample("sample_deck.pptx", window, cx); }
            "demo_chat" => self.open_sample_chat(window, cx),
            "coedit_word" => {
                self.enter_coedit_demo_workshop(window, cx);
                self.switch_coedit_scenario(ScenarioKey::WordSameParagraph, window, cx);
            }
            "coedit_excel" => {
                self.enter_coedit_demo_workshop(window, cx);
                self.switch_coedit_scenario(ScenarioKey::ExcelSameCellConflict, window, cx);
            }
            "coedit_ppt" => {
                self.enter_coedit_demo_workshop(window, cx);
                self.switch_coedit_scenario(ScenarioKey::PptMoveAndText, window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_palette_content_match(
        &mut self,
        path: PathBuf,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ide_active() {
            self.open_source_at(
                SourceLocation { path, line: line.saturating_sub(1), column: 0, utf16_column: true },
                window,
                cx,
            );
        } else {
            self.open_workspace_any_file(path, window, cx);
        }
    }

    // ── What Kar reports ────────────────────────────────────────────────────

    fn on_bridge_event(&mut self, ev: KarBridgeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            KarBridgeEvent::StorageInspected(report) => self.storage_breakdown = Some(report),
            KarBridgeEvent::EditorsLoaded(editors) => self.installed_editors = editors,
            KarBridgeEvent::RegistryCatalog(rows) => self.registry_catalog = rows,
            KarBridgeEvent::RegistryInstalled(rows) => {
                for installed in &rows {
                    self.installing_agents.remove(&format!("acp:{}", installed.id));
                }
                crate::registry::merge(&mut self.providers, &rows);
                self.registry_installed = rows;
            }
            KarBridgeEvent::LegacyAcpRegistered(id) => {
                self.prefs.custom_acp_agents.retain(|agent| agent.id != id);
                self.save_prefs();
            }
            KarBridgeEvent::ForgeCredentialStored(index) => {
                let old = match index { 0 => &mut self.prefs.github_token, 1 => &mut self.prefs.gitlab_token, _ => &mut self.prefs.linear_token };
                if !old.is_empty() { old.clear(); self.save_prefs(); }
            }
            KarBridgeEvent::UndoFinished { chat_id, result } => {
                use crate::kar_bridge::{UndoFailure, UndoOutcome};
                if self.current_chat_id() == Some(chat_id) && !self.chat_selection_pending() {
                    let loc = self.ui_locale;
                    match result {
                        Ok(UndoOutcome::Archived) => {
                            self.select_project_and_new_chat(self.effective_workspace_dir(), window, cx);
                            self.notify_toast(loc.pick("原对话已归档，可在此开始新对话", "Chat archived. You can start a new chat here."), cx);
                        }
                        Ok(UndoOutcome::Rewound(count)) => {
                            let message = match loc {
                                UiLocale::Zh => format!("已撤回 {count} 轮对话，工作区文件已保留"),
                                UiLocale::En if count == 1 => "Removed 1 turn. Workspace files were kept.".into(),
                                UiLocale::En => format!("Removed {count} turns. Workspace files were kept."),
                            };
                            self.notify_toast(message, cx);
                        }
                        Err(error) => {
                            let detail = match error {
                                UndoFailure::NotWriter => loc.pick("当前窗口没有这段对话的写入权限", "This window no longer controls the chat").to_owned(),
                                UndoFailure::Changed => loc.pick("对话状态已改变，请在任务结束后重新选择轮次", "The chat changed. Select the turn again when the chat is idle").to_owned(),
                                UndoFailure::StoreUnavailable => loc.pick("对话存储不可用", "Chat storage is unavailable").to_owned(),
                                UndoFailure::Backend(detail) => detail,
                            };
                            self.notify_warning(format!("{}{detail}", loc.pick("未能撤回对话：", "Couldn't undo messages: ")), cx);
                        }
                    }
                }
            }
            KarBridgeEvent::StoreReady { .. } => {
                for provider in &mut self.providers {
                    provider.clear_model_catalog();
                }
                self.bridge.send(KarCommand::Registry(crate::registry::Action::List));
                for agent in self.prefs.custom_acp_agents.iter().filter(|agent| agent.enabled) {
                    self.bridge.send(KarCommand::Registry(crate::registry::Action::Register(agent.clone())));
                }

                let legacy = [self.prefs.github_token.clone(), self.prefs.gitlab_token.clone(), self.prefs.linear_token.clone()];
                if legacy.iter().any(|s| !s.is_empty()) {
                    self.bridge.send(KarCommand::StoreForgeCredentials(crate::kar_bridge::ForgeCredentials(legacy)));
                }
            }
            KarBridgeEvent::ModelCatalogInvalidated { runtime } => {
                if let Some(provider) = self.providers.iter_mut().find(|p| p.id == runtime) {
                    provider.clear_model_catalog();
                }
            }
            KarBridgeEvent::ProvidersProbing(probing) => {
                self.providers_probing = probing;
            }
            KarBridgeEvent::AgentInstallFinished { id } => {
                self.installing_agents.remove(&id);
            }
            KarBridgeEvent::ProviderQuotaUpdated {
                runtime_id,
                quota_summary,
                quota_state,
            } => {
                self.quota_refreshed_at
                    .insert(runtime_id.clone(), Instant::now());
                if let Some(provider) = self.providers.iter_mut().find(|p| p.id == runtime_id) {
                    provider.quota_summary = quota_summary;
                    provider.quota_state = quota_state;
                }
            }
            KarBridgeEvent::ModelCatalogUpdated { runtime, workspace, status, models } => {
                if workspace == self.effective_workspace_dir()
                    && let Some(provider) = self.providers.iter_mut().find(|p| p.id == runtime && p.is_ready())
                {
                    provider.apply_picker_catalog(workspace, status, models);
                    self.reconcile_selected_model();
                }
            }
            KarBridgeEvent::ProvidersUpdated { providers: mut list, accounts_checked, workspace } => {
                self.provider_accounts_checked = accounts_checked;
                if accounts_checked {
                    for provider in &list {
                        if matches!(provider.auth, crate::types::ProviderAuthState::LoggedIn { .. }) {
                            self.provider_sign_in.signed_in(&provider.id);
                        }
                    }
                }
                for provider in &list {
                    if provider.readiness() != crate::types::ProviderReadiness::NotInstalled {
                        self.installing_agents.remove(&provider.id);
                    }
                }
                crate::registry::merge(&mut list, &self.registry_installed);
                let current_workspace = self.effective_workspace_dir();
                for provider in &mut list {
                    let previous = self.providers.iter().find(|item| item.id == provider.id);
                    provider.merge_scan_catalog(&workspace, &current_workspace, previous);
                }
                if crate::aster::is_aster(&self.selected_runtime)
                    && let Some(aster) = list.iter().find(|p| crate::aster::is_aster(&p.id))
                {
                    self.selected_runtime = aster.id.clone();
                }
                self.providers = list;
                self.agent_space.sync_providers_into_pool(&self.providers);
                self.persist_and_sync_agent_space();
                self.reconcile_selected_model();
                self.refresh_agent_notice(cx);
            }
            KarBridgeEvent::SidebarMetadata { dir, rows } => {
                if self.config.chat_dir != dir { return; }
                for (id, meta) in &rows {
                    if meta.pinned { self.project_registry.pinned_chats.insert(*id); } else { self.project_registry.pinned_chats.remove(id); }
                    if meta.settled || meta.archived { self.settled_chats.insert(*id); } else { self.settled_chats.remove(id); }
                }
                self.sidebar_metadata = rows;
                for entry in &mut self.chat_list {
                    if let Some(title) = self.sidebar_metadata.get(&entry.info.id).and_then(|m| m.title.as_deref()) {
                        entry.title = title.to_owned();
                    }
                }
            }
            KarBridgeEvent::ReadReceiptsChanged { dir, bytes } => {
                if self.config.chat_dir == dir { self.read_receipts.refresh(&bytes); }
            }
            KarBridgeEvent::ChatsPatched { dir, changed, removed } => {
                if self.config.chat_dir != dir { return; }
                self.chat_list.retain(|entry| !removed.contains(&entry.info.id));
                for mut entry in changed {
                    if let Some(title) = self.sidebar_metadata.get(&entry.info.id).and_then(|m| m.title.as_ref()) {
                        entry.title.clone_from(title);
                    }
                    if let Some(existing) = self.chat_list.iter_mut().find(|old| old.info.id == entry.info.id) {
                        *existing = entry;
                    } else {
                        self.chat_list.push(entry);
                    }
                }
                self.chat_list.sort_by_key(|entry| std::cmp::Reverse(entry.last_activity_ms));
            }
            KarBridgeEvent::ChatsListed(entries) => {
                let latest = std::mem::take(&mut self.config.open_latest_chat);
                let resume = std::mem::take(&mut self.config.resume_last_chat);
                self.chat_list = entries;
                for entry in &mut self.chat_list {
                    if let Some(title) = self.sidebar_metadata.get(&entry.info.id).and_then(|m| m.title.as_deref()) {
                        entry.title = title.to_owned();
                    }
                }
                if (latest || resume) && matches!(self.access_mode, ChatAccessMode::NoneSelected)
                    && self.queued_prompts.is_empty() && self.composer_editor.read(cx).value().is_empty()
                    && self.config.subscribe_http.is_none() && !self.config.start_demo_chat {
                    let chat = if latest {
                        self.chat_list.first().map(|entry| entry.info.id)
                    } else {
                        self.resume_chat_or_workspace_plan(cx)
                    };
                    if let Some(chat_id) = chat {
                        self.request_navigation(LocalChatDestination::Thread(chat_id), cx);
                    } else if self.config.initial_terminal_cmd.take().is_some() {
                        self.notify_warning("没有可重新打开的对话，启动命令已取消", cx);
                    }
                }
            }
            KarBridgeEvent::TurnTargetsLoaded(map) => {
                self.turn_targets = map;
                self.turn_navigation.invalidate();
            }
            KarBridgeEvent::TurnDiffLoaded { key, result } => {
                if let Some(review) = &mut self.turn_review && review.key == key {
                    review.patch = Some(result.map(std::sync::Arc::new));
                }
            }
            KarBridgeEvent::WorkspaceFilesRestored { files } => {
                let restored: Vec<PathBuf> = files
                    .into_iter()
                    .map(|p| p.canonicalize().unwrap_or(p))
                    .collect();
                let active_idx = self.active_office_tab;
                let mut reloaded_any = false;
                for idx in 0..self.office_tabs.len() {
                    let should_reload = {
                        let tab = &self.office_tabs[idx];
                        !tab.is_demo
                            && !tab.is_dirty(cx)
                            && tab
                                .path(cx)
                                .map(|p| restored.contains(&p.canonicalize().unwrap_or(p)))
                                .unwrap_or(false)
                    };
                    if should_reload && let Some(path) = self.office_tabs[idx].path(cx) {
                        let id = self.office_tabs[idx].id;
                        if let Ok(fresh) = OfficeTab::open_file(id, path, false, None, window, cx) {
                            self.office_tabs[idx] = fresh;
                            reloaded_any = true;
                        }
                    }
                }
                self.active_office_tab = active_idx;
                if reloaded_any {
                    self.notify_toast("已同步恢复右侧打开的文档", cx);
                }
            }
            KarBridgeEvent::SessionCommandsUpdated { chat_id, commands } => {
                if matches!(self.access_mode, ChatAccessMode::WriteController { chat_id: active } if active == chat_id) {
                    self.session_commands = Some((chat_id, commands));
                }
            }
            KarBridgeEvent::AsterModeReady { chat_id, result } => self.aster_mode_result(chat_id, result, window, cx),
            KarBridgeEvent::PlanChatCreated { chat_id, request_id, topic } => {
                self.plan_chat_created(chat_id, request_id, topic, window, cx);
            }
            KarBridgeEvent::PlanDelta {chat_id, request_id, item, delta} => self.plan_delta(chat_id, request_id, item, &delta, cx),
            KarBridgeEvent::PlanProgress { chat_id, request_id, label } => self.plan_progress(chat_id,request_id,label,cx),
            KarBridgeEvent::PlanGenerated { chat_id, request_id, result } => {
                self.finish_planning(chat_id, request_id, result, window, cx);
            }
            KarBridgeEvent::PlanQuestions {chat_id, request_id, questions} => {
                self.receive_plan_questions(chat_id, request_id, questions, window, cx);
            }
            KarBridgeEvent::HandoffReceipt { chat_id, latest } => {
                if self.current_chat_id() == Some(chat_id) {
                    self.handoff_receipt = latest.map(|row| (chat_id,row));
                }
            }
            KarBridgeEvent::HostedSession(chat) => self.hosted_writer = Some(chat),
            KarBridgeEvent::NavigationStarted(request) => {
                if let Some(pending) = &mut self.pending_navigation {
                    pending.started = pending.request == request;
                }
            }
            KarBridgeEvent::NavigationUnavailable(request) => {
                if self.pending_navigation.as_ref().is_some_and(|p| p.request == request) {
                    self.pending_navigation = None;
                    let writable = self.access_mode.is_writable()
                        || matches!(self.access_mode, ChatAccessMode::NoneSelected);
                    self.composer_editor.update(cx, |editor, cx| {
                        editor.disabled = !writable;
                        cx.notify();
                    });
                    self.notify_warning(
                        self.ui_locale.pick("暂时无法打开对话存储", "Chat storage is unavailable"),
                        cx,
                    );
                }
            }
            KarBridgeEvent::ChatCreated { request, chat_id } => {
                if !self.owns_chat_creation(request) {
                    return;
                }
                self.creating_chat = None;
                let mode = ChatAccessMode::WriteController { chat_id };
                self.on_bridge_event(KarBridgeEvent::AccessModeChanged(mode), window, cx);
                if let Some(queued) = self.queued_prompts.pop_front() {
                    self.dispatch_prompt(queued.text, queued.target, queued.attachments, cx);
                }
            }
            KarBridgeEvent::AccessModeChanged(mode) => {
                if self.pending_navigation.as_ref().is_some_and(|navigation| {
                    !navigation.started || !navigation.destination.matches(&mode)
                }) {
                    return;
                }
                self.pending_navigation = None;
                self.hosted_writer = None;
                if let Some(id) = mode.selected_chat_id() { self.load_saved_plan(id, cx); }
                self.session_commands = None;
                let writable =
                    mode.is_writable() || matches!(mode, ChatAccessMode::NoneSelected);
                let placeholder = self.composer_placeholder_for_mode(&mode);
                self.composer_editor.update(cx, |ed, cx| {
                    ed.disabled = !writable;
                    ed.set_placeholder(placeholder);
                    cx.notify();
                });
                let chat_changed = std::mem::discriminant(&self.access_mode)
                    != std::mem::discriminant(&mode)
                    || self.current_chat_id() != chat_id_of(&mode);
                if chat_changed && self.config.subscribe_http.is_none()
                    && let ChatAccessMode::WriteController { chat_id } | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
                        | ChatAccessMode::ArchivedReadOnly { chat_id, .. } = &mode
                    && let Err(err) = crate::client_store::remember_chat(&self.config.chat_dir, *chat_id) {
                    self.notify_warning(format!("无法保存上次打开的对话：{err}"), cx);
                }
                if chat_changed {
                    self.chat_selection_popover = None;
                    self.chat_selection_drag_start = None;
                    self.chat_search_open = false;
                    self.chat_search_match_ix = 0;
                    self.side_question_open=false;
                    self.side_question_capability=None;
                    self.side_question_request = None;
                    self.side_question_pending = false;
                    self.side_question_last_reply = None;
                    self.side_question_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                if self.settings_open
                    && self.active_settings_tab == SettingsTab::Remote
                    && self.access_mode.is_remote_paired() != mode.is_remote_paired()
                {
                    self.focus_handle.focus(window, cx);
                }
                if self.remote_pair_pending
                    && matches!(mode, ChatAccessMode::RemoteController { .. })
                {
                    self.remote_pair_pending = false;
                    self.remote_connect_code_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                if self.access_mode != mode
                    && (self.access_mode.is_remote_paired() || mode.is_remote_paired())
                {
                    self.projected.queued_inputs.clear();
                }
                self.access_mode = mode;
                if chat_changed {
                    self.follow_selected_project();
                }
                self.sync_plan_placeholder(cx);
                let live = matches!(self.access_mode, ChatAccessMode::HttpReadOnly { .. } | ChatAccessMode::RemoteController { .. });
                if (chat_changed || live) && self.main_stage_view == MainStageView::Conversation {
                    match self.access_mode {
                        ChatAccessMode::WriteController { chat_id }
                        | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
                        | ChatAccessMode::ArchivedReadOnly { chat_id, .. } => {
                            self.record_location(WorkspaceLocation::Thread(chat_id));
                        }
                        ChatAccessMode::DemoShowcase => self.record_location(WorkspaceLocation::Demo),
                        ChatAccessMode::HttpReadOnly { ref url, .. }
                        | ChatAccessMode::RemoteController { ref url, .. } => {
                            self.record_location(WorkspaceLocation::Live(url.clone()));
                        }
                        ChatAccessMode::NoneSelected => {}
                    }
                }
                if chat_changed && self.creating_chat.is_none() && !self.queued_prompts.is_empty() {
                    self.restore_queued_prompt(window, cx);
                }
                self.switch_composer_draft(window, cx);
                if chat_changed {
                    self.clear_notice(NoticeTopic::Event, cx);
                    self.clear_notice(NoticeTopic::Connection, cx);
                    self.tool_detail = None;
                    self.live_prompt_suggestion = None;
                    self.turn_review = None;
                    self.question_draft = None;
                    self.patch_review_cache.get_mut().retain(|key, _| !key.starts_with("turn-patch-"));
                    self.sync_workspace_panels(window, cx);
                    self.client_reducer.detail_cache.release_all_unlocked();
                    if let Some(cid) = self.current_chat_id() {
                        let inv = BriefInventory::load(&self.config.chat_dir, &cid.to_string());
                        self.active_briefs = inv.briefs;
                    } else if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
                        if !self.config.start_brief_demo {
                            self.active_briefs.clear();
                        }
                    } else {
                        self.active_briefs.clear();
                    }
                }
                self.refresh_agent_notice(cx);
            }
            KarBridgeEvent::ConnectionStateChanged(conn) => {
                if self.pending_navigation.is_some() {
                    return;
                }
                match &conn {
                    FeedConnectionState::Disconnected { reason, .. } => {
                        let detail = format!("{reason} 已收到的内容都还在。");
                        self.show_notice(
                            Notice {
                                topic: NoticeTopic::Connection,
                                tone: NoticeTone::Error,
                                title: "连接已断开".into(),
                                detail,
                                action: NoticeAction::None,
                            },
                            cx,
                        );
                    }
                    FeedConnectionState::Connected { .. } | FeedConnectionState::Idle => {
                        self.clear_notice(NoticeTopic::Connection, cx);
                    }
                    _ => {}
                }
                self.connection_state = conn;
            }
            KarBridgeEvent::ChatTurnActivity { chat_id, status, activity_ms } => {
                if let Some(entry) = self.chat_list.iter_mut().find(|entry| entry.info.id == chat_id)
                    && entry.last_activity_ms.is_none_or(|last| activity_ms >= last)
                {
                    entry.last_status = Some(status);
                    entry.last_activity_ms = Some(activity_ms);
                }
            }
            KarBridgeEvent::ChatStateUpdated(mut proj) => {
                if self.pending_navigation.is_some() {
                    return;
                }
                // Ignore stale projections arriving from a previously deselected chat.
                if let Some(proj_cid) = proj.chat_id
                    && !proj.is_demo
                {
                    if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
                        return;
                    }
                    if let Some(cur_cid) = self.current_chat_id()
                        && cur_cid != proj_cid
                    {
                        return;
                    }
                }

                if proj.chat_id == self.projected.chat_id && proj.goal.is_none() {
                    proj.goal = self.projected.goal.clone();
                }
                if self.question_draft.as_ref().is_some_and(|(cursor, _)| {
                    !proj
                        .pending_requests
                        .iter()
                        .any(|request| &request.cursor == cursor)
                }) {
                    self.question_draft = None;
                }
                let same_chat =
                    proj.chat_id == self.projected.chat_id && proj.is_demo == self.projected.is_demo;
                let max_y = f32::from(self.chat_scroll.max_offset().y);
                let cur_y = f32::from(self.chat_scroll.offset().y);
                let at_end = max_y + cur_y <= 1.;
                let new_turn_appended = same_chat && proj.turns.len() > self.projected.turns.len();
                let switched_chat = !same_chat;
                if switched_chat {
                    self.chat_follow_paused = false;
                    self.submitted_request_ids.clear();
                } else {
                    self.submitted_request_ids.retain(|key| {
                        proj.pending_requests
                            .iter()
                            .any(|r| format!("{:?}:{}", r.cursor, r.id) == *key)
                    });
                    proj.pending_requests.retain(|r| {
                        !self
                            .submitted_request_ids
                            .contains(&format!("{:?}:{}", r.cursor, r.id))
                    });
                }

                let was_running = same_chat && self.turn_in_progress();
                let had_pending = same_chat && !self.projected.pending_requests.is_empty();
                self.turn_navigation.update_turns(&self.projected, &proj);
                self.sync_timeline_entities(&proj, cx);
                self.sync_client_projection(&proj);
                let workspace_changed = self.projected.info.as_ref().map(|i| &i.workspace)
                    != proj.info.as_ref().map(|i| &i.workspace);
                if same_chat && self.access_mode.is_remote_paired() {
                    // Kar's public event feed projects turns; the paired state endpoint owns its queue.
                    proj.queued_inputs = std::mem::take(&mut self.projected.queued_inputs);
                }
                if self.projected.goal != proj.goal && let Some(id) = proj.chat_id {
                    self.sync_goal_form(id, proj.goal.as_ref().and_then(Option::as_ref), window, cx);
                }
                if let Some(id) = proj.chat_id
                    && let Some(entry) = self.chat_list.iter_mut().find(|entry| entry.info.id == id)
                {
                    if let Some(turn) = proj.turns.last() {
                        if entry.turn_count == 0 && entry.title == "新对话" {
                            entry.title =
                                ChatListEntry::from_info_and_turns(entry.info.clone(), &proj.turns)
                                    .title;
                        }
                        entry.turn_count = proj.turns.len();
                        entry.last_status = Some(turn.status);
                        entry.last_activity_ms = Some(turn.finished_ms.unwrap_or(turn.started_ms));
                    }
                    entry.pending_attention =
                        ChatPendingAttention::from_requests(&proj.pending_requests);
                    entry.pending_request_count = proj
                        .pending_requests
                        .iter()
                        .filter(|r| {
                            matches!(
                                r.kind,
                                kar::RequestKind::Permission | kar::RequestKind::Question
                            )
                        })
                        .count();
                }
                self.projected = proj;
                self.reconcile_plan_submission(cx);
                if !had_pending
                    && self.access_mode.is_writable()
                    && let Some(info) = &self.projected.info
                {
                    let is_allow = crate::prefs::is_approval_allow(info.approvals);
                    let is_deny = info.approvals == ApprovalMode::Deny;
                    if is_allow || is_deny {
                        for req in self.projected.pending_requests.clone() {
                            if req.kind == kar::RequestKind::Permission {
                                let decision = if is_allow {
                                    let controls = req.controls();
                                    if controls
                                        .decisions
                                        .contains(&kar::PermissionDecision::AllowForSession)
                                    {
                                        kar::PermissionDecision::AllowForSession
                                    } else {
                                        kar::PermissionDecision::AllowOnce
                                    }
                                } else {
                                    kar::PermissionDecision::Deny
                                };
                                self.submit_permission_decision(req, decision, cx);
                            }
                        }
                    }
                }
                let now_running = self.turn_in_progress();
                let now_pending = !self.projected.pending_requests.is_empty();
                self.caffeinate_guard
                    .sync(self.prefs.keep_awake_while_working && now_running);
                if (!had_pending && now_pending)
                    && self.prefs.system_notifications != crate::prefs::NotificationLevel::Off
                {
                    crate::forge_devices_voice::send_macos_notification(
                        "Kwork 需要你的确认",
                        "智能体正在等待权限审批或问题回复",
                        self.prefs.notification_sound,
                    );
                } else if was_running && !now_running {
                    let failed = self
                        .projected
                        .turns
                        .last()
                        .is_some_and(|t| t.status == TurnStatus::Failed);
                    if !failed {
                        self.auto_reveal_turn_office_documents(window, cx);
                    }
                    if failed
                        && self.prefs.system_notifications != crate::prefs::NotificationLevel::Off
                    {
                        crate::forge_devices_voice::send_macos_notification(
                            "Kwork 对话执行受阻",
                            "最新一轮智能体任务未能完成，请查看详情",
                            self.prefs.notification_sound,
                        );
                    } else if !failed
                        && self.prefs.system_notifications
                            == crate::prefs::NotificationLevel::All
                    {
                        crate::forge_devices_voice::send_macos_notification(
                            "Kwork 任务已完成",
                            "智能体已完成本轮回复与改动",
                            self.prefs.notification_sound,
                        );
                    }
                    if !now_pending
                        && self.creating_chat.is_none()
                        && self.access_mode.is_writable()
                        && let Some(queued) = self.queued_prompts.pop_front()
                    {
                        self.dispatch_prompt(queued.text, queued.target, queued.attachments, cx);
                    }
                }
                if switched_chat || workspace_changed {
                    self.follow_selected_project();
                    self.sync_workspace_panels(window, cx);
                }
                if self.chat_is_open() && self.projected.info.is_some()
                    && let Some(command) = self.config.initial_terminal_cmd.take()
                {
                    self.run_terminal_command_str(command, window, cx);
                }
                // A newly displayed decision reveals its first field. Subsequent feed
                // updates must preserve the reader's position while they fill it out.
                if self.pending_decisions().next().is_none() {
                    if switched_chat && self.projected.turns.len() <= 1 && !self.turn_in_progress() {
                        self.chat_scroll.set_offset(point(px(0.), px(0.)));
                    } else if switched_chat || (!self.chat_follow_paused
                        && (new_turn_appended || (at_end && !was_running && !now_running))) {
                        self.chat_scroll.scroll_to_bottom();
                    }
                }
            }
            KarBridgeEvent::PromptLifecycle { attempt } => {
                let failed = attempt.last_error.is_some();
                self.planning.observe_attempt(&attempt);
                self.prompt_attempts.insert(attempt.request_id, attempt);
                if failed { self.reconcile_plan_submission(cx); }
            }
            KarBridgeEvent::Hardware {workspace,request_id,result} => self.on_hardware(workspace,request_id,result,window,cx),
            KarBridgeEvent::GoalResult { chat_id, action, result } =>
                self.on_goal_result(chat_id, action, result, window, cx),
            KarBridgeEvent::GoalChatCreated(chat_id) => {
                self.goal_pending.insert(chat_id);
            }
            KarBridgeEvent::ChatCreateFailed {
                request,
                plan_request_id,
                cause,
                mut detail,
            } => {
                if let Some(id) = plan_request_id {
                    self.plan_create_failed(id, window, cx);
                }
                if !self.owns_chat_creation(request) {
                    return;
                }
                self.restore_queued_prompt(window, cx);
                self.creating_chat = None;
                self.config.initial_terminal_cmd = None;
                let (title, action) = match cause {
                    ChatCreateFailure::Store => ("无法保存新对话".into(), NoticeAction::None),
                    ChatCreateFailure::Runtime(id) => (
                        format!("{} 没能启动", runtime_display_name(&id)), NoticeAction::ShowAgents,
                    ),
                    ChatCreateFailure::Worktree => {
                        if !self.git_snapshot.is_repo {
                            detail = "请选择包含 Git 仓库的项目，或在输入框下方切回本地目录。".into();
                        }
                        ("无法创建隔离工作树".into(), NoticeAction::ChooseProject)
                    }
                };
                self.show_notice(
                    Notice {
                        topic: NoticeTopic::Event,
                        tone: NoticeTone::Error,
                        title,
                        detail,
                        action,
                    },
                    cx,
                );
            }
            KarBridgeEvent::HttpServerState {
                listening_url,
                message,
                ..
            } => {
                let was_sharing = self.active_http_server_url.is_some();
                match (&listening_url, was_sharing) {
                    (Some(_), _) => self.notify_toast("已开启双向节点与 6 位短码服务", cx),
                    (None, true) => self.notify_toast("已停止节点共享", cx),
                    (None, false) => {}
                }
                self.active_http_server_url = listening_url;
                if let Some(msg) = message {
                    self.notify_warning(msg, cx);
                }
                self.sync_host_extended_snapshot();
            }
            KarBridgeEvent::BannerNotice {
                title,
                detail,
                is_error,
            } => {
                self.show_notice(
                    Notice {
                        topic: NoticeTopic::Event,
                        tone: if is_error {
                            NoticeTone::Error
                        } else {
                            NoticeTone::Info
                        },
                        title,
                        detail,
                        action: NoticeAction::None,
                    },
                    cx,
                );
            }
            KarBridgeEvent::QueuedInputRetrieved {
                chat_id,
                input_id,
                text,
                attachments,
            } => {
                let location = DraftLocation::Chat(chat_id);
                let target = self.turn_targets.get(&input_id).cloned();
                let text = if target.is_some() {
                    strip_selection_envelope(&text).to_owned()
                } else {
                    text
                };
                self.prepend_composer_draft(
                    location.clone(),
                    QueuedPrompt {
                        id: Uuid::new_v4(),
                        text,
                        target,
                        attachments,
                    },
                    window,
                    cx,
                );
                if self.drafts.location == location {
                    self.composer_editor
                        .update(cx, |ed, cx| ed.focus(window, cx));
                }
                self.notify_toast(
                    self.ui_locale
                        .pick("已取回至对话草稿", "Returned to conversation draft"),
                    cx,
                );
            }
            KarBridgeEvent::ToastMessage { text, warning } => {
                if warning {
                    self.notify_warning(text, cx);
                } else {
                    self.notify_toast(text, cx);
                }
            }
            KarBridgeEvent::OfficeMcpCall(call) => {
                self.handle_office_mcp_call(call, window, cx);
            }
            KarBridgeEvent::RemotePairFailed { code_rejected } => {
                self.remote_pair_pending = false;
                let (field, message) = if code_rejected {
                    (
                        &self.remote_connect_code_input,
                        self.ui_locale.pick(
                            "配对码未被接受，请核对主机当前显示的配对码。",
                            "Code not accepted. Check the code on the host.",
                        ),
                    )
                } else {
                    (
                        &self.remote_connect_url_input,
                        self.ui_locale.pick(
                            "无法配对。请检查地址及主机的共享状态。",
                            "Could not pair. Check the address and confirm the host is sharing.",
                        ),
                    )
                };
                field.update(cx, |input, cx| input.set_error(message, cx));
                if !self.settings_open {
                    self.notify_warning(message, cx);
                }
            }
            KarBridgeEvent::RemoteTelemetryUpdated(telem) => {
                if self.settings_open
                    && self.active_settings_tab == SettingsTab::Remote
                    && !self.remote_tab_connect
                    && (self.remote_telemetry.listen_url.is_some() != telem.listen_url.is_some()
                        || self.remote_telemetry.active_ticket.is_some()
                            != telem.active_ticket.is_some())
                {
                    self.focus_handle.focus(window, cx);
                }
                let people: Vec<PresencePerson> = telem
                    .peers
                    .iter()
                    .filter(|p| !p.revoked)
                    .map(|p| {
                        PresencePerson::new(p.peer_id.to_string(), p.device_name.clone())
                            .with_status(PresenceStatus::Active)
                            .with_detail(p.role.label())
                    })
                    .collect();
                if people.is_empty() {
                    self.presence_stack = None;
                } else {
                    self.presence_stack = Some(cx.new(|cx| {
                        PresenceStack::new("kar-remote-presence", people, cx)
                            .with_size(PresenceSize::Small)
                    }));
                }
                // Sync online paired peer devices into Agent Space member presence
                for m in &mut self.agent_space.members {
                    if m.role != crate::agent_space::SpaceRole::Owner {
                        m.online = telem.peers.iter().any(|p| {
                            !p.revoked
                                && (m.device_label
                                    .as_deref()
                                    .is_some_and(|d| d.eq_ignore_ascii_case(&p.device_name))
                                    || m.name.eq_ignore_ascii_case(&p.device_name))
                        });
                    }
                }
                self.remote_telemetry = telem;
            }
            KarBridgeEvent::RemoteQueueCopied {
                url,
                peer_id,
                chat_id,
                result,
            } => {
                if !matches!(&self.access_mode, ChatAccessMode::RemoteController { url: current, peer_id: peer, chat_id: Some(chat), role, .. }
                    if current == &url && *peer == peer_id && *chat == chat_id && role.can_mutate())
                {
                    return;
                }
                let loc = self.ui_locale;
                match result {
                    Ok(text) => {
                        let location = DraftLocation::Remote(url, Some(chat_id));
                        self.prepend_composer_draft(location.clone(), QueuedPrompt { text, ..Default::default() }, window, cx);
                        if self.drafts.location == location {
                            self.composer_editor.update(cx, |ed, cx| ed.focus(window, cx));
                        }
                        self.notify_toast(loc.pick("已复制到草稿，原消息仍保留在主机队列中", "Copied to draft. The original stays queued on the host."), cx);
                    }
                    Err(reason) => self.notify_warning(match reason {
                        QueueCopyError::HostAttachments => loc.pick("这条消息含主机附件，请在主机上编辑。原消息仍在队列中。", "Edit this message on the host to keep its attachments. It remains queued."),
                        QueueCopyError::Changed => loc.pick("该消息已离开此对话的待发队列，草稿已保留", "This message is no longer pending in this thread. Your draft is unchanged."),
                        QueueCopyError::Unavailable => loc.pick("无法确认主机队列，草稿已保留", "Could not verify the host queue. Your draft is unchanged."),
                    }, cx),
                }
            }
            KarBridgeEvent::RemoteExtendedStateUpdated {
                url,
                peer_id,
                snapshot: ext,
            } => {
                if matches!(&self.access_mode, ChatAccessMode::RemoteController { url: current, chat_id, peer_id: peer, .. } if current == &url && *peer == peer_id && *chat_id == ext.chat_id)
                {
                    self.projected.queued_inputs = ext.queued_inputs.unwrap_or_default();
                    self.active_briefs = ext.briefs;
                    for (tid, cap) in ext.turn_captures {
                        self.client_reducer.record_turn_capture(cap);
                        let _ = tid;
                    }
                    if let (Some(cid), Some(assoc)) = (ext.chat_id, ext.association) {
                        self.client_reducer.bind_association(cid, assoc);
                    }
                }
            }
            KarBridgeEvent::WorkflowsLoaded { workspace, result, saved, run_task, report_errors } => {
                if workspace != self.effective_workspace_dir() { return; }
                self.ensure_schedule_workspace();
                if saved { self.schedule_save_pending = false; }
                if let Some(task)=run_task {
                    if result.is_ok() { self.schedule_pending_runs.remove(&task); }
                    else if let Some((_,in_flight))=self.schedule_pending_runs.get_mut(&task) { *in_flight=false; }
                }
                self.schedule_error=result.as_ref().err().cloned();
                match result {
                    Ok(registry) => {
                        for task in &registry.tasks {
                            for receipt in &task.history {
                                if let Some(chat) = receipt.chat_id && self.client_reducer.associations.get(&chat).is_none() {
                                    self.client_reducer.bind_association(chat, task.association());
                                }
                            }
                        }
                        self.schedule_loaded = true;
                        self.schedule_registry = registry;
                        if saved {
                            self.schedule_title_input.update(cx, |input,cx| input.set_value("", window, cx));
                            self.schedule_prompt_input.update(cx, |input,cx| input.set_value("", window, cx));
                            self.editing_schedule_id = None;
                            self.schedule_creator_open = false;
                            self.notify_toast("任务已保存到工作台", cx);
                        }
                    }
                    Err(error) => {
                        if report_errors { self.notify_warning(error, cx); }
                        else { log::warn!("Cannot refresh Kar workflows: {error}"); }
                    }
                }
                cx.notify();
            }
            KarBridgeEvent::AutoBackgroundedCommand(bg) => {
                let summary = bg.command_summary.clone();
                self.client_reducer.register_background_command(bg);
                self.notify_toast(
                    format!("命令 `{summary}` 已超 30s，已自动转入后台跟踪，新补充立即送达"),
                    cx,
                );
            }
            KarBridgeEvent::GitCommitFinished { workspace, message, success } => {
                self.committing_workspaces.remove(&workspace);
                if success && self.git_drafts.get(&workspace).is_some_and(|draft| draft.trim() == message) {
                    self.git_drafts.remove(&workspace);
                }
                if success && workspace == self.effective_workspace_dir()
                    && self.git_commit_input.read(cx).value(cx).trim() == message {
                    self.git_commit_input.update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            KarBridgeEvent::GitWorkspaceUpdated { workspace, snapshot } => {
                if workspace != self.effective_workspace_dir() { return; }
                let refresh_tree = self.workspace_tree_view.is_none() || self.git_snapshot != snapshot;
                self.git_snapshot = snapshot;
                if refresh_tree && self.ide_active() {
                    self.update_ide_explorer_tree(cx);
                }
                self.inline_git_diffs.clear();
                self.patch_review_cache.get_mut()
                    .retain(|k, _| !k.starts_with("inline-diff-"));
                if let Some((ref exp_rel, staged)) = self.expanded_git_diff_file {
                    if self.git_snapshot.files.iter().any(|f| &f.path == exp_rel && if staged { f.is_staged() } else { f.has_unstaged() }) {
                        self.bridge.send(KarCommand::LoadGitFileDiff {
                            staged,
                            workspace: self.effective_workspace_dir(),
                            rel_path: exp_rel.clone(),
                            is_demo: self.git_snapshot.is_demo,
                        });
                    } else {
                        self.expanded_git_diff_file = None;
                    }
                }
                self.git_branch_graph = None;
                if refresh_tree {
                    self.bridge.send(KarCommand::RefreshWorkspaceTree { workspace, show_hidden: self.tree_show_hidden });
                }
            }
            KarBridgeEvent::GitFileDiffLoaded { workspace, rel_path, staged, hunks } => {
                if workspace != self.panel_workspace { return; }
                let cache_key = format!("inline-diff-{staged}-{}", rel_path.display());
                self.patch_review_cache.get_mut().remove(&cache_key);
                self.inline_git_diffs.insert((rel_path, staged), hunks);
            }
            KarBridgeEvent::WorkspaceTreeUpdated { workspace, show_hidden, tree } => {
                if workspace != self.effective_workspace_dir() || show_hidden != self.tree_show_hidden { return; }
                if self.workspace_tree_view.is_none() || self.workspace_tree != tree {
                    self.workspace_tree = tree;
                    self.rebuild_workspace_tree_view(window, cx);
                }
            }
            KarBridgeEvent::WorktreeCreated { chat_id, meta } => {
                let branch = meta.branch.clone();
                self.project_registry.ensure_project(&meta.repo_root);
                self.project_registry.chat_worktrees.insert(chat_id, meta);
                let _ = self.project_registry.save(&self.config.chat_dir);
                if self.current_chat_id() == Some(chat_id) {
                    self.follow_selected_project();
                }
                self.sync_workspace_panels(window, cx);
                self.notify_toast(format!("已创建隔离 Worktree `{branch}`"), cx);
            }
            KarBridgeEvent::WindowsBuildSource { id, root } => {
                if let Some(task) = self.build_task_diagnostics.get_mut(&id) {
                    task.remote_root = Some(root);
                }
            }
            KarBridgeEvent::WindowsBuildArtifact { id, path } => {
                if let Some(task) = self.build_task_diagnostics.get_mut(&id) {
                    task.artifact = Some(path);
                    cx.notify();
                }
            }
            KarBridgeEvent::TestExplorer { id, workspace, update } => {
                self.test_explorer_update(workspace, id, update, cx);
            }
            KarBridgeEvent::TerminalOutputChunk { id, chunk } => {
                let chunk = self.build_task_output(id, chunk);
                if let Some(run) = self.terminal_runs.iter_mut().find(|r| r.id == id) {
                    const MAX_TERM_CHARS: usize = 48_000;
                    run.output.push_str(&chunk);
                    if run.output.len() > MAX_TERM_CHARS {
                        let drop_to = run.output.len() - 36_000;
                        let boundary = run
                            .output
                            .char_indices()
                            .find(|(idx, _)| *idx >= drop_to)
                            .map(|(idx, _)| idx)
                            .unwrap_or(0);
                        run.output = format!("…(前序输出已截断)\n{}", &run.output[boundary..]);
                    }
                }
            }
            KarBridgeEvent::TerminalCommandFinished { id, exit_code } => {
                let mut was_dotnet_watch = false;
                if let Some(run) = self.terminal_runs.iter_mut().find(|r| r.id == id) {
                    run.running = false;
                    run.exit_code = Some(exit_code);
                    run.duration_ms = Some(run.started_instant.elapsed().as_millis() as u64);
                    if run.command.contains("dotnet watch") {
                        was_dotnet_watch = true;
                    }
                }
                if was_dotnet_watch {
                    self.debugger.dotnet_watch_active = false;
                }
                self.debug_build_finished(id, exit_code, cx);
                self.bridge.send(KarCommand::RefreshGitWorkspace {
                    workspace: self.effective_workspace_dir(),
                });
            }
            KarBridgeEvent::WorkspaceFileRead { workspace, requested, request_id, result } => {
                self.receive_workspace_file_read(&workspace, &requested, request_id, result, window, cx);
            }
            KarBridgeEvent::WorkspaceSourceSaved { workspace, rel_path, text, result } => {
                self.source_saved(workspace, rel_path, text, result, cx);
            }
            KarBridgeEvent::Language(event) => self.on_language(event, cx),
            KarBridgeEvent::DotnetProjectsLoaded { workspace, result } => {
                self.dotnet_projects_loaded(workspace, result, cx);
                self.open_requested_launch_profile(window, cx);
            }
            KarBridgeEvent::CmakeConfigured { workspace, result } => {
                self.cmake_configured(workspace, result, cx);
                self.open_requested_launch_profile(window, cx);
            }
            KarBridgeEvent::CargoTargetsLoaded { workspace, result } => {
                self.cargo_targets_loaded(workspace, result, cx);
                self.open_requested_launch_profile(window, cx);
            }
            KarBridgeEvent::DebuggerConnected { id, control } => self.debugger_connected(id, control),
            KarBridgeEvent::Debugger { id, update } => self.debugger_update(id, update, window, cx),
            KarBridgeEvent::WorkspaceInventoryUpdated(inventory) => {
                if inventory.belongs_to(&self.effective_workspace_dir(), self.active_or_selected_runtime_id()) {
                    self.code_block_cache.retain(|key, _| !key.starts_with("skill-md-"));
                    self.tool_json_viewers.get_mut().retain(|key, _| !key.starts_with("tool-schema-"));
                    self.workspace_inventory = inventory;
                    self.plugin_marketplace.invalidate_installed_cache();
                }
            }
            KarBridgeEvent::GlobalSearchResults { workspace, query, hits } => {
                if workspace == self.panel_workspace
                    && self.cmd_query.trim() == query.trim()
                    && !(self.ide_active() && query.trim().starts_with('#'))
                {
                    if self.ide_active() {
                        let mut merged: Vec<GlobalSearchHit> = self
                            .workspace_index
                            .search_files(query.trim(), 10)
                            .into_iter()
                            .map(|rel_path| GlobalSearchHit::FilePath { rel_path })
                            .collect();
                        let mut seen_paths: std::collections::HashSet<PathBuf> = merged
                            .iter()
                            .filter_map(|h| match h {
                                GlobalSearchHit::FilePath { rel_path } => Some(rel_path.clone()),
                                _ => None,
                            })
                            .collect();
                        for hit in hits {
                            match hit {
                                GlobalSearchHit::ChatMessage { .. } => {}
                                GlobalSearchHit::FilePath { ref rel_path } => {
                                    if seen_paths.insert(rel_path.clone()) {
                                        merged.push(hit);
                                    }
                                }
                                GlobalSearchHit::FileContent { .. } => merged.push(hit),
                            }
                        }
                        self.global_search_hits = merged;
                    } else {
                        self.global_search_hits = hits;
                    }
                }
            }
            KarBridgeEvent::UsageAnalyticsUpdated(analytics) => {
                self.usage_analytics = analytics;
            }
            KarBridgeEvent::SideQuestionCapability{chat,native,supported}=>{
                if self.current_chat_id() == Some(chat) {
                    self.side_question_capability=supported.then_some((chat,native));
                    if supported && self.config.open_side_question {self.config.open_side_question=false; self.side_question_open=true;}
                }
            }
            KarBridgeEvent::SideQuestionAnswered{ request_id,question,result }=>{
                if self.side_question_request!=Some(request_id){return;}
                self.side_question_request=None;
                self.side_question_pending=false;
                match result {
                    Ok(answer)=>self.side_question_last_reply=Some((question,answer)),
                    Err(message)=>self.notify_warning(format!("旁路提问未完成：{message}"),cx),
                }
            }
            KarBridgeEvent::HandoffCompleted {
                target_runtime,
                summary_message,
                chat_id,
            } => {
                if chat_id.is_some() && chat_id != self.current_chat_id() { return; }
                if chat_id.is_none() { self.selected_runtime = target_runtime.clone(); }
                self.handoff_note_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.diag_logs.push(
                    DiagLevel::Info,
                    "handoff",
                    Some("DONE"),
                    format!(
                        "会话已平滑接力至 {}（携带摘要 {} 字节）",
                        runtime_display_name(&target_runtime),
                        summary_message.len()
                    ),
                    Vec::new(),
                );
                self.notify_toast(
                    format!("已切换并接力至 {}", runtime_display_name(&target_runtime)),
                    cx,
                );
            }
            KarBridgeEvent::DiagLogAppended(rec) => {
                self.diag_logs.push(
                    rec.level,
                    rec.source,
                    rec.tag.as_deref(),
                    rec.message,
                    rec.fields,
                );
            }
            KarBridgeEvent::PromptSuggestionUpdated {
                chat_id,
                suggestion,
            } => {
                if self.current_chat_id() == Some(chat_id) {
                    self.live_prompt_suggestion =
                        self.prefs.prompt_suggestions_enabled.then_some(suggestion).flatten();
                }
            }
            KarBridgeEvent::LoginStarted { attempt, runtime_id } => {
                self.provider_sign_in.start(attempt, runtime_id);
            }
            KarBridgeEvent::LoginInteractionPrompt { attempt, auth_url, device_code, message } => {
                self.provider_sign_in.prompt(attempt, auth_url, device_code, message);
            }
            KarBridgeEvent::LoginFinished { attempt } => self.provider_sign_in.finish(attempt),
            KarBridgeEvent::AgentUpdateStatus {
                runtime_id,
                summary,
                update_available,
            } => {
                self.agent_update_statuses
                    .insert(runtime_id, (summary, update_available));
            }
            KarBridgeEvent::ForgeMutationFinished{workspace,chat,operation,created,result} => {
                if self.forge_pending==Some(operation){self.forge_pending=None;}
                match result {
                    Ok(message) => {
                        self.forge_last_operation=None;
                        if self.effective_workspace_dir()==workspace {
                            if created && self.current_chat_id()==Some(chat) {self.forge_create_pr_open=false; self.forge_draft_epoch=self.forge_draft_epoch.wrapping_add(1);}
                            self.bridge.send(KarCommand::RefreshForgeData{workspace:workspace.clone()});
                        }
                        if self.current_chat_id()==Some(chat) && self.effective_workspace_dir()==workspace { self.notify_toast(message,cx); }
                    }
                    Err(error)=>if self.current_chat_id()==Some(chat) && self.effective_workspace_dir()==workspace {self.notify_warning(error,cx)},
                }
            }
            KarBridgeEvent::ForgeDataUpdated {
                workspace,
                prs,
                issues,
                error,
            } => {
                if self.effective_workspace_dir()!=workspace{return;}
                self.forge_workspace=Some(workspace);
                self.forge_prs = prs;
                self.forge_issues = issues;
                self.forge_error = error;
            }
            KarBridgeEvent::CommitMessageGenerated { workspace, result } => {
                let Some(original) = self.generating_commits.remove(&workspace) else { return; };
                match result {
                    Ok(message) if workspace == self.panel_workspace => {
                        if self.git_commit_input.read(cx).value(cx) == original {
                            self.git_commit_input.update(cx, |inp, cx| inp.set_value(message, window, cx));
                        }
                    }
                    Ok(message) => {
                        if self.git_drafts.get(&workspace).map(String::as_str).unwrap_or_default() == original {
                            self.git_drafts.insert(workspace, message);
                        }
                    }
                    Err(error) => self.notify_warning(format!("生成提交说明失败：{error}"), cx),
                }
            }
            KarBridgeEvent::GitRepoCloned { repo_path } => {
                // A background clone can finish after the user has opened a different chat.
                let project = self.project_registry.ensure_project(&repo_path);
                match self.project_registry.save(&self.config.chat_dir) {
                    Ok(()) => self.notify_toast(format!("{} {}", self.ui_locale.pick("已添加项目", "Project added"), project.name), cx),
                    Err(err) => self.notify_warning(format!("{}: {err}", self.ui_locale.pick("无法保存项目列表", "Could not save the project list")), cx),
                }
            }
            KarBridgeEvent::DesktopUpdateChecked(report) => {
                self.notify_toast(report.status_message.clone(), cx);
                self.desktop_update_report = Some(report);
            }
            KarBridgeEvent::GitHubIssueSubmitted {
                request_id,
                workspace,
                result,
            } => {
                if self.github_issue_sheet.pending_request == Some(request_id) {
                    self.github_issue_sheet.pending_request = None;
                    match result {
                        Ok(crate::ui_github_issue::GitHubIssueSubmitOutcome::CreatedViaApi {
                            repo,
                            number,
                            url,
                        }) => {
                            let label = if number > 0 {
                                format!("{repo}#{number}")
                            } else {
                                repo.clone()
                            };
                            self.github_issue_sheet.last_created = Some((label.clone(), url));
                            self.github_issue_sheet
                                .title_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            self.github_issue_sheet
                                .body_editor
                                .update(cx, |ed, cx| ed.set_value("", window, cx));
                            if self.github_issue_sheet.detected_workspace_repo.as_deref()
                                == Some(repo.as_str())
                            {
                                self.bridge.send(KarCommand::RefreshForgeData { workspace });
                            }
                            self.notify_toast(
                                format!(
                                    "{} {label}",
                                    self.ui_locale.pick(
                                        "已成功提交 GitHub Issue：",
                                        "Created GitHub Issue:",
                                    )
                                ),
                                cx,
                            );
                        }
                        Ok(crate::ui_github_issue::GitHubIssueSubmitOutcome::FallbackWebUrl {
                            url,
                            full_markdown,
                            ..
                        }) => {
                            if !full_markdown.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(full_markdown));
                            }
                            cx.open_url(&url);
                            self.github_issue_sheet.open = false;
                            self.notify_toast(
                                self.ui_locale.pick(
                                    "已打开预填好的 GitHub Issue 页面（完整描述已复制到剪贴板）",
                                    "Opened pre-filled GitHub Issue page (body copied to clipboard)",
                                ),
                                cx,
                            );
                        }
                        Err(err) => {
                            self.notify_warning(format!("提交 Issue 失败：{err}"), cx);
                        }
                    }
                }
            }
            KarBridgeEvent::RemoteInfraUpdated(snap) => {
                self.remote_infra = *snap;
            }
            KarBridgeEvent::SpaceRunStarted {
                issue_id,
                chat_id,
                workspace,
            } => {
                self.agent_space.link_issue_chat(issue_id, chat_id, workspace);
                self.persist_and_sync_agent_space();
                self.bridge.send(KarCommand::ListChats);
            }
            KarBridgeEvent::SpaceRunFinished {
                issue_id,
                agent_id,
                chat_id,
                succeeded,
                summary,
                tokens,
                elapsed_ms,
            } => {
                if let Some(cid) = chat_id
                    && let Some(issue) = self.agent_space.issues.iter_mut().find(|i| i.id == issue_id)
                {
                    issue.linked_chat_id = Some(cid);
                }
                let (next_dispatch, notify_msg) = self.agent_space.finish_issue_run(
                    issue_id,
                    &agent_id,
                    succeeded,
                    summary,
                    tokens,
                    elapsed_ms,
                );
                self.persist_and_sync_agent_space();
                if let Some(msg) = notify_msg {
                    self.notify_enabled_channels(msg, succeeded, !succeeded, false);
                }
                if let Some(next_id) = next_dispatch {
                    self.dispatch_agent_space_issue(next_id, cx);
                } else {
                    self.claim_next_agent_space_queued(cx);
                }
                self.bridge.send(KarCommand::ListChats);
            }
            KarBridgeEvent::InboundSpaceAction(cmd) => {
                let ws = self.effective_workspace_dir();
                if let Some(cid) = cmd.channel_id
                    && let Some(ch) = self
                        .agent_space
                        .channels
                        .iter_mut()
                        .find(|c| c.id == cid)
                {
                    ch.deliveries_in += 1;
                    ch.last_event_ms = Some(crate::remote_link::now_epoch_ms());
                }
                let steer_payload = match &cmd.action {
                    crate::agent_space::RemoteSpaceAction::AddComment {
                        issue_id,
                        body,
                        steer_if_running: true,
                    } => self
                        .agent_space
                        .issues
                        .iter()
                        .find(|i| {
                            i.id == *issue_id
                                && i.column == crate::agent_space::IssueColumn::InProgress
                        })
                        .and_then(|i| i.linked_chat_id.map(|cid| (cid, body.clone()))),
                    _ => None,
                };
                let approved_done_msg = match &cmd.action {
                    crate::agent_space::RemoteSpaceAction::ApproveReview { issue_id } => self
                        .agent_space
                        .issues
                        .iter()
                        .find(|i| i.id == *issue_id)
                        .map(|i| format!("[已完成] {} · {} 已由 {} 确认通过。", i.key, i.title, cmd.actor)),
                    _ => None,
                };
                match self
                    .agent_space
                    .apply_remote_action(cmd.action, &cmd.actor, cmd.role, &ws)
                {
                    Ok((msg, maybe_dispatch)) => {
                        self.persist_and_sync_agent_space();
                        self.notify_toast(format!("{} · {msg}", cmd.actor), cx);
                        if let Some(done_text) = approved_done_msg {
                            self.notify_enabled_channels(done_text, false, false, true);
                        }
                        if let Some((chat_id, text)) = steer_payload {
                            self.bridge.send(KarCommand::SteerSpaceIssue { chat_id, text });
                        }
                        if let Some(issue_id) = maybe_dispatch {
                            self.dispatch_agent_space_issue(issue_id, cx);
                        }
                    }
                    Err(err) => {
                        self.notify_warning(format!("远端任务操作被拒绝：{err}"), cx);
                    }
                }
            }
            KarBridgeEvent::SkillCompounded {
                issue_id,
                slug,
                path: _,
            } => {
                if !self.agent_space.compounded_skills.contains(&slug) {
                    self.agent_space.compounded_skills.push(slug.clone());
                }
                if let Some(iid) = issue_id
                    && let Some(issue) = self.agent_space.issues.iter().find(|i| i.id == iid).cloned()
                    && let Some(aid) = self.agent_space.effective_agent_for_issue(&issue)
                    && let Some(agent) = self.agent_space.agents.iter_mut().find(|a| a.id == aid)
                    && !agent.bound_skills.contains(&slug)
                {
                    agent.bound_skills.push(slug.clone());
                }
                self.persist_and_sync_agent_space();
                let rt = self.active_or_selected_runtime_id().to_owned();
                self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                    workspace: self.effective_workspace_dir(),
                    runtime_id: rt,
                });
            }
            KarBridgeEvent::ChannelNotificationSent { channel_id, ok } => {
                if ok
                    && let Some(ch) = self
                        .agent_space
                        .channels
                        .iter_mut()
                        .find(|c| c.id == channel_id)
                {
                    ch.deliveries_out += 1;
                    ch.last_event_ms = Some(crate::remote_link::now_epoch_ms());
                    self.persist_and_sync_agent_space();
                }
            }
            KarBridgeEvent::GitHubAccountUpdated {
                status,
                gh_cli_available,
                sync_to_agent_space,
                avatar,
            } => {
                let was_signed_in = matches!(
                    self.github_auth_status,
                    crate::github_auth::GitHubAuthStatus::SignedIn(_)
                );
                let was_authenticating = matches!(
                    self.github_auth_status,
                    crate::github_auth::GitHubAuthStatus::Authenticating
                        | crate::github_auth::GitHubAuthStatus::DeviceCodeReady(_)
                );
                self.github_gh_cli_available = gh_cli_available;
                self.github_sync_agent_space = sync_to_agent_space;
                if let Some(av) = avatar {
                    self.github_avatar_image = Some(av.into_gpui_image());
                } else if !matches!(status, crate::github_auth::GitHubAuthStatus::SignedIn(_)) {
                    self.github_avatar_image = None;
                }
                match &status {
                    crate::github_auth::GitHubAuthStatus::SignedIn(profile) => {
                        self.github_token_panel_open = false;
                        if self.github_kwork_starred.is_none() {
                            self.bridge.send(KarCommand::GitHubAccount(
                                crate::kar_bridge::GitHubAccountAction::CheckKworkStar,
                            ));
                        }
                        if was_authenticating {
                            let name = profile.display_name().to_owned();
                            self.notify_toast(
                                match self.ui_locale {
                                    UiLocale::Zh => format!("已使用 GitHub 账号 {name} 登录"),
                                    UiLocale::En => format!("Signed in as {name} on GitHub"),
                                },
                                cx,
                            );
                        }
                    }
                    crate::github_auth::GitHubAuthStatus::SignedOut => {
                        self.github_kwork_starred = None;
                        self.github_kwork_starring = false;
                        if was_signed_in {
                            self.notify_toast(
                                self.ui_locale.pick("已退出 GitHub 账号", "Signed out of GitHub"),
                                cx,
                            );
                        }
                    }
                    crate::github_auth::GitHubAuthStatus::Error(msg) if was_authenticating => {
                        if !gh_cli_available {
                            self.github_token_panel_open = true;
                        }
                        self.notify_warning(msg.clone(), cx);
                    }
                    _ => {}
                }
                self.github_auth_status = status;
                if was_authenticating {
                    self.finish_github_onboarding(window, cx);
                }
            }
            KarBridgeEvent::GitHubCliAvailabilityChanged(available) => {
                self.github_gh_cli_available = available;
            }
            KarBridgeEvent::GitHubDeviceCode(prompt) => {
                let code = prompt.user_code.clone();
                let uri = prompt.verification_uri.clone();
                cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                cx.open_url(&uri);
                let msg = match self.ui_locale {
                    UiLocale::Zh => format!("验证码 {code} 已复制，正在打开 GitHub 验证页面"),
                    UiLocale::En => format!("Code {code} copied — opening GitHub verification page"),
                };
                self.notify_toast(msg, cx);
                self.github_auth_status =
                    crate::github_auth::GitHubAuthStatus::DeviceCodeReady(prompt);
            }
            KarBridgeEvent::GitHubKworkStarUpdated {
                starred,
                error,
                user_initiated,
            } => {
                self.github_kwork_starring = false;
                if error.is_none() {
                    self.github_kwork_starred = Some(starred);
                }
                if user_initiated {
                    if let Some(msg) = error {
                        self.notify_warning(msg, cx);
                        cx.open_url(crate::github_auth::KWORK_GITHUB_REPO_URL);
                    } else if starred {
                        self.notify_toast(
                            self.ui_locale.pick(
                                "感谢支持！已为 Kwork 点亮 Star",
                                "Thank you for starring Kwork!",
                            ),
                            cx,
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    fn sync_timeline_entities(&mut self, projected: &ProjectedChatState, cx: &mut Context<Self>) {
        let turns = &projected.turns;
        let root = projected.info.as_ref().map(|info| info.native_id.as_str());
        for turn in turns {
            if turn.status == TurnStatus::Running {
                self.copy_buttons.remove(&turn.id);
                continue;
            }
            let steps = crate::ui_chat::turn_steps::TurnSteps::new(turn, root);
            let reply = reply_markdown(turn.items.iter().enumerate().filter_map(|(index, item)| match &item.item {
                Item::Message { text, .. } if steps.is_answer(index) => Some(text.as_str()),
                _ => None,
            }));

            if !reply.is_empty() {
                if let Some(button) = self.copy_buttons.get(&turn.id) {
                    button.update(cx, |b, _| b.set_text(reply));
                } else {
                    let id = format!("copy-{}", turn.id);
                    let button = cx.new(|_| {
                        CopyButton::new(id, reply, self.ui_locale.pick("复制本轮回复", "Copy entire response")).toolbar()
                    });
                    self.copy_buttons.insert(turn.id, button);
                }
            } else {
                self.copy_buttons.remove(&turn.id);
            }
        }

        let on_screen: BTreeSet<Uuid> = turns.iter().map(|t| t.id).collect();
        self.copy_buttons.retain(|id, _| on_screen.contains(id));
        let chat = projected.chat_id;
        self.rollback_hold_buttons.get_mut().retain(|(owner, turn, _), _| Some(*owner) == chat && on_screen.contains(turn));
        self.part_open.retain(|(id, _), _| on_screen.contains(id));
        if self.tool_detail.is_some_and(|(id, _)| !on_screen.contains(&id)) {
            self.tool_detail = None;
        }
    }

    pub(crate) fn refresh_agent_notice(&mut self, cx: &mut Context<Self>) {
        if matches!(self.access_mode, ChatAccessMode::NoneSelected)
            && let Some(agent) = self.providers.iter().find(|p| p.id == self.selected_runtime)
            && let Some(reason) = agent.diagnostic_reason()
        {
            let notice = Notice {
                topic: NoticeTopic::Agent,
                tone: NoticeTone::Warning,
                title: format!("{} {}", agent.display_name(), agent.status_label()),
                detail: reason,
                action: NoticeAction::ShowAgents,
            };
            let busy_with_error = self.notice_open
                && self
                    .notice
                    .as_ref()
                    .is_some_and(|n| n.topic != NoticeTopic::Agent);
            if !busy_with_error && (self.notice.as_ref() != Some(&notice) || !self.notice_open) {
                self.show_notice(notice, cx);
            }
            return;
        }
        self.clear_notice(NoticeTopic::Agent, cx);
    }

    // ── Chats ───────────────────────────────────────────────────────────────

    fn write_chat_preference<T: serde::Serialize>(
        &mut self,
        key: &str,
        value: T,
        cx: &mut Context<Self>,
    ) {
        let result = serde_json::to_string(&value)
            .map_err(std::io::Error::other)
            .and_then(|value| {
                crate::client_store::write_desktop_preference(&self.config.chat_dir, key, &value)
            });
        if let Err(error) = result {
            self.notify_warning(error.to_string(), cx);
        }
    }

    fn reconcile_selected_model(&mut self) {
        if let Some(selected) = &self.selected_model
            && let Some(provider) = self.providers.iter().find(|p| p.id == self.selected_runtime)
            && provider.model_catalog == crate::types::ModelCatalogState::Available
            && !provider.models.is_empty()
            && !provider.models.iter().any(|m| &m.id == selected)
            && !self.prefs.has_custom_model(&provider.id, selected)
        {
            self.selected_model = None;
        }
    }

    pub(crate) fn save_agent_choice(&mut self, cx: &mut Context<Self>) {
        self.write_chat_preference(
            "agent-choice",
            AgentChoice {
                runtime: self.selected_runtime.clone(),
                model: self.selected_model.clone(),
                effort: self.selected_effort().map(str::to_owned),
            },
            cx,
        );
    }

    pub(crate) fn effective_chat_approvals(&self) -> ApprovalMode {
        self.projected
            .info
            .as_ref()
            .filter(|_| self.chat_is_open())
            .map(|i| i.approvals)
            .unwrap_or(self.approval_mode)
    }

    pub(crate) fn set_new_chat_approvals(&mut self, mode: ApprovalMode, cx: &mut Context<Self>) {
        self.approval_mode = mode;
        self.write_chat_preference("new-chat-approvals", mode, cx);
        cx.notify();
    }

    pub(crate) fn set_active_or_new_chat_approvals(
        &mut self,
        mode: ApprovalMode,
        cx: &mut Context<Self>,
    ) {
        if self.chat_is_open()
            && self.access_mode.is_writable()
            && let Some(chat_id) = self.current_chat_id()
        {
            if let Some(ref mut info) = self.projected.info {
                info.approvals = mode;
            }
            self.bridge
                .send(KarCommand::SetChatApprovalMode { chat_id, mode });
            let label = self.ui_locale.approval_label(mode);
            self.notify_toast(
                format!(
                    "{}「{label}」",
                    self.ui_locale
                        .pick("当前对话权限已切换为", "Thread permission set to ")
                ),
                cx,
            );
            cx.notify();
        } else {
            self.set_new_chat_approvals(mode, cx);
        }
    }

    pub(crate) fn set_new_chat_worktree(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.new_chat_use_worktree = enabled;
        self.write_chat_preference("new-chat-worktree", enabled, cx);
        cx.notify();
    }

    pub(crate) fn builtin_runtime_id(&self) -> String {
        self.providers
            .iter()
            .find(|p| crate::aster::is_aster(&p.id))
            .map_or_else(|| crate::aster::ID.to_owned(), |p| p.id.clone())
    }

    /// Choose the agent new chats start with.
    pub fn select_runtime_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected_runtime != id {
            self.aster_planning.draft = false;
            self.selected_runtime = id.to_owned();
            if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
                self.sync_workspace_inventory(&self.effective_workspace_dir());
            }
            if let Some(sel_model) = &self.selected_model {
                let valid = self
                    .providers
                    .iter()
                    .find(|p| p.id == id)
                    .is_some_and(|p| p.models.iter().any(|m| &m.id == sel_model));
                if !valid && !self.prefs.has_custom_model(id, sel_model) {
                    self.selected_model = None;
                }
            }
        }
        self.open_menu = None;
        self.sync_plan_placeholder(cx);
        self.refresh_agent_notice(cx);
        cx.notify();
    }

    pub(crate) fn offered_efforts(&self) -> &[String] {
        self.providers
            .iter()
            .find(|p| p.id == self.selected_runtime)
            .map_or(&[], |p| p.effort_levels(self.selected_model.as_deref()))
    }

    pub(crate) fn selected_effort(&self) -> Option<&str> {
        self.reasoning_effort
            .as_deref()
            .filter(|level| self.offered_efforts().iter().any(|item| item == level))
    }

    pub(crate) fn effective_runtime(&self) -> String {
        match (&self.access_mode, self.projected.info.as_ref()) {
            (ChatAccessMode::NoneSelected | ChatAccessMode::DemoShowcase, _) | (_, None) => {
                self.selected_runtime.clone()
            }
            (_, Some(info)) => info.runtime.clone(),
        }
    }

    pub(crate) fn chat_is_open(&self) -> bool {
        !matches!(
            self.access_mode,
            ChatAccessMode::NoneSelected | ChatAccessMode::DemoShowcase
        )
    }

    /// Work in this window can outlive the selected conversation or the visible panel.
    pub(crate) fn running_thread_ids(&self) -> BTreeSet<Uuid> {
        let mut running: BTreeSet<_> = self.chat_list.iter()
            .filter(|entry| entry.last_status == Some(TurnStatus::Running))
            .map(|entry| entry.info.id).collect();
        running.extend(self.prompt_attempts.values()
            .filter(|attempt| attempt.in_flight).filter_map(|attempt| attempt.chat_id));
        running
    }

    pub(crate) fn unread_completion(&self, entry: &ChatListEntry) -> Option<u64> {
        let at = entry.last_activity_ms?;
        let visited = self.sidebar_metadata.get(&entry.info.id).and_then(|meta| meta.visited_ms);
        (entry.last_status == Some(TurnStatus::Completed)
            && self.read_receipts.unread(entry.info.id, at, visited)).then_some(at)
    }

    fn mark_visible_reply_read(&mut self, window_active: bool) {
        let Some(id) = self.current_chat_id() else { return };
        if self.projected.chat_id != Some(id) {
            return;
        }
        let Some(turn) = self.projected.turns.last().filter(|turn| turn.status == TurnStatus::Completed)
        else { return };
        let at = turn.finished_ms.unwrap_or(turn.started_ms);
        // An explicit open acknowledges only the reply the reader chose. A later background
        // completion still needs attention, even if this chat is selected in an inactive window.
        let opened = self.opened_unread_reply == Some((id, at));
        if !window_active && !opened { return; }
        if opened { self.opened_unread_reply = None; }
        let visited = self.sidebar_metadata.get(&id).and_then(|meta| meta.visited_ms);
        if !self.read_receipts.unread(id, at, visited) { return; }
        self.read_receipts.acknowledge(id, at);
        if self.sidebar_metadata.contains_key(&id) {
            self.bridge.send(KarCommand::UpdateSidebar {
                chat_id: id, action: crate::kar_bridge::SidebarAction::Visit(at),
            });
        }
    }

    /// Scoped strictly to the currently open chat so switching chats or pressing `⌘N`
    /// is never blocked by an in-flight turn on another chat.
    pub(crate) fn turn_in_progress(&self) -> bool {
        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            return false;
        }
        let cur_cid = self.current_chat_id();
        self.projected
            .turns
            .last()
            .is_some_and(|t| t.status == TurnStatus::Running)
            || self.prompt_attempts.values().any(|a| {
                a.in_flight
                    && match (cur_cid, a.chat_id) {
                        (Some(c), Some(ac)) => c == ac,
                        (None, None) => matches!(self.access_mode, ChatAccessMode::DemoShowcase),
                        _ => false,
                    }
            })
    }

    pub(crate) fn current_chat_id(&self) -> Option<Uuid> {
        chat_id_of(&self.access_mode).or_else(|| match self.access_mode {
            ChatAccessMode::NoneSelected | ChatAccessMode::DemoShowcase => None,
            _ => self.projected.info.as_ref().map(|i| i.id),
        })
    }

    fn current_chat_info(&self) -> Option<&kar::chat::ChatInfo> {
        let id = self.current_chat_id()?;
        self.projected.info.as_ref().filter(|info| info.id == id).or_else(|| {
            self.chat_list.iter().find(|entry| entry.info.id == id).map(|entry| &entry.info)
        })
    }

    // A local thread owns both its execution directory and the project used
    // by the next new chat. A shared or remote thread cannot set a local project.
    fn follow_selected_project(&mut self) {
        if matches!(self.access_mode, ChatAccessMode::WriteController { .. }
            | ChatAccessMode::LocalReadOnlySubscriber { .. } | ChatAccessMode::ArchivedReadOnly { .. })
            && let Some(info) = self.current_chat_info()
        {
            let root = self.project_registry.project_root_for_chat(&info.workspace, info.id);
            let group = self.project_registry.project_for_chat(&info.workspace, info.id)
                .map_or_else(|| crate::studio_hub::project_id_for_path(root), |project| project.id.clone());
            if root != self.config.workspace_dir {
                self.config.workspace_dir = crate::studio_hub::normalize_project_path(root);
            }
            if self.project_registry.collapsed_projects.remove(&group) {
                let _ = self.project_registry.save(&self.config.chat_dir);
            }
        }
    }

    /// Active workspace directory: returns the chat's isolated Git Worktree (or chat workspace)
    /// when a local chat is open, otherwise `self.config.workspace_dir`.
    pub fn effective_workspace_dir(&self) -> PathBuf {
        if self.ide_active() {
            return self.prefs.ide_workspace.clone().unwrap_or_else(|| self.config.workspace_dir.clone());
        }
        if let Some(cid) = self.current_chat_id()
            && let Some(wt) = self.project_registry.worktree_for(cid)
        {
            return wt.worktree_path.clone();
        }
        if let Some(info) = self.current_chat_info()
            && info.workspace.is_dir()
        {
            return info.workspace.clone();
        }
        self.config.workspace_dir.clone()
    }

    fn sync_workspace_inventory(&mut self, workspace: &Path) {
        let runtime = self.active_or_selected_runtime_id().to_owned();
        if !self.workspace_inventory.belongs_to(workspace, &runtime) {
            self.workspace_inventory = crate::studio_hub::seed_local_workspace_inventory(workspace, &runtime);
            self.plugin_marketplace.invalidate_installed_cache();
            self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                workspace: workspace.to_owned(),
                runtime_id: runtime,
            });
        }
    }

    fn sync_workspace_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_staged_limit = 32;
        self.git_unstaged_limit = 32;
        let workspace = self.effective_workspace_dir();
        if !self.ide_active() {
            self.sync_workspace_inventory(&workspace);
        }
        if workspace == self.panel_workspace {
            return;
        }

        if !self.ide_active() {
            for provider in &mut self.providers {
                if provider.catalog_workspace.as_ref().is_some_and(|(path, _)| path != &workspace) {
                    provider.clear_model_catalog();
                }
            }
            if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
                self.request_model_catalog(&self.selected_runtime);
            }
        }

        let previous = std::mem::replace(&mut self.panel_workspace, workspace.clone());
        let draft = self.git_commit_input.read(cx).value(cx).to_string();
        if !draft.is_empty() {
            self.git_drafts.insert(previous.clone(), draft);
        }
        let next_draft = self.git_drafts.remove(&workspace).unwrap_or_default();
        self.git_commit_input
            .update(cx, |input, cx| input.set_value(next_draft, window, cx));

        self.git_snapshot = GitWorkspaceSnapshot::default();
        self.git_branch_graph = None;
        self.expanded_git_diff_file = None;
        self.inline_git_diffs.clear();
        self.workspace_tree.clear();
        self.workspace_tree_view = None;
        self.switch_source_workspaces(previous, &workspace);
        self.signature_help = None;
        self.inlay_hints.clear();
        self.refresh_workspace_index(cx);
        self.code_block_cache.clear();
        self.patch_review_cache.get_mut()
            .retain(|key, _| key.starts_with("turn-patch-"));
        if matches!(self.right_surface, RightPaneSurface::CodeFile(_)) {
            if let Some(path) = self.code_tab_order.last().cloned() {
                self.right_surface = RightPaneSurface::CodeFile(path);
            } else {
                self.files_tab_open = true;
                self.right_surface = RightPaneSurface::Files;
            }
        }
        self.global_search_hits.clear();
        self.bridge.send(KarCommand::RefreshGitWorkspace {
            workspace: workspace.clone(),
        });
        if self.tree_show_hidden {
            self.bridge.send(KarCommand::RefreshWorkspaceTree {
                workspace: workspace.clone(),
                show_hidden: true,
            });
        }
    }

    fn record_location(&mut self, location: WorkspaceLocation) {
        if self.navigation.get(self.navigation_index) == Some(&location) {
            return;
        }
        self.navigation.truncate(self.navigation_index + 1);
        if self.navigation.len() >= 128 {
            self.navigation.remove(0);
        }
        self.navigation.push(location);
        self.navigation_index = self.navigation.len() - 1;
    }

    fn next_history_index(&self, forward: bool) -> Option<usize> {
        let reachable = |index: &usize| match &self.navigation[*index] {
            WorkspaceLocation::Live(recorded) => matches!(&self.access_mode,
                ChatAccessMode::HttpReadOnly { url, .. } | ChatAccessMode::RemoteController { url, .. } if recorded == url),
            _ => true,
        };
        if forward {
            (self.navigation_index + 1..self.navigation.len()).find(reachable)
        } else {
            (0..self.navigation_index).rev().find(reachable)
        }
    }

    pub(crate) fn can_navigate(&self, forward: bool) -> bool {
        self.next_history_index(forward).is_some()
    }

    pub(crate) fn navigate_history(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.next_history_index(forward) else {
            return;
        };
        self.navigation_index = index;
        match self.navigation[self.navigation_index].clone() {
            WorkspaceLocation::Draft(workspace) => {
                self.select_project_and_new_chat(workspace, window, cx)
            }
            WorkspaceLocation::Thread(id) => self.open_chat(id, window, cx),
            WorkspaceLocation::Live(_) => {
                self.dismiss_compact_sidebar(cx);
                self.close_all_overlays(cx);
                self.main_stage_view = MainStageView::Conversation;
                cx.notify();
            }
            WorkspaceLocation::AgentSpace => self.open_agent_space_stage(cx),
            WorkspaceLocation::Inbox => self.open_tasks_inbox_stage(cx),
            WorkspaceLocation::Automations => self.open_automations_stage(cx),
            WorkspaceLocation::Plugins => self.open_plugins_stage(cx),
            WorkspaceLocation::Issues => self.open_issues_stage(cx),
            WorkspaceLocation::PullRequests => self.open_prs_stage(cx),
            WorkspaceLocation::Documents => self.open_office_gallery_stage(cx),
            WorkspaceLocation::Demo => self.open_sample_chat(window, cx),
        }
    }

    pub fn open_agent_space_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::AgentSpace);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::AgentSpace;
        self.agent_space.sync_providers_into_pool(&self.providers);
        self.persist_and_sync_agent_space();
        self.bridge.send(KarCommand::RemoteInfra(
            crate::kar_bridge::RemoteInfraAction::RefreshAll,
        ));
        if self.workspace_inventory.skills.is_empty() {
            let rt = self.active_or_selected_runtime_id().to_owned();
            self.bridge.send(KarCommand::ProbeWorkspaceInventory {
                workspace: self.effective_workspace_dir(),
                runtime_id: rt,
            });
        }
        cx.notify();
    }

    pub fn open_tasks_inbox_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Inbox);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::TasksInbox;
        cx.notify();
    }

    pub fn open_automations_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Automations);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Automations;
        self.refresh_schedules(crate::remote_link::now_epoch_ms(), true, cx);
        cx.notify();
    }

    pub fn open_plugins_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Plugins);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Plugins;
        let rt = self.active_or_selected_runtime_id().to_owned();
        self.bridge.send(KarCommand::ProbeWorkspaceInventory {
            workspace: self.effective_workspace_dir(),
            runtime_id: rt,
        });
        cx.notify();
    }

    pub fn open_issues_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Issues);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Issues;
        let stale = !self.github_work.issues_loaded_once
            || self.github_work.issues_error.is_some()
            || self
                .github_work
                .issues_fetched_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(45));
        if stale {
            self.refresh_github_issues_stage(cx);
        }
        cx.notify();
    }

    pub fn open_prs_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::PullRequests);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::PullRequests;
        let stale = !self.github_work.pulls_loaded_once
            || self.github_work.pulls_error.is_some()
            || self
                .github_work
                .pulls_fetched_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(45));
        if stale {
            self.refresh_github_prs_stage(cx);
        }
        cx.notify();
    }

    pub fn open_office_gallery_stage(&mut self, cx: &mut Context<Self>) {
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Documents);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::OfficeGallery;
        if self.workspace_tree.is_empty() {
            self.bridge.send(KarCommand::RefreshWorkspaceTree {
                workspace: self.effective_workspace_dir(),
                show_hidden: self.tree_show_hidden,
            });
        }
        cx.notify();
    }

    pub fn start_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aster_planning = Default::default();
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Draft(self.config.workspace_dir.clone()));
        self.config.resume_last_chat = false;
        self.config.open_latest_chat = false;
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Conversation;
        self.coedit_panel_open = false;
        self.restore_queued_prompt(window, cx);
        self.active_briefs.clear();
        if self.chat_selection_pending() || !matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            self.request_navigation(LocalChatDestination::Draft, cx);
        }
        self.access_mode = ChatAccessMode::NoneSelected;
        self.projected = ProjectedChatState::default();
        self.switch_composer_draft(window, cx);
        self.sync_workspace_panels(window, cx);
        self.composer_editor
            .update(cx, |ed, cx| ed.focus(window, cx));
        cx.notify();
    }

    fn owns_chat_creation(&self, request: Uuid) -> bool {
        self.creating_chat.as_ref().is_some_and(|creation| creation.request == request)
    }

    fn creating_chat_goal(&self) -> bool {
        self.creating_chat.as_ref().is_some_and(|creation| creation.goal_draft.is_some())
    }

    fn chat_selection_pending(&self) -> bool {
        self.creating_chat.is_some() || self.pending_navigation.is_some()
    }

    fn request_navigation(&mut self, destination: LocalChatDestination, cx: &mut Context<Self>) {
        let request = Uuid::new_v4();
        self.creating_chat = None;
        self.pending_navigation = Some(PendingNavigation {
            request,
            destination,
            started: false,
        });
        self.composer_editor.update(cx, |editor, cx| {
            editor.disabled = destination != LocalChatDestination::Draft;
            cx.notify();
        });
        self.bridge.send(KarCommand::Navigate { request, destination });
    }

    pub fn open_chat(&mut self, chat_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // Clicking any thread logo while watching a browser video in fullscreen or full-width
        // mode smoothly reveals the chat beside the live playing video (Split view) without pausing.
        if self.is_browser_video_fullscreen() {
            let _ = self.exit_browser_video_fullscreen(cx);
        }
        if self.browser.full_stage {
            self.set_browser_full_stage(false, cx);
        }
        self.opened_unread_reply = self.chat_list.iter().find(|entry| entry.info.id == chat_id)
            .and_then(|entry| self.unread_completion(entry)).map(|at| (chat_id, at));
        self.dismiss_compact_sidebar(cx);
        self.config.resume_last_chat = false;
        self.config.open_latest_chat = false;
        self.main_stage_view = MainStageView::Conversation;
        self.coedit_panel_open = false;
        // A failed resume leaves the archive selected. Selecting it again must retry
        // the connection, even though its chat ID is already on screen.
        let already_open = matches!(
            &self.access_mode,
            ChatAccessMode::WriteController { chat_id: active }
            | ChatAccessMode::LocalReadOnlySubscriber { chat_id: active, .. } if *active == chat_id
        );
        self.close_all_overlays(cx);
        if already_open && !self.chat_selection_pending() {
            self.record_location(WorkspaceLocation::Thread(chat_id));
            cx.notify();
            return;
        }
        self.chat_search_open = false;
        self.chat_find_composing.set(false);
        self.restore_queued_prompt(window, cx);
        self.request_navigation(LocalChatDestination::Thread(chat_id), cx);
        cx.notify();
    }

    pub fn toggle_pin_chat(&mut self, chat_id: Uuid, cx: &mut Context<Self>) {
        let pinned = !self.project_registry.is_pinned(chat_id);
        self.bridge.send(KarCommand::UpdateSidebar { chat_id, action: crate::kar_bridge::SidebarAction::Pin(pinned) });
        cx.notify();
    }

    pub fn toggle_project_folder_collapsed(
        &mut self,
        proj_id: &str,
        is_empty: bool,
        cx: &mut Context<Self>,
    ) {
        self.project_registry.toggle_folder_collapsed(proj_id, is_empty);
        let _ = self.project_registry.save(&self.config.chat_dir);
        cx.notify();
    }

    pub(crate) fn toggle_pin_project_folder(
        &mut self,
        proj_id: &str,
        root: &Path,
        cx: &mut Context<Self>,
    ) {
        let target_id = if self.project_registry.projects.iter().any(|p| p.id == proj_id) {
            proj_id.to_owned()
        } else {
            self.project_registry.ensure_project(root).id
        };
        let pinned = self.project_registry.toggle_project_pin(&target_id);
        let _ = self.project_registry.save(&self.config.chat_dir);
        self.close_menu(cx);
        self.notify_toast(
            if pinned {
                self.ui_locale.pick("已置顶项目", "Project pinned")
            } else {
                self.ui_locale.pick("已取消置顶", "Project unpinned")
            },
            cx,
        );
    }

    pub(crate) fn set_project_folder_section(
        &mut self,
        proj_id: &str,
        root: &Path,
        section: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.project_registry
            .set_project_section(proj_id, root, section);
        let _ = self.project_registry.save(&self.config.chat_dir);
        self.close_menu(cx);
        match section {
            Some(name) => self.notify_toast(
                format!(
                    "{}「{name}」",
                    self.ui_locale.pick("已移至分区", "Moved to section")
                ),
                cx,
            ),
            None => self.notify_toast(
                self.ui_locale.pick("已移出分区", "Removed from section"),
                cx,
            ),
        }
    }

    pub(crate) fn toggle_project_section_collapsed(
        &mut self,
        section: &str,
        cx: &mut Context<Self>,
    ) {
        self.project_registry.toggle_section_collapsed(section);
        let _ = self.project_registry.save(&self.config.chat_dir);
        cx.notify();
    }

    pub(crate) fn archive_project_folder_chats(
        &mut self,
        chat_ids: &[Uuid],
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        if chat_ids.is_empty() {
            return;
        }
        for &chat_id in chat_ids {
            self.bridge.send(KarCommand::UpdateSidebar {
                chat_id,
                action: crate::kar_bridge::SidebarAction::Archive(true),
            });
        }
        let count = chat_ids.len();
        self.notify_toast(
            match self.ui_locale {
                UiLocale::Zh => format!("已归档 {count} 条聊天"),
                UiLocale::En => format!("Archived {count} threads"),
            },
            cx,
        );
    }

    pub(crate) fn remove_project_folder(
        &mut self,
        proj_id: &str,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        if !self.project_registry.remove_project(proj_id) {
            self.notify_warning(
                self.ui_locale.pick(
                    "至少需要保留一个项目文件夹",
                    "At least one project folder must remain",
                ),
                cx,
            );
            return;
        }
        let _ = self.project_registry.save(&self.config.chat_dir);
        if self
            .prefs
            .active_project_filter
            .as_deref()
            .is_some_and(|p| p == root)
        {
            self.prefs.active_project_filter = None;
            self.save_prefs();
        }
        let norm_active = crate::studio_hub::normalize_project_path(&self.config.workspace_dir);
        let norm_removed = crate::studio_hub::normalize_project_path(root);
        if norm_active == norm_removed
            && let Some(fallback) = self.project_registry.projects.first().cloned()
        {
            self.switch_workspace_dir(fallback.root_path, window, cx);
        }
        self.notify_toast(
            self.ui_locale.pick("已移除项目", "Project removed"),
            cx,
        );
    }

    fn select_project(&mut self, dir: &Path) {
        let project = self.project_registry.ensure_project(dir);
        self.project_registry.collapsed_projects.remove(&project.id);
        let _ = self.project_registry.save(&self.config.chat_dir);
        self.config.workspace_dir = project.root_path;
    }

    pub fn switch_workspace_dir(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_project(&dir);
        self.switch_composer_draft(window, cx);
        self.sync_workspace_panels(window, cx);
        cx.notify();
    }

    pub fn select_project_and_new_chat(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_project(&dir);
        self.start_new_chat(window, cx);
    }

    pub fn add_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_workspace(window, cx);
    }

    pub fn open_sample_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_queued_prompt(window, cx);
        self.dismiss_compact_sidebar(cx);
        self.record_location(WorkspaceLocation::Demo);
        self.main_stage_view = MainStageView::Conversation;
        self.coedit_panel_open = false;
        if self.chat_selection_pending() || !matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            self.request_navigation(LocalChatDestination::Demo, cx);
        }
        cx.notify();
    }

    fn switch_composer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = DraftLocation::for_mode(&self.access_mode, &self.config.workspace_dir);
        if next != self.drafts.location && self.active_voice_rec.is_some() {
            self.finish_dictation(window, cx);
        }
        let Some(next) = self.drafts.switch(next, || QueuedPrompt {
            id: Uuid::new_v4(),
            text: self.composer_editor.read(cx).value().to_owned(),
            target: self.pinned_target.take(),
            attachments: std::mem::take(&mut self.pending_attachments),
        }) else { return; };
        self.composer_editor.update(cx, |ed, cx| ed.set_value(next.text, window, cx));
        self.pinned_target = next.target;
        self.pending_attachments = next.attachments;
    }

    fn restore_queued_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((workspace, text)) = self.creating_chat.as_mut().and_then(|c| c.goal_draft.take()) {
            self.prepend_composer_draft(
                DraftLocation::Project(workspace),
                QueuedPrompt { text, ..Default::default() },
                window,
                cx,
            );
        }
        while let Some(queued) = self.queued_prompts.pop_back() {
            self.prepend_composer_draft(self.drafts.location.clone(), queued, window, cx);
        }
    }

    pub(crate) fn remove_queued_prompt(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.queued_prompts.retain(|q| q.id != id);
        cx.notify();
    }

    pub(crate) fn edit_queued_prompt(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.queued_prompts.iter().position(|q| q.id == id) else {
            return;
        };
        if let Some(item) = self.queued_prompts.remove(pos) {
            self.prepend_composer_draft(self.drafts.location.clone(), item, window, cx);
            self.composer_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
            cx.notify();
        }
    }

    pub(crate) fn send_queued_prompt_now(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(pos) = self.queued_prompts.iter().position(|q| q.id == id) else {
            return;
        };
        let Some(item) = self.queued_prompts.remove(pos) else {
            return;
        };
        if !self.turn_in_progress() {
            self.dispatch_prompt(item.text, item.target, item.attachments, cx);
            return;
        }
        self.dismiss_completed_goal_on_next_task(&item.text);
        if self.projected.can_steer {
            let request_id = Uuid::new_v4();
            let payload = match &item.target {
                Some(tgt) => tgt.compose_prompt(&item.text),
                None => item.text.clone(),
            };
            if let Some(ref tgt) = item.target {
                self.turn_targets.insert(request_id, tgt.clone());
            }
            self.record_immutable_turn_capture(request_id, item.target.as_ref(), &item.attachments);
            self.bridge.send(KarCommand::SteerOrQueuePrompt {
                request_id,
                raw_user_text: item.text,
                payload,
                target: item.target,
                attachments: item.attachments,
            });
        } else {
            // Runtime does not support mid-turn steering: move this message to the front
            // and interrupt the current turn so it dispatches immediately next.
            self.queued_prompts.push_front(item);
            self.bridge.send(KarCommand::AbortTurn);
        }
        cx.notify();
    }

    fn prepend_composer_draft(
        &mut self,
        location: DraftLocation,
        queued: QueuedPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drafts.location != location {
            self.drafts
                .saved
                .entry(location)
                .or_default()
                .prepend(queued);
            return;
        }
        let mut draft = QueuedPrompt {
            id: Uuid::new_v4(),
            text: self.composer_editor.read(cx).value().to_owned(),
            target: self.pinned_target.take(),
            attachments: std::mem::take(&mut self.pending_attachments),
        };
        draft.prepend(queued);
        self.composer_editor
            .update(cx, |ed, cx| ed.set_value(draft.text, window, cx));
        self.pinned_target = draft.target;
        self.pending_attachments = draft.attachments;
    }

    pub fn create_new_real_chat(&mut self, cx: &mut Context<Self>) -> bool {
        self.create_real_chat_with_goal(None, cx)
    }

    fn create_real_chat_with_goal(&mut self, initial_goal: Option<crate::kar_bridge::GoalEdit>, cx: &mut Context<Self>) -> bool {
        self.create_chat_for_composer(initial_goal, None, cx)
    }

    fn create_chat_for_composer(&mut self, initial_goal: Option<crate::kar_bridge::GoalEdit>, initial_plan: Option<(Uuid, String)>, cx: &mut Context<Self>) -> bool {
        if self.creating_chat.is_some() || self.opening_existing_conversation() {
            return false;
        }
        self.open_menu = None;
        let agent = self
            .providers
            .iter()
            .find(|p| p.id == self.selected_runtime);
        if agent.is_some_and(|a| a.diagnostic_reason().is_some()) {
            self.notice_open = false;
            self.refresh_agent_notice(cx);
            return false;
        }
        let program = agent.and_then(|p| match &p.availability {
            ProviderAvailability::Available { command, .. } => command.clone(),
            _ => None,
        });
        self.project_registry
            .ensure_project(&self.config.workspace_dir);
        let _ = self.project_registry.save(&self.config.chat_dir);
        let request = Uuid::new_v4();
        self.creating_chat = Some(PendingChatCreation {
            request,
            goal_draft: initial_goal.as_ref().map(|goal| {
                (self.config.workspace_dir.clone(), goal.command())
            }),
        });
        self.bridge.send(KarCommand::CreateChat {
            request,
            aster_plan: crate::aster::is_aster(&self.selected_runtime) && self.aster_planning.draft,
            initial_goal,
            initial_plan,
            runtime_id: self.selected_runtime.clone(),
            model: self.selected_model.clone(),
            program,
            workspace: self.config.workspace_dir.clone(),
            approval_mode: self.approval_mode,
            effort: self.selected_effort().map(str::to_owned),
            use_worktree: self.new_chat_use_worktree,
        });
        true
    }

    pub(crate) fn reveal_chat_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.main_stage_view != MainStageView::Conversation {
            let location = match &self.access_mode {
                ChatAccessMode::NoneSelected => {
                    WorkspaceLocation::Draft(self.effective_workspace_dir())
                }
                ChatAccessMode::DemoShowcase => WorkspaceLocation::Demo,
                ChatAccessMode::HttpReadOnly { url, .. }
                | ChatAccessMode::RemoteController { url, .. } => {
                    WorkspaceLocation::Live(url.clone())
                }
                ChatAccessMode::WriteController { chat_id }
                | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
                | ChatAccessMode::ArchivedReadOnly { chat_id, .. } => {
                    WorkspaceLocation::Thread(*chat_id)
                }
            };
            self.record_location(location);
            self.main_stage_view = MainStageView::Conversation;
        }
        self.close_all_overlays(cx);
        self.overlay_return_focus = None;
        if self.browser.full_stage {
            self.set_browser_full_stage(false, cx);
        }
        if f32::from(window.viewport_size().width) < COMPACT_WORKSPACE_WIDTH {
            self.dismiss_compact_sidebar(cx);
            self.set_layout_mode(WorkspaceLayoutMode::ChatFocus, cx);
            self.set_bottom_terminal_open(false, cx);
        }
        self.composer_editor
            .update(cx, |editor, cx| editor.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn is_slash_picker_open(&self, cx: &Context<Self>) -> bool {
        self.slash
            .is_open_for(self.composer_editor.read(cx).value())
    }

    pub fn inject_token_into_composer(
        &mut self,
        prefix_token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.access_mode.is_writable()
            && !matches!(self.access_mode, crate::types::ChatAccessMode::NoneSelected)
        {
            return;
        }
        self.reveal_chat_composer(window, cx);
        let current = self.composer_editor.read(cx).value().to_owned();
        let next = if current.trim().is_empty() {
            prefix_token.to_owned()
        } else {
            format!("{prefix_token}{current}")
        };
        self.composer_editor
            .update(cx, |ed, cx| ed.set_value(next, window, cx));
        let focus = self.composer_editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn fill_starter_prompt(
        &mut self,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_editor.update(cx, |ed, cx| {
            let value = if ed.value().is_empty() {
                prompt.to_owned()
            } else {
                format!("{}\n\n{prompt}", ed.value())
            };
            ed.set_value(value, window, cx);
        });
        self.reveal_chat_composer(window, cx);
    }

    fn opening_existing_conversation(&self) -> bool {
        self.pending_navigation
            .as_ref()
            .is_some_and(|navigation| navigation.destination != LocalChatDestination::Draft)
    }

    pub fn submit_composer_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_existing_conversation()
            || self.aster_switching()
            || self.composer_dictation().is_some()
        {
            return;
        }
        self.open_menu = None;
        let typed = self.composer_editor.read(cx).value().trim().to_owned();
        if (typed.is_empty() && self.pending_attachments.is_empty())
            || self.creating_chat.is_some()
        {
            return;
        }
        if self.submit_slash_command(&typed, window, cx) || self.submit_planning_input(&typed, window, cx) {
            return;
        }
        let raw = if typed.is_empty() {
            "请结合附件内容处理。".to_owned()
        } else {
            typed
        };

        if self.turn_in_progress() {
            if matches!(
                self.access_mode,
                ChatAccessMode::WriteController { .. }
                    | ChatAccessMode::RemoteController {
                        role: PeerRole::Controller,
                        ..
                    }
            ) {
                self.dismiss_completed_goal_on_next_task(&raw);
                let target = self.pinned_target.take();
                let attachments = std::mem::take(&mut self.pending_attachments);
                self.composer_editor
                    .update(cx, |ed, cx| ed.set_value("", window, cx));
                if self.prefs.follow_up_mode == crate::prefs::FollowUpMode::Queue {
                    self.queued_prompts.push_back(QueuedPrompt {
                        id: Uuid::new_v4(),
                        text: raw,
                        target,
                        attachments,
                    });
                    self.queued_messages_expanded = true;
                } else {
                    self.chat_follow_paused = false;
                    self.chat_scroll.scroll_to_bottom();
                    let request_id = Uuid::new_v4();
                    let payload = match &target {
                        Some(tgt) => tgt.compose_prompt(&raw),
                        None => raw.clone(),
                    };
                    if let Some(ref tgt) = target {
                        self.turn_targets.insert(request_id, tgt.clone());
                    }
                    self.record_immutable_turn_capture(request_id, target.as_ref(), &attachments);
                    self.bridge.send(KarCommand::SteerOrQueuePrompt {
                        request_id,
                        raw_user_text: raw,
                        payload,
                        target,
                        attachments,
                    });
                }
                cx.notify();
            }
            return;
        }

        if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            if self.create_new_real_chat(cx) {
                self.queued_prompts.push_back(QueuedPrompt {
                    id: Uuid::new_v4(),
                    text: raw,
                    target: self.pinned_target.take(),
                    attachments: std::mem::take(&mut self.pending_attachments),
                });
                self.composer_editor
                    .update(cx, |ed, cx| ed.set_value("", window, cx));
                self.chat_scroll.scroll_to_bottom();
                cx.notify();
            }
            return;
        }

        if !self.access_mode.is_writable() {
            return;
        }
        let target = self.pinned_target.take();
        let attachments = std::mem::take(&mut self.pending_attachments);
        self.composer_editor
            .update(cx, |ed, cx| ed.set_value("", window, cx));
        self.dispatch_prompt(raw, target, attachments, cx);
    }

    fn dispatch_prompt(
        &mut self,
        raw: String,
        target: Option<SelectionTarget>,
        attachments: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_prompt_id(Uuid::new_v4(), raw, target, attachments, cx);
    }

    fn dispatch_prompt_id(&mut self, request_id: Uuid, raw: String, target: Option<SelectionTarget>, attachments: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.dismiss_completed_goal_on_next_task(&raw);
        let payload = match &target {
            Some(tgt) => tgt.compose_prompt(&raw),
            None => raw.clone(),
        };
        if let Some(ref tgt) = target {
            self.turn_targets.insert(request_id, tgt.clone());
        }
        self.record_immutable_turn_capture(request_id, target.as_ref(), &attachments);
        self.chat_follow_paused = false;
        self.chat_scroll.scroll_to_bottom();
        if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            self.bridge.send(KarCommand::SendDemoPrompt {
                request_id,
                raw_user_text: raw,
                target,
            });
        } else {
            self.bridge.send(KarCommand::SendPrompt {
                request_id,
                raw_user_text: raw,
                payload,
                target,
                attachments,
            });
        }
        cx.notify();
    }

    pub fn retry_turn_with_same_uuid(
        &mut self,
        turn_id: Uuid,
        fallback_user_text: String,
        cx: &mut Context<Self>,
    ) {
        let (raw_user_text, payload, target, attachments) =
            if let Some(prev) = self.prompt_attempts.get(&turn_id) {
                (
                    prev.raw_user_text.clone(),
                    prev.sent_payload.clone(),
                    prev.target.clone(),
                    prev.attachments.clone(),
                )
            } else {
                let target = self.turn_targets.get(&turn_id).cloned();
                let payload = match &target {
                    Some(tgt) => tgt.compose_prompt(&fallback_user_text),
                    None => fallback_user_text.clone(),
                };
                (fallback_user_text, payload, target, Vec::new())
            };
        self.bridge.send(KarCommand::SendPrompt {
            request_id: turn_id,
            raw_user_text,
            payload,
            target,
            attachments,
        });
        cx.notify();
    }

    pub(crate) fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        self.bridge.send(KarCommand::ProbeProvidersOnly);
        cx.notify();
    }

    // ── Sharing ─────────────────────────────────────────────────────────────

    pub(crate) fn start_sharing(&mut self, _cx: &mut Context<Self>) {
        self.open_menu = None;
        let bind_addr = if self.prefs.lan_listen_enabled {
            "0.0.0.0:0"
        } else {
            "127.0.0.1:0"
        };
        let chat_id = match self.access_mode {
            ChatAccessMode::WriteController { chat_id }
            | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
            | ChatAccessMode::ArchivedReadOnly { chat_id, .. } => chat_id,
            _ => Uuid::nil(),
        };
        self.persist_and_sync_agent_space();
        self.bridge.send(KarCommand::StartHttpServer {
            chat_id,
            listen_addr: bind_addr.into(),
        });
    }

    pub(crate) fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.bridge.send(KarCommand::StopHttpServer);
        cx.notify();
    }

    pub(crate) fn open_shared_link_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.command_palette_open = false;
        self.provider_sheet_open = false;
        self.http_dialog
            .update(cx, |d, cx| d.set_open(true, window, cx));
        cx.notify();
    }

    pub(crate) fn open_subscriber_second_window(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        let mut sub_cfg = self.config.clone();
        sub_cfg.open_files.clear();
        sub_cfg.initial_terminal_cmd = None;
        sub_cfg.start_coedit_demo = false;
        sub_cfg.start_demo_chat = false;
        sub_cfg.dark_mode = !self.follow_system_appearance && self.theme_mode == ThemeMode::Dark;
        sub_cfg.light_mode = !self.follow_system_appearance && self.theme_mode == ThemeMode::Light;
        sub_cfg.lang_en = self.ui_locale == UiLocale::En;
        sub_cfg.lang_zh = self.ui_locale == UiLocale::Zh;
        sub_cfg.open_latest_chat = true;
        sub_cfg.subscribe_http = self.active_http_server_url.clone();
        let options = studio_window_options(
            crate::APP_NAME,
            size(px(1260.), px(800.)),
            size(px(860.), px(540.)),
            cx,
        );
        let _ = gpui_kit::open_window(options, cx, move |w, cx| {
            cx.new(|cx| KarWorkbench::new(sub_cfg, w, cx))
        });
    }

    // ── Attachments & Documents ─────────────────────────────────────────────

    pub fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("添加附件".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    if path.is_file() && !this.pending_attachments.contains(&path) {
                        this.pending_attachments.push(path);
                    }
                }
                this.composer_editor
                    .update(cx, |ed, cx| ed.focus(window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn pick_documents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("打开".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.open_local_file(path, window, cx);
                }
            });
        })
        .detach();
    }

    fn open_local_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if OfficeKind::for_path(&path).is_some() {
            self.open_office_file_tab(path, false, None, window, cx);
        } else if let Ok(absolute) = path.canonicalize()
            && let Ok(root) = self.effective_workspace_dir().canonicalize()
            && let Ok(relative) = absolute.strip_prefix(root)
        {
            self.main_stage_view = MainStageView::Conversation;
            self.open_workspace_code_tab(relative.to_owned(), cx);
        } else {
            self.notify_warning(self.ui_locale.pick(
                "要打开这个源码文件，请先选择包含它的工作区。",
                "Select the workspace containing this source file before opening it.",
            ), cx);
        }
    }

    pub fn pick_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.pick_ide_folder(window, cx);
            return;
        }
        self.open_menu = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.select_project_and_new_chat(dir, window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn open_working_sample(
        &mut self,
        filename: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_menu = None;
        let candidate = match crate::office_host::working_sample(&self.config.docs_dir, filename) {
            Ok(path) => path,
            Err(err) => {
                self.notify_warning(format!("无法打开示例 {filename}：{err:#}"), cx);
                return false;
            }
        };
        let path = candidate.canonicalize().unwrap_or(candidate);
        self.open_office_file_tab(path.clone(), false, None, window, cx);
        self.active_office_tab
            .and_then(|index| self.office_tabs.get(index))
            .and_then(|tab| tab.path(cx))
            .as_ref() == Some(&path)
    }

    /// When an AI turn creates or updates an Office / PDF document in the workspace,
    /// automatically open it in Kwrok's right-hand Office canvas (or reload a clean open tab).
    pub(crate) fn auto_reveal_turn_office_documents(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ide_active() || matches!(
            self.access_mode,
            ChatAccessMode::HttpReadOnly { .. } | ChatAccessMode::RemoteController { .. }
        ) {
            return;
        }
        let Some(last_turn) = self.projected.turns.last() else {
            return;
        };
        let Some(cp) = last_turn.checkpoint.as_ref() else {
            return;
        };
        let workspace = self.effective_workspace_dir();
        let mut target_paths: Vec<PathBuf> = Vec::new();
        for change in &cp.files {
            if matches!(
                change.kind,
                kar::chat::ChangeKind::Added | kar::chat::ChangeKind::Modified
            ) && OfficeKind::for_path(&change.path).is_some()
            {
                let full = workspace.join(&change.path);
                if full.is_file() {
                    target_paths.push(full);
                }
            }
        }
        for full in target_paths {
            let canonical = full.canonicalize().unwrap_or_else(|_| full.clone());
            if let Some(idx) = self.office_tabs.iter().position(|t| {
                !t.is_demo
                    && t.path(cx)
                        .map(|p| p.canonicalize().unwrap_or(p) == canonical)
                        .unwrap_or(false)
            }) {
                // If the tab has no unsaved local edits, reload from disk in case a shell tool modified it.
                if !self.office_tabs[idx].is_dirty(cx) {
                    let id = self.office_tabs[idx].id;
                    if let Ok(reloaded) = OfficeTab::open_file(id, canonical, false, None, window, cx)
                    {
                        self.office_tabs[idx] = reloaded;
                    }
                }
                self.main_stage_view = MainStageView::Conversation;
                self.ensure_split_visible(window, cx);
                self.right_surface = RightPaneSurface::Office;
                self.active_office_tab = Some(idx);
            } else {
                self.open_office_file_tab(canonical, false, None, window, cx);
            }
        }
    }

    pub fn open_office_file_tab(
        &mut self,
        path: PathBuf,
        is_demo: bool,
        demo_key: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.main_stage_view = MainStageView::Conversation;
        self.ensure_split_visible(window, cx);
        // Bug #1 Fix: always switch the Right Dock surface back to `Office` when opening a document!
        self.right_surface = RightPaneSurface::Office;
        let canonical = path.canonicalize().unwrap_or(path);
        if let Some(idx) = self.office_tabs.iter().position(|t| {
            t.is_demo == is_demo
                && t.path(cx)
                    .map(|p| p.canonicalize().unwrap_or(p) == canonical)
                    .unwrap_or(false)
        }) {
            self.office_tabs[idx].focus(window, cx);
            self.active_office_tab = Some(idx);
            cx.notify();
            return;
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        match OfficeTab::open_file(id, canonical, is_demo, demo_key, window, cx) {
            Ok(tab) => {
                if !is_demo {
                    self.coedit_panel_open = false;
                }
                tab.focus(window, cx);
                self.office_tabs.push(tab);
                self.active_office_tab = Some(self.office_tabs.len() - 1);
            }
            Err(err) => self.notify_warning(format!("打不开这个文件：{err:#}"), cx),
        }
        cx.notify();
    }

    pub(crate) fn open_blank_office_tab(
        &mut self,
        kind: OfficeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.main_stage_view = MainStageView::Conversation;
        self.ensure_split_visible(window, cx);
        self.right_surface = RightPaneSurface::Office;
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = OfficeTab::new_blank(id, kind, window, cx);
        tab.focus(window, cx);
        self.coedit_panel_open = false;
        self.office_tabs.push(tab);
        self.active_office_tab = Some(self.office_tabs.len() - 1);
        cx.notify();
    }

    pub fn activate_office_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.office_tabs.len() {
            return;
        }
        self.main_stage_view = MainStageView::Conversation;
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
        self.right_surface = RightPaneSurface::Office;
        self.active_office_tab = Some(idx);
        self.office_tabs[idx].focus(window, cx);
        if let Some(key) = self.office_tabs[idx].demo_scenario_key {
            let scenario = scenario_for_key(key);
            self.coedit_panel_open = true;
            self.active_coedit_scenario = scenario;
            self.coedit_segmented
                .update(cx, |seg, cx| seg.sync_value(scenario.as_str(), cx));
        }
        cx.notify();
    }

    pub fn close_office_tab(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.office_tabs.iter().find(|t| t.id == tab_id).cloned() else {
            return;
        };
        if tab.is_demo || !tab.is_dirty(cx) {
            self.remove_office_tab(tab_id, window, cx);
            return;
        }
        let name = clean_display_doc_name(&tab.doc_name(cx));
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("要保存对“{name}”的修改吗？"),
            Some("不保存的话，这些修改会丢失。"),
            &["保存", "不保存", "取消"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match choice {
                0 => {
                    if tab.needs_save_as(cx) {
                        this.save_as_and_then_close(tab, tab_id, window, cx);
                    } else {
                        match tab.save_in_place_from_ui(window, cx) {
                            Ok(_) => this.remove_office_tab(tab_id, window, cx),
                            Err(err) => this.notify_warning(format!("没有保存成功：{err:#}"), cx),
                        }
                    }
                }
                1 => this.remove_office_tab(tab_id, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    fn save_as_and_then_close(
        &mut self,
        tab: OfficeTab,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = tab
            .path(cx)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.config.workspace_dir.clone());
        let suggested = tab.default_save_filename(cx);
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match tab.save_copy_to(&dest, window, cx) {
                    Ok(_) => {
                        this.remove_office_tab(tab_id, window, cx);
                        this.notify_toast("已保存并关闭", cx);
                    }
                    Err(err) => this.notify_warning(format!("没有保存成功：{err:#}"), cx),
                }
            });
        })
        .detach();
    }

    fn remove_office_tab(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.office_tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let removed_active = self.active_office_tab == Some(idx) && self.right_surface == RightPaneSurface::Office;
        let removed_tab = self.office_tabs.remove(idx);
        removed_tab.release_gpu_resources(window, cx);
        drop(removed_tab);
        kantor_mem::release_free_memory_soon(Duration::from_millis(800));
        self.active_office_tab = match self.active_office_tab {
            _ if self.office_tabs.is_empty() => None,
            Some(active) if active > idx => Some(active - 1),
            Some(active) if active == idx => Some(idx.min(self.office_tabs.len() - 1)),
            other => other,
        };
        if self.right_surface == RightPaneSurface::Office && self.office_tabs.is_empty() {
            self.right_surface = self
                .code_tab_order
                .first()
                .cloned()
                .map(RightPaneSurface::CodeFile)
                .unwrap_or_else(|| self.remaining_dock_surface());
        }
        if removed_active && let Some(active) = self.active_office_tab {
            self.office_tabs[active].focus(window, cx);
        }
        if !self.office_tabs.iter().any(|t| t.is_demo) {
            self.coedit_panel_open = false;
        }
        cx.notify();
    }

    pub fn save_active_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        let Some(tab) = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .cloned()
        else {
            return;
        };
        if tab.is_demo {
            self.notify_warning("示例文档仅供演练，不会保存", cx);
            return;
        }
        if tab.needs_save_as(cx) {
            self.prompt_save_as_active_document(window, cx);
            return;
        }
        match tab.save_in_place_from_ui(window, cx) {
            Ok(_) => {
                let doc_key = clean_display_doc_name(&tab.doc_name(cx));
                let _ = self
                    .fence_ledger
                    .bump_human_edit(&doc_key, &format!("saved@{}", now_epoch_ms()));
                self.fence_ledger.save(&self.config.docs_dir);
                self.notify_toast(format!("{} {doc_key}", self.ui_locale.pick("已保存", "Saved")), cx);
            }
            Err(err) => self.notify_warning(format!("没有保存成功：{err:#}"), cx),
        }
    }

    /// Native system Save-As dialog (`cx.prompt_for_new_path`) for untitled or existing documents.
    pub(crate) fn prompt_save_as_active_document(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        let Some(idx) = self.active_office_tab else {
            return;
        };
        let Some(tab) = self.office_tabs.get(idx).cloned() else {
            return;
        };
        if tab.is_demo {
            self.notify_warning("示例文档仅供演练，不会保存", cx);
            return;
        }
        let tab_id = tab.id;
        let dir = tab
            .path(cx)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.config.workspace_dir.clone());
        let suggested = tab.default_save_filename(cx);
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match tab.save_copy_to(&dest, window, cx) {
                    Ok(_) => {
                        let name = dest
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if let Some(pos) = this.office_tabs.iter().position(|t| t.id == tab_id)
                            && let Ok(fresh) =
                                OfficeTab::open_file(tab_id, dest, false, None, window, cx)
                        {
                            this.office_tabs[pos] = fresh;
                            this.active_office_tab = Some(pos);
                        }
                        this.notify_toast(format!("已另存为 {name}"), cx);
                    }
                    Err(err) => this.notify_warning(format!("没有保存成功：{err:#}"), cx),
                }
            });
        })
        .detach();
    }

    /// Save an automatic `.saved.<ext>` sibling copy alongside the original document.
    pub(crate) fn save_copy_of_active_document(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        let Some(idx) = self.active_office_tab else {
            return;
        };
        let Some(tab) = self.office_tabs.get(idx).cloned() else {
            return;
        };
        if tab.is_demo {
            self.notify_warning("示例文档仅供演练，不会保存", cx);
            return;
        }
        let target_path = tab.path(cx).unwrap_or_else(|| {
            let ext = tab.kind.default_extension();
            self.config
                .docs_dir
                .join(format!("untitled_{}.{ext}", tab.id))
        });
        let copy_dest = build_saved_copy_path(&target_path, &self.config.docs_dir);
        match tab.save_copy_to(&copy_dest, window, cx) {
            Ok(_) => {
                let name = copy_dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let removed_tab = self.office_tabs.remove(idx);
                removed_tab.release_gpu_resources(window, cx);
                drop(removed_tab);
                kantor_mem::release_free_memory_soon(Duration::from_millis(800));
                self.active_office_tab = None;
                self.open_office_file_tab(copy_dest, false, None, window, cx);
                self.notify_toast(format!("已保存副本 {name}"), cx);
            }
            Err(err) => self.notify_warning(format!("没有保存成功：{err:#}"), cx),
        }
    }

    pub fn bind_active_selection_to_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        let Some(tab) = self
            .active_office_tab
            .and_then(|idx| self.office_tabs.get(idx))
        else {
            return;
        };
        self.pinned_target = Some(tab.capture_selection(cx));
        self.reveal_chat_composer(window, cx);
    }

    pub fn jump_to_selection_target(
        &mut self,
        target: &SelectionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_split_visible(window, cx);
        if let SelectionLocator::CodeLines { rel_path, .. } = &target.locator {
            self.open_workspace_code_tab(rel_path.clone(), cx);
            return;
        }
        if let SelectionLocator::WebElement { url, selector, .. } = &target.locator {
            self.highlight_selector_in_browser(url, selector, window, cx);
            return;
        }
        let find_tab = |this: &Self, cx: &App| {
            this.office_tabs.iter().position(|tab| tab.matches_target(target, cx))
        };
        let idx = match find_tab(self, cx) {
            Some(idx) => idx,
            None => {
                let Some(path) = target.file_path.as_ref() else {
                    self.notify_warning("这份文档所在的标签页已关闭", cx);
                    return;
                };
                if !path.is_file() || OfficeKind::for_path(path) != Some(target.kind) {
                    self.notify_warning("这份文档已经不在原来的位置了", cx);
                    return;
                }
                self.open_office_file_tab(path.clone(), false, None, window, cx);
                // A failed open may leave a different tab active.
                let Some(idx) = find_tab(self, cx) else { return };
                idx
            }
        };
        self.activate_office_tab(idx, window, cx);
        self.office_tabs[idx].reveal_locator(&target.locator, window, cx);
    }

    pub(crate) fn open_quick_edit_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_overlays(cx);
        self.populate_quick_edit_dialog(window, cx);
        self.quick_edit_dialog
            .update(cx, |d, cx| d.set_open(true, window, cx));
    }

    pub(crate) fn populate_quick_edit_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .cloned()
        else {
            return;
        };
        let sel = tab.capture_selection(cx);
        let (content, place) = match &sel.locator {
            SelectionLocator::WordParagraph { start_para, .. } => {
                // This dialog replaces one whole paragraph at the specified number.
                let OfficeEditorView::Word(view) = &tab.view else { return };
                let paragraph = view.read(cx).agent_read(|doc, _| clean_doc_para_text(doc, *start_para));
                (paragraph, (start_para + 1).to_string())
            }
            SelectionLocator::ExcelRange {
                active_cell,
                raw_input,
                computed_value,
                ..
            } => {
                let initial = if !raw_input.is_empty() {
                    raw_input.clone()
                } else {
                    computed_value.clone()
                };
                (initial, active_cell.clone())
            }
            SelectionLocator::PptObject { bounds_cm, .. } => (
                sel.excerpt.clone(),
                bounds_cm
                    .map(|(x, y, _, _)| format!("{x:.2},{y:.2}"))
                    .unwrap_or_else(|| "2.00,3.00".into()),
            ),
            SelectionLocator::PdfPage { page_index, .. } => {
                (sel.excerpt.clone(), format!("{}", page_index + 1))
            }
            SelectionLocator::MarkdownSection {
                start_line,
                end_line,
                ..
            } => (
                sel.excerpt.clone(),
                format!("{start_line}-{end_line}"),
            ),
            SelectionLocator::CodeLines { start_line, .. } => {
                (sel.excerpt.clone(), format!("{start_line}"))
            }
            SelectionLocator::WebElement { selector, .. } => {
                (sel.excerpt.clone(), selector.clone())
            }
        };
        self.quick_edit_primary
            .update(cx, |inp, cx| inp.set_value(content, window, cx));
        self.quick_edit_secondary
            .update(cx, |inp, cx| inp.set_value(place, window, cx));
    }

    fn apply_quick_edit_from_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .cloned()
        else {
            return;
        };
        let primary = self.quick_edit_primary.read(cx).value(cx).to_owned();
        let secondary = self.quick_edit_secondary.read(cx).value(cx).trim().to_owned();
        let sel = tab.capture_selection(cx);

        let outcome = match &sel.locator {
            SelectionLocator::WordParagraph { start_para, .. } => {
                let idx = secondary
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .unwrap_or(*start_para);
                tab.replace_word_paragraph(idx, &primary, window, cx)
                    .map(|()| format!("已修改第 {} 段", idx + 1))
            }
            SelectionLocator::ExcelRange {
                sheet_index,
                active_cell,
                ..
            } => {
                let cell = if secondary.is_empty() {
                    active_cell.as_str()
                } else {
                    secondary.as_str()
                };
                tab.write_excel_cell(*sheet_index, cell, &primary, window, cx)
                    .map(|shown| format!("{cell} 现在是 {shown}"))
            }
            SelectionLocator::PptObject {
                slide_index,
                shape_id,
                ..
            } => {
                let Some(sid) = *shape_id else {
                    self.notify_warning("这一页没有可以修改的对象", cx);
                    return;
                };
                let parsed_xy = secondary.split_once(',').and_then(|(xs, ys)| {
                    Some((xs.trim().parse::<f64>().ok()?, ys.trim().parse::<f64>().ok()?))
                });
                let new_txt = (!primary.is_empty()).then_some(primary.as_str());
                tab.update_ppt_shape(*slide_index, sid, new_txt, parsed_xy, window, cx)
                    .map(|()| format!("已修改第 {} 页的对象", slide_index + 1))
            }
            SelectionLocator::PdfPage { .. } => {
                let page = secondary
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .unwrap_or(0);
                tab.reveal_locator(
                    &SelectionLocator::PdfPage {
                        page_index: page,
                        total_pages: 1,
                    },
                    window,
                    cx,
                );
                Ok(format!("已跳转至 PDF 第 {} 页", page + 1))
            }
            SelectionLocator::MarkdownSection {
                start_line,
                end_line,
                ..
            } => {
                let (s_line, e_line) = secondary
                    .split_once('-')
                    .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))
                    .or_else(|| secondary.parse::<usize>().ok().map(|n| (n, n)))
                    .unwrap_or((*start_line, *end_line));
                tab.replace_markdown_lines(s_line, e_line, &primary, window, cx)
                    .map(|()| format!("已修改 Markdown 第 {s_line}–{e_line} 行"))
            }
            SelectionLocator::CodeLines { .. } => Ok("代码文件请在聊天或终端中修改".into()),
            SelectionLocator::WebElement { .. } => Ok("网页元素请在对话中直接描述修改要求".into()),
        };

        match outcome {
            Ok(msg) => self.notify_toast(msg, cx),
            Err(err) => self.notify_warning(format!("没有改成：{err:#}"), cx),
        }
    }

    pub fn select_excel_cell_on_active_tab(
        &mut self,
        cell_a1: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self
            .active_office_tab
            .and_then(|i| self.office_tabs.get(i))
            .cloned()
        {
            tab.reveal_locator(
                &SelectionLocator::ExcelRange {
                    sheet_index: 0,
                    sheet_name: String::new(),
                    range: cell_a1.to_owned(),
                    active_cell: cell_a1.to_owned(),
                    raw_input: String::new(),
                    computed_value: String::new(),
                },
                window,
                cx,
            );
            cx.notify();
        }
    }

    // ── Co-editing sample (temporary sample documents only) ─────────────────

    pub fn enter_coedit_demo_workshop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.main_stage_view = MainStageView::Conversation;
        self.ensure_split_visible(window, cx);
        let demo_dir = self.coedit_demo_dir.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("kar_desktop_coedit_demo_{}", std::process::id()))
        });
        match materialize_coedit_demo_files(&demo_dir) {
            Ok((word_p, excel_p, ppt_p)) => {
                self.coedit_demo_dir = Some(demo_dir);
                for (path, scenario) in [
                    (word_p, ScenarioKey::WordSameParagraph),
                    (excel_p, ScenarioKey::ExcelSameCellConflict),
                    (ppt_p, ScenarioKey::PptMoveAndText),
                ] {
                    self.open_office_file_tab(path, true, Some(scenario.as_str()), window, cx);
                }
                for sc in [
                    ScenarioKey::WordSameParagraph,
                    ScenarioKey::ExcelSameCellConflict,
                    ScenarioKey::PptMoveAndText,
                ] {
                    if let Some(tab) = self
                        .office_tabs
                        .iter()
                        .find(|t| t.demo_scenario_key == Some(sc.as_str()))
                    {
                        let base_rev = tab.revision(cx).unwrap_or(1);
                        let shape_id = match (&tab.view, sc) {
                            (OfficeEditorView::Ppt(e), ScenarioKey::PptMoveAndText) => e
                                .read(cx)
                                .agent_read(|p, _| p.slide(0).shapes.first().map(|s| s.id)),
                            _ => None,
                        };
                        self.coedit_engine.reset_scenario(sc, base_rev, shape_id);
                    }
                }
                self.coedit_dismiss_morph
                    .update(cx, |m, cx| m.restore(cx));
                self.coedit_panel_open = true;
                self.switch_coedit_scenario(self.active_coedit_scenario, window, cx);
                self.coedit_feedback = None;
            }
            Err(err) => self.notify_warning(format!("示例文档没有准备好：{err:#}"), cx),
        }
        cx.notify();
    }

    pub fn switch_coedit_scenario(
        &mut self,
        scenario: ScenarioKey,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_coedit_scenario = scenario;
        self.coedit_segmented
            .update(cx, |seg, cx| seg.sync_value(scenario.as_str(), cx));
        if let Some(idx) = self
            .office_tabs
            .iter()
            .position(|t| t.demo_scenario_key == Some(scenario.as_str()))
        {
            self.active_office_tab = Some(idx);
        }
        self.coedit_panel_open = true;
        self.coedit_feedback = None;
        cx.notify();
    }

    pub(crate) fn read_live_coedit_state(
        &self,
        scenario: ScenarioKey,
        cx: &App,
    ) -> Option<LiveTargetState> {
        let tab = self
            .office_tabs
            .iter()
            .find(|t| t.demo_scenario_key == Some(scenario.as_str()))?;
        let revision = tab.revision(cx).unwrap_or(1);
        match (&tab.view, scenario) {
            (OfficeEditorView::Word(e), ScenarioKey::WordSameParagraph) => {
                let text = e.read(cx).agent_read(|doc, _| {
                    if doc.len() > 1 {
                        clean_doc_para_text(doc, 1)
                    } else {
                        String::new()
                    }
                });
                Some(LiveTargetState {
                    scenario,
                    revision,
                    current_value: text,
                    current_aux: String::new(),
                    target_exists: true,
                    ppt_xy_cm: None,
                })
            }
            (OfficeEditorView::Excel(e), ScenarioKey::ExcelSameCellConflict) => {
                if e.read(cx).is_busy() {
                    return None;
                }
                let (b3_val, b4_total) = e.read(cx).agent_read(cx, |book, _| {
                    (book.display_value(0, 2, 1), book.display_value(0, 3, 1))
                });
                Some(LiveTargetState {
                    scenario,
                    revision,
                    current_value: b3_val,
                    current_aux: format!("合计 B4 = {b4_total}"),
                    target_exists: true,
                    ppt_xy_cm: None,
                })
            }
            (OfficeEditorView::Ppt(e), ScenarioKey::PptMoveAndText) => {
                let target_id = self.coedit_ppt_shape_id();
                let (exists, txt, xy) = e.read(cx).agent_read(|pres, _| {
                    if let Some(ix) = pres.shape_index(0, target_id) {
                        let s = &pres.slide(0).shapes[ix];
                        let t = s
                            .text
                            .as_ref()
                            .map(|t| t.plain_text())
                            .unwrap_or_default();
                        let xfrm = s.xfrm.or_else(|| pres.placed((0, ix)).map(|p| p.xfrm));
                        let coords = xfrm.map(|x| (x.x as f64 / 360_000.0, x.y as f64 / 360_000.0));
                        (true, t, coords)
                    } else {
                        (false, String::new(), None)
                    }
                });
                Some(LiveTargetState {
                    scenario,
                    revision,
                    current_value: txt,
                    current_aux: String::new(),
                    target_exists: exists,
                    ppt_xy_cm: xy,
                })
            }
            _ => None,
        }
    }

    fn coedit_ppt_shape_id(&self) -> u32 {
        self.coedit_engine
            .proposals()
            .iter()
            .find(|p| p.scenario == ScenarioKey::PptMoveAndText)
            .and_then(|p| p.target_shape_id)
            .unwrap_or(2)
    }

    pub fn trigger_coedit_human_step(
        &mut self,
        step: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sc = self.active_coedit_scenario;
        let Some(tab) = self
            .office_tabs
            .iter()
            .find(|t| t.demo_scenario_key == Some(sc.as_str()))
            .cloned()
        else {
            return;
        };

        if let Some(live_before) = self.read_live_coedit_state(sc, cx) {
            let _ = self.coedit_engine.sync_live_state(&live_before);
        }

        let res = match step {
            "word_human_date" => tab.replace_word_paragraph(
                1,
                "发布排期：日期 2026-12-01，负责人：待定，状态：评审中",
                window,
                cx,
            ),
            "word_mid_conflict_edit" => tab.replace_word_paragraph(
                1,
                "发布排期：日期 2026-12-08，负责人：待定，状态：加急评审",
                window,
                cx,
            ),
            "excel_human_b3" => tab
                .write_excel_cell(0, "B3", "135000", window, cx)
                .map(|_| ()),
            "excel_mid_conflict_edit" => tab
                .write_excel_cell(0, "B3", "139000", window, cx)
                .map(|_| ()),
            "ppt_human_move" => {
                let sid = self.coedit_ppt_shape_id();
                tab.update_ppt_shape(0, sid, None, Some((6.50, 4.80)), window, cx)
            }
            "ppt_mid_conflict_move" => {
                let sid = self.coedit_ppt_shape_id();
                tab.update_ppt_shape(0, sid, None, Some((8.20, 5.40)), window, cx)
            }
            "ppt_human_delete" => {
                self.coedit_dismiss_morph
                    .update(cx, |m, cx| m.restore(cx));
                let sid = self.coedit_ppt_shape_id();
                tab.delete_ppt_shape(0, sid, window, cx)
            }
            "reset_all" => {
                if let Some(dir) = self.coedit_demo_dir.take() {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                for demo_tab in self.office_tabs.iter().filter(|t| t.is_demo) {
                    demo_tab.release_gpu_resources(window, cx);
                }
                self.office_tabs.retain(|t| !t.is_demo);
                kantor_mem::release_free_memory_soon(Duration::from_millis(800));
                self.active_office_tab = self.office_tabs.len().checked_sub(1);
                self.enter_coedit_demo_workshop(window, cx);
                return;
            }
            _ => Ok(()),
        };

        if let Err(err) = res {
            self.coedit_feedback = Some(format!("这一步没有执行：{err:#}"));
        } else if let Some(live_after) = self.read_live_coedit_state(sc, cx) {
            let _ = self.coedit_engine.sync_live_state(&live_after);
        }
        cx.notify();
    }

    pub fn submit_coedit_choice(
        &mut self,
        op_id: Uuid,
        choice: UserResolutionChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sc = self.active_coedit_scenario;
        let Some(live) = self.read_live_coedit_state(sc, cx) else {
            return;
        };
        let Some(tab) = self
            .office_tabs
            .iter()
            .find(|t| t.demo_scenario_key == Some(sc.as_str()))
            .cloned()
        else {
            return;
        };

        match self.coedit_engine.submit_decision(op_id, choice, &live) {
            Ok(SubmissionOutcome::NeedsReconfirm { latest_value, .. }) => {
                self.coedit_feedback = Some(format!(
                    "你处理的时候文档又变了，现在是“{latest_value}”。请先确认最新内容。"
                ));
            }
            Ok(SubmissionOutcome::Accepted { proposal, mutation }) => {
                let applied = match mutation {
                    DemoEditorMutation::None => Ok(()),
                    DemoEditorMutation::ReplaceWordParagraph { para_idx, text } => {
                        tab.replace_word_paragraph(para_idx, &text, window, cx)
                    }
                    DemoEditorMutation::WriteExcelCell {
                        sheet,
                        cell_a1,
                        value,
                    } => tab
                        .write_excel_cell(sheet, &cell_a1, &value, window, cx)
                        .map(|_| ()),
                    DemoEditorMutation::UpdatePptShape {
                        slide,
                        shape_id,
                        text,
                        xy_cm,
                    } => tab.update_ppt_shape(slide, shape_id, text.as_deref(), xy_cm, window, cx),
                };
                self.coedit_feedback = match applied {
                    Ok(()) => proposal.resolution_result,
                    Err(err) => Some(format!("没有应用成功：{err:#}")),
                };
            }
            Err(err) => {
                self.coedit_feedback = Some(format!("没有提交成功：{err:#}"));
            }
        }
        cx.notify();
    }

    // ── Keyboard ────────────────────────────────────────────────────────────

    fn handle_global_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.any_dialog_open(cx) {
            return;
        }
        let is_modal_input_composing = |ed: &Option<Entity<kui::primitives::editor::Editor>>, cx: &App| {
            ed.as_ref().is_some_and(|e| e.read(cx).is_composing())
        };
        if self.ide_surface.goto_line_open {
            if ev.keystroke.key == "escape"
                && !is_modal_input_composing(&self.ide_surface.goto_line_input, cx)
            {
                self.close_ide_goto_line(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.ide_surface.explorer.form.is_some() {
            if ev.keystroke.key == "escape"
                && !is_modal_input_composing(&self.ide_surface.explorer.input, cx)
            {
                self.close_ide_create_entry(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.ide_surface.rename.is_open() {
            if ev.keystroke.key == "escape" && !self.ide_surface.rename.is_composing(cx) {
                self.close_symbol_rename(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.workspace_symbol_modal_open {
            if ev.keystroke.key == "escape"
                && !is_modal_input_composing(&self.workspace_symbol_editor, cx)
            {
                self.close_workspace_symbols_modal(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.macro_expansion_modal.is_some() {
            if ev.keystroke.key == "escape" {
                self.close_macro_expansion_modal(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.change_sig_open {
            let composing = is_modal_input_composing(&self.change_sig_name_input, cx)
                || is_modal_input_composing(&self.change_sig_params_input, cx);
            if ev.keystroke.key == "escape" && !composing {
                self.close_change_signature_modal(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        // When the interactive PTY terminal owns focus, pure Ctrl chords (Ctrl+Q, Ctrl+K, Ctrl+N,
        // Ctrl+J, Ctrl+W, etc.) belong to the shell/TUI, never to desktop app shortcuts.
        if self.pty_focus.is_focused(window)
            && ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.platform
        {
            return;
        }
        let cmd = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;
        let key = ev.keystroke.key.as_str();
        if key == "escape" && self.open_menu.is_some() {
            self.close_menu(cx);
            cx.stop_propagation();
            return;
        }
        if self.settings_open
            || self.handoff_sheet_open
            || self.side_question_open
            || self.github_issue_sheet.open
        {
            let modal_composing = (self.github_issue_sheet.open
                && (self
                    .github_issue_sheet
                    .title_input
                    .read(cx)
                    .editor()
                    .read(cx)
                    .is_composing()
                    || self.github_issue_sheet.body_editor.read(cx).is_composing()
                    || self
                        .github_issue_sheet
                        .repo_input
                        .read(cx)
                        .editor()
                        .read(cx)
                        .is_composing()))
                || (self.side_question_open
                    && self
                        .side_question_input
                        .read(cx)
                        .editor()
                        .read(cx)
                        .is_composing())
                || (self.settings_open
                    && self
                        .remote_connect_code_input
                        .read(cx)
                        .editor()
                        .read(cx)
                        .is_composing());
            if key == "escape" && modal_composing {
                return;
            }
            if key == "escape" && self.settings_open && self.recording_keybinding_cmd.take().is_some() {
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if key == "escape" && self.open_menu.take().is_some() {
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if key == "escape" || (cmd && key == ",") {
                self.close_all_overlays(cx);
                cx.stop_propagation();
            } else if cmd && key == "k" {
                self.toggle_command_palette(window, cx);
                cx.stop_propagation();
            } else if self.github_issue_sheet.open && cmd && key == "enter" {
                self.submit_github_issue_now(false, cx);
                cx.stop_propagation();
            }
            return;
        }

        if self.command_palette_open {
            if !cmd && key == "escape" && !self.cmd_query_editor.read(cx).is_composing() {
                self.close_command_palette(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.ide_active() && self.signature_help.is_some() && !cmd && key == "escape" {
            self.dismiss_signature_help(cx);
            cx.stop_propagation();
            return;
        }
        if self.ide_active() && !cmd && key == "escape" && self.collapse_multi_cursors_active_source(cx) {
            cx.stop_propagation();
            return;
        }

        // In IDE mode, route through the active IDE keymap plugin (default: IntelliJ IDEA)
        // while keeping `⌘Q` quit safety intact.
        if self.ide_active() {
            let ks = &ev.keystroke;
            if !(cmd && key.eq_ignore_ascii_case("q") && !shift && !ks.modifiers.alt) {
                if self.handle_ide_keystroke(ev, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
                return;
            }
        }

        // Codex-style `Shift+Tab` to toggle Plan Mode in Conversation view.
        if !self.ide_active()
            && key == "tab"
            && shift
            && !cmd
            && !ev.keystroke.modifiers.alt
            && !ev.is_held
            && self.open_menu.is_none()
            && !self.command_palette_open
            && !self.chat_search_open
            && self.main_stage_view == MainStageView::Conversation
            && self.can_toggle_plan_mode()
        {
            self.toggle_plan_mode(window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }

        if key == "f6" && !cmd && !shift && !ev.keystroke.modifiers.alt
            && !ev.is_held && !self.command_palette_open
        {
            self.build_selected_workspace(cx);
            cx.stop_propagation();
            return;
        }
        if !cmd && !ev.keystroke.modifiers.alt && !ev.is_held && !self.command_palette_open
            && self.handle_debug_key(key, shift, cx)
        {
            cx.stop_propagation();
            return;
        }

        // Codex-style follow-up suggestion: pressing Enter or Tab when the composer is empty
        // materializes the muted ghost suggestion into real editable text in the composer.
        if !cmd
            && !shift
            && !ev.keystroke.modifiers.alt
            && matches!(key, "enter" | "tab")
            && self.open_menu.is_none()
            && !self.command_palette_open
            && !self.chat_search_open
            && self.main_stage_view == MainStageView::Conversation
            && self.focus_handle.is_focused(window)
            && self.accept_followup_suggestion(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }

        // Custom & built-in dynamic keybindings (`prefs.matches_command`) + `⌘Q` quit safety
        let ks = &ev.keystroke;
        if cmd && key.eq_ignore_ascii_case("q") && !shift && !ks.modifiers.alt {
            match self.prefs.quit_shortcut_mode {
                crate::prefs::QuitShortcutMode::Immediate => {
                    if self.confirm_close_source_workbench(true, window, cx) {
                        cx.quit();
                    }
                    return;
                }
                crate::prefs::QuitShortcutMode::PressTwice => {
                    if self
                        .quit_pending_since
                        .is_some_and(|t| t.elapsed().as_secs_f32() < 2.2)
                    {
                        if self.confirm_close_source_workbench(true, window, cx) {
                            cx.quit();
                        }
                    } else {
                        self.quit_pending_since = Some(Instant::now());
                        self.notify_toast(
                            self.ui_locale
                                .pick("再按一次 ⌘Q 退出 Kwork", "Press ⌘Q again to quit"),
                            cx,
                        );
                    }
                    cx.stop_propagation();
                    return;
                }
                crate::prefs::QuitShortcutMode::Hold => {
                    if self
                        .quit_pending_since
                        .is_some_and(|t| t.elapsed().as_millis() >= 650 && t.elapsed().as_secs_f32() < 3.5)
                    {
                        if self.confirm_close_source_workbench(true, window, cx) {
                            cx.quit();
                        }
                    } else if self.quit_pending_since.is_none_or(|t| t.elapsed().as_secs_f32() >= 3.5) {
                        self.quit_pending_since = Some(Instant::now());
                        self.notify_toast(
                            self.ui_locale
                                .pick("继续按住 ⌘Q 退出应用…", "Keep holding ⌘Q to quit…"),
                            cx,
                        );
                    }
                    cx.stop_propagation();
                    return;
                }
            }
        }

        if self.ide_active() {
            return;
        }

        let matched_cmd = crate::prefs::KEYBINDING_COMMANDS
            .iter()
            .find(|def| self.prefs.matches_command(def.id, ks))
            .map(|def| def.id);
        if let Some(cid) = matched_cmd {
            let mut dispatched = true;
            match cid {
                "app.command_palette" => self.toggle_command_palette(window, cx),
                "app.settings" => self.toggle_settings(self.active_settings_tab, cx),
                "theme.toggle" => {
                    let next = if self.theme_mode == ThemeMode::Dark {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    };
                    self.select_appearance(next, cx);
                }
                "locale.toggle" => self.toggle_ui_locale(window, cx),
                "chat.new" => self.start_new_chat(window, cx),
                "chat.find"
                    if self.main_stage_view == MainStageView::Conversation
                        && self.right_surface == RightPaneSurface::Browser
                        && self.layout_mode != WorkspaceLayoutMode::ChatFocus
                        && !self.composer_editor.read(cx).focus.is_focused(window)
                        && !self.chat_search_open
                        && self
                            .browser
                            .active_tab()
                            .is_some_and(|t| !t.url.is_empty() && t.webview.is_some()) =>
                {
                    self.open_browser_find_bar(window, cx);
                }
                "chat.find" if self.main_stage_view == MainStageView::Conversation
                    && (self.layout_mode == WorkspaceLayoutMode::ChatFocus
                        || self.focus_handle.contains_focused(window, cx)) =>
                {
                    self.chat_search_open = !self.chat_search_open;
                    cx.notify();
                }
                "chat.handoff" => self.toggle_handoff_sheet(cx),
                "chat.side_question" => self.toggle_side_question_sheet(cx),
                "app.github_issue" => self.toggle_github_issue_sheet(window, cx),
                "chat.voice_dictate" => {
                    if !ev.is_held {
                        if self.prefs.voice_dictation_mode == crate::prefs::DictationTriggerMode::Hold {
                            if self.active_voice_rec.is_none() {
                                self.held_voice_key = Some(key.to_owned());
                                self.toggle_voice_dictation(window, cx);
                                if self.active_voice_rec.is_none() {self.held_voice_key=None;}
                            }
                        } else {
                            self.toggle_voice_dictation(window, cx);
                        }
                    }
                },
                "chat.compact" => self.bridge.send(KarCommand::CompactChat),
                "view.toggle_sidebar" => self.toggle_sidebar(cx),
                "view.toggle_terminal" => self.toggle_bottom_terminal(cx),
                "view.toggle_right_dock" => self.toggle_document_pane(cx),
                "view.open_agent_space" => {
                    self.open_agent_space_stage(cx);
                }
                "view.open_inbox" => self.open_tasks_inbox_stage(cx),
                "view.open_gallery" => self.open_office_gallery_stage(cx),
                "view.open_browser" => self.open_browser_dock_tab(cx),
                "view.open_git" => self.open_git_workbench_tab(cx),
                "view.open_prs" => {
                    self.git_sub_mode = GitSubMode::PullRequests;
                    self.open_git_workbench_tab(cx);
                }
                "view.open_issues" => {
                    self.git_sub_mode = GitSubMode::Issues;
                    self.open_git_workbench_tab(cx);
                }
                "view.open_files" => self.open_files_dock_tab(cx),
                "office.save" if self.active_source_path().is_some() => {
                    if let Some(path) = self.active_source_path() {
                        self.save_workspace_source(&path, cx);
                    }
                }
                "office.save"
                    if self.active_office_tab.is_some()
                        && self.right_surface == RightPaneSurface::Office
                        && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.save_active_document(window, cx);
                }
                "editor.open_external" => self.open_workspace_in_preferred_editor(None, cx),
                "settings.agents" => self.toggle_settings(SettingsTab::Agents, cx),
                "settings.usage" => self.toggle_settings(SettingsTab::Usage, cx),
                "settings.schedules" => self.toggle_settings(SettingsTab::Schedules, cx),
                "settings.keybindings" => self.toggle_settings(SettingsTab::Keybindings, cx),
                "settings.devices" => self.toggle_settings(SettingsTab::Devices, cx),
                "settings.remote" => self.toggle_settings(SettingsTab::Remote, cx),
                "settings.logs" => self.toggle_settings(SettingsTab::Logs, cx),
                _ => dispatched = false,
            }
            if dispatched {
                cx.stop_propagation();
                return;
            }
        }

        if cmd {
            let primary_only = if cfg!(target_os = "macos") {
                ev.keystroke.modifiers.platform && !ev.keystroke.modifiers.control
            } else {
                ev.keystroke.modifiers.control && !ev.keystroke.modifiers.platform
            };
            let alt = ev.keystroke.modifiers.alt;
            // Note: `⌘B` is intentionally NOT hijacked here so Word/Excel/PPT retain native Bold!
            let handled = match key.to_ascii_lowercase().as_str() {
                "k" => {
                    self.toggle_command_palette(window, cx);
                    true
                }
                "," => {
                    self.toggle_settings(self.active_settings_tab, cx);
                    true
                }
                "n" if primary_only && !shift && !alt => {
                    self.start_new_chat(window, cx);
                    true
                }
                "o" if !shift && !alt => {
                    self.pick_documents(window, cx);
                    true
                }
                "s" if self.active_source_path().is_some() => {
                    if shift {
                        self.save_all_workspace_sources(cx);
                    } else if let Some(path) = self.active_source_path() {
                        self.save_workspace_source(&path, cx);
                    }
                    true
                }
                "s" if shift
                    && self.active_office_tab.is_some()
                    && self.right_surface == RightPaneSurface::Office
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.prompt_save_as_active_document(window, cx);
                    true
                }
                "s" if self.active_office_tab.is_some()
                    && self.right_surface == RightPaneSurface::Office
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.save_active_document(window, cx);
                    true
                }
                "." | "\\" => {
                    if self.sidebar_open && self.sidebar_focus.contains_focused(window, cx) {
                        self.focus_handle.focus(window, cx);
                    }
                    self.toggle_sidebar(cx);
                    true
                }
                "j" if primary_only && !shift && !alt => {
                    self.toggle_document_pane(cx);
                    if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
                        self.composer_editor
                            .update(cx, |ed, cx| ed.focus(window, cx));
                    }
                    true
                }
                "g" if shift
                    && self.browser.find_open
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.browser_find_step(true, cx);
                    true
                }
                "g" if !shift
                    && self.browser.find_open
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.browser_find_step(false, cx);
                    true
                }
                "g" if shift => {
                    self.open_git_workbench_tab(cx);
                    true
                }
                "b" if shift => {
                    self.toggle_browser_dock_tab(cx);
                    true
                }
                "l" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.focus_browser_address_bar(window, cx);
                    true
                }
                "r" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.reload_active_browser(window, cx);
                    true
                }
                "r" if shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.hard_reload_active_browser(window, cx);
                    true
                }
                "f" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.open_browser_find_bar(window, cx);
                    true
                }
                "[" if shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.select_adjacent_browser_subtab(-1, window, cx);
                    true
                }
                "]" if shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.select_adjacent_browser_subtab(1, window, cx);
                    true
                }
                "[" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.browser_go_back(window, cx);
                    true
                }
                "]" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.browser_go_forward(window, cx);
                    true
                }
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                    if !shift
                        && self.right_surface == RightPaneSurface::Browser
                        && self.layout_mode != WorkspaceLayoutMode::ChatFocus
                        && !self.composer_editor.read(cx).focus.is_focused(window) =>
                {
                    if let Ok(num) = key.parse::<usize>() {
                        self.select_browser_subtab_by_number(num, window, cx);
                    }
                    true
                }
                "=" | "+"
                    if self.right_surface == RightPaneSurface::Browser
                        && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.adjust_browser_zoom(Some(0.15), cx);
                    true
                }
                "-" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.adjust_browser_zoom(Some(-0.15), cx);
                    true
                }
                "0" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.adjust_browser_zoom(None, cx);
                    true
                }
                "t" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
                    self.new_browser_subtab(window, cx);
                    true
                }
                "w" if !shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus =>
                {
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
                    true
                }
                "e" if shift => {
                    self.open_files_dock_tab(cx);
                    true
                }
                "t" if shift
                    && self.right_surface == RightPaneSurface::Browser
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus
                    && !self.browser.recently_closed_tabs.is_empty() =>
                {
                    let _ = self.reopen_closed_browser_tab(window, cx);
                    true
                }
                "t" if shift => {
                    self.open_terminal_dock_tab(cx);
                    true
                }
                "u" if shift => {
                    self.toggle_settings(SettingsTab::Usage, cx);
                    true
                }
                "l" if shift => {
                    self.toggle_settings(SettingsTab::Logs, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }

        if key == "escape"
            && (self.command_palette_open
                || self.settings_open
                || self.provider_sheet_open
                || self.remote_sheet_open
                || self.schedules_sheet_open
                || self.skills_sheet_open
                || self.usage_sheet_open
                || self.handoff_sheet_open
                || self.side_question_open
                || self.github_issue_sheet.open
                || self.logs_sheet_open
                || self.open_menu.is_some())
        {
            self.close_all_overlays(cx);
            cx.stop_propagation();
        } else if key == "escape" && self.chat_selection_popover.take().is_some() {
            gpui_kit::base::TextSelection::clear(window, cx);
            cx.notify();
            cx.stop_propagation();
        } else if key == "escape" && self.thread_details_open && !self.thread_details_margin_available {
            self.toggle_thread_details(cx);
            cx.stop_propagation();
        } else if key == "escape" && self.turn_review.is_some() {
            self.close_file_review(window, cx);
            cx.stop_propagation();
        }
    }

    // ── Modals (`deferred` priority 4 above toolbars & popovers) ────────────

    pub(crate) fn render_modal(
        &self,
        id: &'static str,
        open: bool,
        top: f32,
        card: AnyElement,
        on_close: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let scrim_alpha = if StudioPalette::get(cx).dark { 0.48 } else { 0.18 };
        pro_presence(id, open, 0.17, 0.12, move |amount| {
            div()
                .absolute()
                .inset_0()
                .child(
                    deferred(
                        div()
                            .id(id)
                            .size_full()
                            .bg(hsla(0., 0., 0., scrim_alpha * amount))
                            .flex()
                            .flex_col()
                            .items_center()
                            .pt(px(top + 8. * (1. - amount)))
                            .px(px(20.))
                            .when(open, |d| {
                                let weak = weak.clone();
                                d.occlude()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        move |_, window, cx| {
                                            if let Some(entity) = weak.upgrade() {
                                                entity.update(cx, |this, cx| {
                                                    on_close(this, window, cx);
                                                    cx.notify();
                                                });
                                            }
                                        },
                                    )
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_mouse_down(MouseButton::Middle, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                            })
                            .child(
                                div()
                                    .max_w_full()
                                    .opacity(amount)
                                    .when(open, |d| {
                                        d.occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_mouse_down(MouseButton::Middle, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_key_down(|ev: &KeyDownEvent, _, cx| {
                                                if ev.keystroke.key == "tab"
                                                    && !ev.keystroke.modifiers.platform
                                                    && !ev.keystroke.modifiers.control
                                                {
                                                    cx.stop_propagation();
                                                }
                                            })
                                    })
                                    .child(card),
                            ),
                    )
                    .with_priority(120),
                )
                .into_any_element()
        })
    }

    fn move_palette_selection(&mut self, forward: bool, count: usize, cx: &mut Context<Self>) {
        if count > 0 {
            self.cmd_selected_ix = if forward {
                (self.cmd_selected_ix + 1) % count
            } else {
                self.cmd_selected_ix.checked_sub(1).unwrap_or(count - 1).min(count - 1)
            };
            self.reveal_cmd_selection = true;
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn palette_option(
        id: impl Into<ElementId>,
        index: usize,
        active: bool,
        s: &StudioPalette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        // Arrow keys operate from the search field. Pointer movement changes the same
        // active option, so Enter always opens the row that is visibly highlighted.
        div()
            .id(id)
            .role(Role::ListBoxOption)
            .aria_selected(active)
            .when(active, |row| row.aria_active_descendant().bg(s.active))
            .w_full()
            .h(px(32.))
            .flex_none()
            .px(px(10.))
            .rounded(px(R_CTRL))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.cmd_selected_ix != index {
                    this.cmd_selected_ix = index;
                    cx.notify();
                }
            }))
    }

    fn render_command_palette_modal(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !kui::components::pro_chrome::pro_presence_visible(
            "kar-command-palette",
            self.command_palette_open,
            window,
            cx,
        ) {
            return div().into_any_element();
        }
        let loc = self.ui_locale;
        let viewport = window.viewport_size();
        let items = self.filtered_palette_items();
        let plugin_cmds = self.filtered_plugin_palette_commands();
        let trimmed = self.cmd_query.trim().to_owned();
        let searching = !trimmed.is_empty();
        let has_ask = searching && self.can_prompt_from_palette();
        let hit_count = if searching {
            self.global_search_hits.len().min(12)
        } else {
            0
        };
        let total = items.len() + plugin_cmds.len() + hit_count + usize::from(has_ask);
        let selected = if total > 0 {
            self.cmd_selected_ix.min(total - 1)
        } else {
            0
        };

        let mut list = div()
            .id("kar-cmd-palette-scroll")
            .role(Role::ListBox)
            .aria_label(loc.pick("命令结果", "Command results"))
            .track_scroll(&self.cmd_scroll)
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .px(px(8.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(1.));
        let mut selected_child = selected;
        let mut current_section = "";
        for (ix, item) in items.iter().enumerate() {
            if item.section != current_section {
                current_section = item.section;
                if ix <= selected {
                    selected_child += 1;
                }
                list = list.child(
                    div()
                        .px(px(10.))
                        .flex_none()
                        .pt(px(if ix == 0 { 2. } else { 10. }))
                        .pb(px(4.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(match item.section {
                            "对话" => loc.pick("对话", "Threads"),
                            "工作区侧栏" | "工作区" => loc.pick("工作区", "Workspace"),
                            "代码" => loc.pick("代码", "Code"),
                            "视图" => loc.pick("视图", "View"),
                            "系统与设置" => loc.pick("设置", "Settings"),
                            "文档" => loc.pick("文档", "Documents"),
                            "智能体与共享" => loc.pick("共享", "Sharing"),
                            _ => loc.pick("示例", "Examples"),
                        }),
                );
            }
            let cmd_id = item.id;
            let active = ix == selected;
            list = list.child(
                Self::palette_option(("cmd-palette-item", ix), ix, active, s, cx)
                    .child(pro_icon(
                        item.icon,
                        ICON_SM,
                        if active { s.ink } else { s.muted },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_UI))
                            .line_height(s.line_height(LH_UI))
                            .text_color(if active { s.ink } else { s.text })
                            .child(loc.pick(item.label, item.label_en)),
                    )
                    .when(!item.shortcut.is_empty(), |row| {
                        row.child(render_kbd(item.shortcut, s))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.accept_command_palette(window, cx);
                        this.execute_command_id(cmd_id, window, cx);
                    })),
            );
        }

        if !plugin_cmds.is_empty() {
            if selected >= items.len() {
                selected_child += 1;
            }
            list = list.child(
                div()
                    .px(px(10.))
                    .flex_none()
                    .pt(px(if items.is_empty() { 2. } else { 10. }))
                    .pb(px(4.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.muted)
                    .child(loc.pick("插件命令", "Plugin commands")),
            );
            for (p_ix, (plugin_name, cmd)) in plugin_cmds.iter().enumerate() {
                let row_ix = items.len() + p_ix;
                let active = selected == row_ix;
                let cmd_clone = cmd.clone();
                list = list.child(
                    Self::palette_option(("cmd-plugin-item", p_ix), row_ix, active, s, cx)
                        .child(pro_icon(
                            if cmd.hook_command.is_some() {
                                ProIcon::Bolt
                            } else {
                                ProIcon::Terminal
                            },
                            ICON_SM,
                            if active { s.ink } else { s.primary },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .line_height(s.line_height(LH_UI))
                                .text_color(if active { s.ink } else { s.text })
                                .child(cmd.title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(140.))
                                .truncate()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .child(plugin_name.clone()),
                        )
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.accept_command_palette(win, cx);
                            this.execute_plugin_palette_command(&cmd_clone, win, cx);
                        })),
                );
            }
        }

        let hits_base = items.len() + plugin_cmds.len();
        if searching && !self.global_search_hits.is_empty() {
            if selected >= hits_base {
                selected_child += 1;
            }
            list = list.child(
                div()
                    .px(px(10.))
                    .flex_none()
                    .pt(px(if hits_base == 0 { 2. } else { 10. }))
                    .pb(px(4.))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.muted)
                    .child(if self.ide_active() && trimmed.starts_with('#') {
                        loc.pick("工作区符号", "Workspace symbols")
                    } else if self.ide_active() {
                        loc.pick("本地文件 (模糊搜索 · 输入 # 搜符号)", "Local files (Fuzzy · # for symbols)")
                    } else {
                        loc.pick("工作区文件与历史对话命中", "Files and threads")
                    }),
            );
            for (h_ix, hit) in self.global_search_hits.iter().take(12).enumerate() {
                let hit_active = selected == hits_base + h_ix;
                match hit {
                    GlobalSearchHit::FilePath { rel_path } => {
                        let rel = rel_path.clone();
                        let label = rel.display().to_string();
                        list = list.child(
                            Self::palette_option(("cmd-hit-path", h_ix), hits_base + h_ix, hit_active, s, cx)
                                .child(pro_icon(ProIcon::PageDoc, ICON_SM, s.pro.accent_info))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.ink)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(loc.pick("打开文件", "Open file")),
                                )
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.accept_command_palette(win, cx);
                                    this.open_workspace_any_file(rel.clone(), win, cx);
                                })),
                        );
                    }
                    GlobalSearchHit::FileContent {
                        rel_path,
                        line,
                        snippet,
                    } => {
                        let rel = rel_path.clone();
                        let line = *line;
                        let title = format!("{}:{line}", rel.display());
                        let sub = snippet.clone();
                        list = list.child(
                            Self::palette_option(("cmd-hit-line", h_ix), hits_base + h_ix, hit_active, s, cx)
                                .child(pro_icon(ProIcon::Search, ICON_SM, s.muted))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.ink)
                                        .child(format!("{title}  —  {sub}")),
                                )
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.accept_command_palette(win, cx);
                                    this.open_palette_content_match(rel.clone(), line, win, cx);
                                })),
                        );
                    }
                    GlobalSearchHit::ChatMessage {
                        chat_id,
                        chat_title,
                        role_label,
                        snippet,
                    } => {
                        let cid = *chat_id;
                        let desc = format!("[{role_label}] {chat_title}: {snippet}");
                        list = list.child(
                            Self::palette_option(("cmd-hit-msg", h_ix), hits_base + h_ix, hit_active, s, cx)
                                .child(pro_icon(ProIcon::Sparkles, ICON_SM, s.pro.purple))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.ink)
                                        .child(desc),
                                )
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.accept_command_palette(win, cx);
                                    this.open_chat(cid, win, cx);
                                })),
                        );
                    }
                }
            }
        }

        if has_ask {
            let ask_ix = hits_base + hit_count;
            let active = selected == ask_ix;
            if active {
                selected_child += 1;
            }
            let q_for_send = trimmed.clone();
            list = list
                .child(
                    div()
                        .px(px(10.))
                        .flex_none()
                        .pt(px(if items.is_empty() { 2. } else { 10. }))
                        .pb(px(4.))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.muted)
                        .child(loc.pick("立即提问", "Ask in thread")),
                )
                .child(
                    Self::palette_option("cmd-palette-ask-agent", ask_ix, active, s, cx)
                        .child(pro_icon(
                            ProIcon::Sparkles,
                            ICON_SM,
                            if active { s.ink } else { s.muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .text_color(s.ink)
                                .child(format!(
                                    "{} “{trimmed}”",
                                    loc.pick("发送给智能体", "Ask the agent")
                                )),
                        )
                        .child(render_kbd("↵", s))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.accept_command_palette(window, cx);
                            this.fill_starter_prompt(&q_for_send, window, cx);
                            this.submit_composer_prompt(window, cx);
                        })),
                );
        }

        if total == 0 {
            list = list.child(
                div()
                    .p(px(12.))
                    .text_size(s.font_size(FS_UI))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "没有匹配的命令、文件或对话",
                        "No matching commands, files, or threads",
                    )),
            );
        }
        if std::mem::take(&mut self.reveal_cmd_selection) {
            self.cmd_scroll.scroll_to_item(selected_child);
        }

        let card = crate::ui_primitives::frosted_panel(&s)
            .key_context(PALETTE_KEY_CONTEXT)
            .on_action(cx.listener(move |this, _: &NextPaletteOption, _, cx| {
                if !this.cmd_query_editor.read(cx).is_composing() {
                    this.move_palette_selection(true, total, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &PreviousPaletteOption, _, cx| {
                if !this.cmd_query_editor.read(cx).is_composing() {
                    this.move_palette_selection(false, total, cx);
                }
            }))
            .w(px((f32::from(viewport.width) - 24.).min(576.)))
            .h(px((f32::from(viewport.height) * 0.85).min(420.)))
            .max_w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(52.))
                    .flex_none()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(pro_icon(ProIcon::Search, ICON_SM, s.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .child(self.cmd_query_editor.clone()),
                    ),
            )
            .child(list)
            .child(
                div()
                    .h(px(38.))
                    .flex_none()
                    .rounded_b(px(R_MODAL))
                    .px(px(14.))
                    .bg(s.stage)
                    .border_t_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(s.font_size(FS_META))
                    .line_height(s.line_height(LH_META))
                    .text_color(s.muted)
                    .child(loc.pick(
                        "↑↓  选择      ↵  执行      Esc  关闭",
                        "↑↓  Navigate      ↵  Select      Esc  Close",
                    )),
            )
            .into_any_element();

        self.render_modal(
            "kar-command-palette",
            self.command_palette_open,
            f32::from(viewport.height) * 0.1,
            card,
            |this, window, cx| this.close_command_palette(window, cx),
            cx,
        )
    }

    // ── ToWork-inspired Client Store, Interactive Briefs, Remote Link & Schedules ─

    fn sync_client_projection(
        &mut self,
        proj: &ProjectedChatState,
    ) {
        self.client_reducer.sync_background_commands(&proj.turns);

        let previous = if self.projected.chat_id == proj.chat_id {
            self.projected.turns.as_slice()
        } else {
            &[]
        };
        self.client_reducer.stream_budget.sync_tool_snapshots(
            proj.chat_id.unwrap_or_default(), previous, &proj.turns,
        );

        // Keep pending-approval tool details protected in the 64 MiB LRU cache
        let has_pending = !proj.pending_requests.is_empty();
        if !has_pending && self.tool_detail.is_none() {
            self.client_reducer.detail_cache.release_all_unlocked();
        }

    }

    fn record_immutable_turn_capture(
        &mut self,
        turn_id: Uuid,
        target: Option<&SelectionTarget>,
        _attachments: &[PathBuf],
    ) {
        let mut office_revs = BTreeMap::new();
        for (doc_name, rev) in &self.fence_ledger.revisions {
            office_revs.insert(doc_name.clone(), *rev);
        }
        let chat_id = self.current_chat_id();
        let association =
            chat_id.and_then(|cid| self.client_reducer.association_for(&cid).cloned());
        let info = self.projected.info.as_ref();
        let cap = TurnCapture {
            turn_id,
            chat_id,
            runtime_id: self.effective_runtime(),
            model: info.map_or_else(|| self.selected_model.clone(), |i| i.model.clone()),
            effort: info.map_or_else(
                || self.selected_effort().map(str::to_owned),
                |i| i.settings.effort.clone(),
            ),
            approval_pretty: TurnCapture::approval_label(
                info.map_or(self.approval_mode, |i| i.approvals),
            )
            .to_owned(),
            workspace: self.effective_workspace_dir(),
            target_selection: target.cloned(),
            approved_plan: self.current_plan_was_approved(chat_id, turn_id),
            document_revisions: office_revs,
            association,
            captured_at_ms: now_epoch_ms(),
        };
        self.client_reducer.record_turn_capture(cap);
        self.sync_host_extended_snapshot();
    }

    pub(crate) fn sync_host_extended_snapshot(&self) {
        if self.active_http_server_url.is_none() && self.remote_telemetry.listen_url.is_none() {
            return;
        }
        let chat_id = self.current_chat_id();
        let association = chat_id.and_then(|cid| self.client_reducer.association_for(&cid).cloned());
        let snap = RemoteExtendedSnapshot {
            host_name: String::new(),
            chat_id,
            association,
            briefs: self.active_briefs.iter().filter(|brief|brief.chat_id==chat_id).cloned().collect(),
            queued_inputs: None,
            turn_captures: self.client_reducer.turn_captures.iter().filter(|(_,capture)|capture.chat_id==chat_id)
                .map(|(id,capture)|(*id,capture.clone())).collect(),
            revision: 0,
        };
        self.bridge
            .send(KarCommand::SyncHostExtendedSnapshot { snapshot: snap });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_brief_for_active_chat(
        &mut self,
        id: Option<String>,
        expected_revision: Option<u64>,
        title: String,
        summary: String,
        badge: Option<String>,
        blocks: Vec<BriefBlock>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<KarBrief> {
        let now_ms = now_epoch_ms();
        let chat_id = self.current_chat_id();
        let turn_id = self.projected.turns.last().map(|t| t.id);
        let mut inv = BriefInventory {
            briefs: self.active_briefs.clone(),
        };
        let brief = inv
            .write_brief(
                id,
                expected_revision,
                chat_id,
                turn_id,
                title,
                summary,
                badge,
                blocks,
                now_ms,
            )?
            .clone();
        if let Some(cid) = chat_id {
            let _ = inv.save(&self.config.chat_dir, &cid.to_string());
        }
        self.active_briefs = inv.briefs;
        self.brief_widgets
            .viewed_revision
            .insert(brief.id.clone(), brief.latest_revision);
        self.sync_host_extended_snapshot();
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
        Ok(brief)
    }

    pub fn insert_showcase_brief(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        let sample = build_showcase_kui_brief(None);
        let snap = sample.current().clone();
        let id = format!("brief-{}", &Uuid::new_v4().to_string()[..6]);
        if let Ok(b) = self.upsert_brief_for_active_chat(
            Some(id),
            None,
            snap.title,
            snap.summary,
            snap.badge,
            snap.blocks,
            cx,
        ) {
            self.notify_toast(format!("已插入示例简报「{}」", b.current().title), cx);
        }
    }

    pub fn select_brief_revision(&mut self, rev: u64, cx: &mut Context<Self>) {
        if let Some(first) = self.active_briefs.first() {
            self.brief_widgets
                .viewed_revision
                .insert(first.id.clone(), rev);
            cx.notify();
        }
    }

    pub fn submit_brief_review(
        &mut self,
        brief_id: &str,
        rev_num: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(brief) = self.active_briefs.iter().find(|b| b.id == brief_id).cloned() else {
            return;
        };

        let Some(revision) = brief.at_revision(Some(rev_num)) else {
            return;
        };
        if brief.submitted_revisions.contains(&rev_num) || !self.access_mode.is_writable() {
            return;
        }
        let formatted = {
            let draft = self
                .brief_widgets
                .drafts
                .entry(brief_id.to_owned())
                .or_default();
            if draft.pinned_revision.is_some_and(|r| r != rev_num)
                || draft.missing_required(revision).is_some()
            {
                return;
            }
            draft.touch_revision(rev_num);
            draft.format_reply_message(&brief)
        };
        if let Some(b_mut) = self.active_briefs.iter_mut().find(|b| b.id == brief_id) {
            b_mut.submitted_revisions.insert(rev_num);
        }
        if let Some(cid) = self.current_chat_id() {
            let inv = BriefInventory {
                briefs: self.active_briefs.clone(),
            };
            let _ = inv.save(&self.config.chat_dir, &cid.to_string());
        }

        if matches!(self.access_mode, ChatAccessMode::RemoteController { .. }) {
            let req_id = Uuid::new_v4();
            self.bridge.send(KarCommand::SendPrompt {
                request_id: req_id,
                raw_user_text: formatted.clone(),
                payload: formatted,
                target: None,
                attachments: Vec::new(),
            });
            let _ = RemoteAction::SubmitBriefFeedback {
                brief_id: brief.id,
                revision: rev_num,
                formatted_reply: String::new(),
            };
        } else if self.turn_in_progress() {
            let req_id = Uuid::new_v4();
            self.bridge.send(KarCommand::SteerOrQueuePrompt {
                request_id: req_id,
                raw_user_text: formatted.clone(),
                payload: formatted,
                target: None,
                attachments: Vec::new(),
            });
        } else if matches!(self.access_mode, ChatAccessMode::NoneSelected) {
            if self.create_new_real_chat(cx) {
                self.queued_prompts.push_back(QueuedPrompt {
                    id: Uuid::new_v4(),
                    text: formatted,
                    target: None,
                    attachments: Vec::new(),
                });
            }
        } else {
            self.dispatch_prompt(formatted, None, Vec::new(), cx);
        }
        self.notify_toast(format!("已提交简报 v{rev_num} 评审结论"), cx);
        cx.notify();
    }

    pub fn start_sharing_and_issue_code(&mut self, cx: &mut Context<Self>) {
        if self.active_http_server_url.is_some() {
            self.bridge.send(KarCommand::IssuePairingCode);
        } else {
            self.start_sharing(cx);
        }
    }

    pub fn toggle_remote_sheet(&mut self, cx: &mut Context<Self>) {
        self.toggle_settings(SettingsTab::Remote, cx);
    }


    pub fn seed_guidance_demo(&mut self, cx: &mut Context<Self>) {
        let now = crate::remote_link::now_epoch_ms();
        self.projected.can_steer = true;
        self.projected.queued_inputs = vec![
            kar::chat::QueuedInput {
                needs_acknowledgement: false,
                uncertainty_acknowledged: false,
                attachments: Vec::new(),
                id: Uuid::new_v4(),
                text: "同时把 B4 单元格的年度增幅公式同步写入周会纪要第 3 段".into(),
                status: kar::chat::InputStatus::Pending,
                refusal: None,
                promotion: None,
            },
            kar::chat::QueuedInput {
                needs_acknowledgement: false,
                uncertainty_acknowledged: false,
                attachments: Vec::new(),
                id: Uuid::new_v4(),
                text: "完成后调用 kar_write_brief 输出 v3 汇总简报卡片".into(),
                status: kar::chat::InputStatus::Pending,
                refusal: None,
                promotion: None,
            },
        ];
        self.client_reducer.background_commands.insert(
            "cmd-cargo-bench-42".into(),
            crate::client_store::BackgroundedCommand {
                tool_id: "cmd-cargo-bench-42".into(),
                turn_id: Uuid::new_v4(),
                command_summary: "cargo test --workspace --test acceptance (≥30s 自动转入后台)".into(),
                started_ms: now.saturating_sub(38_000),
                promoted_ms: now.saturating_sub(8_000),
                auto_promoted_by_guidance: true,
                follow_up_requested: true,
                completed: false,
                exit_code: None,
                output_tail: "running 6 acceptance tests...".into(),
                follow_up_delivered: false,
            },
        );
        cx.notify();
    }

    pub fn submit_remote_pair_form(&mut self, cx: &mut Context<Self>) {
        if self.remote_pair_pending { return; }
        self.remote_connect_code_input
            .update(cx, |field, cx| field.set_error("", cx));
        self.remote_connect_url_input
            .update(cx, |field, cx| field.set_error("", cx));
        let url = self
            .remote_connect_url_input
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        let code = self
            .remote_connect_code_input
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        let dev = self
            .remote_device_name_input
            .read(cx)
            .value(cx)
            .trim()
            .to_owned();
        if url.is_empty() {
            self.notify_warning(
                self.ui_locale.pick(
                    "请填写主机上显示的地址。",
                    "Enter the address shown on the host.",
                ),
                cx,
            );
            return;
        }
        let digits: String = code
            .chars()
            .filter(|ch| !ch.is_whitespace() && !matches!(ch, '-' | '·'))
            .collect();
        if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_digit()) {
            self.notify_warning(
                self.ui_locale.pick(
                    "请输入主机显示的六位数字。",
                    "Enter the six digits shown on the host.",
                ),
                cx,
            );
            return;
        }
        self.remote_pair_pending = true;
        self.bridge.send(KarCommand::PairWithRemoteHost {
            url,
            code: digits,
            device_name: if dev.is_empty() {
                self.ui_locale.pick("本机", "This computer").into()
            } else {
                dev
            },
            role: self.remote_requested_role,
        });
        cx.notify();
    }

    pub fn toggle_schedules_sheet(&mut self, cx: &mut Context<Self>) {
        self.toggle_settings(SettingsTab::Schedules, cx);
    }

    pub(crate) fn ensure_schedule_workspace(&mut self) -> bool {
        let workspace = self.effective_workspace_dir();
        if self.schedule_workspace.as_ref() == Some(&workspace) {
            return false;
        }
        self.schedule_workspace = Some(workspace);
        self.schedule_registry = ScheduleRegistry::default();
        self.schedule_loaded = false;
        self.schedule_error = None;
        self.schedule_creator_open = false;
        self.schedule_save_pending = false;
        self.editing_schedule_id = None;
        self.editing_schedule_revision = None;
        self.expanded_schedule_history.clear();
        self.schedule_pending_runs.clear();
        true
    }

    pub(crate) fn toggle_schedule_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_schedule_workspace();
        self.schedule_creator_open = !self.schedule_creator_open;
        self.editing_schedule_id = None;
        self.editing_schedule_revision = None;
        self.schedule_bind_active_doc = false;
        self.schedule_draft_cadence = ScheduleCadence::DailyNineAm;
        self.schedule_title_input.update(cx, |i,cx| i.set_value("",window,cx));
        self.schedule_prompt_input.update(cx, |i,cx| i.set_value("",window,cx));
        cx.notify();
    }

    pub(crate) fn refresh_schedules(
        &mut self,
        now_ms: u64,
        show_error: bool,
        _cx: &mut Context<Self>,
    ) {
        self.ensure_schedule_workspace();
        self.schedule_refresh_ms = now_ms;
        self.bridge.send(KarCommand::Workflows {workspace:self.effective_workspace_dir(),action:workflow::Action::Refresh,report_errors:show_error});
    }

    fn poll_due_schedules(&mut self, cx: &mut Context<Self>) {
        let now_ms = now_epoch_ms();
        // Wake up any snoozed threads whose reminder time has arrived
        if !self.prefs.snoozed_chats.is_empty() {
            let before = self.prefs.snoozed_chats.len();
            self.prefs.snoozed_chats.retain(|_, wake_ms| *wake_ms > now_ms);
            if self.prefs.snoozed_chats.len() < before {
                self.save_prefs();
                self.notify_toast("已唤醒到期的「稍后提醒」对话", cx);
            }
        }
        // Sniff localhost dev ports when PTY is active without rebuilding styled terminal spans
        if let Some(ref pty) = self.active_pty {
            for port in pty.detected_ports() {
                if !self.detected_dev_ports.contains(&port) {
                    self.detected_dev_ports.push(port);
                }
            }
        }
        let viewing = self.settings_open && self.active_settings_tab == SettingsTab::Schedules;
        let interval = if viewing { 2_000 } else { 30_000 };
        if self.schedule_workspace.as_ref()!=Some(&self.effective_workspace_dir()) || now_ms.saturating_sub(self.schedule_refresh_ms) >= interval {
            self.refresh_schedules(now_ms, false, cx);
        }
    }

    pub fn save_new_schedule_from_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let title = self.schedule_title_input.read(cx).value(cx).trim().to_owned();
        let prompt = self.schedule_prompt_input.read(cx).value(cx).trim().to_owned();
        if title.is_empty() || prompt.is_empty() {
            self.notify_warning("请填写任务标题与执行指令", cx);
            return;
        }
        let template_path = if self.schedule_bind_active_doc {
            self.active_office_tab
                .and_then(|i| self.office_tabs.get(i))
                .and_then(|t| t.path(cx))
        } else {
            None
        };
        if self.ensure_schedule_workspace() || !self.schedule_creator_open || self.schedule_save_pending {return;}
        let existing = self.editing_schedule_id.as_ref()
            .and_then(|id|self.schedule_registry.tasks.iter().find(|t| &t.id==id));
        if self.editing_schedule_id.is_some() && existing.is_none() {
            self.notify_warning("此任务已被移除，请关闭编辑器。",cx);
            return;
        }
        let expected=self.editing_schedule_revision;
        let draft_id = self
            .editing_schedule_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let draft = ScheduledTask {
            id: draft_id.clone(),
            revision: expected.unwrap_or_default(), title, prompt,
            workspace: Some(self.effective_workspace_dir()), cadence:self.schedule_draft_cadence.clone(),
            enabled:existing.is_none_or(|t|t.enabled),
            runtime_id:existing.map_or_else(||self.selected_runtime.clone(),|t|t.runtime_id.clone()),
            model:existing.map_or_else(||self.selected_model.clone(),|t|t.model.clone()),
            effort:existing.map_or_else(||self.selected_effort().map(str::to_owned),|t|t.effort.clone()),
            office_template: template_path.or_else(||existing.and_then(|t|t.office_template.clone())),
            pre_script: existing.and_then(|t|t.pre_script.clone()),
            tone:existing.map_or(crate::schedules::ScheduleToneChoice::Blue,|t|t.tone),
            next_due_ms:None, history:Vec::new(), engine_read_only:false,
        };
        let detected_repo = self
            .github_issue_sheet
            .detected_workspace_repo
            .clone()
            .unwrap_or_default();
        let default_trigger_filter = match self.automation_draft_trigger {
            crate::schedules::AutomationTriggerKind::GitHubIssue => "label:agent-ready",
            crate::schedules::AutomationTriggerKind::PullRequest => "opened, synchronize",
            crate::schedules::AutomationTriggerKind::PushBranch => "branch:main",
            crate::schedules::AutomationTriggerKind::Webhook => "event:dispatch",
            crate::schedules::AutomationTriggerKind::Schedule
            | crate::schedules::AutomationTriggerKind::Manual => "",
        };
        self.automation_meta_store.upsert(
            draft_id,
            crate::schedules::AutomationMeta {
                trigger: self.automation_draft_trigger,
                governance: self.automation_draft_governance,
                outcome: self.automation_draft_outcome,
                limits: crate::schedules::AutomationWorkflowLimits {
                    max_subagents: self.automation_draft_max_subagents,
                    timeout_minutes: self.automation_draft_timeout_min,
                },
                target_repo: detected_repo,
                trigger_filter: default_trigger_filter.to_owned(),
            },
        );
        self.schedule_save_pending = true;
        self.bridge.send(KarCommand::Workflows {workspace:self.effective_workspace_dir(), action:workflow::Action::Save{task:draft,expected},report_errors:true});
        cx.notify();
    }

    pub fn toggle_schedule_enabled(&mut self, task_id: &str, _cx: &mut Context<Self>) {
        if self.ensure_schedule_workspace() {return;}
        if let Ok(id)=task_id.parse()
            && let Some(task)=self.schedule_registry.tasks.iter().find(|t|t.id==task_id) {
            self.bridge.send(KarCommand::Workflows {workspace:self.effective_workspace_dir(),action:workflow::Action::Enable{id,enabled:!task.enabled},report_errors:true});
        }
    }

    pub fn trigger_schedule_now(&mut self, task_id:&str, _window:&mut Window, cx:&mut Context<Self>) {
        if self.ensure_schedule_workspace() { return; }
        if let Ok(id)=task_id.parse() {
            let entry = self.schedule_pending_runs.entry(id).or_insert_with(||(Uuid::new_v4(), false));
            if entry.1 { return; }
            entry.1=true;
            let operation=entry.0;
            self.expanded_schedule_history.insert(task_id.to_owned());
            self.bridge.send(KarCommand::Workflows {workspace:self.effective_workspace_dir(), action:workflow::Action::Run{id,operation},report_errors:true});
            cx.notify();
        }
    }

    pub fn remove_schedule_task(&mut self, task_id:&str, _cx:&mut Context<Self>) {
        if self.ensure_schedule_workspace() {return;}
        self.automation_meta_store.remove(task_id);
        if let Ok(id)=task_id.parse() {
            self.bridge.send(KarCommand::Workflows {workspace:self.effective_workspace_dir(), action:workflow::Action::Remove{id},report_errors:true});
        }
    }

    pub fn withdraw_or_edit_queued_input(
        &mut self,
        input_id: Uuid,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.access_mode.is_writable() {
            return;
        }
        if let ChatAccessMode::RemoteController {
            url,
            peer_id,
            chat_id,
            ..
        } = &self.access_mode
        {
            if let Some(chat_id) = *chat_id {
                self.bridge.send(KarCommand::RemoteQueuedAction {
                    url: url.clone(),
                    peer_id: *peer_id,
                    chat_id,
                    input_id,
                    copy_to_draft: edit,
                });
            }
            return;
        }
        if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            let Some(index) = self
                .projected
                .queued_inputs
                .iter()
                .position(|q| q.id == input_id && q.status == kar::chat::InputStatus::Pending)
            else {
                return;
            };
            let queued = self.projected.queued_inputs.remove(index);
            if edit {
                self.prepend_composer_draft(
                    DraftLocation::Demo,
                    QueuedPrompt {
                        text: queued.text,
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                self.composer_editor
                    .update(cx, |ed, cx| ed.focus(window, cx));
            }
            cx.notify();
        } else if let Some(chat_id) = self.current_chat_id() {
            self.bridge.send(KarCommand::WithdrawQueued {
                chat_id,
                input_id,
                edit,
            });
        }
    }

    /// Resolve a live Revision-Fenced Office conflict (`FenceLedger`).
    pub fn resolve_fenced_conflict(
        &mut self,
        op_id: Uuid,
        apply_agent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conflict) = self.fence_ledger.resolve_fenced_conflict(op_id) else {
            return;
        };
        if apply_agent {
            if let Some(tab) = self
                .office_tabs
                .iter()
                .find(|t| clean_display_doc_name(&t.doc_name(cx)) == conflict.doc_key)
                .cloned()
                && let Some(ref payload) = conflict.pending_mutation
            {
                let res = match payload {
                    FenceMutationPayload::WordParagraph {
                        paragraph_1based,
                        text,
                    } => tab.replace_word_paragraph(
                        paragraph_1based.saturating_sub(1),
                        text,
                        window,
                        cx,
                    ),
                    FenceMutationPayload::ExcelCell {
                        sheet_idx,
                        cell_a1,
                        value,
                    } => tab
                        .write_excel_cell(*sheet_idx, cell_a1, value, window, cx)
                        .map(|_| ()),
                    FenceMutationPayload::PptShapeText {
                        slide_1based,
                        shape_id,
                        text,
                    } => tab.update_ppt_shape(
                        slide_1based.saturating_sub(1),
                        *shape_id,
                        Some(text.as_str()),
                        None,
                        window,
                        cx,
                    ),
                };
                if let Err(err) = res {
                    self.notify_warning(format!("应用修改失败：{err:#}"), cx);
                    return;
                }
            }
            let _ = self.fence_ledger.commit_applied(
                &conflict.doc_key,
                conflict.kind,
                conflict.operation_id,
                conflict.live_revision,
                &conflict.proposed_summary,
                now_epoch_ms(),
            );
            self.fence_ledger.save(&self.config.docs_dir);
            self.notify_toast("已确认并应用智能体提案，Revision Fence 已前推", cx);
        } else {
            self.fence_ledger.save(&self.config.docs_dir);
            self.notify_toast("已保留你的人工版本，忽略过期的智能体提案", cx);
        }
        cx.notify();
    }

    // ── Studio Hub Actions (Git, Code Tabs, Skills/MCP, Usage, Handoff, Logs) ─

    pub(crate) fn is_pane_dragging(&self) -> bool {
        self.pane_drag.is_some()
    }

    /// Synchronously set the split ratio as during live mouse divider dragging (`settle = false`).
    pub fn set_split_ratio_immediate(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let clamped = ratio.clamp(0.28, 0.72);
        self.split_ratio = clamped;
        self.layout_mode = WorkspaceLayoutMode::Split;
        self.split_anim.reset(clamped);
        self.dock_reveal.reset(1.);
        cx.notify();
    }

    /// Current X coordinate of the `Divider::Document` split boundary in window logical px.
    pub fn document_divider_x(&self, viewport_w: f32) -> f32 {
        let rail_space = if self.sidebar_open { self.sidebar_width } else { 0. };
        let usable = (viewport_w - rail_space).max(1.);
        let span = resize::chat_span((usable - SHEET_GUTTER).max(1.), self.split_ratio);
        rail_space + span.value + SHEET_GUTTER * 0.5
    }

    pub(crate) fn any_ide_modal_open(&self) -> bool {
        self.command_palette_open
            || self.settings_open
            || self.handoff_sheet_open
            || self.side_question_open
            || self.github_issue_sheet.open
            || self.workspace_symbol_modal_open
            || self.ide_surface.goto_line_open
            || self.change_sig_open
            || self.macro_expansion_modal.is_some()
            || self.ide_surface.rename.is_open()
            || self.ide_surface.explorer.form.is_some()
    }

    /// Dismiss any floating editor LSP popovers (Hover, Diagnostic, Completion, Code Action) and
    /// Signature Help so opening a modal or menu never lets editor overlays bleed over it.
    pub(crate) fn dismiss_active_editor_popovers(&mut self, cx: &mut Context<Self>) {
        self.signature_help = None;
        self.signature_help_task = None;
        for doc in self.source_documents.values() {
            doc.editor.update(cx, |ed, cx| ed.dismiss_lsp_overlays(cx));
        }
        if let Some(mirror) = self.ide_surface.split_mirror.as_ref() {
            mirror.editor.update(cx, |ed, cx| ed.dismiss_lsp_overlays(cx));
        }
    }

    pub fn close_all_overlays(&mut self, cx: &mut Context<Self>) {
        self.command_palette_open = false;
        self.settings_open = false;
        self.provider_sheet_open = false;
        self.remote_sheet_open = false;
        self.schedules_sheet_open = false;
        self.skills_sheet_open = false;
        self.usage_sheet_open = false;
        self.handoff_sheet_open = false;
        self.side_question_open = false;
        self.github_issue_sheet.open = false;
        self.logs_sheet_open = false;
        self.workspace_symbol_modal_open = false;
        self.workspace_symbol_task = None;
        self.ide_surface.goto_line_open = false;
        self.change_sig_open = false;
        self.macro_expansion_modal = None;
        self.ide_surface.rename.reset();
        self.ide_surface.explorer.form = None;
        self.recording_keybinding_cmd = None;
        self.open_menu = None;
        self.menu_cursor_anchor = None;
        self.dismiss_active_editor_popovers(cx);
        self.dismiss_browser_floating_popup();
        cx.notify();
    }

    pub fn active_or_selected_runtime_id(&self) -> &str {
        self.current_chat_info()
            .map_or(&self.selected_runtime, |info| info.runtime.as_str())
    }

    pub(crate) fn open_surface(&mut self, surface: &RightPaneSurface, cx: &mut Context<Self>) {
        match surface {
            RightPaneSurface::Browser => self.open_browser_dock_tab(cx),
            RightPaneSurface::GitWorkbench => self.open_git_workbench_tab(cx),
            RightPaneSurface::Files => self.open_files_dock_tab(cx),
            RightPaneSurface::Terminal => self.open_terminal_dock_tab(cx),
            RightPaneSurface::Office | RightPaneSurface::CodeFile(_) => {}
        }
    }

    pub(crate) fn close_surface(&mut self, surface: &RightPaneSurface, cx: &mut Context<Self>) {
        match surface {
            RightPaneSurface::Browser => {
                self.teardown_browser_on_dock_close();
                self.browser_tab_open = false;
            }
            RightPaneSurface::GitWorkbench => self.git_tab_open = false,
            RightPaneSurface::Files => self.files_tab_open = false,
            RightPaneSurface::Terminal => self.terminal_tab_open = false,
            _ => return,
        }
        if self.right_surface == *surface {
            self.right_surface = self.remaining_dock_surface();
        }
        cx.notify();
    }

    fn remaining_dock_surface(&self) -> RightPaneSurface {
        if self.browser_tab_open {
            RightPaneSurface::Browser
        } else if self.git_tab_open {
            RightPaneSurface::GitWorkbench
        } else if self.files_tab_open {
            RightPaneSurface::Files
        } else if self.terminal_tab_open {
            RightPaneSurface::Terminal
        } else if let Some(path) = self.code_tab_order.last() {
            RightPaneSurface::CodeFile(path.clone())
        } else {
            RightPaneSurface::Office
        }
    }

    pub fn open_git_workbench_tab(&mut self, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.open_ide_git_view(cx);
            return;
        }
        self.dismiss_compact_sidebar(cx);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Conversation;
        self.git_tab_open = true;
        self.right_surface = RightPaneSurface::GitWorkbench;
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
        self.bridge.send(KarCommand::RefreshGitWorkspace {
            workspace: self.effective_workspace_dir(),
        });
        cx.notify();
    }

    pub fn open_files_dock_tab(&mut self, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.open_ide_file_view(cx);
            return;
        }
        self.dismiss_compact_sidebar(cx);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Conversation;
        self.files_tab_open = true;
        self.right_surface = RightPaneSurface::Files;
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
        if self.workspace_tree.is_empty() {
            self.bridge.send(KarCommand::RefreshWorkspaceTree {
                workspace: self.effective_workspace_dir(),
                show_hidden: self.tree_show_hidden,
            });
        }
        cx.notify();
    }

    pub fn open_terminal_dock_tab(&mut self, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.show_ide_terminal(cx);
            return;
        }
        self.dismiss_compact_sidebar(cx);
        self.set_bottom_terminal_open(false, cx);
        self.close_all_overlays(cx);
        self.main_stage_view = MainStageView::Conversation;
        self.terminal_tab_open = true;
        self.right_surface = RightPaneSurface::Terminal;
        self.pty_needs_focus = true;
        if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
            self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        }
        cx.notify();
    }

    pub fn close_git_workbench_tab(&mut self, cx: &mut Context<Self>) {
        self.close_surface(&RightPaneSurface::GitWorkbench, cx);
    }

    pub fn open_workspace_code_tab(&mut self, rel_path: PathBuf, cx: &mut Context<Self>) {
        let rel_path = self.workspace_source_path(rel_path);
        let secondary_target = self.ide_active() && self.ide_surface.is_secondary_split_active();
        if self.ide_active() {
            self.ide_surface.show_changes = false;
            self.ide_surface.active_file = Some(rel_path.clone());
            self.record_ide_nav(&rel_path);
        } else {
            self.main_stage_view = MainStageView::Conversation;
        }
        if self.pending_source_navigation.as_ref().is_some_and(|location| location.path != rel_path) {
            self.pending_source_navigation = None;
        }
        if self.open_code_tabs.contains_key(&rel_path) {
            if secondary_target {
                if let Some(split) = self.ide_surface.split.as_mut() {
                    if !split.secondary_tabs.contains(&rel_path) {
                        split.secondary_tabs.push(rel_path.clone());
                    }
                    split.secondary_file = Some(rel_path);
                }
                self.refresh_code_outline(cx);
                cx.notify();
                return;
            }
            let changed = !matches!(&self.right_surface, RightPaneSurface::CodeFile(active) if active == &rel_path);
            if self.ide_active() && !self.code_tab_order.contains(&rel_path) {
                self.code_tab_order.push(rel_path.clone());
            }
            self.right_surface = RightPaneSurface::CodeFile(rel_path);
            if !self.ide_active() {
                self.main_stage_view = MainStageView::Conversation;
                if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
                    self.set_layout_mode(WorkspaceLayoutMode::Split, cx);
                }
            }
            if changed {
                self.refresh_code_outline(cx);
            }
            cx.notify();
            return;
        }
        self.request_workspace_file_read(rel_path);
        cx.notify();
    }

    pub fn open_workspace_any_file(
        &mut self,
        rel_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ide_active() {
            self.open_workspace_code_tab(rel_path, cx);
            return;
        }
        let ws = self.effective_workspace_dir();
        let abs = if rel_path.is_absolute() {
            rel_path.clone()
        } else {
            ws.join(&rel_path)
        };
        if OfficeKind::for_path(&abs).is_some() {
            self.open_office_file_tab(abs, false, None, window, cx);
        } else {
            self.open_workspace_code_tab(rel_path, cx);
        }
    }

    fn close_code_tab_now(&mut self, rel_path: &Path, cx: &mut Context<Self>) {
        self.pending_source_reads.remove(rel_path);
        self.forget_ide_session_tab(rel_path);
        self.open_code_tabs.remove(rel_path);
        self.code_tab_order.retain(|p| p != rel_path);
        self.ide_surface.prune_closed_split_path(rel_path);
        if self.right_surface == RightPaneSurface::CodeFile(rel_path.to_path_buf()) {
            if let Some(next_code) = self.code_tab_order.last().cloned() {
                self.right_surface = RightPaneSurface::CodeFile(next_code);
            } else if let Some(promoted) = self.ide_surface.promote_secondary_split_to_primary(&mut self.code_tab_order) {
                self.right_surface = RightPaneSurface::CodeFile(promoted);
            } else if !self.office_tabs.is_empty() {
                self.right_surface = RightPaneSurface::Office;
            } else {
                self.right_surface = self.remaining_dock_surface();
            }
        }
        if self.ide_active() && self.ide_surface.active_file.as_deref() == Some(rel_path) {
            self.ide_surface.active_file = if self.ide_surface.is_secondary_split_active() {
                self.ide_surface
                    .split
                    .as_ref()
                    .and_then(|s| s.secondary_file.clone())
                    .or_else(|| match &self.right_surface {
                        RightPaneSurface::CodeFile(path) => Some(path.clone()),
                        _ => None,
                    })
            } else {
                match &self.right_surface {
                    RightPaneSurface::CodeFile(path) => Some(path.clone()),
                    _ => None,
                }
            };
            self.refresh_code_outline(cx);
        }
        cx.notify();
    }

    pub fn toggle_usage_sheet(&mut self, cx: &mut Context<Self>) {
        self.toggle_settings(SettingsTab::Usage, cx);
    }

    pub fn toggle_handoff_sheet(&mut self, cx: &mut Context<Self>) {
        let next = !self.handoff_sheet_open;
        self.close_all_overlays(cx);
        self.handoff_sheet_open = next;
        if next {
            let cur = self.active_or_selected_runtime_id();
            if self.handoff_target_runtime == cur {
                self.handoff_target_runtime = if cur == "codex" {
                    "claude".into()
                } else {
                    "codex".into()
                };
            }
        }
        cx.notify();
    }

    pub fn toggle_side_question_sheet(&mut self, cx: &mut Context<Self>) {
        if !self.supports_side_question() {return;}
        let next = !self.side_question_open;
        self.close_all_overlays(cx);
        self.side_question_open = next;
        cx.notify();
    }

    pub fn toggle_logs_sheet(&mut self, cx: &mut Context<Self>) {
        self.toggle_settings(SettingsTab::Logs, cx);
    }

    pub fn stage_deferred_chat_delete(
        &mut self,
        chat_id: Uuid,
        title: String,
        cx: &mut Context<Self>,
    ) {
        // Commit any prior pending deletion immediately so at most one is staged
        if let Some((prev_id, _, _)) = self.deferred_delete_chat.take() {
            self.bridge.send(KarCommand::DeleteChat { chat_id: prev_id });
        }
        self.pending_delete_chat = None;
        self.deferred_delete_chat = Some((chat_id, title, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |wb, cx| wb.poll_deferred_delete_chat(cx));
        })
        .detach();
        cx.notify();
    }

    pub fn undo_deferred_chat_delete(&mut self, cx: &mut Context<Self>) {
        if let Some((_, title, _)) = self.deferred_delete_chat.take() {
            self.notify_toast(format!("已撤销删除「{title}」"), cx);
            cx.notify();
        }
    }

    fn poll_deferred_delete_chat(&mut self, cx: &mut Context<Self>) {
        if let Some((cid, _, started)) = self.deferred_delete_chat.as_ref()
            && started.elapsed() >= Duration::from_secs(5)
        {
            let cid = *cid;
            self.deferred_delete_chat = None;
            self.bridge.send(KarCommand::DeleteChat { chat_id: cid });
            cx.notify();
        }
    }

    pub(crate) fn rebuild_workspace_tree_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        fn to_kui_node(item: &WorkspaceTreeItem) -> TreeNode {
            TreeNode::new(
                item.id.clone(),
                item.name.clone(),
                item.children.iter().map(to_kui_node).collect(),
            )
            .with_icon(if item.is_dir { ProIcon::Folder } else { ProIcon::PageDoc })
        }
        let nodes: Vec<TreeNode> = self.workspace_tree.iter().map(to_kui_node).collect();
        let first_expanded: Vec<SharedString> = self
            .workspace_tree
            .iter()
            .filter(|i| i.is_dir)
            .take(2)
            .map(|i| SharedString::from(i.id.clone()))
            .collect();
        let tv = cx.new(|cx| TreeView::new(nodes, cx).expanded(first_expanded).embedded());
        cx.subscribe_in(
            &tv,
            window,
            |this, _, ev: &TreeActivated, window, cx| {
                let rel = PathBuf::from(ev.0.as_ref());
                let workspace = this.effective_workspace_dir();
                match workspace.join(&rel).metadata() {
                    Ok(entry) if entry.is_file() => this.open_workspace_any_file(rel, window, cx),
                    Ok(_) => {}
                    Err(err) => {
                        let message = this.ui_locale.pick("无法打开", "Cannot open");
                        this.notify_warning(format!("{message} {}: {err}", rel.display()), cx);
                        this.bridge.send(KarCommand::RefreshWorkspaceTree {
                            workspace,
                            show_hidden: this.tree_show_hidden,
                        });
                    }
                }
            },
        )
        .detach();
        self.workspace_tree_view = Some(tv);
    }
}

impl Render for KarWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_frame_count = self.render_frame_count.wrapping_add(1);
        if (self.onboarding.requires_github() || !self.ide_active())
            && let Some(screen) = self.onboarding_view(window, cx)
        {
            self.hide_all_browser_webviews();
            return screen;
        }
        let overlay_open = self.settings_open
            || self.handoff_sheet_open
            || self.side_question_open
            || self.github_issue_sheet.open;
        let overlay_input_focused = self.github_issue_sheet.open
            && (self
                .github_issue_sheet
                .title_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
                || self.github_issue_sheet.body_editor.read(cx).focus.is_focused(window)
                || self
                    .github_issue_sheet
                    .repo_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window))
            || self.side_question_open
                && self
                    .side_question_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
        if overlay_open && self.overlay_return_focus.is_none() {
            if !overlay_input_focused {
                self.overlay_return_focus = Some(
                    window
                        .focused(cx)
                        .unwrap_or_else(|| self.focus_handle.clone()),
                );
                self.focus_handle.focus(window, cx);
            } else {
                self.overlay_return_focus = Some(self.focus_handle.clone());
            }
        } else if !overlay_open
            && let Some(origin) = self.overlay_return_focus.take()
            && !self.command_palette_open
            && !self.any_dialog_open(cx)
            && !self.composer_editor.read(cx).focus.is_focused(window)
        {
            origin.focus(window, cx);
        }
        let s = StudioPalette::get(cx);
        if self.toast.as_ref().is_some_and(ToastState::expired) {
            self.toast = None;
        }
        // Check deferred chat deletion expiry without spinning at 120fps; a 5s timer + 1.2s ticker wakes it.
        if self.deferred_delete_chat.is_some() {
            self.poll_deferred_delete_chat(cx);
        }

        if self.ide_active() {
            let ide_theme = cx
                .try_global::<crate::ActiveIdeTheme>()
                .map(|g| g.0.clone())
                .unwrap_or_else(crate::ide_theme::atom_one_dark);
            let ide_surface = self.render_ide_surface(&s, window, cx);
            return self.wrap_desktop_mode_transition(
                ide_surface,
                ide_theme.editor_bg(),
                ide_theme.accent(),
                window,
                cx,
            );
        }

        // Keep both working panes usable when an already-split window is resized.
        let window_w = f32::from(window.viewport_size().width);
        if self.pane_drag.is_some() && (self.previous_window_width - window_w).abs() > 0.1 {
            self.finish_divider(true, cx);
        }
        let compact = window_w < COMPACT_WORKSPACE_WIDTH;
        let crossed_compact = compact && self.previous_window_width >= COMPACT_WORKSPACE_WIDTH;
        let crossed_split = self.layout_mode != WorkspaceLayoutMode::ChatFocus
            && window_w < AUTO_COLLAPSE_RAIL_WIDTH
            && self.previous_window_width >= AUTO_COLLAPSE_RAIL_WIDTH;
        let should_auto_collapse = self.sidebar_mode.is_expanded() && (crossed_compact || crossed_split);
        if should_auto_collapse {
            self.set_sidebar_mode(SidebarMode::Rail, cx);
            self.restore_sidebar_after_resize = true;
        } else if self.restore_sidebar_after_resize
            && !compact
            && (self.layout_mode == WorkspaceLayoutMode::ChatFocus
                || window_w >= AUTO_COLLAPSE_RAIL_WIDTH)
        {
            self.restore_sidebar_after_resize = false;
            self.set_sidebar_mode(SidebarMode::Expanded, cx);
        }
        self.previous_window_width = window_w;
        let in_conversation_stage = self.main_stage_view == MainStageView::Conversation;
        let dock_closed = self.layout_mode == WorkspaceLayoutMode::ChatFocus;
        let dock_reveal = self.dock_reveal.get(window, cx).clamp(0., 1.);
        let show_doc = in_conversation_stage
            && (self.layout_mode != WorkspaceLayoutMode::ChatFocus
                || (!compact && dock_reveal > 0.001));
        if (!show_doc || self.right_surface != RightPaneSurface::Browser)
            && self
                .browser
                .tabs
                .iter()
                .any(|t| t.in_window_fullscreen)
        {
            let _ = self.exit_browser_video_fullscreen(cx);
        }
        let video_fs = show_doc && self.is_browser_video_fullscreen();
        let drawer_active = compact && self.sidebar_mode.is_expanded() && !video_fs;
        if drawer_active
            && self.drawer_return_focus.is_none()
            && !overlay_open
            && !self.command_palette_open
        {
            let origin = window
                .focused(cx)
                .unwrap_or_else(|| self.focus_handle.clone());
            self.drawer_return_focus = Some((self.main_stage_view, origin));
            self.sidebar_search
                .update(cx, |ed, cx| ed.focus(window, cx));
        } else if !drawer_active
            && let Some((stage, origin)) = self.drawer_return_focus.take()
            && !overlay_open
            && !self.command_palette_open
            && !self.any_dialog_open(cx)
            && !self.composer_editor.read(cx).focus.is_focused(window)
        {
            if stage == self.main_stage_view {
                origin
            } else {
                self.focus_handle.clone()
            }
            .focus(window, cx);
        }
        let sidebar_limit = if compact {
            SIDEBAR_W
        } else {
            let wide = resize::sidebar_max(window_w, false);
            wide + (resize::sidebar_max(window_w, true) - wide) * dock_reveal
        };
        let expanded_rail_width = if compact {
            SIDEBAR_W
        } else {
            self.sidebar_width.min(sidebar_limit)
        };
        let drawer_w = self
            .sidebar_anim
            .get(window, cx)
            .clamp(SIDEBAR_RAIL_W, expanded_rail_width);
        let drawer_closing = compact && !drawer_active && !video_fs && drawer_w > SIDEBAR_RAIL_W + 0.5;
        let drawer_visible = drawer_active || drawer_closing;
        let sidebar_w = if compact && !drawer_visible {
            SIDEBAR_RAIL_W
        } else {
            drawer_w
        };
        let rail_space = if compact { SIDEBAR_RAIL_W } else { sidebar_w };
        let expand_progress = ((sidebar_w - SIDEBAR_RAIL_W)
            / (expanded_rail_width - SIDEBAR_RAIL_W).max(1.))
        .clamp(0., 1.);
        self.sidebar_details_visible = drawer_visible || (!compact && expand_progress >= 0.62);
        self.sidebar_expand_progress = if drawer_visible {
            expand_progress
        } else if compact {
            0.
        } else {
            expand_progress
        };
        self.inline_sidebar_width = rail_space;
        if self.browser.full_stage != self.browser_full_animated_target {
            self.browser_full_animated_target = self.browser.full_stage;
            self.browser_full_anim.reset(f32::from(self.browser.full_stage));
        }
        let supports_full_stage = self.right_surface_supports_full_stage();
        if !supports_full_stage
            && (self.browser.full_stage || self.browser_full_anim.value(cx) > 0.001)
        {
            self.browser.full_stage = false;
            self.browser_full_animated_target = false;
            self.browser_full_anim.reset(0.);
        }
        let full_t = if supports_full_stage && !compact && show_doc {
            self.browser_full_anim.get(window, cx).clamp(0., 1.)
        } else {
            0.
        };
        let full_in_flight = full_t > 0.012 && full_t < 0.988;
        let full_settled = full_t >= 0.988;
        let single_dock = (compact || full_settled) && show_doc;
        // Keep `WKWebView` 100% live and visible during `全宽浏览 <-> 恢复分栏` (`full_in_flight`)
        // so videos never freeze and no stale screenshot gap ever appears while sliding at 120fps.
        let browser_mounted = show_doc
            && self.right_surface == RightPaneSurface::Browser
            && (video_fs || full_in_flight || single_dock || dock_reveal > 0.96);
        let floating_menu_open = self
            .open_menu
            .is_some_and(|m| self.menu_uses_browser_floating_popup(m));
        if !floating_menu_open && self.browser.popup_active_menu.is_some() {
            self.dismiss_browser_floating_popup();
        } else if floating_menu_open && self.browser.popup_active_menu != self.open_menu {
            if let Some(menu) = self.open_menu {
                self.browser.popup_active_menu = Some(menu);
                cx.defer_in(window, move |wb, win, cx| {
                    if wb.open_menu == Some(menu) && wb.menu_uses_browser_floating_popup(menu) {
                        wb.present_browser_floating_popup(menu, win, cx);
                    }
                });
            }
        }
        let right_menu_active = !floating_menu_open
            && self.open_menu.is_some_and(|m| {
                single_dock
                    || matches!(
                        m,
                        Menu::DocAdd
                            | Menu::DocMore
                            | Menu::OfficeTabActions(_)
                            | Menu::BrowserViewport
                            | Menu::BrowserMore
                            | Menu::BrowserTabActions(_)
                            | Menu::TerminalPresets
                            | Menu::TerminalContext
                    )
            });
        let now_inst = Instant::now();
        if floating_menu_open {
            self.right_menu_hold_until = None;
            self.right_menu_was_occluding = false;
        } else if self.right_menu_was_occluding && !right_menu_active {
            self.right_menu_hold_until = Some(now_inst + Duration::from_millis(124));
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(128))
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    if wb
                        .right_menu_hold_until
                        .is_some_and(|until| Instant::now() >= until)
                    {
                        wb.right_menu_hold_until = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        } else if right_menu_active {
            self.right_menu_hold_until = None;
        }
        if !floating_menu_open {
            self.right_menu_was_occluding = right_menu_active;
        }
        let menu_exit_holding = if let Some(until) = self.right_menu_hold_until {
            if now_inst < until {
                true
            } else {
                self.right_menu_hold_until = None;
                false
            }
        } else {
            false
        };
        let right_menu_occludes = right_menu_active || menu_exit_holding;
        let browser_occluded = overlay_open
            || drawer_active
            || self.command_palette_open
            || right_menu_occludes
            || self.is_browser_omnibox_dropdown_open(window, cx)
            || self.any_dialog_open(cx)
            || kantor_ui::overlay::menu_shield(window).is_some();
        self.sync_browser_webview_visibility(browser_mounted, browser_occluded, window);
        if in_conversation_stage && !single_dock && !drawer_active && !overlay_open
            && !self.command_palette_open && !self.any_dialog_open(cx)
        {
            self.mark_visible_reply_read(window.is_window_active());
        }
        if ((single_dock || !in_conversation_stage)
            && self.composer_editor.read(cx).focus.is_focused(window))
            || (!self.sidebar_open && self.sidebar_search.read(cx).focus.is_focused(window))
        {
            self.focus_handle.focus(window, cx);
        }

        let max_term_h = (f32::from(window.viewport_size().height) - 180.).max(TERMINAL_MIN_H);
        let term_drawer_h = if in_conversation_stage {
            self.bottom_terminal_anim
                .get(window, cx)
                .clamp(0., max_term_h)
        } else {
            0.
        };

        let usable = (window_w - rail_space).max(1.);
        let split_span = resize::chat_span((usable - SHEET_GUTTER).max(1.), self.split_anim.get(window, cx));
        // Constrain the open layout once, then reveal it from zero. Applying the document
        // minimum to the animated width would jump the divider by up to DOC_MIN_W at click.
        let base_dock_w = split_span.extent - split_span.value;
        let dock_w = if compact && show_doc {
            usable
        } else if full_t > 0. {
            base_dock_w + (usable - base_dock_w) * full_t
        } else {
            base_dock_w
        };
        let gutter_w = if show_doc && !single_dock {
            SHEET_GUTTER * dock_reveal * (1. - full_t)
        } else {
            0.
        };
        let revealed_width = if show_doc && !single_dock {
            dock_w * dock_reveal + gutter_w
        } else if single_dock {
            usable
        } else {
            0.
        };
        let chat_w = (usable - revealed_width).max(0.);
        let target_sidebar_w = if compact || self.sidebar_mode.is_rail() {
            SIDEBAR_RAIL_W
        } else {
            expanded_rail_width
        };
        let sidebar_in_flight =
            !compact && self.pane_drag.is_none() && (sidebar_w - target_sidebar_w).abs() > 1.0;
        let target_dock_reveal = f32::from(!dock_closed);
        let dock_in_flight = !compact
            && self.pane_drag.is_none()
            && (dock_reveal - target_dock_reveal).abs() > 0.012;
        let layout_sliding = full_in_flight || sidebar_in_flight || dock_in_flight;

        let target_usable = (window_w - target_sidebar_w).max(1.);
        let target_split =
            resize::chat_span((target_usable - SHEET_GUTTER).max(1.), self.split_ratio);
        let target_dock_w = if self.browser.full_stage {
            target_usable
        } else {
            (target_split.extent - target_split.value).max(1.)
        };

        // Pin `WKWebView` to a constant >= visible width during ALL animated layout slides AND
        // active divider drags (`full_in_flight`, `sidebar_in_flight`, `dock_in_flight`, `pane_drag`)
        // so WebKit performs zero mid-flight CSS reflows and slides via hardware CALayer clipping at 120fps.
        self.browser.full_stage_slide_width = if (layout_sliding || self.pane_drag.is_some()) && !video_fs {
            let pinned_w = if full_in_flight {
                let target_rail = if !compact && self.sidebar_mode == SidebarMode::Rail {
                    SIDEBAR_RAIL_W
                } else {
                    0.
                };
                (window_w - target_rail).max(dock_w)
            } else {
                *self
                    .browser_slide_pinned_w
                    .get_or_insert_with(|| dock_w.max(target_dock_w))
            };
            Some(pinned_w.max(dock_w))
        } else {
            self.browser_slide_pinned_w = None;
            None
        };

        // Pin layout width ONLY during full-stage slide (`full_in_flight`) or heavy non-conversation
        // grid stages during sidebar slide (`sidebar_in_flight && !in_conversation_stage`).
        // On the Conversation stage during right-dock expand/collapse (`dock_in_flight`) and sidebar
        // slide, pass live `chat_w` so the centered chat lane, composer, and header glide silkily in
        // 1:1 lockstep with the sliding right panel without clipping or end-of-slide snap/teleport.
        let pin_non_chat_stage = sidebar_in_flight && !in_conversation_stage;
        let pinned_chat_layout_w = if full_in_flight {
            let split_rail = if self.restore_sidebar_after_browser_full {
                expanded_rail_width
            } else {
                rail_space
            };
            let split_usable = (window_w - split_rail).max(1.);
            let split_ref = resize::chat_span(
                (split_usable - SHEET_GUTTER).max(1.),
                self.split_anim.get(window, cx),
            );
            split_ref.value.max(1.)
        } else if pin_non_chat_stage {
            let desired = usable.max(target_usable).max(1.);
            (*self.chat_slide_pinned_w.get_or_insert(desired)).max(usable.max(1.))
        } else {
            self.chat_slide_pinned_w = None;
            chat_w.max(1.)
        };
        let stage_avail_w = if pin_non_chat_stage {
            pinned_chat_layout_w
        } else {
            usable
        };
        let (stage_key, inner_stage, review_rail_open) = match self.main_stage_view {
            MainStageView::Conversation if single_dock => ("stage-conversation", div().into_any_element(), false),
            MainStageView::Conversation => {
                let (chat, rail) = self.render_chat_pane(rail_space, pinned_chat_layout_w, revealed_width, window, cx);
                ("stage-conversation", chat, rail)
            }
            MainStageView::AgentSpace => {
                ("stage-agent-space", self.render_agent_space_screen(stage_avail_w, window, cx), false)
            }
            MainStageView::TasksInbox => {
                ("stage-tasks-inbox", self.render_tasks_inbox_screen(stage_avail_w, window, cx), false)
            }
            MainStageView::Automations => {
                ("stage-automations", self.render_automations_stage(stage_avail_w, window, cx), false)
            }
            MainStageView::Plugins => {
                ("stage-plugins", self.render_plugins_stage(stage_avail_w, window, cx), false)
            }
            MainStageView::Issues => {
                ("stage-issues", self.render_issues_stage(stage_avail_w, window, cx), false)
            }
            MainStageView::PullRequests => {
                ("stage-prs", self.render_prs_stage(stage_avail_w, window, cx), false)
            }
            MainStageView::OfficeGallery => {
                ("stage-office-gallery", self.render_office_gallery_screen(stage_avail_w, window, cx), false)
            }
        };
        let chat_view = pro_view_transition_fill("kar-main-stage-vtx", stage_key, inner_stage);
        let term_drawer =
            (term_drawer_h > 0.5).then(|| self.render_bottom_terminal_drawer(&s, window, cx));
        let doc_left_x = rail_space + if single_dock { 0. } else { chat_w + gutter_w };
        let doc_view = show_doc.then(|| self.render_office_pane(dock_w, doc_left_x, single_dock, window, cx));
        let sidebar_view = self.render_sidebar(self.sidebar_details_visible, window, cx);

        // An in-flight split is narrower than its draggable minimum. Until the visible
        // boundary reaches that minimum, a drag would snap to a different width.
        let dividers_ready = !full_in_flight && (compact || !in_conversation_stage ||
            (dock_reveal - f32::from(!dock_closed)).abs() * (dock_w + SHEET_GUTTER) <= 1.);
        let left_handle = (!video_fs
            && dividers_ready
            && (!compact || !self.sidebar_open))
            .then(|| {
                let span = Span {
                    value: match self.sidebar_mode {
                        SidebarMode::Hidden => 0.,
                        SidebarMode::Rail => SIDEBAR_RAIL_W,
                        SidebarMode::Expanded => expanded_rail_width,
                    },
                    min: resize::SIDEBAR_MIN,
                    max: sidebar_limit,
                    extent: window_w,
                };
                let document_width = (!full_settled
                    && show_doc
                    && self.layout_mode != WorkspaceLayoutMode::ChatFocus)
                    .then_some(dock_w);
                let x = if self.sidebar_open { sidebar_w } else { 0. };
                self.workspace_divider(
                    Divider::Sidebar, x, span, !self.sidebar_open, document_width, &s, window, cx,
                )
            });
        let show_right_handle = !video_fs
            && dividers_ready
            && !full_settled
            && in_conversation_stage
            && !review_rail_open
            && !drawer_active
            && (!compact || dock_closed);
        let right_handle = show_right_handle.then(|| {
            let x = if show_doc { rail_space + chat_w + gutter_w * 0.5 } else { window_w };
            self.workspace_divider(
                Divider::Document, x, split_span, dock_closed, None, &s, window, cx,
            )
        });

        let chat_body_slot = if full_in_flight {
            let chat_fade = (1.0 - full_t * 0.45).clamp(0.55, 1.0);
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .opacity(chat_fade)
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(pinned_chat_layout_w))
                        .overflow_hidden()
                        .child(chat_view),
                )
        } else if pin_non_chat_stage {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(stage_avail_w))
                        .overflow_hidden()
                        .child(chat_view),
                )
        } else {
            div().flex_1().min_h_0().overflow_hidden().child(chat_view)
        };

        let chat_column = div()
            .h_full()
            .bg(crate::ui_primitives::material::reading_surface(&s))
            .flex()
            .flex_col()
            .overflow_hidden()
            .map(|d| {
                if show_doc {
                    d.flex_none().w(px(chat_w))
                } else {
                    d.flex_1().min_w_0()
                }
            })
            .child(chat_body_slot)
            .when_some(term_drawer, |d, drawer| {
                d.child(
                    div()
                        .h(px(term_drawer_h))
                        .w_full()
                        .flex_none()
                        .overflow_hidden()
                        .child(drawer),
                )
            });

        // Anchor the right dock toggle to the window so resizing and moving panes cannot shift it.
        // The left sidebar is controlled directly via dragging its divider / left edge (or `⌘.`).
        let toggle_top = titlebar_center_y(window) - CTRL_SM_H / 2.;
        let toggle_slot = || div()
            .absolute()
            .top(px(toggle_top))
            .size(px(CTRL_SM_H))
            .occlude();
        let right_toggle = (in_conversation_stage && !video_fs).then(|| {
            let review = review_rail_open;
            let open = !dock_closed || review;
            let label = if single_dock {
                self.ui_locale.pick("收起右侧面板，返回对话  ⌘J", "Hide right panel and return to thread  ⌘J")
            } else if open {
                self.ui_locale.pick("收起右侧面板  ⌘J", "Hide right panel  ⌘J")
            } else {
                self.ui_locale.pick("展开右侧面板  ⌘J", "Show right panel  ⌘J")
            };
            toggle_slot().right(px(TITLEBAR_EDGE_INSET)).child(
                icon_button_sm("window-toggle-dock", ProIcon::SidebarRight, label, &s)
                    .expanded(open)
                    .on_press(cx, move |this, window, cx| {
                        this.focus_handle.focus(window, cx);
                        this.dismiss_compact_sidebar(cx);
                        if review {
                            this.close_file_review(window, cx);
                        } else {
                            this.toggle_document_pane(cx);
                        }
                    }),
            )
        });

        let stage_inner = div()
            .id("kar-main")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_row()
            .when(!single_dock, |d| d.child(chat_column))
            .when(show_doc && !single_dock, |d| d.child(div().flex_none().h_full().w(px(gutter_w)).bg(s.line)))
            .when_some(doc_view, |d, doc| {
                d.child(
                    div()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(div().w(px(dock_w)).h_full().flex_none().overflow_hidden().child(doc)),
                )
            });

        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()

            .flex()
            .child(stage_inner);

        let rail = div()
            .relative()
            .w(px(sidebar_w))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .child(sidebar_view);
        let (inline_rail, drawer_rail) = if drawer_visible {
            (Some(div().w(px(rail_space)).flex_none()), Some(rail))
        } else {
            (Some(rail), None)
        };

        let command_palette = self.render_command_palette_modal(&s, window, cx);
        let settings_sheet = self.render_settings_modal(&s, window, cx);
        let handoff_sheet = self.render_handoff_modal(&s, window, cx);
        let side_question_sheet = self.render_side_question_modal(&s, window, cx);
        let issue_sheet = self.render_github_issue_modal(&s, window, cx);
        let toast_layer = render_toast(self.toast.as_ref(), &s, window, cx);
        let delete_undo = if self.sidebar_details_visible && !self.settings_open {
            None
        } else {
            self.render_delete_undo(&s, cx)
        };

        let kwork_root = div()
            .id("kar-workbench-root")
            .font_family(ui_font(cx))
            .text_color(s.ink)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if !this.any_dialog_open(cx)
                    && matches!(this.open_menu, Some(Menu::ProjectFolderActions(_)))
                    && !ev.keystroke.modifiers.platform
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt
                    && let Some(target) = this.folder_context_menu_target.clone()
                {
                    match ev.keystroke.key.as_str() {
                        k if k.eq_ignore_ascii_case("p") => {
                            this.toggle_pin_project_folder(&target.folder_id, &target.root, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        k if k.eq_ignore_ascii_case("e") => {
                            this.open_edit_project_folder_dialog(
                                target.folder_id,
                                target.root,
                                &target.name,
                                window,
                                cx,
                            );
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        k if k.eq_ignore_ascii_case("o") => {
                            this.close_menu(cx);
                            cx.reveal_path(&target.root);
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        k if k.eq_ignore_ascii_case("a") && !target.unarchived_chat_ids.is_empty() => {
                            this.archive_project_folder_chats(&target.unarchived_chat_ids, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        _ => {}
                    }
                }
                if ev.keystroke.key == "escape" && !this.any_dialog_open(cx) {
                    if this.cancel_kanban_drag(cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if this.finish_all_workbench_drags(cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if this.composer_dictation().is_some() && !this.composer_editor.read(cx).is_composing() {
                        this.discard_voice_dictation(cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if this.open_menu.is_some() {
                        this.close_menu(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.chat_selection_popover.take().is_some() {
                        gpui_kit::base::TextSelection::clear(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    if this.exit_browser_video_fullscreen(cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    let any_modal_open = this.command_palette_open
                        || this.settings_open
                        || this.handoff_sheet_open
                        || this.side_question_open
                        || this.github_issue_sheet.open;
                    if !any_modal_open
                        && (this.browser.omnibox_editing || this.browser.start_omnibox_editing)
                        && !this.browser.address_editor.read(cx).is_composing()
                        && !this.browser.start_address_editor.read(cx).is_composing()
                    {
                        if let Some(tab) = this.browser.active_tab() {
                            let cur = tab.url.clone();
                            this.browser
                                .address_editor
                                .update(cx, |ed, cx| ed.set_value(cur, window, cx));
                        }
                        this.dismiss_browser_omnibox_editing(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if !any_modal_open
                        && !this.pty_focus.is_focused(window)
                        && this.browser.find_open
                        && !this.browser.find_editor.read(cx).is_composing()
                    {
                        this.close_browser_find_bar(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if !any_modal_open
                        && !this.pty_focus.is_focused(window)
                        && this.chat_search_open
                        && !this.chat_find_composing.get()
                    {
                        this.chat_search_open = false;
                        cx.notify();
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if !any_modal_open
                        && !this.pty_focus.is_focused(window)
                        && this.github_work.repo_picker_open
                    {
                        this.github_work.repo_picker_open = false;
                        cx.notify();
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if !any_modal_open
                        && !this.pty_focus.is_focused(window)
                        && this.main_stage_view == MainStageView::AgentSpace
                        && this.agent_space_ui.selected_issue_id.is_some()
                        && !this.agent_space_ui.detail_title_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.detail_desc_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.comment_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.sub_issue_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.review_feedback_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.quick_editor.read(cx).focus.is_focused(window)
                        && !this.agent_space_ui.search_editor.read(cx).focus.is_focused(window)
                        && !this
                            .agent_space_ui
                            .new_issue_desc
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                    {
                        this.select_agent_space_issue(None, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if this.previous_window_width < COMPACT_WORKSPACE_WIDTH
                        && this.sidebar_mode.is_expanded()
                        && !any_modal_open
                        && !this.pty_focus.is_focused(window)
                        && !this.sidebar_search.read(cx).focus.is_focused(window)
                        && !this.browser.address_editor.read(cx).focus.is_focused(window)
                        && !this.browser.start_address_editor.read(cx).focus.is_focused(window)
                        && !this.browser.find_editor.read(cx).focus.is_focused(window)
                    {
                        this.set_sidebar_open(false, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                let primary_mod = if cfg!(target_os = "macos") {
                    ev.keystroke.modifiers.platform && !ev.keystroke.modifiers.control
                } else {
                    ev.keystroke.modifiers.control && !ev.keystroke.modifiers.platform
                };
                let any_overlay_open = this.command_palette_open
                    || this.settings_open
                    || this.handoff_sheet_open
                    || this.side_question_open
                    || this.github_issue_sheet.open
                    || this.any_dialog_open(cx);
                if !this.ide_active()
                    && !any_overlay_open
                    && !this.pty_focus.is_focused(window)
                    && primary_mod
                    && !ev.keystroke.modifiers.shift
                    && !ev.keystroke.modifiers.alt
                    && matches!(ev.keystroke.key.as_str(), "n" | "j")
                {
                    this.handle_global_key(ev, window, cx);
                }
            }))
            .capture_key_up(cx.listener(|this, ev: &gpui::KeyUpEvent, window, cx| {
                if this.held_voice_key.as_deref() == Some(ev.keystroke.key.as_str()) {
                    this.held_voice_key = None;
                    if this.active_voice_rec.is_some() {this.toggle_voice_dictation(window, cx);}
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(Self::handle_global_key))
            .size_full()
            .relative()
            .bg(crate::ui_primitives::material::window_tint(&s))
            .flex()
            .flex_row()
            .overflow_hidden()
            .when_some(inline_rail, |d, rail| d.child(rail))
            .child(main)
            .children(left_handle)
            .children(right_handle)
            .child(self.render_text_selection_capture_guard(cx))
            .when(self.pane_drag.is_some(), |d| d.child(self.capture_divider_drag(cx)))
            .when(self.has_active_workbench_drag(), |d| {
                d.child(self.capture_workbench_drag(cx))
            })
            .when(self.agent_space_ui.dragging_issue_id.is_some(), |d| {
                d.child(self.capture_kanban_drag(cx))
            })
            .when_some(self.render_kanban_drag_overlay(&s, window, cx), |d, ghost| {
                d.child(ghost)
            })
            .when_some(self.render_browser_omnibox_popover(&s, window, cx), |d, pop| {
                d.child(pop)
            })
            .when_some(drawer_rail, |d, rail| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(drawer_active, |el| el.occlude())
                        .flex()
                        .child(rail)
                        .child(
                            div()
                                .id("close-compact-sidebar")
                                .flex_1()
                                .h_full()
                                .bg(black().opacity(0.25 * expand_progress))
                                .when(drawer_active, |el| {
                                    el.on_click(cx.listener(|this, _, _, cx| {
                                        this.set_sidebar_open(false, cx)
                                    }))
                                }),
                        ),
                )
            })
            .children(right_toggle)
            .when(!self.sidebar_details_visible && !video_fs, |root| {
                root.child(
                    div()
                        .absolute()
                        .left(px(self.rail_titlebar_start(window)))
                        .top(px(titlebar_center_y(window) - 14.))
                        .h(px(28.))
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            icon_button_sm(
                                "rail-expand-sidebar",
                                ProIcon::SidebarLeft,
                                self.ui_locale.pick("展开侧边栏  ⌘.", "Expand sidebar  ⌘."),
                                &s,
                            )
                            .on_press(cx, |this, _, cx| this.toggle_sidebar(cx)),
                        )
                        .child(self.render_brand_title(&s)),
                )
            })
            .when(video_fs, |d| {
                let fs_backing = self
                    .browser
                    .active_tab()
                    .and_then(|t| t.backing_image.clone());
                let fs_left = self.browser_video_fullscreen_left_inset();
                d.child(
                    div()
                        .id("browser-video-fs-backdrop")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .left(px(fs_left))
                        .occlude()
                        .bg(black())
                        .map(|bd| {
                            if let Some(b) = fs_backing {
                                bd.child(img(b).size_full().object_fit(gpui::ObjectFit::Fill))
                            } else {
                                bd
                            }
                        }),
                )
            })
            .when_some(kantor_ui::overlay::menu_shield(window), |d, shield| {
                d.child(shield)
            })
            .child(command_palette)
            .child(settings_sheet)
            .child(handoff_sheet)
            .child(side_question_sheet)
            .child(issue_sheet)
            .child(self.http_dialog.clone())
            .child(self.goal_dialog.clone())
            .child(self.rename_dialog.clone())
            .child(self.branch_dialog.clone())
            .child(self.quick_edit_dialog.clone())
            .child(toast_layer)
            .when(self.render_frame_count <= 2, |root| {
                root.child(crate::ui_browser::render_browser_svg_atlas_prewarm(&s, cx))
            })
            .when_some(delete_undo, |root, banner| {
                root.child(
                    deferred(
                        div()
                            .absolute()
                            .top(px(52.))
                            .left(px(12.))
                            .w_full()
                            .max_w(px(380.))
                            .occlude()
                            .child(banner),
                    )
                    .with_priority(140),
                )
            })
            .into_any_element();
        let kwork_to_bg = if s.dark { s.surface } else { s.stage };
        self.wrap_desktop_mode_transition(kwork_root, kwork_to_bg, s.primary, window, cx)
    }
}

const PLACEHOLDER_NEW_CHAT_ZH: &str = "输入消息，或按 / 查看指令…";
const PLACEHOLDER_NEW_CHAT_EN: &str = "Write a message, or type / for commands…";
const PLACEHOLDER_REMOTE_CTRL: &str = "向远端智能体发送消息…";
const PLACEHOLDER_ELSEWHERE: &str = "这个对话正在另一个窗口里进行，当前窗口实时同步查看";
const PLACEHOLDER_ARCHIVED: &str = "原工作文件夹已不在本机，当前以归档只读查看";
const PLACEHOLDER_SHARED: &str = "这是别人共享的实时对话，只能查看";

fn chat_id_of(mode: &ChatAccessMode) -> Option<Uuid> {
    match mode {
        ChatAccessMode::WriteController { chat_id }
        | ChatAccessMode::LocalReadOnlySubscriber { chat_id, .. }
        | ChatAccessMode::ArchivedReadOnly { chat_id, .. } => Some(*chat_id),
        ChatAccessMode::HttpReadOnly { chat_id, .. }
        | ChatAccessMode::RemoteController { chat_id, .. } => *chat_id,
        ChatAccessMode::NoneSelected | ChatAccessMode::DemoShowcase => None,
    }
}

pub(crate) fn scenario_for_key(key: &str) -> ScenarioKey {
    match key {
        "excel_same_cell" => ScenarioKey::ExcelSameCellConflict,
        "ppt_move_text" => ScenarioKey::PptMoveAndText,
        _ => ScenarioKey::WordSameParagraph,
    }
}

struct PaletteItem {
    id: &'static str,
    label: &'static str,
    label_en: &'static str,
    section: &'static str,
    shortcut: &'static str,
    icon: ProIcon,
    keywords: &'static str,
}

const PALETTE_ITEMS: &[PaletteItem] = &[
    PaletteItem {
        id: "new_chat",
        label: "新建对话",
        label_en: "New thread",
        section: "对话",
        shortcut: "⌘N",
        icon: ProIcon::NewChat,
        keywords: "new chat 新建对话",
    },
    PaletteItem {
        id: "tasks_inbox",
        label: "打开收件箱",
        label_en: "Open inbox",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Thread,
        keywords: "tasks inbox board waterfall approval 任务 待办 看板 审批 瀑布流",
    },
    PaletteItem {
        id: "bind_selection",
        label: "引用文档选区",
        label_en: "Attach document selection",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "bind selection 引用选区 定位",
    },
    PaletteItem {
        id: "pick_attachment",
        label: "添加附件…",
        label_en: "Attach a file…",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Upload,
        keywords: "attach image file 附件 图片",
    },
    PaletteItem {
        id: "pick_workspace",
        label: "选择工作区…",
        label_en: "Choose workspace…",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Folder,
        keywords: "workspace folder 文件夹 目录",
    },
    PaletteItem {
        id: "handoff_chat",
        label: "交接当前对话",
        label_en: "Hand off thread",
        section: "对话",
        shortcut: "",
        icon: ProIcon::ExternalArrow,
        keywords: "handoff switch relay codex claude cursor 接力 切换 移交",
    },
    PaletteItem {
        id: "side_question",
        label: "旁路提问",
        label_en: "Ask a side question",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Sparkles,
        keywords: "side question ephemeral fork 旁路 快问",
    },
    PaletteItem {
        id: "insert_brief",
        label: "插入示例简报",
        label_en: "Insert sample brief",
        section: "对话",
        shortcut: "",
        icon: ProIcon::UsageChart,
        keywords: "brief kui chart sankey review 简报 图表 桑基图 评审",
    },
    PaletteItem {
        id: "context_inspector",
        label: "查看上下文用量",
        label_en: "View context usage",
        section: "对话",
        shortcut: "",
        icon: ProIcon::Memory,
        keywords: "context window capacity bands compact 上下文 词元 压缩",
    },
    PaletteItem {
        id: "browser_dock",
        label: "打开浏览器",
        label_en: "Open browser",
        section: "工作区侧栏",
        shortcut: "⇧⌘B",
        icon: ProIcon::Globe,
        keywords: "browser webview localhost preview inspect dom console 浏览器 网页 预览 点选 控制台",
    },
    PaletteItem {
        id: "git_workbench",
        label: "查看 Git 变更",
        label_en: "Open Git changes",
        section: "工作区侧栏",
        shortcut: "⇧⌘G",
        icon: ProIcon::GitBranch,
        keywords: "git diff changes branch commit stage unstage 变更 分支 提交 暂存",
    },
    PaletteItem {
        id: "files_dock",
        label: "浏览工作区文件",
        label_en: "Browse workspace files",
        section: "工作区侧栏",
        shortcut: "⇧⌘E",
        icon: ProIcon::Folder,
        keywords: "files tree explorer repo 文件树 浏览 代码仓",
    },
    PaletteItem {
        id: "terminal_dock",
        label: "打开终端",
        label_en: "Open terminal",
        section: "工作区侧栏",
        shortcut: "⇧⌘T",
        icon: ProIcon::Terminal,
        keywords: "terminal shell console cargo command 终端 命令行",
    },
    PaletteItem {
        id: "cargo_check",
        label: "检查 Cargo 工作区",
        label_en: "Check Cargo workspace",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "rust cargo check diagnostics 项目 检查 诊断",
    },
    PaletteItem {
        id: "cargo_build",
        label: "构建 Cargo 工作区",
        label_en: "Build Cargo workspace",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "rust cargo build compile 构建 编译",
    },
    PaletteItem {
        id: "cargo_test",
        label: "测试 Cargo 工作区",
        label_en: "Test Cargo workspace",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "rust cargo test 测试",
    },
    PaletteItem {
        id: "cargo_run",
        label: "运行 Cargo 目标",
        label_en: "Run Cargo target",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Play,
        keywords: "rust cargo run launch 运行 启动",
    },
    PaletteItem {
        id: "cargo_targets",
        label: "选择 Cargo 运行目标",
        label_en: "Select Cargo launch target",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::List,
        keywords: "rust cargo target bin example 目标 项目 包",
    },
    PaletteItem {
        id: "cmake_targets",
        label: "配置 CMake 并选择目标",
        label_en: "Configure CMake and select a target",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::List,
        keywords: "cmake configure cpp c++ targets 配置 目标",
    },
    PaletteItem {
        id: "cmake_build",
        label: "构建 CMake 项目",
        label_en: "Build CMake project",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "cmake build cpp c++ compile 构建 编译",
    },
    PaletteItem {
        id: "cmake_test",
        label: "运行 CTest 测试",
        label_en: "Run CTest tests",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "cmake ctest cpp c++ tests 测试",
    },
    PaletteItem {
        id: "cmake_run",
        label: "运行 CMake 目标",
        label_en: "Run CMake target",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Play,
        keywords: "cmake run cpp c++ launch 运行 启动",
    },
    PaletteItem {
        id: "ide_search",
        label: "在项目中搜索",
        label_en: "Search in project",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⇧⌘F" } else { "Ctrl+Shift+F" },
        icon: ProIcon::Search,
        keywords: "find in files workspace text grep 查找 内容 项目",
    },
    PaletteItem {
        id: "ide_outline",
        label: "文档大纲",
        label_en: "Document outline",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::List,
        keywords: "symbols structure declaration navigate 大纲 函数 声明",
    },
    PaletteItem {
        id: "ide_references",
        label: "查找符号引用",
        label_en: "Find symbol references",
        section: "工作区",
        shortcut: "Shift+F12",
        icon: ProIcon::Link,
        keywords: "usage references find symbol 查找引用 使用位置",
    },
    PaletteItem {
        id: "ide_symbol_rename",
        label: "重命名符号",
        label_en: "Rename symbol",
        section: "工作区",
        shortcut: "F2",
        icon: ProIcon::NewChat,
        keywords: "symbol rename refactor 重命名 符号 重构",
    },
    PaletteItem {
        id: "ide_problems",
        label: "打开问题面板",
        label_en: "Show Problems",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⇧⌘M" } else { "Ctrl+Shift+M" },
        icon: ProIcon::AlertTriangle,
        keywords: "problem diagnostics compiler warning errors 问题 诊断 构建",
    },
    PaletteItem {
        id: "ide_workspace_symbols",
        label: "跳转到工作区符号",
        label_en: "Go to Symbol in Workspace",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⌘T" } else { "Ctrl+T" },
        icon: ProIcon::Search,
        keywords: "workspace symbol struct class fn method 符号 跳转 搜索",
    },
    PaletteItem {
        id: "ide_call_hierarchy",
        label: "查看调用层次结构 (Call Hierarchy)",
        label_en: "Show Call Hierarchy",
        section: "工作区",
        shortcut: "⌃⌥H",
        icon: ProIcon::GitBranch,
        keywords: "call hierarchy callers callees incoming outgoing 调用链 层次",
    },
    PaletteItem {
        id: "ide_type_hierarchy",
        label: "查看类型层次结构 (Type Hierarchy)",
        label_en: "Show Type Hierarchy",
        section: "工作区",
        shortcut: "⌃H",
        icon: ProIcon::Grid,
        keywords: "type hierarchy supertypes subtypes trait class interface 类型 继承",
    },
    PaletteItem {
        id: "ide_type_definition",
        label: "转到类型定义",
        label_en: "Go to Type Definition",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "type definition goto 类型定义",
    },
    PaletteItem {
        id: "ide_implementation",
        label: "转到实现",
        label_en: "Go to Implementation",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "implementation trait interface goto 实现",
    },
    PaletteItem {
        id: "ide_quick_fix",
        label: "快速修复 / 代码操作",
        label_en: "Quick Fix / Code Actions",
        section: "工作区",
        shortcut: "⌥↵",
        icon: ProIcon::Bolt,
        keywords: "quick fix lightbulb code action refactor 快速修复 灯泡",
    },
    PaletteItem {
        id: "ide_extract_variable",
        label: "重构: 提取为变量",
        label_en: "Refactor: Extract Variable",
        section: "工作区",
        shortcut: "⌥⌘V",
        icon: ProIcon::Code,
        keywords: "refactor extract variable let 重构 提取 变量",
    },
    PaletteItem {
        id: "ide_extract_function",
        label: "重构: 提取为函数",
        label_en: "Refactor: Extract Function",
        section: "工作区",
        shortcut: "⌥⌘M",
        icon: ProIcon::Code,
        keywords: "refactor extract function method 重构 提取 函数 方法",
    },
    PaletteItem {
        id: "ide_organize_imports",
        label: "重构: 整理导入",
        label_en: "Refactor: Organize Imports",
        section: "工作区",
        shortcut: "⌃⌥O",
        icon: ProIcon::List,
        keywords: "refactor organize sort imports use using 重构 整理 导入",
    },
    PaletteItem {
        id: "ide_inline_variable",
        label: "重构: 内联局部变量 (Inline Variable)",
        label_en: "Refactor: Inline Variable",
        section: "工作区",
        shortcut: "⌥⌘N",
        icon: ProIcon::Code,
        keywords: "refactor inline variable let const 重构 内联 变量",
    },
    PaletteItem {
        id: "ide_move_type_to_file",
        label: "重构: 移动类型到独立文件 (Move Type)",
        label_en: "Refactor: Move Type to Own File",
        section: "工作区",
        shortcut: "⌥⌘F",
        icon: ProIcon::PageDoc,
        keywords: "refactor move type struct class file 重构 移动 文件",
    },
    PaletteItem {
        id: "ide_change_signature",
        label: "重构: 更改函数签名 (Change Signature)",
        label_en: "Refactor: Change Signature",
        section: "工作区",
        shortcut: "⌘F6",
        icon: ProIcon::Sliders,
        keywords: "refactor change signature params function 重构 签名 参数",
    },
    PaletteItem {
        id: "ide_add_cursor_above",
        label: "多光标: 在上方添加光标",
        label_en: "Multi-Cursor: Add Cursor Above",
        section: "工作区",
        shortcut: "⌥⌘↑",
        icon: ProIcon::ArrowUp,
        keywords: "multi cursor column above 多光标 上方 列选择",
    },
    PaletteItem {
        id: "ide_add_cursor_below",
        label: "多光标: 在下方添加光标",
        label_en: "Multi-Cursor: Add Cursor Below",
        section: "工作区",
        shortcut: "⌥⌘↓",
        icon: ProIcon::ArrowDown,
        keywords: "multi cursor column below 多光标 下方 列选择",
    },
    PaletteItem {
        id: "ide_expand_selection",
        label: "智能选择: 扩大 AST 语法选区 (Expand Selection)",
        label_en: "Smart Select: Expand AST Selection",
        section: "工作区",
        shortcut: "⌃⇧→",
        icon: ProIcon::Expand,
        keywords: "expand selection ast smart syntax 扩大 选择 语法树",
    },
    PaletteItem {
        id: "ide_shrink_selection",
        label: "智能选择: 缩小 AST 语法选区 (Shrink Selection)",
        label_en: "Smart Select: Shrink AST Selection",
        section: "工作区",
        shortcut: "⌃⇧←",
        icon: ProIcon::ArrowLeft,
        keywords: "shrink selection ast smart syntax 缩小 选择 语法树",
    },
    PaletteItem {
        id: "ide_attach_process",
        label: "调试: 附加到进程 / Core Dump",
        label_en: "Debug: Attach to Process / Core Dump",
        section: "工作区",
        shortcut: "⌥⌘P",
        icon: ProIcon::Activity,
        keywords: "debug attach process pid core dump lldb 调试 附加 进程",
    },
    PaletteItem {
        id: "ide_set_next_stmt",
        label: "调试: 设置下一语句 (Set Next Statement)",
        label_en: "Debug: Set Next Statement",
        section: "工作区",
        shortcut: "⌃⇧F10",
        icon: ProIcon::ArrowRight,
        keywords: "debug set next statement jump ip 调试 跳转 执行行",
    },
    PaletteItem {
        id: "ide_hot_reload",
        label: "调试: 切换热重载 (Hot Reload)",
        label_en: "Debug: Toggle Hot Reload",
        section: "工作区",
        shortcut: "⌃⌥R",
        icon: ProIcon::Bolt,
        keywords: "debug hot reload edit continue 调试 热重载",
    },
    PaletteItem {
        id: "ide_database",
        label: "打开数据库浏览器 (SQLite)",
        label_en: "Open Database Explorer (SQLite)",
        section: "视图",
        shortcut: "⌃⌥D",
        icon: ProIcon::Database,
        keywords: "database sql sqlite table query 数据库 表 查询",
    },
    PaletteItem {
        id: "ide_live_tests",
        label: "测试: 切换实时单元测试 (Live Unit Testing)",
        label_en: "Test: Toggle Live Unit Testing",
        section: "工作区",
        shortcut: "⌃⌥T",
        icon: ProIcon::Check,
        keywords: "live unit test auto run 实时测试 自动测试",
    },
    PaletteItem {
        id: "ide_load_coverage",
        label: "测试: 加载代码覆盖率高亮 (LCOV / Cobertura)",
        label_en: "Test: Load Code Coverage Highlights",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Activity,
        keywords: "coverage lcov cobertura gutter 覆盖率 测试",
    },
    PaletteItem {
        id: "ide_new_script_plugin",
        label: "插件: 创建可编程脚本插件 (Python/JS Runtime)",
        label_en: "Plugins: Create Programmable Script Plugin",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Sparkles,
        keywords: "plugin script runtime python js sandbox 插件 脚本 扩展",
    },
    PaletteItem {
        id: "ide_select_next_occ",
        label: "多光标: 添加下一个匹配项",
        label_en: "Multi-Cursor: Add Next Occurrence",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⌘D" } else { "Ctrl+D" },
        icon: ProIcon::Plus,
        keywords: "multi cursor select next occurrence 多光标 选区",
    },
    PaletteItem {
        id: "ide_select_all_occ",
        label: "多光标: 选择全部匹配项",
        label_en: "Multi-Cursor: Select All Occurrences",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⇧⌘L" } else { "Ctrl+Shift+L" },
        icon: ProIcon::List,
        keywords: "multi cursor select all occurrences 多光标 全部",
    },
    PaletteItem {
        id: "ide_toggle_minimap",
        label: "切换代码缩略图 (Minimap)",
        label_en: "Toggle Code Minimap",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "minimap overview editor 缩略图 小地图",
    },
    PaletteItem {
        id: "ide_toggle_inlay_hints",
        label: "切换内联类型提示 (Inlay Hints)",
        label_en: "Toggle Inlay Hints",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Sparkles,
        keywords: "inlay hints type parameter 内联 提示",
    },
    PaletteItem {
        id: "ide_unfold_all",
        label: "展开全部代码折叠",
        label_en: "Unfold All Regions",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Expand,
        keywords: "fold unfold expand regions 折叠 展开",
    },
    PaletteItem {
        id: "ide_profiler",
        label: "打开性能分析器 (Profiler)",
        label_en: "Open Performance Profiler",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Activity,
        keywords: "profiler cpu memory flame sample perf 性能 分析 采样 火焰图",
    },
    PaletteItem {
        id: "ide_project_props",
        label: "打开项目属性与依赖管理",
        label_en: "Open Project Properties & Packages",
        section: "视图",
        shortcut: "",
        icon: ProIcon::ProjectFolder,
        keywords: "project properties dependencies cargo nuget cmake launch.json 项目 属性 依赖 包管理",
    },
    PaletteItem {
        id: "ide_right_dock",
        label: "切换右侧检查器停靠栏",
        label_en: "Toggle Right Inspector Dock",
        section: "视图",
        shortcut: "",
        icon: ProIcon::SidebarRight,
        keywords: "right dock inspector layout panel 右侧 停靠 面板",
    },
    PaletteItem {
        id: "ide_layout_vs",
        label: "布局预设: Visual Studio (右侧资源管理器)",
        label_en: "Layout Preset: Visual Studio",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "layout preset visual studio dock 布局 预设",
    },
    PaletteItem {
        id: "ide_layout_dual",
        label: "布局预设: 双侧工作台",
        label_en: "Layout Preset: Dual-Side Focus",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "layout preset dual side dock 布局 预设 双侧",
    },
    PaletteItem {
        id: "ide_layout_modern",
        label: "布局预设: 现代默认",
        label_en: "Layout Preset: Modern Default",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "layout preset modern default dock 布局 预设 默认",
    },
    PaletteItem {
        id: "ide_layout_zen",
        label: "布局预设: 专注模式 (Zen)",
        label_en: "Layout Preset: Zen Focus",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "layout preset zen focus distraction free 布局 专注",
    },
    PaletteItem {
        id: "ide_new_window",
        label: "新建 KDE 窗口",
        label_en: "New IDE Window",
        section: "视图",
        shortcut: "",
        icon: ProIcon::ExternalArrow,
        keywords: "new window multi window ide 新建 窗口 多窗口",
    },
    PaletteItem {
        id: "ide_expand_macro",
        label: "宏递归展开检查器 (LSP / AST)",
        label_en: "Expand Macro Recursively (LSP / AST)",
        section: "代码",
        shortcut: "⌥⌘E",
        icon: ProIcon::Code,
        keywords: "expand macro rust-analyzer preprocessor 宏展开 宏",
    },
    PaletteItem {
        id: "ide_visual_designer",
        label: "打开可视化 UI / 着色器设计器",
        label_en: "Open Visual UI & Shader Designer",
        section: "视图",
        shortcut: "⌃⌥V",
        icon: ProIcon::Sparkles,
        keywords: "visual designer html jsx xaml svg shader wgsl glsl 可视化 设计器 着色器",
    },
    PaletteItem {
        id: "ide_dotnet_hot_reload",
        label: "启动 .NET 进程内 IL 热重载 (dotnet watch)",
        label_en: "Start .NET In-Process IL Hot Reload (dotnet watch)",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "dotnet hot reload watch csharp il edit and continue 热重载",
    },
    PaletteItem {
        id: "ide_new_persistent_plugin",
        label: "新建常驻 JSON-RPC 插件 (Persistent Host)",
        label_en: "New Persistent JSON-RPC Host Plugin",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "persistent plugin host jsonrpc extension 常驻 插件",
    },
    PaletteItem {
        id: "ide_run_to_cursor",
        label: "调试: 运行到光标处",
        label_en: "Debug: Run to Cursor",
        section: "工作区",
        shortcut: "⌥F9",
        icon: ProIcon::Play,
        keywords: "debug run to cursor breakpoint 调试 运行到光标",
    },
    PaletteItem {
        id: "ts_language",
        label: "切换 TypeScript / JS 语言服务",
        label_en: "Toggle TypeScript / JS Language Server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "typescript javascript ts js lsp language server 语言服务",
    },
    PaletteItem {
        id: "python_language",
        label: "切换 Python 语言服务 (pyright)",
        label_en: "Toggle Python Language Server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "python pyright lsp language server 语言服务",
    },
    PaletteItem {
        id: "go_language",
        label: "切换 Go 语言服务 (gopls)",
        label_en: "Toggle Go Language Server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "go golang gopls lsp language server 语言服务",
    },
    PaletteItem {
        id: "ide_format",
        label: "格式化文档",
        label_en: "Format document",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⌥⇧F" } else { "Alt+Shift+F" },
        icon: ProIcon::Code,
        keywords: "format document source indentation 格式化 代码 缩进",
    },
    PaletteItem {
        id: "ide_new_file",
        label: "新建项目文件",
        label_en: "New project file",
        section: "工作区",
        shortcut: if cfg!(target_os = "macos") { "⌘N" } else { "Ctrl+N" },
        icon: ProIcon::NewChat,
        keywords: "create file source 新建 文件",
    },
    PaletteItem {
        id: "ide_new_folder",
        label: "新建项目文件夹",
        label_en: "New project folder",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::FolderPlus,
        keywords: "create folder directory 新建 目录 文件夹",
    },
    PaletteItem {
        id: "ide_rename_entry",
        label: "重命名项目条目",
        label_en: "Rename project entry",
        section: "工作区",
        shortcut: "F2",
        icon: ProIcon::Note,
        keywords: "rename file folder directory 重命名 文件 目录 文件夹",
    },
    PaletteItem {
        id: "test_explorer",
        label: "测试资源管理器",
        label_en: "Test Explorer",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "test explorer unit integration discover rerun cargo ctest dotnet klang 测试 发现 重跑",
    },
    PaletteItem {
        id: "windows_build",
        label: "Windows 远程构建",
        label_en: "Remote Windows build",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "windows remote ssh roylin msbuild msvc wpf winforms 远程 构建 编译",
    },
    PaletteItem {
        id: "dotnet_projects",
        label: "打开 .NET 解决方案与项目",
        label_en: "Open .NET solutions and projects",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::List,
        keywords: "dotnet csharp csproj sln slnx projects 解决方案 项目",
    },
    PaletteItem {
        id: "dotnet_build",
        label: "构建 .NET 解决方案或项目",
        label_en: "Build .NET solution or project",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "dotnet csharp msbuild compile 构建 编译",
    },
    PaletteItem {
        id: "dotnet_test",
        label: "测试 .NET 解决方案或项目",
        label_en: "Test .NET solution or project",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "dotnet csharp mstest xunit nunit 测试",
    },
    PaletteItem {
        id: "dotnet_run",
        label: "运行 .NET 启动项目",
        label_en: "Run .NET startup project",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Play,
        keywords: "dotnet csharp run launch 运行 启动",
    },
    PaletteItem {
        id: "csharp_language",
        label: "切换 C# 语言服务",
        label_en: "Toggle the C# language server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "csharp roslyn lsp completion diagnostics 补全 诊断 代码跳转",
    },
    PaletteItem {
        id: "build_project",
        label: "构建当前项目",
        label_en: "Build current project",
        section: "工作区",
        shortcut: "F6",
        icon: ProIcon::Bolt,
        keywords: "build cargo cmake 构建 编译",
    },
    PaletteItem {
        id: "launch_profiles",
        label: "启动配置",
        label_en: "Launch profiles",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Sliders,
        keywords: "launch run debug arguments environment variables working directory 启动 运行 调试 参数 环境变量",
    },
    PaletteItem {
        id: "debug_start",
        label: "开始或继续调试",
        label_en: "Start or continue debugging",
        section: "工作区",
        shortcut: "F5",
        icon: ProIcon::Bolt,
        keywords: "debug lldb dap cargo breakpoint 调试 断点",
    },
    PaletteItem {
        id: "rust_language",
        label: "切换 Rust 语言服务",
        label_en: "Toggle Rust language server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "rust-analyzer lsp completion diagnostics 补全 诊断 代码跳转",
    },
    PaletteItem {
        id: "cpp_language",
        label: "切换 C/C++ 语言服务",
        label_en: "Toggle C/C++ language server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "clangd cpp c++ lsp completion diagnostics 补全 诊断 代码跳转",
    },
    PaletteItem {
        id: "k_language",
        label: "切换 K 语言服务",
        label_en: "Toggle K language server",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Code,
        keywords: "klang lsp completion diagnostics 诊断 补全 代码跳转",
    },
    PaletteItem {
        id: "k_entry",
        label: "将当前文件设为 K 程序入口",
        label_en: "Set current file as K entry point",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::List,
        keywords: "klang entry main k 程序 入口",
    },
    PaletteItem {
        id: "k_check",
        label: "检查 K 程序",
        label_en: "Check K program",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "klang k check diagnostics 项目 检查 诊断",
    },
    PaletteItem {
        id: "k_build",
        label: "构建 K 程序",
        label_en: "Build K program",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Bolt,
        keywords: "klang k build compile 构建 编译",
    },
    PaletteItem {
        id: "k_run",
        label: "运行 K 程序 · JIT",
        label_en: "Run K program · JIT",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Play,
        keywords: "klang k run launch 运行 启动",
    },
    PaletteItem {
        id: "k_run_native",
        label: "运行 K 程序 · 原生",
        label_en: "Run K program · Native",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Play,
        keywords: "klang k build run native 原生 运行",
    },
    PaletteItem {
        id: "k_test",
        label: "测试 K 工作区",
        label_en: "Test K workspace",
        section: "工作区",
        shortcut: "",
        icon: ProIcon::Check,
        keywords: "klang k test 测试",
    },
    PaletteItem {
        id: "office_gallery",
        label: "打开文档库",
        label_en: "Open documents",
        section: "文档",
        shortcut: "",
        icon: ProIcon::PageDoc,
        keywords: "office gallery templates files word excel ppt 办公 画布 模板 画廊",
    },
    PaletteItem {
        id: "open_file",
        label: "打开文件…",
        label_en: "Open file…",
        section: "文档",
        shortcut: "⌘O",
        icon: ProIcon::PageDoc,
        keywords: "open docx xlsx pptx 打开文件",
    },
    PaletteItem {
        id: "save_doc",
        label: "保存当前文件",
        label_en: "Save active file",
        section: "文档",
        shortcut: "⌘S",
        icon: ProIcon::Check,
        keywords: "save 保存",
    },
    PaletteItem {
        id: "save_as_doc",
        label: "另存为…",
        label_en: "Save as…",
        section: "文档",
        shortcut: "⇧⌘S",
        icon: ProIcon::Download,
        keywords: "save as 另存为",
    },
    PaletteItem {
        id: "new_docx",
        label: "新建文稿",
        label_en: "New document",
        section: "文档",
        shortcut: "",
        icon: ProIcon::PageDoc,
        keywords: "new word docx 新建文档",
    },
    PaletteItem {
        id: "new_xlsx",
        label: "新建电子表格",
        label_en: "New spreadsheet",
        section: "文档",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "new excel xlsx 新建表格",
    },
    PaletteItem {
        id: "new_pptx",
        label: "新建演示文稿",
        label_en: "New presentation",
        section: "文档",
        shortcut: "",
        icon: ProIcon::Note,
        keywords: "new ppt pptx slides 新建演示",
    },
    PaletteItem {
        id: "toggle_docs",
        label: "切换右侧面板",
        label_en: "Toggle right panel",
        section: "视图",
        shortcut: "⌘J",
        icon: ProIcon::SidebarRight,
        keywords: "split docs toggle 分栏 文档区",
    },
    PaletteItem {
        id: "toggle_wide",
        label: "切换宽幅面板",
        label_en: "Toggle wide panel",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Expand,
        keywords: "wide canvas 宽幅 展开文档",
    },
    PaletteItem {
        id: "toggle_sidebar",
        label: "切换侧栏",
        label_en: "Toggle sidebar",
        section: "视图",
        shortcut: "⌘.",
        icon: ProIcon::SidebarLeft,
        keywords: "sidebar rail 侧边栏 导航",
    },
    PaletteItem {
        id: "toggle_theme",
        label: "切换浅色或深色",
        label_en: "Toggle light or dark appearance",
        section: "视图",
        shortcut: "",
        icon: ProIcon::Eye,
        keywords: "theme dark light 深色 浅色 夜间",
    },
    PaletteItem {
        id: "open_settings",
        label: "打开设置",
        label_en: "Open settings",
        section: "系统与设置",
        shortcut: "⌘,",
        icon: ProIcon::Sliders,
        keywords: "settings preferences agents skills usage logs 设置 控制中心 偏好",
    },
    PaletteItem {
        id: "provider_health",
        label: "智能体与账号",
        label_en: "Providers and accounts",
        section: "系统与设置",
        shortcut: "",
        icon: ProIcon::Sliders,
        keywords: "agents models codex claude gemini 智能体 模型 账号 安装",
    },
    PaletteItem {
        id: "remote_pair",
        label: "连接远端设备",
        label_en: "Connect a remote device",
        section: "系统与设置",
        shortcut: "",
        icon: ProIcon::Link,
        keywords: "remote pair hmac code 远端 配对 短码 双向控制",
    },
    PaletteItem {
        id: "schedules",
        label: "查看定时任务",
        label_en: "Open scheduled tasks",
        section: "系统与设置",
        shortcut: "",
        icon: ProIcon::Clock,
        keywords: "schedule cron automation 定时 排程 自动化 关联会话",
    },
    PaletteItem {
        id: "usage_analytics",
        label: "查看用量",
        label_en: "View usage",
        section: "系统与设置",
        shortcut: "⇧⌘U",
        icon: ProIcon::UsageChart,
        keywords: "usage tokens cache quota heatmap rings 用量 缓存 额度 热力图",
    },
    PaletteItem {
        id: "logs_stream",
        label: "查看诊断日志",
        label_en: "View diagnostics",
        section: "系统与设置",
        shortcut: "⇧⌘L",
        icon: ProIcon::Memory,
        keywords: "logs diagnostics stream trace 日志 诊断 事件",
    },
    PaletteItem {
        id: "github_issue",
        label: "一键提交 GitHub Issue / 反馈问题…",
        label_en: "Submit GitHub Issue / Feedback…",
        section: "系统与设置",
        shortcut: "⌥⌘B",
        icon: ProIcon::GitBranch,
        keywords: "github issue bug report feedback 提交 问题 反馈 议题 缺陷",
    },
    PaletteItem {
        id: "start_http",
        label: "共享当前对话",
        label_en: "Share current thread",
        section: "智能体与共享",
        shortcut: "",
        icon: ProIcon::ExternalArrow,
        keywords: "share http feed 共享 链接",
    },
    PaletteItem {
        id: "http_sub",
        label: "查看共享对话…",
        label_en: "Open shared thread…",
        section: "智能体与共享",
        shortcut: "",
        icon: ProIcon::Globe,
        keywords: "subscribe http 打开共享 订阅",
    },
    PaletteItem {
        id: "second_win",
        label: "在新窗口查看对话",
        label_en: "View thread in a new window",
        section: "智能体与共享",
        shortcut: "",
        icon: ProIcon::Copy,
        keywords: "second window 新窗口 双窗口",
    },
    PaletteItem {
        id: "open_docx",
        label: "打开会议纪要示例",
        label_en: "Open meeting notes sample",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::PageDoc,
        keywords: "sample word minutes 示例 纪要",
    },
    PaletteItem {
        id: "open_xlsx",
        label: "打开预算表示例",
        label_en: "Open budget sample",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::Grid,
        keywords: "sample excel formulas 示例 预算",
    },
    PaletteItem {
        id: "open_pptx",
        label: "打开演示文稿示例",
        label_en: "Open slide deck sample",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::Note,
        keywords: "sample ppt deck 示例 演示",
    },
    PaletteItem {
        id: "demo_chat",
        label: "打开演示对话",
        label_en: "Open demo thread",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::Sparkles,
        keywords: "demo chat 示例对话",
    },
    PaletteItem {
        id: "coedit_word",
        label: "演练协同编辑文稿",
        label_en: "Try document co-editing",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::GitBranch,
        keywords: "coedit word 协同 双写 段落",
    },
    PaletteItem {
        id: "coedit_excel",
        label: "演练协同编辑表格",
        label_en: "Try spreadsheet co-editing",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::GitBranch,
        keywords: "coedit excel 协同 双写 冲突 单元格",
    },
    PaletteItem {
        id: "coedit_ppt",
        label: "演练协同编辑演示文稿",
        label_en: "Try presentation co-editing",
        section: "示例演练",
        shortcut: "",
        icon: ProIcon::GitBranch,
        keywords: "coedit ppt 协同 双写 幻灯片",
    },
];

fn build_saved_copy_path(original: &Path, fallback_dir: &Path) -> PathBuf {
    let stem = original
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let clean_stem = stem.strip_suffix(".saved").unwrap_or(stem);
    let ext = original
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("docx");
    let dir = original.parent().unwrap_or(fallback_dir);
    dir.join(format!("{clean_stem}.saved.{ext}"))
}


fn reply_markdown<'a>(messages: impl Iterator<Item = &'a str>) -> String {
    messages
        .filter(|message| !message.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod reply_copy_tests {
    #[test]
    fn whole_reply_preserves_indentation_and_hard_breaks() {
        let parts = ["    val = 2\n", " \n", "End  \nnext\n"];
        assert_eq!(
            super::reply_markdown(parts.into_iter()),
            "    val = 2\n\n\nEnd  \nnext\n"
        );
    }
}

#[cfg(test)]
mod composer_draft_tests {
    use super::{ComposerDrafts, DraftLocation, QueuedPrompt};
    use std::path::PathBuf;
    use uuid::Uuid;

    #[test]
    fn switching_project_and_chat_restores_their_own_drafts_and_attachments() {
        let first = PathBuf::from("/test/first");
        let second = DraftLocation::Project("/test/second".into());
        let chat = DraftLocation::Chat(Uuid::new_v4());
        let mut drafts = ComposerDrafts::new(first.clone());
        let attachment = first.join("notes.md");
        assert!(drafts.switch(DraftLocation::Project(first.clone()), || panic!("same editor")).is_none());
        let first_draft = QueuedPrompt { id: Uuid::new_v4(), text: "project notes".into(), attachments: vec![attachment.clone()], target: None };
        assert!(drafts.switch(chat.clone(), || first_draft).unwrap().text.is_empty());
        assert!(drafts.switch(second.clone(), || QueuedPrompt { text: "chat draft".into(), ..Default::default() }).unwrap().text.is_empty());
        let restored = drafts.switch(DraftLocation::Project(first), QueuedPrompt::default).unwrap();
        assert_eq!(restored.text, "project notes");
        assert_eq!(restored.attachments, vec![attachment]);
        assert_eq!(drafts.switch(chat, QueuedPrompt::default).unwrap().text, "chat draft");
        assert!(drafts.switch(second, QueuedPrompt::default).unwrap().attachments.is_empty());
    }
}

#[cfg(test)]
mod v015_polish_regression_tests {
    use super::*;
    use crate::ui_github_issue::IssueTargetMode;
    use std::path::PathBuf;
    use uuid::Uuid;

    #[::core::prelude::v1::test]
    fn v015_slide_scale_aware_settle_and_coordinate_translation() {
        struct SlideHarness {
            slide: kui::primitives::family::Slide,
            settled: kui::primitives::family::Slide,
            sampled: f32,
            settled_val: f32,
        }
        impl Render for SlideHarness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.sampled = self.slide.get(window, cx);
                self.settled_val = self.settled.get(window, cx);
                div()
            }
        }

        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) = app.add_window_view(|_, cx| {
            let mut slide = kui::primitives::family::Slide::new(0.0);
            slide.duration(300.0, 0.24, cx);
            // Translate coordinate frame mid-flight (scroll/reflow): position and target shift together.
            slide.translate(48.0);
            SlideHarness {
                slide,
                settled: kui::primitives::family::Slide::new(348.0),
                sampled: 0.0,
                settled_val: 0.0,
            }
        });
        window.run_until_parked();
        window.update(|_, cx| {
            let h = view.read(cx);
            assert!(
                h.sampled >= 47.5 && h.sampled <= 348.5,
                "translated slide should stay within shifted bounds [48, 348], got {}",
                h.sampled
            );
            assert_eq!(h.settled_val, 348.0);
        });
    }

    #[::core::prelude::v1::test]
    fn v015_chat_header_folder_icon_and_title_never_overlap_at_narrow_split() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("kwork_header_ws");
        std::fs::create_dir_all(&ws).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        // Seed a real writable chat with the exact long bracketed title from the bug report
        // and open split mode in a narrow window so the chat header enters compact folder mode.
        let chat_id = Uuid::new_v4();
        let info: kar::chat::ChatInfo = serde_json::from_value(serde_json::json!({
            "id": chat_id,
            "runtime": "codex",
            "protocol": "codex",
            "native_id": "sess-1",
            "workspace": ws,
            "created_ms": 1_700_000_000_000_u64,
            "program": "/test/codex",
            "approvals": "host"
        }))
        .unwrap();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.onboarding = crate::ui_onboarding::Onboarding::Hidden;
                wb.access_mode = ChatAccessMode::WriteController { chat_id };
                wb.chat_list.push(ChatListEntry {
                    info,
                    title: "[Kwork Agent Space] 聊天标题不与文件夹图标重叠回归测试".into(),
                    turn_count: 1,
                    last_status: None,
                    last_activity_ms: Some(1_700_000_000_000),
                    pending_attention: ChatPendingAttention::None,
                    pending_request_count: 0,
                });
                wb.set_sidebar_mode(SidebarMode::Expanded, cx);
                wb.layout_mode = WorkspaceLayoutMode::Split;
                wb.previous_window_width = 780.0;
                wb.split_ratio = 0.45;
                wb.split_anim.reset(0.45);
                wb.dock_reveal.reset(1.0);
                cx.notify();
            });
            window.resize(size(px(780.), px(640.)));
        });
        window.run_until_parked();

        let crumb = window
            .debug_bounds("chat-project-crumb")
            .expect("chat-project-crumb must be rendered");
        let title = window
            .debug_bounds("chat-header-title")
            .expect("chat-header-title must be rendered");
        assert!(
            f32::from(crumb.size.width) >= 20.0 && f32::from(title.size.width) > 0.0,
            "both folder crumb ({:?}) and title ({:?}) must have non-zero width",
            crumb,
            title
        );
        assert!(
            crumb.right() <= title.left() + px(0.5),
            "folder icon ({:?}) MUST NOT overlap thread title ({:?})",
            crumb,
            title
        );
    }

    #[::core::prelude::v1::test]
    fn v015_modals_escape_keybinding_notifications_focus_and_playbook_validation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("kwork_interaction_ws");
        std::fs::create_dir_all(&ws).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: ws.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) =
            app.add_window_view(|window, cx| KarWorkbench::new(config, window, cx));

        // 1. I21: `prefs.in_app_notifications` suppresses info toasts while keeping warnings visible.
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                wb.onboarding = crate::ui_onboarding::Onboarding::Hidden;
                wb.prefs.in_app_notifications = false;
                wb.toast = None;
                wb.notify_toast("Muted info toast", cx);
                assert!(
                    wb.toast.is_none(),
                    "info toast must be suppressed when in_app_notifications == false"
                );
                wb.notify_warning("Critical warning toast", cx);
                assert!(
                    wb.toast.as_ref().is_some_and(|t| t.warning),
                    "warning toast must still display when in_app_notifications == false"
                );
                wb.prefs.in_app_notifications = true;
                wb.toast = None;
                wb.notify_toast("Enabled info toast", cx);
                assert!(
                    wb.toast.as_ref().is_some_and(|t| !t.warning),
                    "info toast must display when in_app_notifications == true"
                );
            });
        });

        // 2. I19: `save_team_playbook` rejects empty title/body and returns false without closing state.
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                assert!(
                    !wb.save_team_playbook("   ".into(), String::new(), "body".into(), None, true, cx),
                    "empty playbook title must return false"
                );
                assert!(
                    wb.save_team_playbook(
                        "Release Checklist".into(),
                        "Before shipping".into(),
                        "Run cargo check and cargo test".into(),
                        None,
                        true,
                        cx,
                    ),
                    "non-empty playbook must save and return true"
                );
            });
        });

        // 3. I2: Escape while recording a keybinding in Settings cancels ONLY recording first, then closes Settings.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_settings(SettingsTab::Keybindings, cx);
                wb.recording_keybinding_cmd = Some("chat.new");
                wb.focus_handle.focus(window, cx);
                cx.notify();
            });
        });
        window.run_until_parked();
        window.simulate_keystrokes("escape");
        window.run_until_parked();
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                assert!(
                    wb.recording_keybinding_cmd.is_none(),
                    "first Escape must cancel keybinding recording"
                );
                assert!(
                    wb.settings_open,
                    "first Escape while recording must keep Settings open"
                );
            });
        });
        window.simulate_keystrokes("escape");
        window.run_until_parked();
        window.update(|_, cx| {
            view.update(cx, |wb, _| {
                assert!(!wb.settings_open, "second Escape must close Settings");
            });
        });

        // 4. I4: Opening GitHub Issue sheet closes Settings cleanly, records return focus, and keeps title_input focused.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_settings(SettingsTab::General, cx);
                assert!(wb.settings_open);
                wb.open_github_issue_sheet_with_draft(IssueTargetMode::KworkProduct, None, window, cx);
                assert!(!wb.settings_open, "opening GitHub Issue sheet must close Settings");
                assert!(wb.github_issue_sheet.open);
                assert!(wb.overlay_return_focus.is_some());
                assert!(
                    wb.github_issue_sheet
                        .title_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window),
                    "title_input must be focused on open"
                );
            });
        });
        window.run_until_parked();
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(
                    wb.github_issue_sheet
                        .title_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window),
                    "KarWorkbench::render must NOT steal focus away from GitHub Issue title_input"
                );
            });
        });

        // 5. I16: Opening a workspace code tab from TasksInbox switches main stage back to Conversation.
        window.update(|_, cx| {
            view.update(cx, |wb, cx| {
                wb.github_issue_sheet.open = false;
                wb.main_stage_view = MainStageView::TasksInbox;
                wb.open_workspace_code_tab(PathBuf::from("src/main.rs"), cx);
                assert_eq!(
                    wb.main_stage_view,
                    MainStageView::Conversation,
                    "opening code tab must reveal split stage from TasksInbox"
                );
            });
        });

        // 6. I18: `open_chat` unconditionally closes active modals and clears chat_search_open.
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                wb.open_settings(SettingsTab::General, cx);
                wb.chat_search_open = true;
                wb.open_chat(Uuid::new_v4(), window, cx);
                assert!(!wb.settings_open, "open_chat must close Settings");
                assert!(!wb.chat_search_open, "open_chat must close in-thread search");
            });
        });
        window.run_until_parked();
    }
}
