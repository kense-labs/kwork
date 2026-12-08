//! Workspace settings with a 7-page product-oriented KUI navigation rail and deep `/` search.

use crate::ui_motion::selection::{Group, SelectionStrip};
use gpui::{prelude::*, *};
use kui::{
    components::pro_chrome::{
        pro_mark_selected, pro_person_avatar, pro_pill_indicator, pro_presence,
        pro_selection_sensor, pro_spring_f32, pro_view_transition_fill,
    },
    primitives::{
        editor::{Editor, InputMode},
        family::{Slide, press},
        pro_icons::{ProIcon, pro_icon},
    },
};

use crate::{
    github_auth::{
        GITHUB_TOKEN_CREATE_URL, GitHubAuthStatus, render_github_mark_icon,
    },
    kar_bridge::{GitHubAccountAction, KarCommand},
    prefs::{DesktopPreferences, NotificationLevel, ProjectSortOrder, QuitShortcutMode},
    ui_motion::{
        Tactile, icon_button, outline_button, overflow_label, primary_button, soft_button,
        text_button,
    },
    ui_primitives::{
        FS_META, FS_TAG, FS_TITLE, FS_UI, ICON_SM, ICON_XS, R_CARD, R_CTRL, R_MODAL, R_PILL, R_SM,
        StudioPalette, UiLocale, card_box, mono_font, render_kbd, render_schedule_repeat_icon,
        render_usage_pulse_icon, settings_divider, settings_page_shell,
        settings_row_item, settings_section_title, tnum_features,
    },
    workbench::KarWorkbench,
};

struct SettingsSwitchInteraction {
    focus: FocusHandle,
    hovered: bool,
    stretch: Slide,
    _blur: Subscription,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Keybindings,
    Archived,
    Voice,
    Agents,
    Usage,
    Schedules,
    ProjectsGit,
    Devices,
    Remote,
    Logs,
    Account,
}

impl SettingsTab {
    pub const ALL: [Self; 13] = [
        Self::General,
        Self::Appearance,
        Self::Keybindings,
        Self::Archived,
        Self::Voice,
        Self::Agents,
        Self::Usage,
        Self::Schedules,
        Self::ProjectsGit,
        Self::Devices,
        Self::Remote,
        Self::Logs,
        Self::Account,
    ];

    pub const PRIMARY_NAV: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Keybindings,
        Self::Archived,
        Self::Agents,
        Self::Schedules,
        Self::Usage,
    ];

    pub fn rail_parent(self) -> Self {
        match self {
            Self::Schedules | Self::Remote | Self::Voice => Self::Schedules,
            Self::Usage | Self::ProjectsGit | Self::Devices | Self::Logs => Self::Usage,
            other => other,
        }
    }

    pub fn rail_title(self, locale: UiLocale) -> &'static str {
        match self.rail_parent() {
            Self::General => locale.pick("通用偏好", "General"),
            Self::Appearance => locale.pick("外观与字号", "Appearance"),
            Self::Keybindings => locale.pick("快捷键", "Shortcuts"),
            Self::Archived => locale.pick("已结项与归档", "Settled & Archived"),
            Self::Agents => self.title(locale),
            Self::Schedules => locale.pick("自动化与协同", "Automation & Sync"),
            Self::Usage => locale.pick("工程与维护", "Projects & System"),
            Self::Account => locale.pick("账号", "Account"),
            _ => self.title(locale),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::General => "settings-general",
            Self::Appearance => "settings-appearance",
            Self::Keybindings => "settings-keybindings",
            Self::Archived => "settings-archived",
            Self::Voice => "settings-voice",
            Self::Agents => "settings-agents",
            Self::Usage => "settings-usage",
            Self::Schedules => "settings-schedules",
            Self::ProjectsGit => "settings-projects-git",
            Self::Devices => "settings-devices",
            Self::Remote => "settings-remote",
            Self::Logs => "settings-logs",
            Self::Account => "settings-account",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "通用偏好",
            Self::Appearance => "外观与字号",
            Self::Keybindings => "快捷键",
            Self::Archived => "已结项与归档",
            Self::Voice => "语音听写",
            Self::Agents => "智能体与账号",
            Self::Usage => "用量统计",
            Self::Schedules => "定时任务",
            Self::ProjectsGit => "项目与 Git",
            Self::Devices => "移动与预览",
            Self::Remote => "多端扫码协同",
            Self::Logs => "清理与关于",
            Self::Account => "账号",
        }
    }

    pub fn title(self, locale: UiLocale) -> &'static str {
        let english = match self {
            Self::General => "General",
            Self::Appearance => "Appearance & Themes",
            Self::Keybindings => "Keybindings",
            Self::Archived => "Settled & Archived Chats",
            Self::Voice => "Voice & Dictation",
            Self::Agents => "Agents & Accounts",
            Self::Usage => "Usage & Cache",
            Self::Schedules => "Scheduled Tasks",
            Self::ProjectsGit => "Projects & Git",
            Self::Devices => "Devices & Preview",
            Self::Remote => "Sharing & Remote",
            Self::Logs => "Maintenance & About",
            Self::Account => "Account",
        };
        locale.pick(self.label(), english)
    }
}

struct DeepSettingItem {
    tab: SettingsTab,
    title_zh: &'static str,
    title_en: &'static str,
    keywords: &'static str,
}

const SETTINGS_DEEP_INDEX: &[DeepSettingItem] = &[
    DeepSettingItem {
        tab: SettingsTab::General,
        title_zh: "系统通知与提示音",
        title_en: "Thread & system notifications",
        keywords: "notification toast sound alert 通知 提醒 气泡 声音",
    },
    DeepSettingItem {
        tab: SettingsTab::General,
        title_zh: "侧边栏分组与排序",
        title_en: "Sidebar grouping and order",
        keywords: "sidebar group project sort working 侧栏 分组 排序 运行中 隐藏文件",
    },
    DeepSettingItem {
        tab: SettingsTab::General,
        title_zh: "删除/归档二次确认与 ⌘Q 防误触退出",
        title_en: "Delete/archive confirmations & ⌘Q quit mode",
        keywords: "confirm delete archive unpin terminal quit hold 二次确认 删除 归档 退出 防误触",
    },
    DeepSettingItem {
        tab: SettingsTab::Archived,
        title_zh: "已结项与归档对话管理（查看、恢复到侧边栏或清理）",
        title_en: "Settled & archived conversations (reopen, restore, or delete)",
        keywords: "settled archived history restore unarchive 已结项 归档 历史对话 恢复 取消归档",
    },
    DeepSettingItem {
        tab: SettingsTab::Appearance,
        title_zh: "多彩主题画廊（Catppuccin / Tokyo Night / Nord 等）",
        title_en: "Color theme gallery (900+ Ghostty & Omarchy themes)",
        keywords: "theme dark light catppuccin tokyo gruvbox nord dracula 主题 配色 深色 浅色",
    },
    DeepSettingItem {
        tab: SettingsTab::Appearance,
        title_zh: "界面字号、代码字体与聊天栏宽",
        title_en: "UI font scale, monospace font & chat width",
        keywords: "font size scale mono jetbrains width 字体 字号 缩放 宽度",
    },
    DeepSettingItem {
        tab: SettingsTab::Appearance,
        title_zh: "Diff 分栏/统一对比、发送键与追问排队",
        title_en: "Split vs Unified diff, Enter/⌘Enter & Queue/Steer",
        keywords: "diff split unified whitespace enter send queue steer 差异 分栏 并排 回车 发送 插话",
    },
    DeepSettingItem {
        tab: SettingsTab::Keybindings,
        title_zh: "自定义全局快捷键与冲突检测",
        title_en: "Customize keyboard shortcuts & keybindings.json",
        keywords: "keybindings shortcut hotkey cmd ctrl 快捷键 改键 按键 冲突 keybindings.json",
    },
    DeepSettingItem {
        tab: SettingsTab::Voice,
        title_zh: "本地离线 Whisper 与云端语音听写",
        title_en: "Local Whisper & cloud voice dictation",
        keywords: "voice mic stt whisper openai grok dictation 语音 麦克风 听写 口头禅 词库",
    },
    DeepSettingItem {
        tab: SettingsTab::Agents,
        title_zh: "选择默认智能体、登录和管理账号",
        title_en: "Default agent, sign-in and accounts",
        keywords: "login logout oauth api key update upgrade codex claude gemini 登录 退出 账号 默认 密钥 升级 安装",
    },
    DeepSettingItem {
        tab: SettingsTab::Agents,
        title_zh: "模型管理与新对话权限",
        title_en: "Models and permissions for new chats",
        keywords: "models & access providers & models favorite custom permission effort worktree api aster harness 模型与权限 收藏 隐藏 推理 权限 工作树 API 设置",
    },
    DeepSettingItem {
        tab: SettingsTab::Agents,
        title_zh: "添加自定义 ACP 智能体",
        title_en: "Community ACP agent registry",
        keywords: "acp community goose aider cline roo 第三方 商店 注册",
    },
    DeepSettingItem {
        tab: SettingsTab::Usage,
        title_zh: "Token 消耗、缓存命中率与账号额度监控",
        title_en: "Token usage, prompt cache & account quotas",
        keywords: "usage token cost cache quota 用量 缓存 额度 统计",
    },
    DeepSettingItem {
        tab: SettingsTab::Schedules,
        title_zh: "自定义时间、星期、分钟间隔与 Webhook 定时任务",
        title_en: "Custom schedules, cron, intervals & webhooks",
        keywords: "schedule cron timer webhook daily 定时 自动 排程 星期",
    },
    DeepSettingItem {
        tab: SettingsTab::ProjectsGit,
        title_zh: "项目管理、克隆仓库、外部编辑器与快捷命令",
        title_en: "Projects, Git clone, VS Code / Cursor / Zed & scripts",
        keywords: "project clone vscode cursor zed script 项目 克隆 编辑器 脚本",
    },
    DeepSettingItem {
        tab: SettingsTab::ProjectsGit,
        title_zh: "GitHub / GitLab / Linear 令牌、PR 策略与孤儿工作树清理",
        title_en: "GitHub / GitLab / Linear tokens, PR merge & worktree cleanup",
        keywords: "github gitlab linear pr issue commit worktree 代码托管 提交 合并 工作树 清理",
    },
    DeepSettingItem {
        tab: SettingsTab::Devices,
        title_zh: "iOS 模拟器、Android 设备与本地 localhost 网页预览",
        title_en: "iOS Simulator, Android Emulator & localhost preview",
        keywords: "ios simulator android adb ssh localhost preview 模拟器 真机 截图 预览 端口",
    },
    DeepSettingItem {
        tab: SettingsTab::Remote,
        title_zh: "手机双向派活二维码、SSH 开发机、Tailscale、Cloudflared 隧道与跨机 Peer 互连",
        title_en: "Mobile /remote QR pairing, SSH hosts, Tailscale, Cloudflared tunnel & Peer links",
        keywords: "remote pair qr lan share guest ssh tailscale cloudflared tunnel relay peer mobile 远端 配对 二维码 局域网 访客 分享 手机 隧道 跨机",
    },
    DeepSettingItem {
        tab: SettingsTab::Logs,
        title_zh: "诊断日志、缓存清理、防休眠、旧会话导入与软件更新",
        title_en: "Diagnostics, storage cleanup, caffeinate, import & updates",
        keywords: "logs cache cleanup caffeinate awake import update about version 日志 清理 缓存 防休眠 导入 更新 关于 版本",
    },
    DeepSettingItem {
        tab: SettingsTab::Account,
        title_zh: "GitHub 账号登录、个人资料与本地凭证管理",
        title_en: "GitHub account sign-in, profile, and local credentials",
        keywords: "github account login logout sign in profile avatar token gh 账号 用户 登录 退出 资料 头像",
    },
];

/// Keep the keyboard destination in the same order as the visible search results.
struct SettingsMatches {
    pages: Vec<SettingsTab>,
    items: Vec<&'static DeepSettingItem>,
}

impl SettingsMatches {
    fn for_query(query: &str) -> Self {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Self { pages: Vec::new(), items: Vec::new() };
        }
        let matches = |text: &str| text.to_lowercase().contains(&query);
        let pages = SettingsTab::ALL
            .into_iter()
            .filter(|&tab| {
                [UiLocale::Zh, UiLocale::En].into_iter().any(|locale| {
                    matches(tab.title(locale))
                        || (tab == tab.rail_parent() && matches(tab.rail_title(locale)))
                })
            })
            .collect();
        let items = SETTINGS_DEEP_INDEX
            .iter()
            .filter(|item| [item.title_zh, item.title_en, item.keywords].into_iter().any(matches))
            .take(8)
            .collect();
        Self { pages, items }
    }

    fn first(&self) -> Option<SettingsTab> {
        self.pages
            .first()
            .copied()
            .or_else(|| self.items.first().map(|item| item.tab))
    }
}

impl KarWorkbench {
    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.close_all_overlays(cx);
        self.settings_open = true;
        self.select_settings_tab(tab, cx);
    }

    pub fn toggle_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.settings_open && self.active_settings_tab == tab {
            self.close_all_overlays(cx);
        } else {
            self.open_settings(tab, cx);
        }
    }

    pub fn select_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_settings_tab = tab;
        self.recording_keybinding_cmd = None;
        match tab {
            SettingsTab::Schedules => {
                self.refresh_schedules(crate::remote_link::now_epoch_ms(), true, cx)
            }
            SettingsTab::Usage => {
                self.bridge.send(KarCommand::RefreshUsageAnalytics {
                    providers: self.providers.clone(),
                });
            }
            SettingsTab::Voice => {
                self.microphone_name = crate::hardware::Recording::microphone();
                self.refresh_voice();
            }
            SettingsTab::Devices => {
                self.device_command(None);
                if self.detected_dev_ports.is_empty() {
                    self.detected_dev_ports =
                        crate::forge_devices_voice::probe_local_dev_ports(&[]);
                }
            }
            SettingsTab::Remote => {
                self.bridge.send(KarCommand::RemoteInfra(
                    crate::kar_bridge::RemoteInfraAction::RefreshAll,
                ));
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn settings_switch(
        id: &'static str,
        label: &'static str,
        checked: bool,
        change: fn(&mut Self, &mut Context<Self>),
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let phase = pro_spring_f32((id, 0usize), u8::from(checked) as f32, 0.16, window, cx)
            .clamp(0., 1.);
        let interaction = window.use_keyed_state((id, 1usize), cx, |window, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let blur = cx.on_blur(
                &focus,
                window,
                |state: &mut SettingsSwitchInteraction, _, cx| {
                    state.stretch.set(0., cx);
                    cx.notify();
                },
            );
            SettingsSwitchInteraction {
                focus,
                hovered: false,
                stretch: Slide::snappy(0.),
                _blur: blur,
            }
        });
        let (focus, hovered, stretch) = interaction.update(cx, |state, cx| {
            (
                state.focus.clone(),
                state.hovered,
                state.stretch.get(window, cx).clamp(0., 1.) * 3.,
            )
        });
        let keyboard_focus = focus.is_focused(window) && window.last_input_was_keyboard();
        let (ink, thumb) = if s.dark { (white(), black()) } else { (black(), white()) };
        let hover_tint = if hovered { 0.12 } else { 0. };
        let track = hsla(0., 0., 0.5, 1.).blend(ink.opacity(0.78 * phase + hover_tint));
        let control = div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(checked.into())
            .track_focus(&focus)
            .tab_stop(true)
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .w(px(30.))
                    .h(px(18.))
                    .rounded_full()
                    .bg(track)
                    .child(
                        div()
                            .absolute()
                            .left(px(2. + phase * (12. - stretch)))
                            .top(px(2.))
                            .w(px(14. + stretch))
                            .h(px(14.))
                            .rounded_full()
                            .bg(thumb),
                    )
                    .when(keyboard_focus, |track| {
                        track.child(
                            div()
                                .absolute()
                                .top(px(-2.))
                                .bottom(px(-2.))
                                .left(px(-2.))
                                .right(px(-2.))
                                .rounded_full()
                                .border_1()
                                .border_color(ink),
                        )
                    }),
            )
            .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "tab" => {
                        if ev.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    "space" | "enter"
                        if !ev.keystroke.modifiers.platform
                            && !ev.keystroke.modifiers.control
                            && !ev.keystroke.modifiers.alt =>
                    {
                        change(wb, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .on_click(cx.listener(move |wb, _, _, cx| change(wb, cx)));
        interaction.update(cx, |_, cx| {
            press(control, cx, |state| &mut state.stretch)
                .on_hover(cx.listener(|state, hovered, _, cx| {
                    state.hovered = *hovered;
                    if !hovered {
                        state.stretch.set(0., cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        })
    }

    fn render_general_settings(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let stacked = f32::from(window.viewport_size().width) < 620.;

        // 1. Notifications
        let notif_strip = SelectionStrip::options(
            "general-notif-level",
            loc.pick("系统通知提醒", "System notifications"),
            Group::Choices,
            NotificationLevel::ALL.map(|lv| (lv, lv.label(loc))),
            self.prefs.system_notifications,
            s,
            cx,
            |wb, lv, _, cx| {
                wb.prefs.system_notifications = lv;
                wb.save_prefs();
                cx.notify();
            },
        );
        let in_app_sw = Self::settings_switch(
            "general-in-app-notif",
            loc.pick("应用内气泡提醒", "In-app toast notifications"),
            self.prefs.in_app_notifications,
            |wb, cx| {
                wb.prefs.in_app_notifications = !wb.prefs.in_app_notifications;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let sound_sw = Self::settings_switch(
            "general-notif-sound",
            loc.pick("通知提示音", "Notification sound"),
            self.prefs.notification_sound,
            |wb, cx| {
                wb.prefs.notification_sound = !wb.prefs.notification_sound;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );

        let notif_box = card_box(s)
            .flex()
            .flex_col()
            .child(settings_row_item(
                loc.pick("对话状态系统通知", "Thread notifications"),
                loc.pick(
                    "后台对话完成、报错或需要你审批权限时发送 macOS 系统横幅通知。",
                    "System alerts when a background thread finishes, fails, or needs approval.",
                ),
                notif_strip.into_any_element(),
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("应用内消息气泡", "In-app notifications"),
                loc.pick(
                    "应用处于前台时展示轻量状态提示条。",
                    "Show subtle toast alerts while Kwork has focus.",
                ),
                in_app_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("伴随系统提示音", "Notification sound"),
                loc.pick(
                    "触发系统通知时播放清脆提示音（可点击右侧发送一条测试通知）。",
                    "Play Glass sound when sending system notifications.",
                ),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        soft_button("general-test-notif", loc.pick("测试通知", "Test"), s).on_press(
                            cx,
                            |wb, _, cx| {
                                crate::forge_devices_voice::send_macos_notification(
                                    "Kwork 通知测试",
                                    "后台对话需要确认或已完成时将在此处提醒你",
                                    wb.prefs.notification_sound,
                                );
                                wb.notify_toast("已发送系统测试通知", cx);
                            },
                        ),
                    )
                    .child(sound_sw)
                    .into_any_element(),
                stacked,
                s,
            ));

        // 2. Sidebar & Workspace
        let sidebar_sw = Self::settings_switch(
            "settings-show-sidebar",
            loc.pick("显示左侧导航栏", "Show sidebar"),
            self.sidebar_open,
            |wb, cx| wb.toggle_sidebar(cx),
            s,
            window,
            cx,
        );
        let running_first_switch = Self::settings_switch(
            "general-working-section",
            loc.pick("优先显示进行中的对话", "Show working chats first"),
            self.prefs.sidebar_working_section,
            |wb, cx| {
                wb.prefs.sidebar_working_section = !wb.prefs.sidebar_working_section;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let proj_order_strip = SelectionStrip::options(
            "general-proj-order",
            loc.pick("项目排序方式", "Project order"),
            Group::Choices,
            ProjectSortOrder::ALL.map(|o| (o, o.label(loc))),
            self.prefs.sidebar_project_order,
            s,
            cx,
            |wb, order, _, cx| {
                wb.prefs.sidebar_project_order = order;
                wb.save_prefs();
                cx.notify();
            },
        );
        let hidden_files_sw = Self::settings_switch(
            "settings-hidden-files",
            loc.pick("文件树显示隐藏文件", "Show hidden files"),
            self.tree_show_hidden,
            |wb, cx| {
                wb.tree_show_hidden = !wb.tree_show_hidden;
                wb.prefs.tree_show_hidden = wb.tree_show_hidden;
                wb.save_prefs();
                wb.bridge.send(KarCommand::RefreshWorkspaceTree {
                    workspace: wb.effective_workspace_dir(),
                    show_hidden: wb.tree_show_hidden,
                });
                cx.notify();
            },
            s,
            window,
            cx,
        );

        let unpin_sw = Self::settings_switch(
            "general-confirm-unpin",
            loc.pick("取消置顶前二次确认", "Unpin confirmation"),
            self.prefs.confirm_unpin,
            |wb, cx| {
                wb.prefs.confirm_unpin = !wb.prefs.confirm_unpin;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let archive_sw = Self::settings_switch(
            "general-confirm-archive",
            loc.pick("归档对话前二次确认", "Archive confirmation"),
            self.prefs.confirm_archive,
            |wb, cx| {
                wb.prefs.confirm_archive = !wb.prefs.confirm_archive;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let delete_sw = Self::settings_switch(
            "general-confirm-delete",
            loc.pick("删除对话前确认", "Delete confirmation"),
            self.prefs.confirm_delete,
            |wb, cx| {
                wb.prefs.confirm_delete = !wb.prefs.confirm_delete;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let term_close_sw = Self::settings_switch(
            "general-confirm-terminal-close",
            loc.pick("关闭运行中的终端前确认", "Terminal close confirmation"),
            self.prefs.confirm_terminal_close,
            |wb, cx| {
                wb.prefs.confirm_terminal_close = !wb.prefs.confirm_terminal_close;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );
        let quit_strip = SelectionStrip::options(
            "general-quit-shortcut",
            loc.pick("退出防误触", "Quit shortcut"),
            Group::Choices,
            QuitShortcutMode::ALL.map(|m| (m, m.label(loc))),
            self.prefs.quit_shortcut_mode,
            s,
            cx,
            |wb, mode, _, cx| {
                wb.prefs.quit_shortcut_mode = mode;
                wb.save_prefs();
                cx.notify();
            },
        );

        let more_open_state =
            window.use_keyed_state("settings-general-more-open", cx, |_, _| false);
        let more_open = *more_open_state.read(cx);
        let more_toggle_state = more_open_state.clone();

        let archived_count = self
            .chat_list
            .iter()
            .filter(|e| {
                self.deferred_delete_chat
                    .as_ref()
                    .is_none_or(|(id, _, _)| *id != e.info.id)
                    && (self.settled_chats.contains(&e.info.id)
                        || self
                            .sidebar_metadata
                            .get(&e.info.id)
                            .is_some_and(|m| m.archived || m.settled))
            })
            .count();
        let manage_archived_btn = soft_button(
            "general-open-archived-tab",
            format!(
                "{} ({archived_count})",
                loc.pick("查看与管理", "Manage")
            ),
            s,
        )
        .on_press(cx, |wb, _, cx| wb.select_settings_tab(SettingsTab::Archived, cx));

        let sidebar_box = card_box(s)
            .flex()
            .flex_col()
            .child(settings_row_item(
                loc.pick("显示左侧会话栏", "Show sidebar"),
                loc.pick("在左侧显示项目文件夹和历史对话。", "Keep projects and threads visible beside the stage."),
                sidebar_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("把进行中的对话置顶", "Show working chats first"),
                loc.pick("在每个文件夹里优先显示正在工作或等待确认的对话。", "Show working chats first in each folder."),
                running_first_switch,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("已结项与归档对话", "Settled & archived chats"),
                loc.pick(
                    "已结项与归档的对话统一收纳在设置中，保持侧边栏清爽。",
                    "Keep settled and archived threads organized inside Settings.",
                ),
                manage_archived_btn.into_any_element(),
                stacked,
                s,
            ));

        let confirm_box = card_box(s)
            .flex()
            .flex_col()
            .child(settings_row_item(
                loc.pick("删除对话前确认", "Delete confirmation"),
                loc.pick("移除本地对话记录前开启二次确认保护，防止手滑误删。", "Protect threads from accidental deletion."),
                delete_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("退出应用防误触（⌘Q）", "Quit shortcut safety"),
                loc.pick("防止切换窗口时误按 ⌘Q 打断正在执行的任务。", "Prevent accidental ⌘Q while tasks are running."),
                quit_strip.into_any_element(),
                stacked,
                s,
            ));

        let advanced_box = card_box(s)
            .flex()
            .flex_col()
            .child(settings_row_item(
                loc.pick("项目列表排序方式", "Project order"),
                loc.pick("侧边栏项目文件夹的排列顺序。", "Order of projects in the sidebar."),
                proj_order_strip.into_any_element(),
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("文件列表显示隐藏文件", "Show hidden files"),
                loc.pick("在文件浏览器中显示以点开头的配置文件（如 .env、.github）。", "Include dotfiles in the workspace file tree."),
                hidden_files_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("取消置顶前二次确认", "Unpin confirmation"),
                loc.pick("将置顶的重要对话移出前提示确认。", "Confirm before unpinning a thread."),
                unpin_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("归档对话前二次确认", "Archive confirmation"),
                loc.pick("点击归档按钮时需再点一次确认。", "Confirm before archiving a thread."),
                archive_sw,
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("关闭运行中的终端前确认", "Terminal close confirmation"),
                loc.pick("终端仍有命令运行时，关闭前提示确认。", "Ask before closing active terminals."),
                term_close_sw,
                stacked,
                s,
            ));

        // 4. Language & Time Format
        let language_btn = soft_button(
            "settings-ui-language",
            loc.pick("简体中文 · 点击切换 English", "English · Switch to 中文"),
            s,
        )
        .on_press(cx, |wb, window, cx| wb.toggle_ui_locale(window, cx));

        let time_24h_sw = Self::settings_switch(
            "general-24h-time",
            loc.pick("使用 24 小时制时间", "Use 24-hour clock"),
            self.prefs.time_format_24h,
            |wb, cx| {
                wb.prefs.time_format_24h = !wb.prefs.time_format_24h;
                wb.save_prefs();
                cx.notify();
            },
            s,
            window,
            cx,
        );

        let locale_box = card_box(s)
            .flex()
            .flex_col()
            .child(settings_row_item(
                loc.pick("界面显示语言", "Interface language"),
                loc.pick("即时切换工作台导航、办公套件工具栏与提示文案语言。", "Switch workbench and Office editor language."),
                language_btn.into_any_element(),
                stacked,
                s,
            ))
            .child(settings_divider(s))
            .child(settings_row_item(
                loc.pick("24 小时制时间戳", "24-hour timestamps"),
                loc.pick("在对话历史、定时任务与诊断日志中使用 24 小时格式。", "Format timestamps in 24-hour notation."),
                time_24h_sw,
                stacked,
                s,
            ));

        div()
            .id("settings-general-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                settings_page_shell()
                    .child(
                        div()
                            .child(settings_section_title(loc.pick("语言与时间显示", "Language & Time"), s))
                            .child(locale_box),
                    )
                    .child(
                        div()
                            .child(settings_section_title(loc.pick("欢迎动画", "Welcome animation"), s))
                            .child(div().flex().child(
                                text_button("general-replay-intro", loc.pick("播放动画", "Play animation"), s)
                                    .on_press(cx, |wb, window, cx| wb.replay_intro(window, cx)),
                            )),
                    )
                    .child(
                        div()
                            .child(settings_section_title(loc.pick("对话列表与侧边栏", "Sidebar"), s))
                            .child(sidebar_box),
                    )
                    .child(
                        div()
                            .child(settings_section_title(loc.pick("消息通知提醒", "Notifications"), s))
                            .child(notif_box),
                    )
                    .child(
                        div()
                            .child(settings_section_title(loc.pick("防误触保护", "Safety"), s))
                            .child(confirm_box),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                soft_button(
                                    "general-toggle-more",
                                    if more_open {
                                        loc.pick("收起更多细节选项 ▴", "Hide extra options ▴")
                                    } else {
                                        loc.pick("展开更多细节选项（隐藏文件 / 排序 / 细粒度确认） ▾", "More options ▾")
                                    },
                                    s,
                                )
                                .on_press(cx, move |_, _, cx| {
                                    more_toggle_state.update(cx, |v, cx| {
                                        *v = !*v;
                                        cx.notify();
                                    });
                                }),
                            )
                            .when(more_open, |d| d.child(advanced_box)),
                    ),
            )
            .into_any_element()
    }

    fn render_archived_threads_settings(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let now_ms = crate::remote_link::now_epoch_ms();
        let filter_ed = window.use_keyed_state("settings-archived-filter", cx, |win, cx| {
            let mut ed = Editor::new(
                loc.pick("搜索已结项或归档对话", "Filter settled & archived"),
                InputMode::Search,
                win,
                cx,
            );
            ed.font_size = FS_UI;
            ed.set_placeholder(loc.pick(
                "按对话标题或所属项目筛选…",
                "Filter by title or project…",
            ));
            ed
        });
        let query = filter_ed.read(cx).value().trim().to_lowercase();
        let filter_focus = filter_ed.focus_handle(cx);

        let mut entries: Vec<_> = self
            .chat_list
            .iter()
            .filter(|e| {
                self.deferred_delete_chat
                    .as_ref()
                    .is_none_or(|(id, _, _)| *id != e.info.id)
                    && (self.settled_chats.contains(&e.info.id)
                        || self
                            .sidebar_metadata
                            .get(&e.info.id)
                            .is_some_and(|m| m.archived || m.settled))
            })
            .collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.last_activity_ms.unwrap_or(0)));

        let total_count = entries.len();
        if !query.is_empty() {
            entries.retain(|e| {
                let proj = self
                    .project_registry
                    .project_for_chat(&e.info.workspace, e.info.id)
                    .map(|p| p.name.as_str())
                    .or_else(|| e.info.workspace.file_name()?.to_str())
                    .map_or("Kwork", crate::studio_hub::project_display_name);
                e.title.to_lowercase().contains(&query) || proj.to_lowercase().contains(&query)
            });
        }

        let search_box = div()
            .h(px(34.))
            .w_full()
            .px(px(10.))
            .rounded(px(R_SM))
            .bg(s.card)
            .border_1()
            .border_color(if filter_focus.is_focused(window) {
                s.pro.accent_info
            } else {
                s.line
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .child(pro_icon(ProIcon::Search, 14., s.muted))
            .child(div().flex_1().min_w_0().h(px(20.)).child(filter_ed));

        let list_card: AnyElement = if entries.is_empty() {
            card_box(s)
                .p(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(pro_icon(ProIcon::Inbox, 22., s.muted))
                .child(
                    div()
                        .text_size(s.font_size(FS_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .child(if total_count == 0 {
                            loc.pick("暂无已结项或归档的对话", "No settled or archived chats")
                        } else {
                            loc.pick("未找到匹配的对话", "No matching chats")
                        }),
                )
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "在侧边栏对话右侧菜单中选择「标记为已结项」或「归档对话」后，会集中收纳在此处。",
                            "Threads marked as settled or archived from the sidebar appear here.",
                        )),
                )
                .into_any_element()
        } else {
            let mut list = card_box(s).flex().flex_col();
            for (idx, entry) in entries.into_iter().enumerate() {
                if idx > 0 {
                    list = list.child(settings_divider(s));
                }
                let chat_id = entry.info.id;
                let is_archived = self
                    .sidebar_metadata
                    .get(&chat_id)
                    .is_some_and(|m| m.archived);
                let is_settled = self.settled_chats.contains(&chat_id)
                    || self
                        .sidebar_metadata
                        .get(&chat_id)
                        .is_some_and(|m| m.settled);
                let proj_name = self
                    .project_registry
                    .project_for_chat(&entry.info.workspace, chat_id)
                    .map(|p| p.name.as_str())
                    .or_else(|| entry.info.workspace.file_name()?.to_str())
                    .map_or("Kwork", crate::studio_hub::project_display_name)
                    .to_owned();
                let title = if entry.turn_count == 0 && entry.title == "新对话" {
                    loc.pick("新对话", "New thread").to_owned()
                } else {
                    entry.title.clone()
                };
                let del_title = title.clone();
                let age = crate::types::localized_relative_age(entry.last_activity_ms, now_ms, loc);
                let badge_text = if is_archived {
                    loc.pick("已归档", "Archived")
                } else {
                    loc.pick("已结项", "Settled")
                };

                list = list.child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            Tactile::ghost(("archived-open-row", idx), s)
                                .flex_1()
                                .min_w_0()
                                .py(px(4.))
                                .px(px(6.))
                                .radius(R_SM)
                                .gap(px(10.))
                                .child(pro_icon(ProIcon::Thread, 15., s.muted))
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
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(s.font_size(FS_UI))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(s.ink)
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(R_PILL))
                                                        .bg(s.soft)
                                                        .text_size(s.font_size(FS_TAG))
                                                        .text_color(s.muted)
                                                        .child(badge_text),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .truncate()
                                                .child(if age.is_empty() {
                                                    proj_name
                                                } else {
                                                    format!("{proj_name} · {age}")
                                                }),
                                        ),
                                )
                                .on_press(cx, move |wb, win, cx| {
                                    wb.close_all_overlays(cx);
                                    wb.open_chat(chat_id, win, cx);
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    soft_button(
                                        SharedString::from(format!("archived-restore-{chat_id}")),
                                        loc.pick("移回对话栏", "Restore"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        if is_archived {
                                            wb.bridge.send(KarCommand::UpdateSidebar {
                                                chat_id,
                                                action: crate::kar_bridge::SidebarAction::Archive(
                                                    false,
                                                ),
                                            });
                                        }
                                        if is_settled {
                                            wb.settled_chats.remove(&chat_id);
                                            wb.prefs.settled_chats.remove(&chat_id);
                                            wb.save_prefs();
                                            wb.bridge.send(KarCommand::UpdateSidebar {
                                                chat_id,
                                                action: crate::kar_bridge::SidebarAction::Settle(
                                                    false,
                                                ),
                                            });
                                        }
                                        wb.notify_toast(
                                            loc.pick(
                                                "已将对话恢复到左侧列表",
                                                "Restored chat to sidebar",
                                            ),
                                            cx,
                                        );
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    icon_button(
                                        SharedString::from(format!("archived-delete-{chat_id}")),
                                        ProIcon::Trash,
                                        loc.pick("删除对话", "Delete chat"),
                                        s,
                                    )
                                    .on_press(cx, move |wb, _, cx| {
                                        wb.stage_deferred_chat_delete(
                                            chat_id,
                                            del_title.clone(),
                                            cx,
                                        );
                                    }),
                                ),
                        ),
                );
            }
            list.into_any_element()
        };

        div()
            .id("settings-archived-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                settings_page_shell()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(settings_section_title(
                                loc.pick("已结项与归档记录", "Settled & Archived Threads"),
                                s,
                            ))
                            .child(search_box)
                            .child(list_card),
                    ),
            )
            .into_any_element()
    }

    fn render_github_avatar_circle(
        &self,
        display_name: &str,
        side: f32,
        s: &StudioPalette,
        cx: &App,
    ) -> AnyElement {
        if let Some(image) = self.github_avatar_image.clone() {
            div()
                .flex_none()
                .size(px(side))
                .rounded_full()
                .overflow_hidden()
                .border_1()
                .border_color(s.line)
                .bg(s.soft)
                .child(
                    img(image)
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element()
        } else {
            pro_person_avatar(display_name, side, false, None, cx).into_any_element()
        }
    }

    /// Bottom-left pinned user profile card inside the Settings rail, styled in Kwork's
    /// monochrome editorial language (light & dark).
    fn render_settings_rail_account_card(
        &self,
        active_tab: SettingsTab,
        compact: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let selected = active_tab == SettingsTab::Account;

        let (leading, title, subtitle, tooltip_text): (AnyElement, String, String, String) =
            match &self.github_auth_status {
                GitHubAuthStatus::SignedIn(profile) => {
                    let name = profile.display_name().to_owned();
                    let sub = profile.subtitle();
                    let tip = format!("{name} · @{}\n{}", profile.login, loc.pick("查看账号设置", "Account settings"));
                    (
                        self.render_github_avatar_circle(&name, 30., s, cx),
                        name,
                        sub,
                        tip,
                    )
                }
                GitHubAuthStatus::Authenticating | GitHubAuthStatus::DeviceCodeReady(_) => (
                    div()
                        .flex_none()
                        .size(px(30.))
                        .rounded_full()
                        .bg(s.soft)
                        .border_1()
                        .border_color(s.line)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui_motion::isolated_spinner(
                            "settings-gh-rail-spin",
                            14.,
                            s.ink,
                            window,
                            cx,
                        ))
                        .into_any_element(),
                    loc.pick("正在连接 GitHub", "Connecting GitHub").to_owned(),
                    loc.pick("点击查看授权状态", "View verification status").to_owned(),
                    loc.pick("正在登录 GitHub", "Signing in with GitHub").to_owned(),
                ),
                GitHubAuthStatus::SignedOut | GitHubAuthStatus::Error(_) => (
                    div()
                        .flex_none()
                        .size(px(30.))
                        .rounded_full()
                        .bg(s.soft)
                        .border_1()
                        .border_color(s.line)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_github_mark_icon(16., s.ink))
                        .into_any_element(),
                    loc.pick("登录 GitHub", "Sign in with GitHub").to_owned(),
                    loc.pick("账号与仓库协作", "Account & GitHub sync").to_owned(),
                    loc.pick("使用 GitHub 账号登录 Kwork", "Sign in with GitHub").to_owned(),
                ),
            };

        let card_btn = Tactile::ghost("settings-rail-account-card", s)
            .w_full()
            .px(px(if compact { 4. } else { 8. }))
            .py(px(7.))
            .gap(px(9.))
            .radius(R_SM)
            .lit(selected)
            .lit_fill(s.sidebar_selected)
            .aria(tooltip_text.clone())
            .when(compact, |b| b.justify_center().tip(tooltip_text))
            .child(leading)
            .when(!compact, |b| {
                b.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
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
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.muted)
                                .truncate()
                                .child(subtitle),
                        ),
                )
            })
            .on_press(cx, |wb, _, cx| {
                wb.select_settings_tab(SettingsTab::Account, cx);
            });

        div()
            .flex_none()
            .w_full()
            .pt(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .child(card_btn)
    }

    fn render_account_settings(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let stacked = f32::from(window.viewport_size().width) < 620.;

        let mut shell = settings_page_shell().child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(s.font_size(FS_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.ink)
                        .child(loc.pick("账号与身份", "Account")),
                )
                .child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(loc.pick(
                            "管理你的 GitHub 登录身份、个人资料与本地凭证安全。",
                            "Manage your GitHub identity, profile details, and local credentials.",
                        )),
                ),
        );

        match &self.github_auth_status {
            GitHubAuthStatus::SignedIn(profile) => {
                let name = profile.display_name().to_owned();
                let login = profile.login.clone();
                let html_url = profile.html_url.clone();
                let email = profile.email.clone();
                let bio = profile.bio.clone();
                let repos = profile.public_repos;
                let followers = profile.followers;
                let source_lbl = profile.auth_source.label(loc);

                let hero_card = card_box(s)
                    .w_full()
                    .p(px(18.))
                    .rounded(px(R_CARD))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(14.))
                                    .min_w_0()
                                    .child(self.render_github_avatar_circle(&name, 52., s, cx))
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
                                                    .flex_wrap()
                                                    .gap(px(7.))
                                                    .child(
                                                        div()
                                                            .text_size(s.font_size(FS_TITLE))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(s.ink)
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.))
                                                            .py(px(1.5))
                                                            .rounded(px(R_PILL))
                                                            .bg(s.tray)
                                                            .font_family(mono_font(cx))
                                                            .text_size(s.font_size(FS_TAG))
                                                            .text_color(s.muted)
                                                            .child(format!("@{login}")),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.))
                                                            .py(px(1.5))
                                                            .rounded(px(R_PILL))
                                                            .bg(s.pro.green_soft)
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(s.font_size(FS_TAG))
                                                            .text_color(s.pro.green_ink)
                                                            .child(
                                                                div()
                                                                    .size(px(5.5))
                                                                    .rounded_full()
                                                                    .bg(s.pro.green),
                                                            )
                                                            .child(loc.pick("已登录", "Connected")),
                                                    ),
                                            )
                                            .when_some(email, |col, mail| {
                                                col.child(
                                                    div()
                                                        .text_size(s.font_size(FS_META))
                                                        .text_color(s.muted)
                                                        .truncate()
                                                        .child(mail),
                                                )
                                            })
                                            .when_some(bio, |col, text| {
                                                col.child(
                                                    div()
                                                        .text_size(s.font_size(FS_META))
                                                        .text_color(s.text)
                                                        .line_clamp(2)
                                                        .child(text),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child({
                                        let starred = self.github_kwork_starred == Some(true);
                                        let starring = self.github_kwork_starring;
                                        let star_color = if starred {
                                            s.pro.amber
                                        } else {
                                            s.pro.amber_ink
                                        };
                                        let fill = if starred {
                                            s.pro.amber_soft
                                        } else {
                                            s.tray
                                        };
                                        let hover_fill = if starred {
                                            s.pro.amber_soft.blend(s.pro.amber.opacity(0.10))
                                        } else {
                                            s.hover
                                        };
                                        let border = if starred {
                                            s.pro.amber.opacity(if s.dark { 0.42 } else { 0.36 })
                                        } else {
                                            s.line
                                        };
                                        let border_hover = if starred {
                                            s.pro.amber.opacity(if s.dark { 0.58 } else { 0.52 })
                                        } else {
                                            s.line_strong
                                        };
                                        Tactile::ghost("account-star-kwork-repo", s)
                                            .h(px(30.))
                                            .px(px(11.))
                                            .radius(R_CTRL)
                                            .gap(px(6.))
                                            .fills(fill, hover_fill)
                                            .outlined(border, border_hover)
                                            .elevated(true)
                                            .disabled(starring)
                                            .tip(if starred {
                                                loc.pick(
                                                    "在 GitHub 查看 kense-labs/kwork",
                                                    "View kense-labs/kwork on GitHub",
                                                )
                                            } else {
                                                loc.pick(
                                                    "为你喜欢的 Kwork 项目点亮一颗 Star（仅在你点击时执行）",
                                                    "Star kense-labs/kwork on GitHub (only when you click)",
                                                )
                                            })
                                            .child(crate::github_auth::render_star_icon(
                                                13.5,
                                                starred,
                                                star_color,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(s.font_size(FS_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if starred {
                                                        s.pro.amber_ink
                                                    } else {
                                                        s.ink
                                                    })
                                                    .child(if starring {
                                                        loc.pick("点亮中...", "Starring...")
                                                    } else if starred {
                                                        loc.pick("已 Star Kwork", "Starred Kwork")
                                                    } else {
                                                        loc.pick("给 Kwork 点 Star", "Star Kwork")
                                                    }),
                                            )
                                            .on_press(cx, move |wb, _, cx| {
                                                if starred {
                                                    cx.open_url(
                                                        crate::github_auth::KWORK_GITHUB_REPO_URL,
                                                    );
                                                } else if !wb.github_kwork_starring {
                                                    wb.github_kwork_starring = true;
                                                    wb.bridge.send(KarCommand::GitHubAccount(
                                                        GitHubAccountAction::StarKworkRepo,
                                                    ));
                                                    cx.notify();
                                                }
                                            })
                                    })
                                    .child(
                                        outline_button(
                                            "account-open-github-profile",
                                            loc.pick("GitHub 主页", "GitHub profile"),
                                            s,
                                        )
                                        .child(pro_icon(ProIcon::ExternalArrow, ICON_XS, s.muted))
                                        .on_press(cx, move |_, _, cx| {
                                            cx.open_url(&html_url);
                                        }),
                                    )
                                    .child(
                                        soft_button(
                                            "account-sign-out",
                                            loc.pick("退出登录", "Sign out"),
                                            s,
                                        )
                                        .ink(s.pro.red_ink, s.pro.red_ink)
                                        .on_press(cx, |wb, _, cx| {
                                            wb.bridge.send(KarCommand::GitHubAccount(
                                                GitHubAccountAction::SignOut,
                                            ));
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .child(settings_divider(s))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(18.))
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(render_github_mark_icon(13., s.muted))
                                    .child(format!(
                                        "{}：{source_lbl}",
                                        loc.pick("登录方式", "Method")
                                    )),
                            )
                            .child(format!(
                                "{}：{repos}",
                                loc.pick("公开仓库", "Public repos")
                            ))
                            .child(format!(
                                "{}：{followers}",
                                loc.pick("关注者", "Followers")
                            )),
                    );

                let sync_sw = Self::settings_switch(
                    "account-sync-agent-space",
                    loc.pick("同步 GitHub 身份到智能体空间", "Sync identity to Agent Space"),
                    self.github_sync_agent_space,
                    |wb, cx| {
                        let next = !wb.github_sync_agent_space;
                        wb.github_sync_agent_space = next;
                        wb.bridge.send(KarCommand::GitHubAccount(
                            GitHubAccountAction::SetSyncToAgentSpace(next),
                        ));
                        cx.notify();
                    },
                    s,
                    window,
                    cx,
                );

                let prefs_card = card_box(s)
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(settings_row_item(
                        loc.pick("同步 GitHub 身份到团队协作", "Sync profile to team collaboration"),
                        loc.pick(
                            "在智能体空间与 GitHub Issue 反馈中优先使用当前 GitHub 资料。",
                            "Use your GitHub identity across Agent Space and GitHub Issue actions.",
                        ),
                        sync_sw,
                        stacked,
                        s,
                    ))
                    .child(settings_divider(s))
                    .child(settings_row_item(
                        loc.pick("GitHub CLI (gh) 状态", "GitHub CLI (gh) status"),
                        if self.github_gh_cli_available {
                            loc.pick(
                                "已检测到本机 gh CLI，支持直接联动仓库 PR 与 Issue 操作。",
                                "Local gh CLI detected and ready for repository PR and Issue workflows.",
                            )
                        } else {
                            loc.pick(
                                "未检测到 gh CLI，当前通过个人访问令牌安全认证。",
                                "gh CLI not detected; authenticated via your Personal Access Token.",
                            )
                        },
                        Tactile::soft("account-refresh-profile", s)
                            .h(px(30.))
                            .px(px(11.))
                            .gap(px(6.))
                            .text_size(s.font_size(FS_META))
                            .font_weight(FontWeight::MEDIUM)
                            .ink(s.ink, s.ink)
                            .aria(loc.pick("刷新 GitHub 资料", "Refresh GitHub profile"))
                            .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                            .child(loc.pick("刷新资料", "Refresh"))
                            .on_press(cx, |wb, _, cx| {
                                wb.bridge.send(KarCommand::GitHubAccount(
                                    GitHubAccountAction::RefreshProfile,
                                ));
                                wb.notify_toast(
                                    wb.ui_locale.pick(
                                        "正在同步 GitHub 资料…",
                                        "Refreshing GitHub profile…",
                                    ),
                                    cx,
                                );
                            })
                            .into_any_element(),
                        stacked,
                        s,
                    ))
                    .child(settings_divider(s))
                    .child(settings_row_item(
                        loc.pick("本地凭证存储", "Local credential storage"),
                        loc.pick(
                            "账号资料与令牌仅以私有权限（0600）保存在本机目录，不会上传至第三方服务器。",
                            "Profile and credentials stay strictly on this device with owner-only (0600) permissions.",
                        ),
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(R_PILL))
                            .bg(s.tray)
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child("0600 · Local only")
                            .into_any_element(),
                        stacked,
                        s,
                    ));

                shell = shell
                    .child(hero_card)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(settings_section_title(
                                loc.pick("账号与凭证", "Preferences & security"),
                                s,
                            ))
                            .child(prefs_card),
                    );
            }
            GitHubAuthStatus::DeviceCodeReady(prompt) => {
                let code = prompt.user_code.clone();
                let code_for_copy = code.clone();
                let uri = prompt.verification_uri.clone();
                let uri_for_open = uri.clone();

                shell = shell.child(
                    card_box(s)
                        .w_full()
                        .p(px(22.))
                        .rounded(px(R_CARD))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(14.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .size(px(36.))
                                        .rounded(px(10.))
                                        .bg(s.soft)
                                        .border_1()
                                        .border_color(s.line)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(render_github_mark_icon(18., s.ink)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(s.ink)
                                                .child(loc.pick(
                                                    "在浏览器中完成 GitHub 授权",
                                                    "Complete GitHub authorization in your browser",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .child(loc.pick(
                                                    "复制下方一次性验证码并粘贴到 GitHub 设备验证页，完成后将自动登录。",
                                                    "Copy this one-time code into GitHub's device page — Kwork signs in automatically once approved.",
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(12.))
                                .rounded(px(R_SM))
                                .bg(s.tray)
                                .border_1()
                                .border_color(s.line)
                                .font_family(mono_font(cx))
                                .text_size(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.ink)
                                .child(code),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(10.))
                                .child(
                                    primary_button(
                                        "account-copy-device-code",
                                        loc.pick("复制验证码并打开浏览器", "Copy code & open GitHub"),
                                        s,
                                    )
                                    .child(pro_icon(ProIcon::ExternalArrow, ICON_XS, s.on_primary))
                                    .on_press(cx, move |wb, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code_for_copy.clone(),
                                        ));
                                        cx.open_url(&uri_for_open);
                                        wb.notify_toast(
                                            wb.ui_locale.pick(
                                                "已复制验证码并打开 GitHub 验证页面",
                                                "Copied code and opened GitHub",
                                            ),
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    soft_button(
                                        "account-cancel-device",
                                        loc.pick("返回", "Cancel"),
                                        s,
                                    )
                                    .on_press(cx, |wb, _, cx| wb.cancel_github_sign_in(cx)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(crate::ui_motion::isolated_spinner(
                                            "settings-gh-wait-spin",
                                            13.,
                                            s.muted,
                                            window,
                                            cx,
                                        ))
                                        .child(loc.pick("等待授权确认…", "Waiting for approval…")),
                                ),
                        ),
                );
            }
            GitHubAuthStatus::Authenticating => {
                shell = shell.child(
                    card_box(s)
                        .w_full()
                        .p(px(24.))
                        .rounded(px(R_CARD))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(crate::ui_motion::isolated_spinner(
                                    "settings-gh-auth-spin",
                                    16.,
                                    s.ink,
                                    window,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .text_size(s.font_size(FS_UI))
                                        .text_color(s.ink)
                                        .child(loc.pick(
                                            "正在连接 GitHub 并验证账号资料…",
                                            "Connecting to GitHub and verifying your profile…",
                                        )),
                                ),
                        )
                        .child(
                            soft_button("account-cancel-auth", loc.pick("取消", "Cancel"), s)
                                .on_press(cx, |wb, _, cx| wb.cancel_github_sign_in(cx)),
                        ),
                );
            }
            GitHubAuthStatus::SignedOut | GitHubAuthStatus::Error(_) => {
                let err_msg = match &self.github_auth_status {
                    GitHubAuthStatus::Error(msg) => Some(msg.clone()),
                    _ => None,
                };
                let token_open = self.github_token_panel_open || !self.github_gh_cli_available;

                shell = shell.child(
                    card_box(s)
                        .w_full()
                        .p(px(20.))
                        .rounded(px(R_CARD))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(42.))
                                        .rounded(px(11.))
                                        .bg(s.soft)
                                        .border_1()
                                        .border_color(s.line)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(render_github_mark_icon(22., s.ink)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(s.ink)
                                                .child(loc.pick(
                                                    "使用 GitHub 账号登录 Kwork",
                                                    "Sign in to Kwork with GitHub",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.muted)
                                                .child(loc.pick(
                                                    "一键复用本机 GitHub CLI 授权，或通过浏览器设备码 / 访问令牌登录。",
                                                    "Sign in instantly via GitHub CLI, browser device verification, or a Personal Access Token.",
                                                )),
                                        ),
                                ),
                        )
                        .when_some(err_msg, |card, msg| {
                            card.child(
                                div()
                                    .w_full()
                                    .px(px(12.))
                                    .py(px(9.))
                                    .rounded(px(R_SM))
                                    .bg(s.pro.red_soft)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(pro_icon(ProIcon::AlertTriangle, ICON_SM, s.pro.red))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.pro.red_ink)
                                            .child(msg),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(10.))
                                .child(
                                    Tactile::primary("account-signin-github", s)
                                        .h(px(32.))
                                        .px(px(13.))
                                        .gap(px(7.))
                                        .text_size(s.font_size(FS_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .aria(loc.pick("使用 GitHub 登录", "Sign in with GitHub"))
                                        .child(render_github_mark_icon(15., s.on_primary))
                                        .child(loc.pick("使用 GitHub 登录", "Sign in with GitHub"))
                                        .on_press(cx, |wb, _, cx| wb.start_github_sign_in(cx)),
                                )
                                .child(
                                    outline_button(
                                        "account-toggle-token-panel",
                                        if token_open {
                                            loc.pick("收起 Token 登录", "Hide Token sign-in")
                                        } else {
                                            loc.pick("使用 GitHub Token 登录", "Sign in with Token")
                                        },
                                        s,
                                    )
                                    .on_press(cx, |wb, _, cx| {
                                        wb.github_token_panel_open = !wb.github_token_panel_open;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .when(token_open, |card| {
                            card.child(settings_divider(s)).child(
                                div()
                                    .w_full()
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
                                                    .text_size(s.font_size(FS_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(s.ink)
                                                    .child(loc.pick(
                                                        "Personal Access Token (read:user / user:email)",
                                                        "Personal Access Token (read:user / user:email)",
                                                    )),
                                            )
                                            .child(
                                                text_button(
                                                    "account-create-token-link",
                                                    loc.pick("前往 GitHub 生成", "Create on GitHub"),
                                                    s,
                                                )
                                                .child(pro_icon(
                                                    ProIcon::ExternalArrow,
                                                    ICON_XS,
                                                    s.muted,
                                                ))
                                                .on_press(cx, |_, _, cx| {
                                                    cx.open_url(GITHUB_TOKEN_CREATE_URL);
                                                }),
                                            ),
                                    )
                                    .child(self.github_token_input.clone())
                                    .child(
                                        div()
                                            .flex()
                                            .justify_end()
                                            .child(
                                                primary_button(
                                                    "account-submit-token",
                                                    loc.pick("验证并登录", "Verify & sign in"),
                                                    s,
                                                )
                                                .on_press(cx, |wb, window, cx| {
                                                    let raw = wb
                                                        .github_token_input
                                                        .read(cx)
                                                        .value(cx)
                                                        .trim()
                                                        .to_owned();
                                                    if raw.is_empty() {
                                                        wb.notify_warning(
                                                            wb.ui_locale.pick(
                                                                "请先粘贴你的 GitHub Token",
                                                                "Please paste a GitHub token first",
                                                            ),
                                                            cx,
                                                        );
                                                        return;
                                                    }
                                                    wb.github_token_input.update(cx, |f, cx| {
                                                        f.set_value("", window, cx);
                                                    });
                                                    wb.github_auth_status =
                                                        GitHubAuthStatus::Authenticating;
                                                    wb.bridge.send(KarCommand::GitHubAccount(
                                                        GitHubAccountAction::SignInWithToken(raw),
                                                    ));
                                                    cx.notify();
                                                }),
                                            ),
                                    ),
                            )
                        }),
                );
            }
        }

        div()
            .id("settings-account-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(shell)
            .into_any_element()
    }

    fn settings_header(&self, tab: SettingsTab, s: &StudioPalette, cx: &mut Context<Self>) -> Div {
        let loc = self.ui_locale;
        let action: Option<AnyElement> = match tab {
            SettingsTab::General => Some(
                outline_button(
                    "settings-restore-defaults",
                    loc.pick("恢复默认偏好", "Restore defaults"),
                    s,
                )
                .on_press(cx, |wb, _, cx| {
                    let keep_settled = wb.prefs.settled_chats.clone();
                    wb.prefs = DesktopPreferences {
                        settled_chats: keep_settled,
                        ..DesktopPreferences::default()
                    };
                    wb.save_prefs();
                    crate::apply_theme_and_typography(wb.theme_mode, &wb.prefs, cx);
                    wb.notify_toast("已将设备设置恢复为默认值", cx);
                })
                .into_any_element(),
            ),
            SettingsTab::Agents => Some(
                text_button(
                    "agents-recheck",
                    if self.providers_probing {
                        loc.pick("检查中…", "Checking…")
                    } else {
                        loc.pick("重新扫描智能体", "Rescan agents")
                    },
                    s,
                )
                .disabled(self.providers_probing)
                .on_press(cx, |wb, _, cx| wb.refresh_agents(cx))
                .into_any_element(),
            ),
            SettingsTab::Usage | SettingsTab::Devices => Some(
                text_button("settings-refresh", loc.pick("刷新", "Refresh"), s)
                    .on_press(cx, move |wb, _, cx| wb.select_settings_tab(tab, cx))
                    .into_any_element(),
            ),
            SettingsTab::Schedules => Some(
                soft_button(
                    "sched-toggle-creator",
                    if self.schedule_creator_open {
                        loc.pick("收起编辑器", "Close editor")
                    } else {
                        loc.pick("新建定时任务", "New task")
                    },
                    s,
                )
                .disabled(self.schedule_save_pending)
                .on_press(cx, |wb, window, cx| wb.toggle_schedule_form(window,cx))
                .into_any_element(),
            ),
            SettingsTab::Account
                if matches!(self.github_auth_status, GitHubAuthStatus::SignedIn(_)) =>
            {
                Some(
                    text_button(
                        "settings-account-refresh",
                        loc.pick("同步资料", "Sync profile"),
                        s,
                    )
                    .on_press(cx, |wb, _, cx| {
                        wb.bridge.send(KarCommand::GitHubAccount(
                            GitHubAccountAction::RefreshProfile,
                        ));
                        wb.notify_toast(
                            wb.ui_locale.pick("正在同步 GitHub 资料…", "Syncing GitHub profile…"),
                            cx,
                        );
                    })
                    .into_any_element(),
                )
            }
            _ => None,
        };

        div()
            .w_full()
            .flex_none()
            .h(px(48.))
            .pl(px(20.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(s.line_soft)
            .text_size(s.font_size(FS_UI))
            .child(div().text_color(s.muted).child(loc.pick("设置", "Settings")))
            .child(pro_icon(ProIcon::ChevronRight, 12., s.faint))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(tab.title(loc)),
            )
            .when_some(action, |row, el| row.child(el))
            .child(
                icon_button(
                    "settings-close",
                    ProIcon::Close,
                    loc.pick("关闭设置 · Esc", "Close settings · Esc"),
                    s,
                )
                .on_press(cx, |wb, window, cx| {
                    wb.close_all_overlays(cx);
                    window.focus(&wb.focus_handle, cx);
                }),
            )
    }

    pub(crate) fn render_settings_modal(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !kui::components::pro_chrome::pro_presence_visible(
            "kar-unified-settings-modal",
            self.settings_open,
            window,
            cx,
        ) {
            return div().into_any_element();
        }

        let active_tab = self.active_settings_tab;
        let loc = self.ui_locale;
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let small_screen = width < 768.;
        let inset = if width >= 1024. {
            36.
        } else if width >= 640. {
            20.
        } else {
            0.
        };
        let card_h = (height - 2. * inset).clamp(1., 980.);
        let rail_top_padding = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            let card_top = (height - card_h) * 0.5;
            (40. - card_top).max(10.)
        } else {
            10.
        };
        let expanded = window.use_keyed_state("settings-nav-expanded", cx, |_, _| false);
        let compact = small_screen && !*expanded.read(cx);
        let modal_focus = window
            .use_keyed_state("settings-focus", cx, |window, cx| {
                let handle = cx.focus_handle();
                window.focus(&handle, cx);
                handle
            })
            .read(cx)
            .clone();
        let search = window.use_keyed_state("kar-settings-search", cx, |window, cx| {
            let mut editor = Editor::new(
                loc.pick("搜索全部设置项", "Search all settings"),
                InputMode::Search,
                window,
                cx,
            );
            editor.font_size = FS_UI;
            editor.set_placeholder(loc.pick("搜索任意设置…", "Search settings…"));
            editor
        });
        let input = search.read(cx).value().trim();
        let searching = !input.is_empty();
        let matches = SettingsMatches::for_query(input);
        let pages = if !searching { &SettingsTab::PRIMARY_NAV[..] } else { &matches.pages };
        let search_editor = search.clone();
        let search_rail = expanded.clone();
        let section_focus = modal_focus.clone();
        let open_result = move |tab, wb: &mut Self, win: &mut Window, cx: &mut Context<Self>| {
            wb.select_settings_tab(tab, cx);
            search_editor.update(cx, |editor, cx| editor.set_value("", win, cx));
            search_rail.update(cx, |open, cx| {
                *open = false;
                cx.notify();
            });
            win.focus(&section_focus, cx);
        };
        let rail_active = active_tab.rail_parent();
        let nav_sensor = pro_selection_sensor();
        let mut nav_items = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(pro_pill_indicator(
                "kar-settings-rail-pill",
                if searching { active_tab.key() } else { rail_active.key() },
                nav_sensor.clone(),
                R_SM,
                s.sidebar_selected,
                None,
                false,
            ));

        for (index, &tab) in pages.iter().enumerate() {
            let is_primary = tab == tab.rail_parent();
            let title = if is_primary { tab.rail_title(loc) } else { tab.title(loc) };
            if !compact && !searching {
                let group = match tab {
                    SettingsTab::General => Some(loc.pick("日常体验", "Basics")),
                    SettingsTab::Agents => Some(loc.pick("AI 与扩展", "AI & Capabilities")),
                    SettingsTab::Usage => Some(loc.pick("工程与维护", "Projects & System")),
                    _ => None,
                };
                if let Some(group) = group {
                    nav_items = nav_items.child(
                        div()
                            .px(px(10.))
                            .pt(px(if index == 0 { 4. } else { 14. }))
                            .pb(px(4.))
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.muted)
                            .child(group),
                    );
                }
            }
            let selected = if !searching { tab == rail_active } else { tab == active_tab };
            let color = if selected { s.ink } else { s.muted };
            let icon = match tab {
                SettingsTab::General => pro_icon(ProIcon::Sliders, 15., color),
                SettingsTab::Appearance => pro_icon(ProIcon::Eye, 15., color),
                SettingsTab::Keybindings => pro_icon(ProIcon::Code, 15., color),
                SettingsTab::Archived => pro_icon(ProIcon::Inbox, 15., color),
                SettingsTab::Agents => pro_icon(ProIcon::Users, 15., color),
                SettingsTab::Schedules => render_schedule_repeat_icon(15., color),
                SettingsTab::Usage => render_usage_pulse_icon(15., color),
                SettingsTab::Account => render_github_mark_icon(15., color),
                _ => pro_icon(ProIcon::Settings, 15., color),
            };
            let rail_archived_count = (tab == SettingsTab::Archived && !compact).then(|| {
                self.chat_list
                    .iter()
                    .filter(|e| {
                        self.deferred_delete_chat
                            .as_ref()
                            .is_none_or(|(id, _, _)| *id != e.info.id)
                            && (self.settled_chats.contains(&e.info.id)
                                || self
                                    .sidebar_metadata
                                    .get(&e.info.id)
                                    .is_some_and(|m| m.archived || m.settled))
                    })
                    .count()
            }).filter(|&n| n > 0);
            let open = open_result.clone();
            nav_items = nav_items.child(
                div()
                    .relative()
                    .w_full()
                    .h(px(32.))
                    .when(selected, |d| d.child(pro_mark_selected(&nav_sensor)))
                    .child(
                        Tactile::ghost(tab.key(), s)
                            .w_full()
                            .h_full()
                            .px(px(10.))
                            .gap(px(8.))
                            .radius(R_SM)
                            .aria(title)
                            .when(compact, |b| b.justify_center().tip(title))
                            .child(icon)
                            .when(!compact, |b| {
                                b.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(s.font_size(FS_UI))
                                        .font_weight(if selected {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if selected { s.ink } else { s.text })
                                        .child(overflow_label("settings-nav-label", title)),
                                )
                            })
                            .when_some(rail_archived_count, |b, cnt| {
                                b.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(R_PILL))
                                        .bg(s.soft)
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(cnt.to_string()),
                                )
                            })
                            .on_press(cx, move |wb, win, cx| open(tab, wb, win, cx)),
                    ),
            );
        }

        // Deep item-level search hits directly in the rail so any sub-setting is 1 click away!
        if !compact && !matches.items.is_empty() {
            nav_items = nav_items.child(
                div()
                    .px(px(10.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .text_size(s.font_size(FS_TAG))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.muted)
                    .child(loc.pick("匹配的具体设置项", "Matching settings")),
            );
            for (hix, hit) in matches.items.iter().enumerate() {
                let target_tab = hit.tab;
                let open = open_result.clone();
                nav_items = nav_items.child(
                    Tactile::ghost(("settings-deep-hit", hix), s)
                        .w_full()
                        .py(px(6.))
                        .px(px(10.))
                        .radius(R_SM)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.ink)
                                        .child(loc.pick(hit.title_zh, hit.title_en)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .px(px(5.))
                                                .rounded(px(R_PILL))
                                                .bg(s.soft)
                                                .text_size(s.font_size(FS_TAG))
                                                .text_color(s.muted)
                                                .child(target_tab.title(loc)),
                                        ),
                                ),
                        )
                        .on_press(cx, move |wb, win, cx| open(target_tab, wb, win, cx)),
                );
            }
        }

        if pages.is_empty() && matches.items.is_empty() {
            nav_items = nav_items.child(
                div()
                    .px(px(10.))
                    .py(px(16.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("未找到相关设置项", "No matching settings")),
            );
        }

        let search_input_focus = search.focus_handle(cx);
        let search_clear_ent = search.clone();
        let compact_search = expanded.clone();
        let search_row = div()
            .h(px(32.))
            .w_full()
            .rounded(px(R_SM))
            .bg(s.card)
            .border_1()
            .border_color(if search_input_focus.is_focused(window) {
                s.line_strong
            } else {
                s.line_soft
            })
            .flex()
            .items_center()
            .px(px(8.))
            .gap(px(7.))
            .child(div().flex_none().child(pro_icon(ProIcon::Search, 14., s.muted)))
            .child(div().flex_1().min_w_0().h(px(20.)).child(search.clone()))
            .when(searching, |d| {
                d.child(
                    Tactile::ghost("settings-search-clear", s)
                        .flex_none()
                        .size(px(18.))
                        .justify_center()
                        .radius(999.)
                        .tip(loc.pick("清空搜索  Esc", "Clear search  Esc"))
                        .child(pro_icon(ProIcon::Close, 10.5, s.muted))
                        .on_press(cx, move |_, win, cx| {
                            search_clear_ent.update(cx, |ed, cx| {
                                ed.set_value("", win, cx);
                                ed.focus(win, cx);
                            });
                        }),
                )
            })
            .when(!searching, |d| d.child(render_kbd("/", s)));

        // Floating modal sits over live workspace content; keep solid elevated Grok surfaces inside
        // the card so underlying chat text never ghosts through, while the soft scrim frames the
        // native frosted workbench around the 36pt perimeter.
        let rail_bg = if s.dark {
            s.stage.blend(white().opacity(0.02))
        } else {
            s.stage
        };

        let rail = div()
            .map(|d| {
                if small_screen && !compact {
                    d.w_full()
                } else {
                    d.w(px(if compact { 56. } else { 244. }))
                }
            })
            .h_full()
            .flex_none()
            .bg(rail_bg)
            .when(inset > 0., |d| {
                let radius = px(R_MODAL - 1.);
                d.rounded_l(radius)
                    .when(small_screen && !compact, |d| d.rounded_r(radius))
            })
            .when(!(small_screen && !compact), |d| {
                d.border_r_1().border_color(s.line_soft)
            })
            .p(px(10.))
            .pt(px(rail_top_padding))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!compact, |d| d.child(search_row))
            .when(compact, |d| {
                d.child(
                    icon_button(
                        "settings-expand-search",
                        ProIcon::Search,
                        loc.pick("搜索设置", "Search settings"),
                        s,
                    )
                    .on_press(cx, move |_, win, cx| {
                        compact_search.update(cx, |open, cx| {
                            *open = true;
                            cx.notify();
                        });
                        win.focus(&search_input_focus, cx);
                    }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id("settings-rail-scroll")
                    .overflow_y_scroll()
                    .child(nav_items),
            )
            .child(self.render_settings_rail_account_card(active_tab, compact, s, window, cx));

        let content: AnyElement = match active_tab {
            SettingsTab::General => self.render_general_settings(s, window, cx),
            SettingsTab::Appearance => self.render_appearance_settings(s, window, cx),
            SettingsTab::Keybindings => self.render_keybindings_settings(s, window, cx),
            SettingsTab::Archived => self.render_archived_threads_settings(s, window, cx),
            SettingsTab::Voice => self.render_voice_settings(s, window, cx),
            SettingsTab::Agents => div()
                .id("kar-settings-agents-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(self.render_agents_panel(s, window, cx))
                .into_any_element(),
            SettingsTab::Usage => self.render_usage_panel(s, window, cx),
            SettingsTab::Schedules => div()
                .id("kar-settings-schedules-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(self.render_schedules_panel(s, window, cx))
                .into_any_element(),
            SettingsTab::ProjectsGit => self.render_projects_git_settings(s, window, cx),
            SettingsTab::Devices => self.render_devices_preview_settings(s, window, cx),
            SettingsTab::Remote => div()
                .id("kar-settings-remote-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(self.render_remote_panel(s, window, cx))
                .into_any_element(),
            SettingsTab::Logs => self.render_maintenance_about_settings(s, window, cx),
            SettingsTab::Account => self.render_account_settings(s, window, cx),
        };

        let sub_strip: Option<Div> = match rail_active {
            SettingsTab::Schedules => Some(
                div()
                    .px(px(20.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(SelectionStrip::options(
                        "settings-automation-subtabs",
                        loc.pick("自动化与协同分类", "Automation & Sync"),
                        Group::Tabs,
                        [
                            (SettingsTab::Schedules, loc.pick("定时任务", "Schedules")),
                            (SettingsTab::Remote, loc.pick("手机扫码协同", "Remote Sync")),
                            (SettingsTab::Voice, loc.pick("语音听写", "Voice Input")),
                        ],
                        active_tab,
                        s,
                        cx,
                        |wb, t, _, cx| wb.select_settings_tab(t, cx),
                    )),
            ),
            SettingsTab::Usage => Some(
                div()
                    .px(px(20.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(SelectionStrip::options(
                        "settings-system-subtabs",
                        loc.pick("工程与维护分类", "Projects & System"),
                        Group::Tabs,
                        [
                            (SettingsTab::Usage, loc.pick("用量统计", "Usage")),
                            (SettingsTab::ProjectsGit, loc.pick("项目与 Git", "Projects & Git")),
                            (SettingsTab::Devices, loc.pick("移动与预览", "Devices & Preview")),
                            (SettingsTab::Logs, loc.pick("清理与更新", "Maintenance & About")),
                        ],
                        active_tab,
                        s,
                        cx,
                        |wb, t, _, cx| wb.select_settings_tab(t, cx),
                    )),
            ),
            _ => None,
        };

        let focus_before_close = modal_focus.clone();
        let key_search = search.clone();
        let key_expand = expanded.clone();
        let card_bg = if s.dark {
            s.surface.blend(white().opacity(0.025))
        } else {
            s.surface
        };
        let card_border = if s.dark {
            white().opacity(0.12)
        } else {
            black().opacity(0.10)
        };
        let card = div()
            .id("settings-panel")
            .track_focus(&modal_focus)
            .on_key_down(cx.listener(move |wb, ev: &KeyDownEvent, win, cx| {
                let focus = key_search.focus_handle(cx);
                let mods = ev.keystroke.modifiers;
                if key_search.read(cx).is_composing() {
                    return;
                }
                if ev.keystroke.key == "escape" {
                    if ev.is_held {
                        cx.stop_propagation();
                        return;
                    }
                    if wb.recording_keybinding_cmd.take().is_some() {
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    if !key_search.read(cx).value().is_empty() {
                        key_search.update(cx, |ed, cx| ed.set_value("", win, cx));
                        win.focus(&focus, cx);
                    } else if *key_expand.read(cx) {
                        key_expand.update(cx, |open, cx| {
                            *open = false;
                            cx.notify();
                        });
                        win.focus(&focus_before_close, cx);
                    } else if wb.open_menu.is_none() {
                        wb.close_all_overlays(cx);
                        win.focus(&wb.focus_handle, cx);
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                } else if ev.keystroke.key == "/"
                    && !mods.platform
                    && !mods.control
                    && !mods.alt
                    && focus_before_close.is_focused(win)
                {
                    if small_screen {
                        key_expand.update(cx, |open, cx| {
                            *open = true;
                            cx.notify();
                        });
                    }
                    win.focus(&focus, cx);
                    cx.stop_propagation();
                } else if ev.keystroke.key == "enter" && focus.is_focused(win) {
                    let input = key_search.read(cx).value();
                    if let Some(tab) = SettingsMatches::for_query(input).first() {
                        open_result(tab, wb, win, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .w(px((width - 2. * inset).clamp(1., 1280.)))
            .h(px(card_h))
            .max_w_full()
            .when(inset > 0., |d| d.rounded(px(R_MODAL)).border_1())
            .bg(card_bg)
            .border_color(card_border)
            .shadow(s.popover_shadow())
            .overflow_hidden()
            .flex()
            .flex_row()
            .child(rail)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.settings_header(active_tab, s, cx))
                    .when_some(sub_strip, |d, bar| d.child(bar))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .child(pro_view_transition_fill(
                                "kar-settings-pane-transition",
                                active_tab.key(),
                                content,
                            )),
                    ),
            )
            .into_any_element();

        let scrim_alpha = if s.dark { 0.48 } else { 0.18 };
        let open = self.settings_open;
        let weak = cx.weak_entity();
        pro_presence("kar-unified-settings-modal", open, 0.15, 0.12, move |phase| {
            div()
                .absolute()
                .inset_0()
                .child(
                    deferred(
                        div()
                            .id("settings-backdrop")
                            .size_full()
                            .bg(hsla(0., 0., 0., scrim_alpha * phase))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(open, |d| {
                                let weak = weak.clone();
                                d.occlude()
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        if let Some(wb) = weak.upgrade() {
                                            wb.update(cx, |wb, cx| {
                                                wb.close_all_overlays(cx);
                                                window.focus(&wb.focus_handle, cx);
                                            });
                                        }
                                    })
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
                                    .opacity(phase)
                                    .when(open, |d| {
                                        d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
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
}

#[cfg(test)]
mod tests {
    use super::{SettingsMatches, SettingsTab};

    #[test]
    fn settings_search_uses_visible_labels_and_has_no_empty_destination() {
        for (input, target) in [
            ("  ", None),
            ("missing-setting-9377", None),
            ("models & ACCESS", Some(SettingsTab::Agents)),
            ("模型与权限", Some(SettingsTab::Agents)),
            ("智能体与账号", Some(SettingsTab::Agents)),
            ("Agents & Accounts", Some(SettingsTab::Agents)),
            ("工程与维护", Some(SettingsTab::Usage)),
            ("Voice & Dictation", Some(SettingsTab::Voice)),
            ("whisper", Some(SettingsTab::Voice)),
            ("已结项", Some(SettingsTab::Archived)),
            ("归档", Some(SettingsTab::Archived)),
            ("github 账号", Some(SettingsTab::Account)),
        ] {
            assert_eq!(SettingsMatches::for_query(input).first(), target, "{input}");
        }
        assert!(SettingsMatches::for_query("account").pages.contains(&SettingsTab::Account));
        assert!(SettingsMatches::for_query("账号").pages.contains(&SettingsTab::Account));
    }
}
