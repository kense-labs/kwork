//! Native workspace chrome and thread navigation.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use kui::{
    components::pro_chrome::{
        pro_mark_selected, pro_pill_indicator, pro_progress_ring, pro_selection_sensor,
    },
    primitives::pro_icons::{ProIcon, pro_icon},
};

use crate::{
    prefs::RecentChatFilter,
    remote_link::now_epoch_ms,
    studio_hub::{project_display_name, project_id_for_path},
    types::{
        ChatAccessMode, ChatListEntry, ChatPendingAttention, localized_relative_age,
        runtime_display_name,
    },
    ui_motion::{
        MenuPlacement, Tactile, close_button, icon_button_sm, menu_caption, menu_check, menu_divider, menu_hint,
        menu_host, menu_icon_item, soft_button,
    },
    ui_primitives::{
        CTRL_H, CTRL_SM_H, FS_META, FS_TAG, FS_UI, ICON, ICON_SM, ICON_XS, LH_UI, R_CTRL, StudioPalette, TITLEBAR_BUTTON_GAP,
        clean_display_doc_name, macos_traffic_pad, render_approval_hand,
        render_circle_check_icon,
        sidebar_texture, render_office_chip,
        render_radar_link_icon, render_runtime_mark, render_sample_tag,
        render_schedule_repeat_icon, render_skills_puzzle_icon,
        tnum_features,
    },
    ui_settings::SettingsTab,
    workbench::{
        FolderContextMenuTarget, KarWorkbench, MainStageView, Menu, RightPaneSurface,
        WorkspaceLayoutMode,
    },
};

const DELETE_CONFIRM_TTL: Duration = Duration::from_secs(3);
const THREAD_ROW_H: f32 = CTRL_H;
const PROJECT_CHAT_PREVIEW: usize = 5;
const RECENT_CHAT_LIMIT: usize = 10;

#[derive(Clone, Copy)]
enum SidebarThreadRow {
    Project { nested: bool },
    Recent,
}

struct SidebarFolder<'a> {
    id: String,
    root: PathBuf,
    name: String,
    last_activity: u64,
    entries: Vec<&'a ChatListEntry>,
}

impl SidebarFolder<'_> {
    fn new(id: String, root: &Path, name: &str) -> Self {
        Self {
            id,
            root: root.to_path_buf(),
            name: project_display_name(name).to_owned(),
            last_activity: 0,
            entries: Vec::new(),
        }
    }

    fn label(&self, parents: &HashMap<PathBuf, String>) -> String {
        match parents.get(&self.root) {
            Some(parent) => format!("{} · {parent}", self.name),
            None => self.name.clone(),
        }
    }
}

// Two folders named "work" should stay distinguishable even when their parents
// have the same name. Show just enough of the parent path in that case.
fn folder_disambiguators(folders: &[SidebarFolder<'_>]) -> HashMap<PathBuf, String> {
    let mut by_name = HashMap::<String, Vec<&Path>>::new();
    for folder in folders {
        by_name
            .entry(folder.name.to_lowercase())
            .or_default()
            .push(&folder.root);
    }
    let mut labels = HashMap::new();
    for roots in by_name.values().filter(|paths| paths.len() > 1) {
        for &root in roots {
            let Some(parent) = root.parent() else {
                continue;
            };
            let mut suffix = PathBuf::new();
            for part in parent.components().rev() {
                suffix = if suffix.as_os_str().is_empty() {
                    PathBuf::from(part.as_os_str())
                } else {
                    Path::new(part.as_os_str()).join(suffix)
                };
                let unique = roots.iter().all(|&other| {
                    other == root || !other.parent().is_some_and(|p| p.ends_with(&suffix))
                });
                if unique {
                    break;
                }
            }
            labels.insert(root.to_owned(), suffix.display().to_string());
        }
    }
    labels
}

/// Returns `true` when a chat belongs to a visible, expanded project folder (and expanded section)
/// so folded/unexpanded folders do not leak their conversations into the collapsed Mini Icon Rail.
fn entry_visible_in_mini_rail(
    registry: &crate::studio_hub::ProjectRegistry,
    folder_id: &str,
    folder_root: &Path,
    scope: Option<&Path>,
) -> bool {
    if scope.is_some_and(|path| path != folder_root) {
        return false;
    }
    if registry.is_project_hidden(folder_id) {
        return false;
    }
    if registry.is_folder_collapsed(folder_id, false) {
        return false;
    }
    if let Some(sec) = registry.section_for(folder_id)
        && registry.is_section_collapsed(sec)
    {
        return false;
    }
    true
}

/// Keep settled and archived chats searchable. The normal list leaves them in Settings.
fn filter_sidebar_folders<'a>(
    folders: &mut Vec<SidebarFolder<'a>>,
    scope: Option<&Path>,
    query: &str,
    parents: &HashMap<PathBuf, String>,
    settled: &BTreeSet<uuid::Uuid>,
    live: Option<&kar::chat::ChatInfo>,
) -> Vec<&'a ChatListEntry> {
    let mut shelf = Vec::new();
    folders.retain_mut(|folder| {
        if scope.is_some_and(|path| path != folder.root) {
            return false;
        }
        if query.is_empty() {
            folder.entries.retain(|&entry| {
                if settled.contains(&entry.info.id) {
                    shelf.push(entry);
                    false
                } else {
                    true
                }
            });
            return true;
        }
        if scope.is_none() && (folder.name.to_lowercase().contains(query)
            || parents.get(&folder.root).is_some_and(|p| p.to_lowercase().contains(query)))
        {
            return true;
        }
        folder.entries.retain(|e| {
            e.title.to_lowercase().contains(query)
                || runtime_display_name(e.runtime(live)).to_lowercase().contains(query)
        });
        !folder.entries.is_empty()
    });
    shelf.sort_by_key(|entry| std::cmp::Reverse(sidebar_activity_ms(entry)));
    shelf
}

fn sidebar_activity_ms(entry: &ChatListEntry) -> u64 {
    entry.last_activity_ms.unwrap_or(entry.info.created_ms)
}

fn recent_sidebar_chats<'a>(
    folders: &[SidebarFolder<'a>],
    mut include: impl FnMut(&ChatListEntry) -> bool,
) -> Vec<&'a ChatListEntry> {
    let mut entries: Vec<_> = folders
        .iter()
        .flat_map(|folder| folder.entries.iter().copied())
        .filter(|entry| include(entry))
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(sidebar_activity_ms(entry)));
    entries.truncate(RECENT_CHAT_LIMIT);
    entries
}

fn show_in_project_preview(
    index: usize,
    entry: &ChatListEntry,
    active: Option<uuid::Uuid>,
    running: &BTreeSet<uuid::Uuid>,
    projects: &crate::studio_hub::ProjectRegistry,
) -> bool {
    let id = entry.info.id;
    index < PROJECT_CHAT_PREVIEW || active == Some(id) || running.contains(&id)
        || projects.is_pinned(id) || entry.pending_attention.needs_user()
}

impl KarWorkbench {
    pub(crate) fn workspace_toolbar(
        &self,
        title: &'static str,
        action: Option<AnyElement>,
        s: &StudioPalette,
        window: &Window,
    ) -> Div {
        let left = if self.is_sidebar_rail() {
            20.
        } else {
            20. + (macos_traffic_pad(window) - 20.) * (1. - self.inline_sidebar_reveal)
        };
        crate::ui_primitives::titlebar_row(window)
            .w_full()
            .pl(px(left))
            .pr(px(12.))
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(s.font_size(FS_UI))
                    .line_height(s.line_height(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(title),
            )
            .when_some(action, |row, button| row.child(button))
    }

    pub(crate) fn render_delete_undo(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Option<Div> {
        let loc = self.ui_locale;
        self
            .deferred_delete_chat
            .as_ref()
            .map(|(_, del_title, started)| {
                let elapsed = started.elapsed().as_secs_f32();
                let remain = (1.0 - elapsed / 5.0).clamp(0.0, 1.0);
                div().px(px(10.)).pb(px(6.)).flex_none().child(
                    div()
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(R_CTRL))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line)
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(pro_progress_ring(
                            remain,
                            14.,
                            2.,
                            s.pro.amber,
                            s.line_strong,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.ink)
                                .child(format!(
                                    "{} \"{del_title}\"",
                                    loc.pick("即将删除", "Deleting")
                                )),
                        )
                        .child(
                            soft_button("undo-pending-thread-deletion", loc.pick("撤销", "Undo"), s)
                                .on_press(cx, |this, _, cx| this.undo_deferred_chat_delete(cx)),
                        ),
                )
            })
    }

    pub(crate) fn render_sidebar(
        &mut self,
        width: f32,
        expand_t: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expand_t = expand_t.clamp(0., 1.);
        let label_alpha = ((expand_t - 0.18) / 0.62).clamp(0., 1.);
        let top_bar_alpha = ((expand_t - 0.25) / 0.60).clamp(0., 1.);
        let rail_toggle_alpha = ((0.55 - expand_t) / 0.55).clamp(0., 1.);
        let collapsed_icon_mode = expand_t < 0.25;
        let row_inner_w = (width - 16.).max(36.);
        let centered_icon_pl = ((row_inner_w - ICON) * 0.5).max(9.);
        let icon_pl = centered_icon_pl + (9. - centered_icon_pl) * expand_t;
        let icon_pr = if collapsed_icon_mode { 0. } else { 9. };

        let s = StudioPalette::get(cx);
        let loc = self.ui_locale;
        let now_ms = now_epoch_ms();
        let active_chat_id = self.current_chat_id();
        let has_query = expand_t >= 0.45 && !self.sidebar_filter.trim().is_empty();
        let split_navigation = expand_t >= 0.62;
        let query = if has_query { self.sidebar_filter.trim().to_lowercase() } else { String::new() };
        let docs_shown = self.layout_mode != WorkspaceLayoutMode::ChatFocus;

        if self
            .pending_delete_chat
            .is_some_and(|(_, at)| at.elapsed() >= DELETE_CONFIRM_TTL)
        {
            self.pending_delete_chat = None;
        }

        let in_conv = self.main_stage_view == MainStageView::Conversation;
        let on_start_screen = in_conv
            && self.projected.turns.is_empty()
            && self.active_briefs.is_empty()
            && self.queued_prompts.is_empty()
            && matches!(
                self.access_mode,
                ChatAccessMode::NoneSelected | ChatAccessMode::WriteController { .. }
            );

        let git_selected = in_conv && docs_shown && self.right_surface == RightPaneSurface::GitWorkbench;
        let browser_selected = in_conv && docs_shown && self.right_surface == RightPaneSurface::Browser;
        let show_chat_selection = in_conv && !on_start_screen && !git_selected && !self.settings_open;
        let nav_sensor = pro_selection_sensor();
        let left_inset = macos_traffic_pad(window);
        let top_bar = crate::ui_primitives::titlebar_row(window)
            .relative()
            .flex_none()
            .pl(px(left_inset))
            .pr(px(8.))
            .gap(px(TITLEBAR_BUTTON_GAP))
            .when(top_bar_alpha > 0.01, |bar| {
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .opacity(top_bar_alpha)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(TITLEBAR_BUTTON_GAP))
                                .child(
                                    icon_button_sm("side-back", ProIcon::ArrowLeft, loc.pick("后退", "Go back"), &s)
                                        .disabled(!self.can_navigate(false))
                                        .on_press(cx, |this, win, cx| this.navigate_history(false, win, cx)),
                                )
                                .child(
                                    icon_button_sm("side-forward", ProIcon::ArrowRight, loc.pick("前进", "Go forward"), &s)
                                        .disabled(!self.can_navigate(true))
                                        .on_press(cx, |this, win, cx| this.navigate_history(true, win, cx)),
                                ),
                        )
                        .child(
                            icon_button_sm(
                                "side-collapse-toggle",
                                ProIcon::SidebarLeft,
                                loc.pick("收起侧边栏  ⌘.", "Collapse sidebar  ⌘."),
                                &s,
                            )
                            .on_press(cx, |this, _, cx| this.toggle_sidebar(cx)),
                        ),
                )
            });

        // When collapsed into the compact Grok-style icon rail, surface the `[| ]` expand
        // toggle smoothly right below the macOS traffic-light titlebar.
        let rail_expand_slot_h = ((1. - expand_t) * (CTRL_H + 4.)).max(0.);
        let rail_expand_slot = (rail_expand_slot_h > 0.5).then(|| {
            div()
                .w_full()
                .h(px(rail_expand_slot_h))
                .flex_none()
                .overflow_hidden()
                .px(px(8.))
                .pb(px(4. * (1. - expand_t)))
                .opacity(rail_toggle_alpha)
                .child(
                    Tactile::ghost("side-rail-expand-toggle", &s)
                        .w_full()
                        .h(px(CTRL_H))
                        .pl(px(icon_pl))
                        .radius(R_CTRL + 1.)
                        .aria(loc.pick("展开侧边栏", "Expand sidebar"))
                        .when(collapsed_icon_mode, |b| {
                            b.tip(loc.pick("展开侧边栏  ⌘.", "Expand sidebar  ⌘."))
                        })
                        .child(pro_icon(ProIcon::SidebarLeft, ICON, s.text))
                        .on_press(cx, |this, _, cx| this.toggle_sidebar(cx)),
                )
        });

        let search_focused = expand_t >= 0.45 && self.sidebar_search.read(cx).focus.is_focused(window);
        let search_group = "sidebar-thread-search";
        let search_tip = loc.pick("搜索对话", "Search threads");
        let search = div()
            .id("side-search-field")
            .group(search_group)
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(CTRL_H))
            .pl(px(icon_pl))
            .pr(px(icon_pr))
            .gap(px(10.))
            .rounded(px(R_CTRL + 1.))
            .flex()
            .items_center()
            .overflow_hidden()
            .when(collapsed_icon_mode, |d| {
                d.cursor_pointer()
                    .hover(|h| h.bg(s.sidebar_hover))
                    .tooltip(move |win, cx| Tooltip::new(search_tip).build(win, cx))
            })
            .when(!collapsed_icon_mode, |d| d.cursor(CursorStyle::IBeam))
            .on_click(cx.listener(move |this, _, win, cx| {
                if collapsed_icon_mode {
                    this.set_sidebar_mode(crate::prefs::SidebarMode::Expanded, cx);
                    this.prefs.sidebar_mode = Some(crate::prefs::SidebarMode::Expanded);
                    this.prefs.sidebar_open = Some(true);
                    this.save_prefs();
                }
                this.sidebar_search.update(cx, |ed, cx| ed.focus(win, cx))
            }))
            .child(
                div()
                    .size(px(ICON))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(if search_focused || has_query || collapsed_icon_mode { 0.92 } else { 0.65 })
                    .group_hover(search_group, |style| style.opacity(1.))
                    .child(pro_icon(ProIcon::Search, ICON, s.ink)),
            )
            .when(search_focused, |row| {
                let alpha = if window.last_input_was_keyboard() {
                    0.34
                } else {
                    0.20
                };
                row.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .bottom(px(1.))
                        .h(px(1.))
                        .rounded_full()
                        .bg(s.ink.opacity(alpha)),
                )
            })
            .when(expand_t > 0.04, |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(21.))
                        .overflow_hidden()
                        .opacity(label_alpha)
                        .child(self.sidebar_search.clone()),
                )
            })
            .when(expand_t > 0.45 && !self.sidebar_filter.is_empty(), |d| {
                d.child(
                    div().opacity(label_alpha).child(
                        close_button("side-search-clear", loc.pick("清空搜索", "Clear search"), &s)
                            .on_press(cx, |this, win, cx| {
                                this.sidebar_search.update(cx, |ed, cx| {
                                    ed.set_value("", win, cx);
                                    ed.focus(win, cx);
                                });
                            }),
                    ),
                )
            });
        let search_bar = div()
            .w_full()
            .flex_none()
            .flex()
            .px(px(8.))
            .pb(px(4.))
            .child(search);
        let undo_banner = self
            .sidebar_open
            .then(|| self.render_delete_undo(&s, cx))
            .flatten();
        let running_threads = self.running_thread_ids();
        let mut folders: Vec<_> = self
            .project_registry
            .projects
            .iter()
            .map(|project| {
                SidebarFolder::new(project.id.clone(), &project.root_path, &project.name)
            })
            .collect();
        let mut by_root: HashMap<PathBuf, usize> = folders
            .iter()
            .enumerate()
            .map(|(i, folder)| (folder.root.clone(), i))
            .collect();
        let scope = self.prefs.active_project_filter.as_deref();
        let grouped = scope.is_none();
        let mut hidden_roots: HashSet<&Path> = HashSet::new();
        for entry in &self.chat_list {
            if self
                .deferred_delete_chat
                .as_ref()
                .is_some_and(|(id, _, _)| *id == entry.info.id)
            {
                continue;
            }
            let root = self
                .project_registry
                .project_root_for_chat(&entry.info.workspace, entry.info.id);
            let index = if let Some(index) = by_root.get(root) {
                *index
            } else if hidden_roots.contains(root) {
                continue;
            } else {
                // Resolve aliases via cache (0 syscalls per frame after first lookup).
                let canonical = self.cached_canonical_path(root);
                let candidate_id = project_id_for_path(&canonical);
                if self.project_registry.is_project_hidden(&candidate_id) {
                    hidden_roots.insert(root);
                    continue;
                }
                let index = *by_root.entry(canonical.clone()).or_insert_with(|| {
                    let name = canonical
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("workspace");
                    folders.push(SidebarFolder::new(candidate_id, &canonical, name));
                    folders.len() - 1
                });
                by_root.insert(root.to_owned(), index);
                index
            };
            let folder = &mut folders[index];
            folder.last_activity = folder
                .last_activity
                .max(sidebar_activity_ms(entry));
            folder.entries.push(entry);
        }
        let parents = folder_disambiguators(&folders);
        match self.prefs.sidebar_project_order {
            crate::prefs::ProjectSortOrder::Recent => {
                folders.sort_by_key(|f| {
                    (
                        !self.project_registry.is_project_pinned(&f.id),
                        std::cmp::Reverse(f.last_activity),
                    )
                });
            }
            crate::prefs::ProjectSortOrder::Alphabetical => {
                folders.sort_by_cached_key(|f| {
                    (
                        !self.project_registry.is_project_pinned(&f.id),
                        f.name.to_lowercase(),
                    )
                });
            }
            crate::prefs::ProjectSortOrder::Manual => {
                folders.sort_by_key(|f| !self.project_registry.is_project_pinned(&f.id));
            }
        }
        let project_scope_label = self.sidebar_project_scope_label(&folders, &parents);
        let project_picker = self.sidebar_project_picker(
            &folders, &parents, &project_scope_label, split_navigation, &s, window, cx,
        );
        let (top_project_picker, section_project_picker) = if split_navigation {
            (Some(project_picker), None)
        } else {
            (None, Some(project_picker))
        };
        let thread_header = div()
            .w_full()
            .h(px(CTRL_H))
            .mt(px(if has_query { 2. } else { 12. }))
            .pl(px(9.))
            .gap(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.muted)
                    .child(if has_query {
                        loc.pick("搜索结果", "Search results")
                    } else if grouped {
                        loc.pick("项目", "Projects")
                    } else {
                        loc.pick("对话", "Chats")
                    }),
            )
            .when(split_navigation && scope.is_some(), |header| {
                header.child(self.sidebar_project_scope_chip(project_scope_label.clone(), &s, cx))
            })
            .children(section_project_picker);

        let settled_entries = filter_sidebar_folders(
            &mut folders, scope, &query, &parents, &self.settled_chats, self.projected.info.as_ref(),
        );
        let recents = (split_navigation && !has_query).then(|| {
            let entries = if self.prefs.sidebar_recents_open {
                recent_sidebar_chats(&folders, |entry| {
                    let running = running_threads.contains(&entry.info.id);
                    match self.prefs.sidebar_recent_filter {
                        RecentChatFilter::All => true,
                        RecentChatFilter::Running => running,
                        RecentChatFilter::NeedsInput => self
                            .sidebar_thread_attention(entry, self.sidebar_thread_selected(entry.info.id, active_chat_id))
                            .needs_user(),
                        RecentChatFilter::Unread => !running && self.unread_completion(entry).is_some(),
                    }
                })
            } else {
                Vec::new()
            };
            self.render_sidebar_recents(entries, active_chat_id, &running_threads, now_ms, &s, window, cx)
        });
        let inbox_attention_count = self.projected.pending_requests.len();
        let mut list_col = div().relative().flex().flex_col().gap(px(1.)).when(
            show_chat_selection,
            |list| {
                let active_key: SharedString = match &self.access_mode {
                    ChatAccessMode::DemoShowcase => "nav-sample".into(),
                    ChatAccessMode::HttpReadOnly { .. } | ChatAccessMode::RemoteController { .. } => "nav-shared".into(),
                    _ => active_chat_id.map(|id| format!("chat-{id}").into()).unwrap_or_default(),
                };
                list.child(pro_pill_indicator(
                    "kar-sidebar-nav-pill", active_key, nav_sensor.clone(), R_CTRL, s.sidebar_selected, None, false,
                ))
            },
        );

        // ── Special active Demo / Shared / Remote thread cards ──────────────
        let shared_agent = self.projected.info.as_ref()
            .filter(|info| Some(info.id) == self.access_mode.selected_chat_id());
        if grouped && !has_query && matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            list_col = list_col.child(self.render_demo_showcase_cards(in_conv.then_some(&nav_sensor), &s, cx));
        } else if grouped && !has_query && let ChatAccessMode::RemoteController { ref host_name, .. } = self.access_mode {
            list_col = list_col.child(
                div()
                    .relative()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(R_CTRL))
                    .when(in_conv, |d| d.child(pro_mark_selected(&nav_sensor)))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(match shared_agent {
                                        Some(info) => thread_agent_mark("remote-thread-agent", &info.runtime, &s, cx).into_any_element(),
                                        None => render_radar_link_icon(13., s.pro.green).into_any_element(),
                                    })
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .text_color(s.muted)
                                            .child("remote"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(s.font_size(FS_TAG))
                                    .text_color(s.pro.green_ink)
                                    .child("live"),
                            ),
                    )
                    .child(
                        thread_title("remote-thread-title", format!("{} {host_name}", loc.pick("远端主机：", "Remote:")), &s)
                            .w_full()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM),
                    ),
            );
        } else if grouped && !has_query && self.access_mode.is_http_read_only() {
            list_col = list_col.child(
                div()
                    .relative()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(R_CTRL))
                    .when(in_conv, |d| d.child(pro_mark_selected(&nav_sensor)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(match shared_agent {
                        Some(info) => thread_agent_mark("shared-thread-agent", &info.runtime, &s, cx).into_any_element(),
                        None => pro_icon(ProIcon::Link, ICON_SM, s.text),
                    })
                    .child(
                        thread_title("shared-thread-title", loc.pick("共享的实时对话", "Shared live thread"), &s)
                            .font_weight(FontWeight::MEDIUM),
                    ),
            );
        }

        // Searching temporarily opens matching folders without rewriting the user's saved tree.
        let search_folds = window.use_keyed_state("sidebar-search-folds", cx, |_, _| {
            (String::new(), HashSet::<String>::new())
        });
        if search_folds.read(cx).0 != query {
            search_folds.update(cx, |(previous, folded), _| {
                previous.clone_from(&query);
                folded.clear();
            });
        }
        let expanded_project_chats = window.use_keyed_state("sidebar-long-projects", cx, |_, _| {
            HashSet::<String>::new()
        });
        let has_results = folders.iter().any(|folder| grouped || !folder.entries.is_empty());
        // Group folders by user-defined sections (`分区`) when showing the full project tree.
        let mut section_buckets: Vec<(Option<String>, Vec<SidebarFolder<'_>>)> = Vec::new();
        if grouped {
            let mut ungrouped_folders: Vec<SidebarFolder<'_>> = Vec::new();
            let mut by_section: HashMap<String, Vec<SidebarFolder<'_>>> = HashMap::new();
            for folder in folders {
                if let Some(sec) = self.project_registry.section_for(&folder.id) {
                    by_section.entry(sec.to_owned()).or_default().push(folder);
                } else {
                    ungrouped_folders.push(folder);
                }
            }
            if !ungrouped_folders.is_empty() {
                section_buckets.push((None, ungrouped_folders));
            }
            for sec in &self.project_registry.sections {
                if let Some(sec_folders) = by_section.remove(sec)
                    && !sec_folders.is_empty()
                {
                    section_buckets.push((Some(sec.clone()), sec_folders));
                }
            }
            for (sec, sec_folders) in by_section {
                if !sec_folders.is_empty() {
                    section_buckets.push((Some(sec), sec_folders));
                }
            }
        } else if !folders.is_empty() {
            section_buckets.push((None, folders));
        }

        for (section_name, bucket_folders) in section_buckets {
            if let Some(sec_label) = section_name {
                let sec_collapsed = !has_query
                    && self.project_registry.is_section_collapsed(&sec_label);
                let sec_for_toggle = sec_label.clone();
                list_col = list_col.child(
                    Tactile::ghost(
                        SharedString::from(format!("side-section-{sec_label}")),
                        &s,
                    )
                    .w_full()
                    .h(px(24.))
                    .mt(px(8.))
                    .px(px(8.))
                    .gap(px(5.))
                    .expanded(!sec_collapsed)
                    .aria(sec_label.clone())
                    .child(pro_icon(
                        if sec_collapsed {
                            ProIcon::ChevronRight
                        } else {
                            ProIcon::ChevronDown
                        },
                        11.,
                        s.faint,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.faint)
                            .child(sec_label.clone()),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.toggle_project_section_collapsed(&sec_for_toggle, cx);
                    }),
                );
                if sec_collapsed {
                    continue;
                }
            }
            for mut folder in bucket_folders {
                let is_empty = folder.entries.is_empty();
                let collapsed = if has_query {
                    search_folds.read(cx).1.contains(&folder.id)
                } else {
                    self.project_registry.is_folder_collapsed(&folder.id, is_empty)
                };
                let parent = parents.get(&folder.root);
                let name = folder.label(&parents);
                if grouped {
                    let group = SharedString::from(format!("project-folder-{}", folder.id));
                    let focus = window.use_keyed_state(group.clone(), cx, |_, cx| cx.focus_handle());
                    let focus = focus.read(cx).clone();
                    let folder_menu_key =
                        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, folder.id.as_bytes());
                    let folder_menu = Menu::ProjectFolderActions(folder_menu_key);
                    let folder_menu_open = self.open_menu == Some(folder_menu);
                    let folder_pinned = self.project_registry.is_project_pinned(&folder.id);
                    let show_action = folder_menu_open
                        || window.last_input_was_touch()
                        || window.last_input_was_keyboard() && focus.contains_focused(window, cx);
                    let id = folder.id.clone();
                    let search_state = search_folds.clone();
                    let unarchived_chat_ids: Vec<uuid::Uuid> = folder
                        .entries
                        .iter()
                        .filter(|e| {
                            !self
                                .sidebar_metadata
                                .get(&e.info.id)
                                .is_some_and(|meta| meta.archived)
                        })
                        .map(|e| e.info.id)
                        .collect();
                    let is_registered = self
                        .project_registry
                        .projects
                        .iter()
                        .any(|p| p.id == folder.id);
                    let can_remove = !is_registered || self.project_registry.projects.len() > 1;
                    let ctx_target = FolderContextMenuTarget {
                        key: folder_menu_key,
                        folder_id: folder.id.clone(),
                        root: folder.root.clone(),
                        name: folder.name.clone(),
                        unarchived_chat_ids,
                        can_remove,
                    };
                    let ctx_target_for_click = ctx_target.clone();
                    let toggle = Tactile::ghost(SharedString::from(format!("side-folder-{id}")), &s)
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .px(px(8.))
                        .gap(px(8.))
                        .expanded(!collapsed)
                        .aria(name.clone())
                        .child(pro_icon(
                            if collapsed {
                                ProIcon::Folder
                            } else {
                                ProIcon::FolderOpen
                            },
                            ICON,
                            s.muted,
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_UI))
                                .text_color(s.text)
                                .child(folder.name.clone()),
                        )
                        .when(folder_pinned, |row| {
                            row.child(pro_icon(ProIcon::Pin, ICON_XS, s.faint))
                        })
                        .when_some(parent, |row, parent| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(parent.clone()),
                            )
                        })
                        .on_press(cx, move |wb, _, cx| {
                            if has_query {
                                search_state.update(cx, |(_, folded), _| {
                                    if !folded.remove(&id) {
                                        folded.insert(id.clone());
                                    }
                                });
                                cx.notify();
                            } else {
                                wb.toggle_project_folder_collapsed(&id, is_empty, cx);
                            }
                        });
                    let new_label = format!(
                        "{} · {name}",
                        loc.pick("在此项目中新建对话", "New chat in project")
                    );
                    let add = icon_button_sm(
                        SharedString::from(format!("side-folder-new-{}", folder.id)),
                        ProIcon::NewChat,
                        new_label,
                        &s,
                    )
                    .on_press(cx, move |wb, win, cx| {
                        wb.select_project_and_new_chat(folder.root.clone(), win, cx)
                    });
                    let mut folder_row = div()
                        .relative()
                        .group(group.clone())
                        .track_focus(&focus)
                        .w_full()
                        .mt(px(3.))
                        .flex()
                        .items_center()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |wb, ev: &MouseDownEvent, win, cx| {
                                cx.stop_propagation();
                                wb.open_folder_context_menu(
                                    ctx_target_for_click.clone(),
                                    ev.position,
                                    win,
                                    cx,
                                );
                            }),
                        )
                        .child(toggle)
                        .child(
                            div()
                                .flex_none()
                                .when(!show_action, |d| {
                                    d.opacity(0.).group_hover(group, |s| s.opacity(1.))
                                })
                                .child(add),
                        );
                    if folder_menu_open {
                        folder_row = folder_row.child(self.render_project_folder_context_menu(
                            folder_menu,
                            ctx_target,
                            &s,
                            cx,
                        ));
                    }
                    list_col = list_col.child(folder_row);
                    if collapsed {
                        continue;
                    }
                    if is_empty {
                        list_col = list_col.child(
                            div()
                                .id(SharedString::from(format!("side-folder-empty-{}", folder.id)))
                                .w_full()
                                .h(px(THREAD_ROW_H))
                                .pl(px(8. + ICON + 8.))
                                .pr(px(8.))
                                .flex()
                                .items_center()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.faint)
                                .child(if has_query {
                                    loc.pick("无匹配聊天", "No matching threads")
                                } else {
                                    loc.pick("暂无聊天", "No threads")
                                }),
                        );
                        continue;
                    }
                }
                folder.entries.sort_by_key(|e| {
                    let snoozed = self
                        .prefs
                        .snoozed_chats
                        .get(&e.info.id)
                        .is_some_and(|&wake| wake > now_ms);
                    (
                        snoozed,
                        self.prefs.sidebar_working_section && !running_threads.contains(&e.info.id),
                        !self.project_registry.is_pinned(e.info.id),
                        std::cmp::Reverse(sidebar_activity_ms(e)),
                    )
                });
                let use_preview = split_navigation && grouped && !has_query;
                let expanded = expanded_project_chats.read(cx).contains(&folder.id);
                let mut hidden_by_preview = 0;
                for (index, entry) in folder.entries.into_iter().enumerate() {
                    if use_preview && !show_in_project_preview(
                        index, entry, active_chat_id, &running_threads, &self.project_registry,
                    ) {
                        hidden_by_preview += 1;
                        if !expanded {
                            continue;
                        }
                    }
                    list_col = list_col.child(self.render_sidebar_thread_card(
                        running_threads.contains(&entry.info.id),
                        entry.clone(),
                        SidebarThreadRow::Project { nested: split_navigation && grouped },
                        active_chat_id,
                        now_ms,
                        Some(&name),
                        Some(&nav_sensor),
                        &s,
                        window,
                        cx,
                    ));
                }
                if hidden_by_preview > 0 {
                    let label = match (expanded, loc) {
                        (true, _) => loc.pick("收起旧对话", "Show fewer chats").to_owned(),
                        (false, crate::ui_primitives::UiLocale::Zh) => format!("再显示 {hidden_by_preview} 条对话"),
                        (false, _) => format!("Show {hidden_by_preview} more"),
                    };
                    let project = folder.id;
                    let expanded_chats = expanded_project_chats.clone();
                    list_col = list_col.child(
                        Tactile::ghost(SharedString::from(format!("side-folder-more-{project}")), &s)
                            .w_full().h(px(27.)).pl(px(8. + ICON + 8.)).pr(px(8.)).gap(px(4.))
                            .justify_start().expanded(expanded).text_color(s.muted)
                            .text_size(s.font_size(FS_META)).aria(format!("{label} · {name}"))
                            .child(label)
                            .child(pro_icon(
                                if expanded { ProIcon::ChevronUp } else { ProIcon::ChevronDown },
                                ICON_XS, s.muted,
                            ))
                            .on_press(cx, move |wb, _, cx| {
                                if matches!(wb.open_menu, Some(Menu::ThreadActions(_))) {
                                    wb.close_menu(cx);
                                }
                                expanded_chats.update(cx, |open, _| {
                                    if !open.remove(&project) {
                                        open.insert(project.clone());
                                    }
                                });
                                cx.notify();
                            }),
                    );
                }
            }
        }

        // ── Open Kantor Office Documents shelf (shown when ≥ 1 doc is open) ─
        let doc_matches = |tab: &crate::office_host::OfficeTab| {
            clean_display_doc_name(&tab.doc_name(cx))
                .to_lowercase()
                .contains(&query)
        };
        let has_docs = self.office_tabs.iter().any(doc_matches);
        if !has_results && (has_query && !has_docs || !grouped && !has_query) {
            let message = if has_query {
                loc.pick("未找到匹配项", "No matches")
            } else if settled_entries.is_empty() {
                loc.pick("此项目还没有对话", "No chats in this project yet")
            } else {
                loc.pick("此项目没有活跃对话", "No active chats in this project")
            };
            list_col = list_col.child(
                div().px(px(9.)).py(px(16.)).text_size(s.font_size(FS_META)).text_color(s.muted)
                    .child(message),
            );
        }
        if has_docs {
            let mut docs_col = div()
                .mt(px(8.))
                .pt(px(8.))
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .px(px(6.))
                        .pb(px(2.))
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.faint)
                        .child(loc.pick("打开的文档", "Open documents")),
                );
            for (idx, tab) in self.office_tabs.iter().enumerate() {
                let name = clean_display_doc_name(&tab.doc_name(cx));
                if !query.is_empty() && !name.to_lowercase().contains(&query) {
                    continue;
                }
                let in_front = docs_shown
                    && self.right_surface == RightPaneSurface::Office
                    && self.active_office_tab == Some(idx);
                let dirty = tab.is_dirty(cx);
                let tab_id = tab.id;
                let is_demo = tab.is_demo;
                let disk_path = tab.path(cx);
                let doc_menu = Menu::SidebarDocActions(tab_id);
                let doc_menu_open = self.open_menu == Some(doc_menu);
                let grp = SharedString::from(format!("side-doc-grp-{tab_id}"));
                let row_focus = window.use_keyed_state(grp.clone(), cx, |_, cx| cx.focus_handle());
                let row_focus = row_focus.read(cx).clone();
                let show_doc_acts = doc_menu_open
                    || (window.last_input_was_keyboard() && row_focus.contains_focused(window, cx));
                let mut doc_row = div()
                    .relative()
                    .w_full()
                    .h(px(34.))
                    .group(grp.clone())
                    .track_focus(&row_focus)
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, win, cx| {
                            cx.stop_propagation();
                            this.open_context_menu_at(doc_menu, ev.position, win, cx);
                        }),
                    )
                    .child(
                        Tactile::ghost(SharedString::from(format!("side-doc-{tab_id}")), &s)
                            .lit(in_front)
                            .lit_fill(s.sidebar_selected)
                            .flex_1()
                            .min_w_0()
                            .h(px(34.))
                            .pl(px(8.))
                            .pr(px(4.))
                            .gap(px(7.))
                            .child(render_office_chip(tab.kind, &s))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(if in_front {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if in_front { s.ink } else { s.text })
                                    .child(name),
                            )
                            .when(dirty, |row| row.child(status_dot(s.pro.amber)))
                            .when(tab.is_demo, |row| row.child(render_sample_tag(&s)))
                            .on_press(cx, move |this, win, cx| this.activate_office_tab(idx, win, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .mr(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .when(!show_doc_acts, |d| d.opacity(0.).group_hover(grp, |st| st.opacity(1.)))
                            .child(
                                close_button(
                                    SharedString::from(format!("side-doc-close-{tab_id}")),
                                    loc.pick("关闭文档", "Close document"),
                                    &s,
                                )
                                .on_press(cx, move |this, win, cx| {
                                    this.close_office_tab(tab_id, win, cx)
                                }),
                            ),
                    );
                if doc_menu_open {
                    doc_row = doc_row.child(self.render_office_tab_context_menu(
                        doc_menu,
                        idx,
                        tab_id,
                        is_demo,
                        disk_path,
                        MenuPlacement::BelowEnd,
                        &s,
                        cx,
                    ));
                }
                docs_col = docs_col.child(doc_row);
            }
            list_col = list_col.child(docs_col);
        }

        let nav_row_el = |id, icon_el: AnyElement, label: &'static str, selected, urgent_dot: bool| {
            let icon_slot = div()
                .relative()
                .size(px(ICON))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon_el)
                .when(urgent_dot && expand_t < 0.35, |slot| {
                    slot.child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .right(px(-3.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(s.pro.amber)
                            .border_1()
                            .border_color(s.stage),
                    )
                });
            Tactile::ghost(id, &s)
                .w_full()
                .h(px(CTRL_H))
                .pl(px(icon_pl))
                .pr(px(icon_pr))
                .gap(px(10.))
                .flex_none()
                .aria(label)
                .when(collapsed_icon_mode, |b| b.tip(label))
                .lit(selected)
                .lit_fill(s.sidebar_selected)
                .radius(R_CTRL + 1.)
                .child(icon_slot)
                .when(expand_t > 0.04, |row| {
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .opacity(label_alpha)
                            .text_size(s.font_size(FS_UI))
                            .line_height(s.line_height(LH_UI))
                            .text_color(s.ink)
                            .child(label),
                    )
                })
        };
        let nav_row = |id, icon: ProIcon, label: &'static str, selected| {
            nav_row_el(id, pro_icon(icon, ICON, if selected { s.ink } else { s.text }), label, selected, false)
        };
        let nav_row_urgent = |id, icon: ProIcon, label: &'static str, selected, urgent: bool| {
            nav_row_el(id, pro_icon(icon, ICON, if selected { s.ink } else { s.text }), label, selected, urgent)
        };
        let docs_selected = self.main_stage_view == MainStageView::OfficeGallery && !self.settings_open;
        let more = menu_host(
            nav_row(
                "side-more",
                ProIcon::MoreHorizontal,
                loc.pick("更多操作", "More actions"),
                self.open_menu == Some(Menu::SidebarMore),
            )
            .on_press(cx, |this, _, cx| this.toggle_menu(Menu::SidebarMore, cx)),
            self.render_sidebar_more_menu(
                docs_selected,
                browser_selected && !self.settings_open,
                git_selected && !self.settings_open,
                &s,
                cx,
            ),
        );
        let space_attention = self.agent_space.attention_count();
        let space_running = self.agent_space.running_count();
        let active_automations_count = self
            .schedule_registry
            .tasks
            .iter()
            .filter(|t| t.enabled)
            .count();
        let navigation = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                nav_row(
                    "side-new-thread-btn",
                    ProIcon::Plus,
                    loc.pick("新建对话", "New chat"),
                    on_start_screen && !git_selected && !browser_selected && !self.settings_open,
                )
                .on_press(cx, |this, win, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    if let Some(root) = this.prefs.active_project_filter.clone() {
                        this.select_project_and_new_chat(root, win, cx);
                    } else {
                        this.start_new_chat(win, cx);
                    }
                }),
            )
            .child(
                nav_row_urgent(
                    "side-nav-agent-space",
                    ProIcon::Grid,
                    loc.pick("智能体空间", "Agent Space"),
                    self.main_stage_view == MainStageView::AgentSpace && !self.settings_open,
                    space_attention > 0,
                )
                .when(expand_t > 0.25 && (space_attention > 0 || space_running > 0), |row| {
                    row.child(
                        div()
                            .opacity(label_alpha)
                            .text_size(s.font_size(FS_META))
                            .font_features(tnum_features())
                            .text_color(if space_attention > 0 {
                                s.pro.amber_ink
                            } else {
                                s.primary
                            })
                            .child((space_attention + space_running).to_string()),
                    )
                })
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_agent_space_stage(cx);
                }),
            )
            .child(
                nav_row_urgent(
                    "side-nav-tasks-inbox",
                    ProIcon::Inbox,
                    loc.pick("收件箱", "Inbox"),
                    self.main_stage_view == MainStageView::TasksInbox && !self.settings_open,
                    inbox_attention_count > 0,
                )
                .when(expand_t > 0.25 && inbox_attention_count > 0, |row| {
                    row.child(
                        div()
                            .opacity(label_alpha)
                            .text_size(s.font_size(FS_META))
                            .font_features(tnum_features())
                            .text_color(s.pro.amber_ink)
                            .child(inbox_attention_count.to_string()),
                    )
                })
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_tasks_inbox_stage(cx);
                }),
            )
            .child(
                nav_row_el(
                    "side-nav-automations",
                    render_schedule_repeat_icon(ICON, s.text),
                    loc.pick("自动化任务", "Automations"),
                    self.main_stage_view == MainStageView::Automations && !self.settings_open,
                    false,
                )
                .when(expand_t > 0.25 && active_automations_count > 0, |row| {
                    row.child(
                        div()
                            .opacity(label_alpha)
                            .text_size(s.font_size(FS_META))
                            .font_features(tnum_features())
                            .text_color(s.muted)
                            .child(active_automations_count.to_string()),
                    )
                })
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_automations_stage(cx);
                }),
            )
            .child(
                nav_row_el(
                    "side-nav-plugins",
                    render_skills_puzzle_icon(ICON, s.text),
                    loc.pick("插件市场", "Plugin Marketplace"),
                    self.main_stage_view == MainStageView::Plugins && !self.settings_open,
                    false,
                )
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_plugins_stage(cx);
                }),
            )
            .child(
                nav_row(
                    "side-nav-issues",
                    ProIcon::Tasks,
                    "Issues",
                    self.main_stage_view == MainStageView::Issues && !self.settings_open,
                )
                .when(
                    expand_t > 0.25
                        && self
                            .github_work
                            .issues
                            .iter()
                            .any(|i| i.state == "open"),
                    |row| {
                        let cnt = self
                            .github_work
                            .issues
                            .iter()
                            .filter(|i| i.state == "open")
                            .count();
                        row.child(
                            div()
                                .opacity(label_alpha)
                                .text_size(s.font_size(FS_META))
                                .font_features(tnum_features())
                                .text_color(s.muted)
                                .child(cnt.to_string()),
                        )
                    },
                )
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_issues_stage(cx);
                }),
            )
            .child(
                nav_row(
                    "side-nav-prs",
                    ProIcon::GitBranch,
                    "Pull Requests",
                    self.main_stage_view == MainStageView::PullRequests && !self.settings_open,
                )
                .when(
                    expand_t > 0.25
                        && self
                            .github_work
                            .pulls
                            .iter()
                            .any(|p| p.state == "open"),
                    |row| {
                        let cnt = self
                            .github_work
                            .pulls
                            .iter()
                            .filter(|p| p.state == "open")
                            .count();
                        row.child(
                            div()
                                .opacity(label_alpha)
                                .text_size(s.font_size(FS_META))
                                .font_features(tnum_features())
                                .text_color(s.muted)
                                .child(cnt.to_string()),
                        )
                    },
                )
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    if this.browser.full_stage {
                        this.set_browser_full_stage(false, cx);
                    }
                    this.open_prs_stage(cx);
                }),
            )
            .child(more);
        let settings_footer = div()
            .flex_none()
            .mx(px(8.))
            .border_t_1()
            .border_color(s.line_soft)
            .py(px(6.))
            .child(
                nav_row(
                    "side-footer-settings",
                    ProIcon::Settings,
                    loc.pick("设置", "Settings"),
                    self.settings_open,
                )
                .on_press(cx, |this, _, cx| {
                    if this.is_browser_video_fullscreen() {
                        let _ = this.exit_browser_video_fullscreen(cx);
                    }
                    this.toggle_settings(SettingsTab::General, cx);
                }),
            );

        // Keep search pinned. On short windows scrolling reaches both navigation and history;
        // a search brings matching threads directly beneath the field.
        let scroll = window.use_keyed_state("sidebar-query-scroll", cx, |_, _| {
            (String::new(), None::<PathBuf>, ScrollHandle::new())
        });
        let scroll = scroll.update(cx, |(previous, previous_scope, scroll), _| {
            if previous != &query || previous_scope.as_deref() != scope {
                previous.clone_from(&query);
                *previous_scope = scope.map(Path::to_owned);
                scroll.set_offset(point(px(0.), px(0.)));
            }
            scroll.clone()
        });
        let threads_section: AnyElement = if expand_t >= 0.45 {
            let expanded_threads_alpha = ((expand_t - 0.45) / 0.55).clamp(0., 1.);
            div()
                .w_full()
                .opacity(expanded_threads_alpha)
                .child(thread_header)
                .when_some(undo_banner, |d, b| d.child(b))
                .child(list_col)
                .into_any_element()
        } else {
            let rail_tiles_alpha = ((0.45 - expand_t) / 0.45).clamp(0., 1.);
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .opacity(rail_tiles_alpha)
                .child(div().w(px(36.)).h(px(1.)).my(px(8.)).bg(s.line_soft))
                .child(self.render_rail_thread_tiles(&s, window, cx))
                .into_any_element()
        };
        let body_scroll = div()
            .id("kar-sidebar-scroll")
            .track_scroll(&scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(8.))
            .when(!has_query && !split_navigation, |d| d.child(navigation))
            .child(threads_section)
            .when_some(recents, |d, section| d.child(section));

        let has_running_task = self.sidebar_open && self.has_running_task();
        let root = div()
            .track_focus(&self.sidebar_focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_r_1()
            .border_color(s.line)
            .bg(s.stage)
            .when(!split_navigation, |root| root.child(sidebar_texture(&s, width, has_running_task, window, cx)))
            .child(top_bar);
        if !split_navigation {
            return root
                .when_some(rail_expand_slot, |col, slot| col.child(slot))
                .child(div().flex().justify_center().pb(px(4.)).child(self.render_desktop_mode_switch(true, &s, cx)))
                .child(search_bar)
                .child(body_scroll)
                .child(settings_footer)
                .into_any_element();
        }

        let rail_button = |id, icon, label, selected| icon_button_sm(id, icon, label, &s)
            .size(px(31.)).lit(selected);
        let rail_more = menu_host(
            rail_button("kwork-sidebar-more", ProIcon::MoreHorizontal, loc.pick("更多操作", "More actions"), self.open_menu == Some(Menu::SidebarMore))
                .on_press(cx, |this, _, cx| this.toggle_menu(Menu::SidebarMore, cx)),
            self.render_sidebar_more_menu(docs_selected, browser_selected && !self.settings_open, git_selected && !self.settings_open, &s, cx),
        );
        let rail = div().w(px(46.)).flex_none().h_full().flex().flex_col().items_center().gap(px(6.))
            .py(px(6.)).border_r_1().border_color(s.line_soft).bg(s.tray.opacity(0.55))
            .child(rail_button("kwork-sidebar-home", ProIcon::Home, loc.pick("聊天工作台", "Chat workspace"), in_conv)
                .on_press(cx, |this, _, cx| {
                    this.close_all_overlays(cx);
                    this.main_stage_view = MainStageView::Conversation;
                    cx.notify();
                }))
            .child(rail_button("kwork-sidebar-inbox", ProIcon::Inbox, loc.pick("收件箱", "Inbox"), self.main_stage_view == MainStageView::TasksInbox)
                .on_press(cx, |this, _, cx| this.open_tasks_inbox_stage(cx)))
            .child(rail_button("kwork-sidebar-automations", ProIcon::Calendar, loc.pick("自动化任务", "Automations"), self.main_stage_view == MainStageView::Automations)
                .on_press(cx, |this, _, cx| this.open_automations_stage(cx)))
            .child(rail_button("kwork-sidebar-plugins", ProIcon::Grid, loc.pick("插件市场", "Plugin Marketplace"), self.main_stage_view == MainStageView::Plugins)
                .on_press(cx, |this, _, cx| this.open_plugins_stage(cx)))
            .child(rail_more)
            .child(div().w(px(24.)).h(px(1.)).bg(s.line_soft).my(px(3.)))
            .child(rail_button("kwork-sidebar-prs", ProIcon::GitBranch, "Pull Requests", self.main_stage_view == MainStageView::PullRequests)
                .on_press(cx, |this, _, cx| this.open_prs_stage(cx)))
            .child(rail_button("kwork-sidebar-issues", ProIcon::Tasks, "Issues", self.main_stage_view == MainStageView::Issues)
                .on_press(cx, |this, _, cx| this.open_issues_stage(cx)))
            .child(div().flex_1())
            .child(rail_button("kwork-sidebar-settings", ProIcon::Settings, loc.pick("设置", "Settings"), self.settings_open)
                .on_press(cx, |this, _, cx| this.toggle_settings(SettingsTab::General, cx)));
        let header = div().flex().items_center().flex_none().h(px(38.)).px(px(9.)).gap(px(3.))
            .child(self.render_desktop_mode_switch(false, &s, cx))
            .child(div().flex_1().min_w_0())
            .children(top_project_picker)
            .child(icon_button_sm("kwork-sidebar-search", ProIcon::Search, loc.pick("搜索对话", "Search threads"), &s)
                .lit(self.sidebar_show_search || has_query)
                .on_press(cx, |this, window, cx| {
                    if this.sidebar_show_search || !this.sidebar_filter.is_empty() {
                        this.sidebar_show_search = false;
                        this.sidebar_search.update(cx, |editor, cx| editor.set_value("", window, cx));
                        this.focus_handle.focus(window, cx);
                    } else {
                        this.sidebar_show_search = true;
                        this.sidebar_search.update(cx, |editor, cx| editor.focus(window, cx));
                    }
                    cx.notify();
                }));
        let shortcuts = div().flex().flex_col().flex_none().gap(px(1.)).px(px(8.)).pb(px(3.))
            .child(Tactile::ghost("kwork-sidebar-new-chat", &s).w_full().h(px(31.)).px(px(8.)).gap(px(8.)).justify_start()
                .aria(loc.pick("新建对话", "New chat"))
                .child(pro_icon(ProIcon::NewChat, ICON, s.text))
                .child(loc.pick("新建对话", "New chat"))
                .on_press(cx, Self::start_sidebar_chat))
            .child(Tactile::ghost("kwork-sidebar-agent-space", &s).w_full().h(px(31.)).px(px(8.)).gap(px(8.)).justify_start()
                .aria(loc.pick("智能体空间", "Agent Space")).lit(self.main_stage_view == MainStageView::AgentSpace)
                .child(pro_icon(ProIcon::Users, ICON, s.text))
                .child(loc.pick("智能体空间", "Agent Space"))
                .on_press(cx, |this, _, cx| this.open_agent_space_stage(cx)));
        root.child(div().flex().flex_1().min_h_0()
            .child(rail)
            .child(div().flex().flex_col().flex_1().min_w_0().min_h_0()
                .child(header)
                .when(self.sidebar_show_search || has_query || search_focused, |content| content.child(search_bar))
                .when(!has_query, |content| content.child(shortcuts))
                .child(body_scroll)))
            .into_any_element()
    }

    fn start_sidebar_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.prefs.active_project_filter.clone() {
            self.select_project_and_new_chat(root, window, cx);
        } else {
            self.start_new_chat(window, cx);
        }
    }

    fn set_sidebar_recent_filter(&mut self, filter: RecentChatFilter, cx: &mut Context<Self>) {
        self.prefs.sidebar_recent_filter = filter;
        self.prefs.sidebar_recents_open = true;
        self.close_menu(cx);
        self.save_prefs();
        cx.notify();
    }

    fn sidebar_recent_filter(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let menu = Menu::SidebarRecentFilter;
        let open = self.open_menu == Some(menu);
        let filter = self.prefs.sidebar_recent_filter;
        let current = RecentChatFilter::ALL.iter().position(|&choice| choice == filter).unwrap_or(0);
        let navigation = window.use_keyed_state("side-recent-filter-options", cx, |_, _| None::<usize>);
        let trigger_focus = window
            .use_keyed_state("side-recent-filter-focus", cx, |_, cx| cx.focus_handle().tab_stop(true))
            .read(cx)
            .clone();
        if !open && navigation.read(cx).is_some() {
            navigation.update(cx, |cursor, _| *cursor = None);
        }
        let cursor = *navigation.read(cx);
        let label = loc.pick("筛选最近对话", "Filter recent chats");
        let trigger = icon_button_sm(
            "sidebar-recent-filter",
            ProIcon::Sliders,
            format!("{label} · {}", filter.label(loc)),
            s,
        )
        .lit(open || filter != RecentChatFilter::All)
        .expanded(open)
        .track_focus(&trigger_focus)
        .on_press(cx, move |this, window, cx| {
            trigger_focus.focus(window, cx);
            this.toggle_menu(menu, cx);
        });
        let rows = RecentChatFilter::ALL.into_iter().enumerate().map(|(index, choice)| {
            let icon = match choice {
                RecentChatFilter::All => ProIcon::List,
                RecentChatFilter::Running => ProIcon::Activity,
                RecentChatFilter::NeedsInput => ProIcon::AlertTriangle,
                RecentChatFilter::Unread => ProIcon::Inbox,
            };
            menu_icon_item(("sidebar-recent-filter", index), icon, choice.label(loc), s)
                .lit(cursor == Some(index))
                .when(choice == filter, |row| row.child(menu_check(s)))
                .on_press(cx, move |this, _, cx| this.set_sidebar_recent_filter(choice, cx))
                .into_any_element()
        }).collect();
        menu_host(trigger, self.render_menu(menu, MenuPlacement::BelowEnd, 184., rows, s, cx))
            .debug_selector(|| "sidebar-recent-filter-button".into())
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if this.open_menu != Some(menu) || event.keystroke.modifiers.modified() {
                    return;
                }
                let options = RecentChatFilter::ALL;
                let index = navigation.read(cx).unwrap_or(current);
                match event.keystroke.key.as_str() {
                    "escape" => this.close_menu(cx),
                    "enter" | "space" => this.set_sidebar_recent_filter(options[index], cx),
                    "up" | "down" | "home" | "end" => {
                        let next = match event.keystroke.key.as_str() {
                            "up" => (index + options.len() - 1) % options.len(),
                            "down" => (index + 1) % options.len(),
                            "home" => 0,
                            _ => options.len() - 1,
                        };
                        navigation.update(cx, |cursor, _| *cursor = Some(next));
                        cx.notify();
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sidebar_recents(
        &self,
        entries: Vec<&ChatListEntry>,
        active: Option<uuid::Uuid>,
        running: &BTreeSet<uuid::Uuid>,
        now_ms: u64,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let expanded = self.prefs.sidebar_recents_open;
        let header = div().w_full().h(px(28.)).flex().items_center().gap(px(2.))
            .child(Tactile::ghost("sidebar-toggle-recent", s).flex_1().min_w_0().h(px(28.))
                .px(px(8.)).gap(px(4.)).justify_start()
                .expanded(expanded).aria(loc.pick("最近对话", "Recent chats"))
                .text_color(s.muted).text_size(px(FS_META)).font_weight(FontWeight::MEDIUM)
                .child(div().truncate().child(loc.pick("最近", "Recent")))
                .child(pro_icon(if expanded { ProIcon::ChevronDown } else { ProIcon::ChevronRight }, 11., s.muted))
                .on_press(cx, |this, _, cx| {
                    this.prefs.sidebar_recents_open = !this.prefs.sidebar_recents_open;
                    if matches!(this.open_menu, Some(Menu::RecentThreadActions(_)) | Some(Menu::SidebarRecentFilter)) {
                        this.close_menu(cx);
                    }
                    this.save_prefs();
                    cx.notify();
                }))
            .child(self.sidebar_recent_filter(s, window, cx))
            .child(icon_button_sm("sidebar-recent-new-chat", ProIcon::NewChat, loc.pick("新建对话", "New chat"), s)
                .on_press(cx, Self::start_sidebar_chat));
        let mut section = div().id("kwork-sidebar-recent").mt(px(9.)).flex().flex_col().child(header);
        if expanded {
            if entries.is_empty() {
                let message = if self.prefs.sidebar_recent_filter == RecentChatFilter::All {
                    loc.pick("暂无最近对话", "No recent chats")
                } else {
                    loc.pick("没有符合筛选条件的对话", "No chats match this filter")
                };
                section = section.child(div().px(px(9.)).py(px(4.)).text_size(px(FS_META)).text_color(s.muted).child(message));
            }
            for entry in entries {
                section = section.child(self.render_sidebar_thread_card(
                    running.contains(&entry.info.id), entry.clone(), SidebarThreadRow::Recent,
                    active, now_ms, None, None, s, window, cx,
                ));
            }
        }
        section.into_any_element()
    }

    /// Compact agent-logo thread tiles rendered below the navigation icons when the sidebar
    /// is collapsed into the Grok-style icon rail, surfacing live running spinners and `?` alerts.
    fn render_rail_thread_tiles(
        &mut self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let active_chat_id = self.current_chat_id();
        let in_conv = self.main_stage_view == MainStageView::Conversation;
        let running_threads = self.running_thread_ids();

        // Build sorted thread list: `?` (Permission/Question) -> Running (Spinner) -> Pinned -> Recent
        struct RailThreadRow<'a> {
            entry: &'a ChatListEntry,
            selected: bool,
            running: bool,
            attention: ChatPendingAttention,
            unread: bool,
            pinned: bool,
        }

        let by_root: HashMap<PathBuf, (String, PathBuf)> = self
            .project_registry
            .projects
            .iter()
            .map(|p| (p.root_path.clone(), (p.id.clone(), p.root_path.clone())))
            .collect();
        let scope = self.prefs.active_project_filter.as_deref();
        let mut rail_entries: Vec<RailThreadRow<'_>> = self
            .chat_list
            .iter()
            .filter(|e| {
                if self.settled_chats.contains(&e.info.id)
                    || self
                        .deferred_delete_chat
                        .as_ref()
                        .is_some_and(|(id, _, _)| *id == e.info.id)
                {
                    return false;
                }
                let root = self
                    .project_registry
                    .project_root_for_chat(&e.info.workspace, e.info.id);
                let (folder_id, folder_root) = if let Some((id, r)) = by_root.get(root) {
                    (id.clone(), r.clone())
                } else {
                    let canonical = self.cached_canonical_path(root);
                    let id = by_root
                        .get(&canonical)
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| project_id_for_path(&canonical));
                    (id, canonical)
                };
                entry_visible_in_mini_rail(&self.project_registry, &folder_id, &folder_root, scope)
            })
            .map(|entry| {
                let cid = entry.info.id;
                let selected = active_chat_id == Some(cid)
                    && matches!(
                        self.access_mode,
                        ChatAccessMode::WriteController { .. }
                            | ChatAccessMode::LocalReadOnlySubscriber { .. }
                            | ChatAccessMode::ArchivedReadOnly { .. }
                    );
                let running = running_threads.contains(&cid);
                let attention = if selected {
                    ChatPendingAttention::from_requests(&self.projected.pending_requests)
                } else {
                    entry.pending_attention
                };
                let unread = !running && self.unread_completion(entry).is_some();
                let pinned = self.project_registry.is_pinned(cid);
                RailThreadRow {
                    entry,
                    selected,
                    running,
                    attention,
                    unread,
                    pinned,
                }
            })
            .collect();

        rail_entries.sort_by_key(|row| {
            (
                !row.attention.needs_user(),
                !row.running,
                !row.pinned,
                std::cmp::Reverse(sidebar_activity_ms(row.entry)),
            )
        });

        let mut tiles = div()
            .w_full()
            .py(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(9.));

        // Helper to render one 40×40pt Logo tile with live Spinner / `?` / Unread badge.
        let render_logo_tile = |tile_id: SharedString,
                                runtime: &str,
                                selected: bool,
                                running: bool,
                                attention: ChatPendingAttention,
                                unread: bool,
                                tooltip: String,
                                window: &mut Window,
                                cx: &mut Context<Self>,
                                on_click: Box<dyn Fn(&mut KarWorkbench, &mut Window, &mut Context<KarWorkbench>)>| {
            let needs_user = attention.needs_user();
            let tile_bg = if needs_user {
                s.pro.amber_soft
            } else if selected {
                s.sidebar_selected
            } else {
                transparent_black()
            };
            let tile_border = if needs_user {
                s.pro.amber.opacity(0.75)
            } else if selected {
                s.line_strong
            } else if running {
                s.line
            } else {
                transparent_black()
            };

            let status_badge: Option<AnyElement> = if needs_user {
                // High-contrast circular `?` badge for Permission approvals & Agent questions
                let badge_bg: Hsla = if s.dark {
                    s.pro.amber
                } else {
                    rgb(0xd97706).into()
                };
                Some(
                    div()
                        .absolute()
                        .top(px(-4.))
                        .right(px(-4.))
                        .size(px(18.))
                        .rounded_full()
                        .bg(badge_bg)
                        .border_1()
                        .border_color(s.stage)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.5))
                        .line_height(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if s.dark { rgb(0x141416) } else { rgb(0xffffff) })
                        .child("?")
                        .into_any_element(),
                )
            } else if running {
                // Smooth isolated spinner badge (`转圈圈`, never triggers 120Hz full workbench re-render)
                let spin_id: SharedString = format!("mini-rail-spin-{tile_id}").into();
                Some(
                    div()
                        .absolute()
                        .top(px(-4.))
                        .right(px(-4.))
                        .size(px(18.))
                        .rounded_full()
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_strong)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui_motion::isolated_spinner(spin_id, 12., s.ink, window, cx))
                        .into_any_element(),
                )
            } else if unread {
                // Subtle completion dot
                Some(
                    div()
                        .absolute()
                        .top(px(-1.5))
                        .right(px(-1.5))
                        .size(px(9.))
                        .rounded_full()
                        .bg(s.pro.green)
                        .border_1()
                        .border_color(s.stage)
                        .into_any_element(),
                )
            } else {
                None
            };

            let btn = Tactile::ghost(tile_id, s)
                .size(px(40.))
                .justify_center()
                .radius(10.)
                .fills(tile_bg, s.sidebar_hover)
                .border_1()
                .border_color(tile_border)
                .tip(tooltip.clone())
                .aria(tooltip)
                .child(render_runtime_mark(runtime, 22., s, cx))
                .on_press(cx, move |wb, win, cx| {
                    on_click(wb, win, cx);
                });

            div()
                .relative()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(3.))
                            .h(px(18.))
                            .rounded_r(px(3.))
                            .bg(if needs_user { s.pro.amber } else { s.ink }),
                    )
                })
                .child(
                    div()
                        .relative()
                        .size(px(40.))
                        .child(btn)
                        .when_some(status_badge, |wrap, badge| wrap.child(badge)),
                )
        };

        // Include active Demo Showcase thread tile when in `--demo-chat`
        if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            let demo_rt = self
                .projected
                .info
                .as_ref()
                .map_or("claude", |i| i.runtime.as_str());
            let demo_attention =
                ChatPendingAttention::from_requests(&self.projected.pending_requests);
            let demo_running = self.turn_in_progress();
            let tip = format!(
                "{} · {}",
                loc.pick("演示对话", "Demo thread"),
                match demo_attention {
                    ChatPendingAttention::Question => loc.pick("智能体提问中 (?)", "Question pending (?)"),
                    ChatPendingAttention::Permission => loc.pick("等待权限允许 (?)", "Permission needed (?)"),
                    ChatPendingAttention::None if demo_running => loc.pick("运行中", "Working"),
                    ChatPendingAttention::None => loc.pick("示例会话", "Sample"),
                }
            );
            tiles = tiles.child(render_logo_tile(
                "mini-rail-demo-chat".into(),
                demo_rt,
                in_conv && !self.settings_open,
                demo_running,
                demo_attention,
                false,
                tip,
                window,
                cx,
                Box::new(|wb, _, cx| {
                    if wb.is_browser_video_fullscreen() {
                        let _ = wb.exit_browser_video_fullscreen(cx);
                    }
                    if wb.browser.full_stage {
                        wb.set_browser_full_stage(false, cx);
                    }
                    wb.main_stage_view = MainStageView::Conversation;
                    wb.settings_open = false;
                    cx.notify();
                }),
            ));
        }

        for row in rail_entries {
            let cid = row.entry.info.id;
            let runtime = row.entry.runtime(self.projected.info.as_ref());
            let title = if row.entry.turn_count == 0 && row.entry.title == "新对话" {
                loc.pick("新对话", "New thread").to_owned()
            } else {
                row.entry.title.clone()
            };
            let proj_name = self
                .project_registry
                .project_for_chat(&row.entry.info.workspace, cid)
                .map(|p| p.name.as_str())
                .or_else(|| row.entry.info.workspace.file_name()?.to_str())
                .map_or("Kwork", project_display_name);
            let status_txt = match row.attention {
                ChatPendingAttention::Question => loc.pick(" · 提问中 (?)", " · Asking question (?)"),
                ChatPendingAttention::Permission => loc.pick(" · 需要允许 (?)", " · Approval needed (?)"),
                ChatPendingAttention::None if row.running => loc.pick(" · 运行中", " · Working"),
                ChatPendingAttention::None if row.unread => loc.pick(" · 有新回复", " · Unread reply"),
                ChatPendingAttention::None => "",
            };
            let tip = format!("{title} · {proj_name}{status_txt}");
            tiles = tiles.child(render_logo_tile(
                SharedString::from(format!("mini-rail-chat-{cid}")),
                runtime,
                in_conv && row.selected && !self.settings_open,
                row.running,
                row.attention,
                row.unread,
                tip,
                window,
                cx,
                Box::new(move |wb, win, cx| {
                    wb.pending_delete_chat = None;
                    wb.open_chat(cid, win, cx);
                }),
            ));
        }

        tiles.into_any_element()
    }

    fn sidebar_thread_selected(&self, chat_id: uuid::Uuid, active: Option<uuid::Uuid>) -> bool {
        active == Some(chat_id)
            && matches!(
                self.access_mode,
                ChatAccessMode::WriteController { .. }
                    | ChatAccessMode::LocalReadOnlySubscriber { .. }
                    | ChatAccessMode::ArchivedReadOnly { .. }
            )
    }

    fn sidebar_thread_attention(&self, entry: &ChatListEntry, selected: bool) -> ChatPendingAttention {
        if selected {
            ChatPendingAttention::from_requests(&self.projected.pending_requests)
        } else {
            entry.pending_attention
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sidebar_thread_card(
        &self,
        running: bool,
        entry: ChatListEntry,
        placement: SidebarThreadRow,
        active_chat_id: Option<uuid::Uuid>,
        now_ms: u64,
        folder_name: Option<&str>,
        nav_sensor: Option<&kui::components::pro_chrome::ProSelectionSensor>,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let chat_id = entry.info.id;
        let (prefix, nested, menu) = match placement {
            SidebarThreadRow::Project { nested } => ("project", nested, Menu::ThreadActions(chat_id)),
            SidebarThreadRow::Recent => ("recent", false, Menu::RecentThreadActions(chat_id)),
        };
        let is_settled = self.settled_chats.contains(&chat_id);
        let selected_indicator = nav_sensor.filter(|_| !is_settled);
        let selected = self.sidebar_thread_selected(chat_id, active_chat_id);
        let unread = !running && self.unread_completion(&entry).is_some();
        let active_attention = self.sidebar_thread_attention(&entry, selected);
        let needs_approval = active_attention.needs_user();
        let pinned = self.project_registry.is_pinned(chat_id);
        let has_assoc = self.client_reducer.association_for(&chat_id).is_some();
        let snoozed = self.prefs.snoozed_chats.get(&chat_id).is_some_and(|&wake| wake > now_ms);

        let proj_name = folder_name.unwrap_or_else(|| {
            self.project_registry.project_for_chat(&entry.info.workspace, chat_id)
                .map(|p| p.name.as_str())
                .or_else(|| entry.info.workspace.file_name()?.to_str())
                .map_or("Kwork", project_display_name)
        });

        let display_title = if entry.turn_count == 0 && entry.title == "新对话" {
            loc.pick("新对话", "New thread").to_owned()
        } else {
            entry.title.clone()
        };
        let age_txt = localized_relative_age(Some(sidebar_activity_ms(&entry)), now_ms, loc);
        let row_id = SharedString::from(format!("thread-{prefix}-{chat_id}"));
        let row_focus = window.use_keyed_state(row_id.clone(), cx, |_, cx| cx.focus_handle());
        let row_focus = row_focus.read(cx).clone();
        let keyboard = window.last_input_was_keyboard() && row_focus.contains_focused(window, cx);
        let menu_open = self.open_menu == Some(menu);
        let show_actions = keyboard || menu_open || window.last_input_was_touch();
        let in_conv = self.main_stage_view == MainStageView::Conversation;
        let archived = self
            .sidebar_metadata
            .get(&chat_id)
            .is_some_and(|meta| meta.archived);
        let location = if archived {
            loc.pick("已归档", "Archived")
        } else if entry.info.worktree_id.is_some() {
            loc.pick("工作树", "Worktree")
        } else {
            loc.pick("本机", "Local")
        };
        let runtime = entry.runtime(self.projected.info.as_ref());
        let context = format!("{proj_name} · {location} · {}", runtime_display_name(runtime));
        let mut row_label = format!("{display_title} · {context}");
        for (visible, label) in [
            (pinned, loc.pick("已置顶", "Pinned")),
            (has_assoc, loc.pick("已关联任务", "Linked task")),
            (snoozed, loc.pick("稍后提醒", "Snoozed")),
            (needs_approval, loc.pick("待确认", "Approval needed")),
            (running && !needs_approval, loc.pick("运行中", "Working")),
            (unread, loc.pick("新回复", "New reply")),
        ] {
            if visible {
                row_label.push_str(" · ");
                row_label.push_str(label);
            }
        }
        let main = Tactile::ghost(
            SharedString::from(format!("chat-card-{prefix}-{chat_id}")),
            s,
        )
        .aria(row_label)
        .lit(in_conv && selected && selected_indicator.is_none())
        .lit_fill(s.sidebar_selected)
        .w_full()
        .h(px(THREAD_ROW_H))
        .pl(px(if nested { 8. + ICON + 8. } else { 8. }))
        .pr(px(8.))
        .gap(px(8.))
        .when(!nested, |row| row.child(thread_agent_mark(
            SharedString::from(format!("thread-agent-{prefix}-{chat_id}")), runtime, s, cx,
        )))
        .child(thread_title(
            SharedString::from(format!("thread-title-{prefix}-{chat_id}")), display_title.clone(), s,
        ))
        .when(snoozed, |row| row.child(pro_icon(ProIcon::Clock, ICON_SM, s.muted)))
        .when(pinned, |row| row.child(pro_icon(ProIcon::Pin, ICON_SM, s.muted)))
        .when(has_assoc, |row| row.child(render_schedule_repeat_icon(ICON_SM, s.muted)))
        .child({
            let trailing = div().flex_none().h(px(ICON)).min_w(px(ICON))
                .flex().items_center().justify_center()
                .text_size(s.font_size(FS_META)).font_features(tnum_features()).text_color(s.muted);
            if needs_approval {
                let badge_label = match active_attention {
                    ChatPendingAttention::Question => loc.pick("待答复 ?", "Question ?"),
                    _ => loc.pick("待确认 ?", "Approval ?"),
                };
                trailing.text_color(s.pro.amber_ink).child(badge_label)
            } else if running {
                let spin_id: SharedString = format!("sidebar-spin-{prefix}-{chat_id}").into();
                trailing.child(crate::ui_motion::isolated_spinner(spin_id, ICON, s.muted, window, cx))
            } else if unread {
                trailing
                    .when(show_actions, |d| d.ml(px(CTRL_SM_H)))
                    .when(!show_actions, |d| d.group_hover(row_id.clone(), |st| st.ml(px(CTRL_SM_H))))
                    .child(div().size(px(7.)).rounded_full().bg(s.ink))
            } else {
                trailing.when(show_actions, |d| d.invisible())
                    .when(!show_actions, |d| d.group_hover(row_id.clone(), |st| st.invisible()))
                    .child(age_txt)
            }
        })
        .on_press(cx, move |this, win, cx| {
            this.pending_delete_chat = None;
            this.open_chat(chat_id, win, cx);
        });
        let mut row = div()
            .id(row_id.clone())
            .group(row_id.clone())
            .track_focus(&row_focus)
            .relative()
            .w_full()
            .rounded(px(R_CTRL))
            .when_some(selected_indicator.filter(|_| in_conv && selected), |d, sensor| {
                d.child(pro_mark_selected(sensor))
            })
            .child(main);
        if !running {
            let trigger =
                Tactile::ghost(SharedString::from(format!("thread-actions-{prefix}-{chat_id}")), s)
                    .size(px(CTRL_SM_H))
                    .justify_center()
                    .radius(R_CTRL)
                    .aria(format!(
                        "{} · {display_title}",
                        loc.pick("对话操作", "Chat actions")
                    ))
                    .lit(menu_open)
                    .child(pro_icon(ProIcon::MoreHorizontal, ICON, s.text))
                    .on_press(cx, move |this, _, cx| {
                        cx.stop_propagation();
                        this.pending_delete_chat = None;
                        this.toggle_menu(menu, cx);
                    });
            let mut actions = div()
                .absolute()
                .right(px(if unread { 3. + CTRL_SM_H } else { 3. }))
                .top(px((THREAD_ROW_H - CTRL_SM_H) / 2.))
                .when(!show_actions, |d| {
                    d.opacity(0.).group_hover(row_id, |st| st.opacity(1.))
                })
                .child(trigger);
            if menu_open {
                actions = actions.child(self.render_thread_action_menu(
                    menu,
                    &entry,
                    display_title,
                    context,
                    is_settled,
                    archived,
                    pinned,
                    s,
                    cx,
                ));
            }
            row = row.child(actions);
        }
        row
    }

    #[allow(clippy::too_many_arguments)]
    fn render_thread_action_menu(
        &self,
        menu: Menu,
        entry: &ChatListEntry,
        display_title: String,
        context: String,
        is_settled: bool,
        archived: bool,
        pinned: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chat_id = entry.info.id;
        let title = entry.title.clone();
        let loc = self.ui_locale;
        let now_ms = now_epoch_ms();
        let confirming_del = self
            .pending_delete_chat
            .is_some_and(|(id, at)| id == chat_id && at.elapsed() < DELETE_CONFIRM_TTL);
        let action = |id: &'static str, icon: ProIcon, label: &'static str| {
            menu_icon_item(
                SharedString::from(format!("thread-{id}-{chat_id}")),
                icon,
                label,
                s,
            )
        };
        let is_snoozed = self
            .prefs
            .snoozed_chats
            .get(&chat_id)
            .is_some_and(|&wake| wake > now_ms);
        let mut items = vec![menu_caption(context, s).into_any_element()];
        if !archived {
            items.push(
                action(
                    "pin",
                    ProIcon::Pin,
                    if pinned {
                        loc.pick("取消置顶", "Unpin")
                    } else {
                        loc.pick("置顶对话", "Pin")
                    },
                )
                .on_press(cx, move |wb, _, cx| {
                    wb.confirm_or_run(
                        format!("unpin-{chat_id}"),
                        pinned && wb.prefs.confirm_unpin,
                        loc.pick("再次点击确认取消置顶", "Click again to unpin"),
                        cx,
                        move |wb, cx| {
                            wb.close_menu(cx);
                            wb.toggle_pin_chat(chat_id, cx);
                        },
                    );
                })
                .into_any_element(),
            );
        }
        items.push(
            action("rename", ProIcon::NewChat, loc.pick("重命名", "Rename"))
                .on_press(cx, move |wb, win, cx| {
                    wb.open_rename_chat_dialog(chat_id, &title, win, cx)
                })
                .into_any_element(),
        );
        items.push(
            action(
                "snooze",
                ProIcon::Clock,
                if is_snoozed {
                    loc.pick("取消稍后提醒", "Wake thread")
                } else {
                    loc.pick("稍后提醒 · 2 小时", "Snooze for 2 hours")
                },
            )
            .on_press(cx, move |wb, _, cx| {
                wb.close_menu(cx);
                if wb.prefs.snoozed_chats.remove(&chat_id).is_some() {
                    wb.notify_toast(loc.pick("已取消稍后提醒", "Reminder cleared"), cx);
                } else {
                    wb.prefs
                        .snoozed_chats
                        .insert(chat_id, now_epoch_ms() + 2 * 3_600_000);
                    wb.notify_toast(loc.pick("已设为 2 小时后提醒", "Snoozed for 2 hours"), cx);
                }
                wb.save_prefs();
            })
            .into_any_element(),
        );
        if !archived {
            items.push(
                action(
                    "settle",
                    ProIcon::Check,
                    if is_settled {
                        loc.pick("移回活跃列表", "Move to active")
                    } else {
                        loc.pick("标记为已结项", "Mark settled")
                    },
                )
                .on_press(cx, move |wb, _, cx| {
                    wb.confirm_or_run(
                        format!("settle-{chat_id}"),
                        !is_settled && wb.prefs.confirm_archive,
                        loc.pick(
                            "再次点击确认将对话标记为已结项",
                            "Click again to mark settled",
                        ),
                        cx,
                        move |wb, cx| {
                            wb.close_menu(cx);
                            wb.toggle_settle_chat(chat_id, cx);
                        },
                    );
                })
                .into_any_element(),
            );
        }
        items.push(
            action(
                "archive",
                ProIcon::Inbox,
                if archived {
                    loc.pick("取消归档", "Unarchive")
                } else {
                    loc.pick("归档对话", "Archive")
                },
            )
            .on_press(cx, move |wb, _, cx| {
                wb.confirm_or_run(
                    format!("archive-thread-{chat_id}"),
                    !archived && wb.prefs.confirm_archive,
                    loc.pick("再次点击归档对话", "Click again to archive"),
                    cx,
                    move |wb, cx| {
                        wb.close_menu(cx);
                        wb.bridge
                            .send(crate::kar_bridge::KarCommand::UpdateSidebar {
                                chat_id,
                                action: crate::kar_bridge::SidebarAction::Archive(!archived),
                            });
                    },
                );
            })
            .into_any_element(),
        );
        items.push(menu_divider(s).into_any_element());
        items.push(
            action(
                "delete",
                ProIcon::Trash,
                if confirming_del {
                    loc.pick("确认删除对话", "Confirm deletion")
                } else {
                    loc.pick("删除对话", "Delete chat")
                },
            )
            .text_color(s.pro.red_ink)
            .on_press(cx, move |wb, _, cx| {
                if wb.prefs.confirm_delete && !wb.pending_delete_chat.is_some_and(|(id, at)| id == chat_id && at.elapsed() < DELETE_CONFIRM_TTL) {
                    wb.pending_delete_chat = Some((chat_id, std::time::Instant::now()));
                    cx.notify();
                } else {
                    wb.close_menu(cx);
                    wb.stage_deferred_chat_delete(chat_id, display_title.clone(), cx);
                }
            })
            .into_any_element(),
        );
        self.render_menu(
            menu,
            MenuPlacement::BelowEnd,
            220.,
            items,
            s,
            cx,
        )
    }

    /// Codex-style right-click context menu for sidebar project folders (`置顶 / 编辑 / 分区 / 在 Finder 中显示 / 归档聊天 / 移除项目`).
    fn render_project_folder_context_menu(
        &self,
        menu: Menu,
        target: FolderContextMenuTarget,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let folder_id = target.folder_id;
        let root = target.root;
        let name = target.name;
        let unarchived_chat_ids = target.unarchived_chat_ids;
        let can_remove = target.can_remove;
        let pinned = self.project_registry.is_project_pinned(&folder_id);
        let current_section = self.project_registry.section_for(&folder_id).map(str::to_owned);
        let submenu_open = self.folder_section_submenu_open;
        let can_archive = !unarchived_chat_ids.is_empty();

        let close_sub_on_hover =
            |wrap_id: String, el: AnyElement, cx: &mut Context<Self>| -> AnyElement {
                div()
                    .id(SharedString::from(wrap_id))
                    .w_full()
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if *hovered && wb.folder_section_submenu_open {
                            wb.folder_section_submenu_open = false;
                            cx.notify();
                        }
                    }))
                    .child(el)
                    .into_any_element()
            };

        let pin_id = folder_id.clone();
        let pin_root = root.clone();
        let pin_row = close_sub_on_hover(
            format!("folder-ctx-pin-wrap-{folder_id}"),
            menu_icon_item(
                SharedString::from(format!("folder-ctx-pin-{folder_id}")),
                ProIcon::Pin,
                if pinned {
                    loc.pick("取消置顶", "Unpin")
                } else {
                    loc.pick("置顶", "Pin")
                },
                s,
            )
            .child(menu_hint("P", s))
            .on_press(cx, move |wb, _, cx| {
                wb.toggle_pin_project_folder(&pin_id, &pin_root, cx);
            })
            .into_any_element(),
            cx,
        );

        let edit_id = folder_id.clone();
        let edit_root = root.clone();
        let edit_name = name;
        let edit_row = close_sub_on_hover(
            format!("folder-ctx-edit-wrap-{folder_id}"),
            menu_icon_item(
                SharedString::from(format!("folder-ctx-edit-{folder_id}")),
                ProIcon::Settings,
                loc.pick("编辑", "Edit"),
                s,
            )
            .child(menu_hint("E", s))
            .on_press(cx, move |wb, win, cx| {
                wb.open_edit_project_folder_dialog(
                    edit_id.clone(),
                    edit_root.clone(),
                    &edit_name,
                    win,
                    cx,
                );
            })
            .into_any_element(),
            cx,
        );

        let section_row = div()
            .id(SharedString::from(format!("folder-ctx-section-wrap-{folder_id}")))
            .w_full()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                if *hovered && !wb.folder_section_submenu_open {
                    wb.folder_section_submenu_open = true;
                    cx.notify();
                }
            }))
            .child(
                menu_icon_item(
                    SharedString::from(format!("folder-ctx-section-{folder_id}")),
                    ProIcon::List,
                    loc.pick("分区", "Section"),
                    s,
                )
                .lit(submenu_open)
                .child(pro_icon(ProIcon::ChevronRight, ICON_SM, s.faint))
                .on_press(cx, |wb, _, cx| {
                    wb.folder_section_submenu_open = !wb.folder_section_submenu_open;
                    cx.notify();
                }),
            )
            .into_any_element();

        let finder_root = root.clone();
        let finder_row = close_sub_on_hover(
            format!("folder-ctx-finder-wrap-{folder_id}"),
            menu_icon_item(
                SharedString::from(format!("folder-ctx-finder-{folder_id}")),
                ProIcon::Folder,
                loc.pick("在 Finder 中显示", "Reveal in Finder"),
                s,
            )
            .child(menu_hint("O", s))
            .on_press(cx, move |wb, _, cx| {
                wb.close_menu(cx);
                cx.reveal_path(&finder_root);
            })
            .into_any_element(),
            cx,
        );

        let archive_ids = unarchived_chat_ids;
        let archive_row = close_sub_on_hover(
            format!("folder-ctx-archive-wrap-{folder_id}"),
            menu_icon_item(
                SharedString::from(format!("folder-ctx-archive-{folder_id}")),
                ProIcon::Inbox,
                loc.pick("归档聊天", "Archive threads"),
                s,
            )
            .child(menu_hint("A", s))
            .disabled(!can_archive)
            .on_press(cx, move |wb, _, cx| {
                wb.archive_project_folder_chats(&archive_ids, cx);
            })
            .into_any_element(),
            cx,
        );

        let remove_id = folder_id.clone();
        let remove_root = root.clone();
        let remove_row = close_sub_on_hover(
            format!("folder-ctx-remove-wrap-{folder_id}"),
            menu_icon_item(
                SharedString::from(format!("folder-ctx-remove-{folder_id}")),
                ProIcon::Close,
                loc.pick("移除项目", "Remove project"),
                s,
            )
            .disabled(!can_remove)
            .on_press(cx, move |wb, win, cx| {
                wb.remove_project_folder(&remove_id, &remove_root, win, cx);
            })
            .into_any_element(),
            cx,
        );

        let rows = vec![
            pin_row,
            edit_row,
            menu_divider(s).into_any_element(),
            section_row,
            finder_row,
            menu_divider(s).into_any_element(),
            archive_row,
            menu_divider(s).into_any_element(),
            remove_row,
        ];

        let submenu = if submenu_open {
            let mut sub_rows: Vec<AnyElement> = Vec::new();
            for (idx, sec) in self.project_registry.sections.iter().enumerate() {
                let is_selected = current_section.as_deref() == Some(sec.as_str());
                let sec_name = sec.clone();
                let target_id = folder_id.clone();
                let target_root = root.clone();
                sub_rows.push(
                    menu_icon_item(
                        SharedString::from(format!("folder-ctx-sec-item-{idx}-{folder_id}")),
                        ProIcon::List,
                        sec_name.clone(),
                        s,
                    )
                    .when(is_selected, |row| row.child(menu_check(s)))
                    .on_press(cx, move |wb, _, cx| {
                        wb.set_project_folder_section(
                            &target_id,
                            &target_root,
                            Some(&sec_name),
                            cx,
                        );
                    })
                    .into_any_element(),
                );
            }
            if current_section.is_some() {
                let clear_id = folder_id.clone();
                let clear_root = root.clone();
                sub_rows.push(
                    menu_icon_item(
                        SharedString::from(format!("folder-ctx-sec-none-{folder_id}")),
                        ProIcon::Close,
                        loc.pick("移出分区", "Remove from section"),
                        s,
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.set_project_folder_section(&clear_id, &clear_root, None, cx);
                    })
                    .into_any_element(),
                );
            }
            if !sub_rows.is_empty() {
                sub_rows.push(menu_divider(s).into_any_element());
            }
            let new_sec_id = folder_id.clone();
            let new_sec_root = root;
            sub_rows.push(
                menu_icon_item(
                    SharedString::from(format!("folder-ctx-sec-new-{folder_id}")),
                    ProIcon::Plus,
                    loc.pick("新建分区…", "New section…"),
                    s,
                )
                .on_press(cx, move |wb, win, cx| {
                    wb.open_new_project_section_dialog(
                        new_sec_id.clone(),
                        new_sec_root.clone(),
                        win,
                        cx,
                    );
                })
                .into_any_element(),
            );
            Some((69., 176., sub_rows))
        } else {
            None
        };

        self.render_menu_with_submenu_at_cursor(
            menu,
            MenuPlacement::BelowStart,
            212.,
            rows,
            submenu,
            s,
            cx,
        )
    }

    /// Example threads shown only in explicit demo mode.
    fn render_demo_showcase_cards(
        &self,
        nav_sensor: Option<&kui::components::pro_chrome::ProSelectionSensor>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let show_companions = self.chat_list.is_empty();
        let mut col = div().flex().flex_col().gap(px(3.));

        if show_companions {
            // Companion 1: Approval badge card (`harbor-api`)
            col = col.child(demo_static_card(
                "demo-comp-approval",
                "harbor-api",
                loc.pick(
                    "为公开搜索接口增加限流保护",
                    "Rate limit the public search endpoint",
                ),
                Some("feat/search-rate-limit"),
                "codex",
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.5))
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.pro.amber_ink)
                    .child(render_approval_hand(12., s.pro.amber_ink))
                    .child(loc.pick("待确认", "Approval"))
                    .into_any_element(),
                false,
                None,
                s,
                cx,
            ));
        }

        // Active selected Demo thread card
        col = col.child(demo_static_card(
            "nav-row-sample",
            "kar-studio",
            loc.pick(
                "重连时自动同步离线队列修改",
                "Sync offline edits on reconnect",
            ),
            Some("feat/offline-sync"),
            "claude",
            div()
                .font_features(tnum_features())
                .text_size(s.font_size(FS_META))
                .text_color(s.muted)
                .child("24m")
                .into_any_element(),
            nav_sensor.is_some(),
            nav_sensor,
            s,
            cx,
        ));

        if show_companions {
            col = col
                .child(demo_static_card(
                    "demo-comp-flaky",
                    "kar-studio",
                    loc.pick(
                        "修复结算流程偶发超时测试",
                        "Fix the flaky checkout test",
                    ),
                    Some("fix/flaky-checkout-test"),
                    "codex",
                    div()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child("41m")
                        .into_any_element(),
                    false,
                    None,
                    s,
                    cx,
                ))
                .child(demo_static_card(
                    "demo-comp-done",
                    "fieldnotes",
                    loc.pick(
                        "重写快速上手指南与预算表说明",
                        "Rewrite the quickstart guide",
                    ),
                    None,
                    "opencode",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.5))
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.green_ink)
                        .child(render_circle_check_icon(12., s.pro.green))
                        .child(loc.pick("已完成", "Done"))
                        .into_any_element(),
                    false,
                    None,
                    s,
                    cx,
                ))
                .child(demo_static_card(
                    "demo-comp-node",
                    "harbor-api",
                    loc.pick("升级运行时依赖至最新 LTS", "Upgrade to Node 24"),
                    Some("chore/node-24"),
                    "claude",
                    div()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child("2h")
                        .into_any_element(),
                    false,
                    None,
                    s,
                    cx,
                ));
        }

        col
    }

    fn set_sidebar_project_filter(
        &mut self,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.prefs.active_project_filter = root;
        self.close_menu(cx);
        self.save_prefs();
        cx.notify();
    }

    fn sidebar_project_scope_label(
        &self,
        folders: &[SidebarFolder<'_>],
        parents: &HashMap<PathBuf, String>,
    ) -> String {
        let filter_path = self.prefs.active_project_filter.as_deref();
        folders.iter().find(|folder| Some(folder.root.as_path()) == filter_path)
            .map(|folder| folder.label(parents))
            .unwrap_or_else(|| {
                filter_path.and_then(|path| path.file_name()?.to_str())
                    .map(project_display_name)
                    .unwrap_or(self.ui_locale.pick("全部项目", "All projects"))
                    .to_owned()
            })
    }

    fn sidebar_project_scope_chip(&self, scope: String, s: &StudioPalette, cx: &mut Context<Self>) -> Tactile {
        let loc = self.ui_locale;
        let label = format!("{} · {scope}", loc.pick("清除项目筛选", "Clear project filter"));
        Tactile::ghost("side-clear-project-scope", s)
            .max_w(relative(0.6))
            .min_w_0()
            .h(px(CTRL_SM_H))
            .px(px(6.))
            .gap(px(4.))
            .radius(R_CTRL)
            .aria(label.clone())
            .tip(label)
            .ink(s.text, s.ink)
            .child(div().min_w_0().truncate().text_size(s.font_size(FS_META)).child(scope))
            .child(div().flex_none().child(pro_icon(ProIcon::Close, 11., s.muted)))
            .on_press(cx, |this, _, cx| this.set_sidebar_project_filter(None, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn sidebar_project_picker(
        &self,
        folders: &[SidebarFolder<'_>],
        parents: &HashMap<PathBuf, String>,
        scope: &str,
        icon_only: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let filter_path = self.prefs.active_project_filter.as_deref();
        let active = folders.iter().position(|folder| Some(folder.root.as_path()) == filter_path);
        let open = self.open_menu == Some(Menu::SidebarFilter);
        let scope_label = format!(
            "{} · {scope}",
            loc.pick("按项目筛选对话", "Filter chats by project")
        );
        let trigger_focus = window
            .use_keyed_state("side-project-options-focus", cx, |_, cx| cx.focus_handle().tab_stop(true))
            .read(cx)
            .clone();
        let trigger = if icon_only {
            icon_button_sm("side-project-scope", ProIcon::Filter, scope_label, s)
                .lit(open || filter_path.is_some())
        } else {
            Tactile::ghost("side-project-scope", s)
                .max_w_full()
                .min_w_0()
                .h(px(CTRL_SM_H))
                .px(px(6.))
                .gap(px(4.))
                .radius(R_CTRL)
                .lit(open)
                .ink(if filter_path.is_some() { s.text } else { s.muted }, s.ink)
                .aria(scope_label)
                .child(div().min_w_0().truncate().text_size(s.font_size(FS_META)).child(scope.to_owned()))
                .child(div().flex_none().child(pro_icon(ProIcon::ChevronDown, 11., s.muted)))
        }
            .expanded(open)
            .track_focus(&trigger_focus)
            .on_press(cx, move |this, window, cx| {
                trigger_focus.focus(window, cx);
                this.toggle_menu(Menu::SidebarFilter, cx);
            });

        let current = active.map_or(0, |index| index + 1);
        let last = folders.len() + 1;
        let navigation = window.use_keyed_state("side-project-options", cx, |_, _| {
            (None::<usize>, ScrollHandle::new())
        });
        if !open && navigation.read(cx).0.is_some() {
            navigation.update(cx, |state, _| state.0 = None);
        }
        let (cursor, scroll) = navigation.read(cx).clone();
        let all = menu_icon_item(
            "side-flt-all",
            ProIcon::List,
            loc.pick("全部项目", "All projects"),
            s,
        )
        .lit(cursor == Some(0))
        .when(filter_path.is_none(), |row| row.child(menu_check(s)))
        .on_press(cx, |this, _, cx| this.set_sidebar_project_filter(None, cx));
        let mut rows = div()
            .id("side-project-options-list")
            .max_h(px(
                (f32::from(window.viewport_size().height) - 32.).clamp(36., 348.)
            ))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .child(all)
            .child(menu_divider(s));
        for (index, folder) in folders.iter().enumerate() {
            let root = folder.root.clone();
            rows = rows.child(
                menu_icon_item(("side-flt-proj", index), ProIcon::Folder, folder.label(parents), s)
                    .lit(cursor == Some(index + 1))
                    .when(index + 1 == current, |row| row.child(menu_check(s)))
                    .on_press(cx, move |this, _, cx| {
                        this.set_sidebar_project_filter(Some(root.clone()), cx)
                    }),
            );
        }
        rows = rows.child(menu_divider(s)).child(
            menu_icon_item(
                "side-add-project",
                ProIcon::FolderPlus,
                loc.pick("添加项目…", "Add project…"),
                s,
            )
            .lit(cursor == Some(last))
            .on_press(cx, |this, win, cx| {
                this.open_menu = None;
                this.add_project_folder(win, cx);
            }),
        );
        let menu = self.render_menu(
            Menu::SidebarFilter,
            MenuPlacement::BelowEnd,
            228.,
            vec![rows.into_any_element()],
            s,
            cx,
        );
        let paths: Vec<_> = folders.iter().map(|folder| folder.root.clone()).collect();
        menu_host(trigger, menu)
            .debug_selector(|| "sidebar-project-filter-button".into())
            .when(!icon_only, |host| host.max_w(relative(0.66)))
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, win, cx| {
                if this.open_menu != Some(Menu::SidebarFilter) || ev.keystroke.modifiers.modified()
                {
                    return;
                }
                let selected = navigation.read(cx).0.unwrap_or(current).min(last);
                let next = match ev.keystroke.key.as_str() {
                    "escape" => {
                        this.close_menu(cx);
                        win.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    "down" => (selected + 1) % (last + 1),
                    "up" => (selected + last) % (last + 1),
                    "home" => 0,
                    "end" => last,
                    "enter" | "space" => {
                        if selected == last {
                            this.open_menu = None;
                            this.add_project_folder(win, cx);
                        } else {
                            let root = selected
                                .checked_sub(1)
                                .map(|index| paths[index].clone());
                            this.set_sidebar_project_filter(root, cx);
                        }
                        win.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    _ => return,
                };
                navigation.update(cx, |(cursor, scroll), _| {
                    *cursor = Some(next);
                    scroll.scroll_to_item(next + usize::from(next > 0) + usize::from(next == last));
                });
                win.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn render_sidebar_more_menu(
        &self,
        docs_selected: bool,
        browser_selected: bool,
        git_selected: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let rows = vec![
            menu_icon_item(
                "side-more-office-docs",
                ProIcon::PageDoc,
                loc.pick("文档", "Documents"),
                s,
            )
            .when(docs_selected, |row| row.child(menu_check(s)))
            .on_press(cx, |this, _, cx| {
                this.open_menu = None;
                this.open_office_gallery_stage(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "side-more-browser",
                ProIcon::Globe,
                loc.pick("浏览器", "Browser"),
                s,
            )
            .when(!self.detected_dev_ports.is_empty(), |row| {
                row.child(status_dot(s.pro.green))
            })
            .when(browser_selected, |row| row.child(menu_check(s)))
            .on_press(cx, |this, _, cx| {
                this.open_menu = None;
                this.open_browser_dock_tab(cx);
            })
            .into_any_element(),
            menu_icon_item(
                "side-more-git-changes",
                ProIcon::GitBranch,
                loc.pick("Git 变更", "Git changes"),
                s,
            )
            .when(git_selected, |row| row.child(menu_check(s)))
            .on_press(cx, |this, _, cx| {
                this.open_menu = None;
                this.open_git_workbench_tab(cx);
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "side-more-palette",
                ProIcon::Search,
                loc.pick("命令面板", "Command palette"),
                s,
            )
            .child(menu_hint("⌘K", s))
            .on_press(cx, |this, window, cx| {
                this.open_menu = None;
                this.toggle_command_palette(window, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "side-more-archived",
                ProIcon::Inbox,
                loc.pick("已结项与归档…", "Settled & archived…"),
                s,
            )
            .on_press(cx, |this, _, cx| {
                this.open_menu = None;
                this.open_settings(SettingsTab::Archived, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "side-more-github-issue",
                ProIcon::GitBranch,
                loc.pick("提交 GitHub Issue…", "Submit GitHub Issue…"),
                s,
            )
            .child(menu_hint("⌥⌘B", s))
            .on_press(cx, |this, window, cx| {
                this.open_github_issue_sheet(
                    crate::ui_github_issue::IssueTargetMode::KworkProduct,
                    window,
                    cx,
                );
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "side-more-remote",
                ProIcon::Link,
                loc.pick("远端短码双向配对…", "Remote 6-digit pairing…"),
                s,
            )
            .on_press(cx, |this, _, cx| {
                this.open_settings(SettingsTab::Remote, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "side-more-link",
                ProIcon::Globe,
                loc.pick("打开共享只读链接…", "Open shared feed link…"),
                s,
            )
            .on_press(cx, |this, window, cx| {
                this.open_shared_link_dialog(window, cx)
            })
            .into_any_element(),
        ];
        self.render_menu(
            Menu::SidebarMore,
            MenuPlacement::BelowStart,
            236.,
            rows,
            s,
            cx,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn demo_static_card(
    id: &'static str,
    proj: &str,
    title: &str,
    branch: Option<&str>,
    runtime: &str,
    right_status: AnyElement,
    selected: bool,
    sensor: Option<&kui::components::pro_chrome::ProSelectionSensor>,
    s: &StudioPalette,
    cx: &App,
) -> Stateful<Div> {
    let project = branch.map_or_else(|| proj.to_owned(), |branch| format!("{proj} · {branch}"));
    let context = SharedString::from(format!("{title} · {project} · {}", runtime_display_name(runtime)));
    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(THREAD_ROW_H))
        .px(px(9.))
        .rounded(px(R_CTRL))
        .when(!selected, |d| d.hover(|h| h.bg(s.sidebar_hover)))
        .when_some(sensor, |d, sn| d.child(pro_mark_selected(sn)))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(thread_agent_mark(SharedString::from(format!("{id}-agent")), runtime, s, cx))
        .child(
            thread_title(SharedString::from(format!("{id}-title")), title.to_owned(), s)
                .tooltip(move |window, cx| Tooltip::new(context.clone()).build(window, cx)),
        )
        .child(right_status)
}

struct TitleOverflow {
    origin: Point<Pixels>,
    solid: Range<Pixels>,
    edge: Range<Pixels>,
    rtl: bool,
}

impl TitleOverflow {
    fn layout(
        title: &str,
        width: Pixels,
        bounds: Bounds<Pixels>,
        max_fade: Pixels,
        snap: impl FnOnce(Pixels) -> Pixels,
    ) -> Option<Self> {
        if width <= bounds.size.width {
            return None;
        }
        let rtl = unicode_bidi::get_base_direction(title) == unicode_bidi::Direction::Rtl;
        let fade = max_fade.min(bounds.size.width / 2.);
        let (x, solid, edge) = if rtl {
            let boundary = snap(bounds.left() + fade);
            (bounds.right() - width, boundary..bounds.right(), bounds.left()..boundary)
        } else {
            let boundary = snap(bounds.right() - fade);
            (bounds.left(), bounds.left()..boundary, boundary..bounds.right())
        };
        Some(Self { origin: point(x, bounds.top()), solid, edge, rtl })
    }

    fn opacity(&self, fraction_from_left: f32) -> f32 {
        if self.rtl { fraction_from_left } else { 1. - fraction_from_left }
    }
}

fn thread_title(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    s: &StudioPalette,
) -> Stateful<Div> {
    let title = title.into();
    let font_size = s.font_size(FS_UI);
    let ink = s.ink;
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(title.clone())
        .flex_1()
        .min_w_0()
        .h(s.line_height(LH_UI))
        .text_color(ink)
        .child(canvas(
            move |bounds, window, _| {
                if bounds.is_empty() || !bounds.intersects(&window.content_mask().bounds) {
                    return None;
                }
                let title = if title.contains(['\r', '\n']) {
                    title.replace(['\r', '\n'], " ").into()
                } else {
                    title
                };
                let run = window.text_style().to_run(title.len());
                Some(window.text_system().shape_line(title, font_size, &[run], None))
            },
            move |bounds, line, window, cx| {
                let Some(line) = line else { return };
                let height = bounds.size.height;
                let Some(layout) = TitleOverflow::layout(
                    line.text.as_ref(), line.width(), bounds, font_size * 1.6, |x| window.pixel_snap(x),
                ) else {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        let _ = line.paint(bounds.origin, height, TextAlign::Left, None, window, cx);
                    });
                    return;
                };
                let origin = layout.origin;
                let edge = &layout.edge;
                let slice = |left, right| {
                    Bounds::from_corners(point(left, bounds.top()), point(right, bounds.bottom()))
                };
                let mask = ContentMask { bounds: slice(layout.solid.start, layout.solid.end) };
                window.with_content_mask(Some(mask), |window| {
                    let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
                });

                // Fade the glyphs themselves so hover and selection show through color emoji too.
                let baseline = origin + point(px(0.), (height + line.ascent - line.descent) / 2.);
                let mut edge_glyphs = Vec::new();
                for run in &line.runs {
                    let extent = window.text_system().bounding_box(run.font_id, font_size);
                    for glyph in &run.glyphs {
                        let origin = baseline + glyph.position;
                        // Include a pixel on either side for the native antialiasing fringe.
                        let left = origin.x + extent.left() - px(1.);
                        let right = origin.x + extent.right() + px(1.);
                        if right > edge.start && left < edge.end {
                            edge_glyphs.push((run.font_id, glyph, origin, left, right));
                        }
                    }
                }
                const BANDS: u32 = 16;
                for i in 0..BANDS {
                    let start_fraction = i as f32 / BANDS as f32;
                    let end_fraction = (i + 1) as f32 / BANDS as f32;
                    let at = |fraction| window.pixel_snap(edge.start + (edge.end - edge.start) * fraction);
                    let clip = slice(at(start_fraction), at(end_fraction));
                    if clip.is_empty() {
                        continue;
                    }
                    let midpoint = (start_fraction + end_fraction) / 2.;
                    let alpha = layout.opacity(midpoint);
                    div().overflow_hidden().opacity(alpha).interactivity().paint(
                        None, None, clip, None, window, cx, |_, window, _| {
                            for &(font, glyph, origin, left, right) in &edge_glyphs {
                                if right > clip.left() && left < clip.right() {
                                    let _ = if glyph.is_emoji {
                                        window.paint_emoji(origin, font, glyph.id, font_size)
                                    } else {
                                        window.paint_glyph(origin, font, glyph.id, font_size, ink)
                                    };
                                }
                            }
                        },
                    );
                }
            },
        ).size_full())
}

fn status_dot(color: Hsla) -> Div {
    div().size(px(6.)).flex_none().rounded_full().bg(color)
}

fn thread_agent_mark(
    id: impl Into<ElementId>,
    runtime: &str,
    s: &StudioPalette,
    cx: &App,
) -> Stateful<Div> {
    let name = SharedString::from(runtime_display_name(runtime));
    div()
        .id(id)
        .size(px(ICON))
        .flex_none()
        .child(render_runtime_mark(runtime, ICON, s, cx))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}


#[cfg(test)]
mod tests {
    use super::{ChatListEntry, TitleOverflow};
    use gpui::{Bounds, point, px, size};

    fn chat(title: &str, workspace: &str) -> ChatListEntry {
        let info = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4(), "runtime": "codex", "protocol": "codex",
            "native_id": "session", "workspace": workspace, "created_ms": 1,
            "program": "/test/codex", "approvals": "host"
        })).unwrap();
        ChatListEntry::from_info_and_turns_with_title(info, &[], Some(title))
    }

    #[test]
    fn folders_with_the_same_name_show_only_the_distinct_parent_suffix() {
        use super::{SidebarFolder, folder_disambiguators};
        use std::path::Path;

        let dirs = [
            "/clients/a/src/app",
            "/clients/b/src/app",
            "/docs/app",
            "/docs/notes",
        ];
        let folders = dirs.map(|dir| {
            let path = Path::new(dir);
            SidebarFolder::new(
                dir.into(),
                path,
                path.file_name().unwrap().to_str().unwrap(),
            )
        });
        let labels = folder_disambiguators(&folders);
        assert_eq!(Path::new(&labels[Path::new(dirs[0])]), Path::new("a/src"));
        assert_eq!(Path::new(&labels[Path::new(dirs[1])]), Path::new("b/src"));
        assert_eq!(labels[Path::new(dirs[2])], "docs");
        assert!(!labels.contains_key(Path::new(dirs[3])));
    }

    #[test]
    fn project_scope_limits_search_and_settled_rows_without_hiding_empty_folders() {
        use super::{SidebarFolder, filter_sidebar_folders, folder_disambiguators};
        use std::{collections::BTreeSet, path::Path};
        let a = "/clients/a/app";
        let b = "/clients/b/app";
        let empty = "/clients/empty";
        let active = chat("active", a);
        let old_a = chat("old A", a);
        let old_b = chat("old B", b);
        let settled = BTreeSet::from([old_a.info.id, old_b.info.id]);

        let visible = |scope: Option<&str>, query: &str| {
            let mut folders = [
                (a, vec![&active, &old_a]),
                (b, vec![&old_b]),
                (empty, vec![]),
            ].into_iter().map(|(root, entries)| {
                let path = Path::new(root);
                let mut folder = SidebarFolder::new(root.into(), path, path.file_name().unwrap().to_str().unwrap());
                folder.entries = entries;
                folder
            }).collect::<Vec<_>>();
            let parents = folder_disambiguators(&folders);
            let shelf = filter_sidebar_folders(&mut folders, scope.map(Path::new), query, &parents, &settled, None);
            let folders = folders.into_iter().map(|f| {
                (f.root, f.entries.into_iter().map(|e| e.info.id).collect::<Vec<_>>())
            }).collect::<Vec<_>>();
            (folders, shelf.into_iter().map(|e| e.info.id).collect::<Vec<_>>())
        };
        let (all, shelf) = visible(None, "");
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].1, [active.info.id]);
        assert!(all[1].1.is_empty() && all[2].1.is_empty());
        assert_eq!(shelf.len(), 2);
        let (single, shelf) = visible(Some(a), "");
        assert_eq!(single, [(a.into(), vec![active.info.id])]);
        assert_eq!(shelf, [old_a.info.id]);
        assert_eq!(visible(Some(empty), ""), (vec![(empty.into(), vec![])], vec![]));
        assert_eq!(visible(Some(a), "old"), (vec![(a.into(), vec![old_a.info.id])], vec![]));
        assert_eq!(visible(Some(b), "active"), (vec![], vec![]));
        assert_eq!(visible(Some(a), "app"), (vec![], vec![]));
        assert_eq!(visible(None, "app").0.len(), 2);
    }

    #[test]
    fn long_projects_keep_important_chats_visible_without_limiting_recents_or_search() {
        use super::{
            PROJECT_CHAT_PREVIEW, RECENT_CHAT_LIMIT, SidebarFolder, filter_sidebar_folders,
            folder_disambiguators, recent_sidebar_chats, show_in_project_preview,
        };
        use crate::{studio_hub::ProjectRegistry, types::ChatPendingAttention};
        use std::{collections::BTreeSet, path::Path};

        let repo = "/projects/kwork";
        let mut chats: Vec<_> = (0..14).map(|idx| {
            let mut entry = chat(&format!("Task {idx}"), repo);
            entry.last_activity_ms = Some((14 - idx) as u64);
            entry
        }).collect();
        chats[0].last_activity_ms = None;
        chats[0].info.created_ms = 14;
        chats[10].pending_attention = ChatPendingAttention::Question;
        let settled = BTreeSet::from([chats[1].info.id]);
        let running = BTreeSet::from([chats[11].info.id]);
        let selected = Some(chats[12].info.id);
        let mut registry = ProjectRegistry::default();
        registry.pinned_chats.insert(chats[13].info.id);

        let mut folder = SidebarFolder::new("kwork".into(), Path::new(repo), "Kwork");
        folder.entries.extend(&chats);
        let mut folders = vec![folder];
        let parents = folder_disambiguators(&folders);
        let mut search = vec![SidebarFolder::new("kwork".into(), Path::new(repo), "Kwork")];
        search[0].entries.extend(&chats);
        filter_sidebar_folders(&mut search, None, "task 9", &parents, &settled, None);
        assert_eq!(search[0].entries[0].info.id, chats[9].info.id);

        filter_sidebar_folders(&mut folders, None, "", &parents, &settled, None);
        let preview: Vec<_> = folders[0].entries.iter().enumerate().filter_map(|(index, entry)| {
            show_in_project_preview(index, entry, selected, &running, &registry)
                .then_some(entry.title.as_str())
        }).collect();
        assert_eq!(preview.len(), PROJECT_CHAT_PREVIEW + 4);
        assert_eq!(preview, [
            "Task 0", "Task 2", "Task 3", "Task 4", "Task 5",
            "Task 10", "Task 11", "Task 12", "Task 13",
        ]);
        let recent: Vec<_> = recent_sidebar_chats(&folders, |_| true).iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(recent.len(), RECENT_CHAT_LIMIT);
        assert_eq!(recent.first(), Some(&"Task 0"));
        assert_eq!(recent.last(), Some(&"Task 10"));
        assert!(recent.contains(&"Task 9"));
        assert!(!recent.contains(&"Task 1"));
        let working = recent_sidebar_chats(&folders, |entry| running.contains(&entry.info.id));
        assert_eq!(working.iter().map(|entry| entry.title.as_str()).collect::<Vec<_>>(), ["Task 11"]);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn expanded_sidebar_filters_are_operable_with_keyboard() {
        use gpui::{Modifiers, TestAppContext};

        use crate::{
            prefs::{ProjectSortOrder, RecentChatFilter, SidebarMode},
            workbench::{Menu, WorkbenchConfig},
        };

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let config = WorkbenchConfig {
            workspace_dir: first.clone(),
            chat_dir: root.join("chats"),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (view, window) = app.add_window_view(|window, cx| {
            let mut workbench = crate::workbench::KarWorkbench::new(config, window, cx);
            workbench.prefs.sidebar_project_order = ProjectSortOrder::Manual;
            workbench.project_registry.ensure_project(&second);
            workbench.set_sidebar_mode(SidebarMode::Expanded, cx);
            workbench
        });
        window.run_until_parked();
        let project = window.debug_bounds("sidebar-project-filter-button").unwrap();
        window.simulate_click(project.center(), Modifiers::default());
        window.update(|_, cx| {
            assert_eq!(view.read(cx).open_menu, Some(Menu::SidebarFilter));
        });
        window.simulate_keystrokes("home down down enter");
        window.update(|_, cx| {
            assert_eq!(view.read(cx).prefs.active_project_filter.as_deref(), Some(second.as_path()));
        });
        let recent = window.debug_bounds("sidebar-recent-filter-button").unwrap();
        window.simulate_click(recent.center(), Modifiers::default());
        window.update(|_, cx| {
            assert_eq!(view.read(cx).open_menu, Some(Menu::SidebarRecentFilter));
        });
        window.simulate_keystrokes("home down enter");
        window.update(|_, cx| {
            let workbench = view.read(cx);
            assert_eq!(workbench.prefs.sidebar_recent_filter, RecentChatFilter::Running);
            assert!(workbench.prefs.sidebar_recents_open);
            assert!(workbench.open_menu.is_none());
        });
    }

    #[test]
    fn overflowing_thread_titles_preserve_the_logical_start_in_both_directions() {
        let bounds = Bounds::new(point(px(40.), px(12.)), size(px(120.), px(20.)));
        let layout = |title: &str, width| TitleOverflow::layout(title, px(width), bounds, px(20.), |x| x);

        // With the old left-anchored clip, these two titles showed the same suffix.
        for title in ["שלום פרטי השיחה סיום", "בדיקה פרטי השיחה סיום"] {
            let clip = layout(title, 270.).unwrap();
            assert_eq!(clip.origin.x + px(270.), bounds.right());
            assert_eq!(clip.solid, px(60.)..bounds.right());
            assert_eq!(clip.edge, bounds.left()..px(60.));
            assert_eq!((clip.opacity(0.), clip.opacity(1.)), (0., 1.));
        }

        let mixed = layout("Review בדיקה", 270.).unwrap();
        assert_eq!(mixed.origin.x, bounds.left());
        assert_eq!(mixed.solid, bounds.left()..px(140.));
        assert_eq!(mixed.edge, px(140.)..bounds.right());
        assert_eq!((mixed.opacity(0.), mixed.opacity(1.)), (1., 0.));
        assert!(layout("שלום", 120.).is_none());
    }

    #[test]
    fn mini_rail_hides_chats_in_collapsed_folders_and_collapsed_sections() {
        use super::entry_visible_in_mini_rail;
        use crate::studio_hub::ProjectRegistry;
        use std::path::Path;

        let mut reg = ProjectRegistry::default();
        let open_path = Path::new("/tmp/open-proj");
        let folded_path = Path::new("/tmp/folded-proj");
        let sec_folded_path = Path::new("/tmp/sec-folded-proj");
        let open_id = reg.ensure_project(open_path).id.clone();
        let folded_id = reg.ensure_project(folded_path).id.clone();
        let sec_folded_id = reg.ensure_project(sec_folded_path).id.clone();

        reg.toggle_folder_collapsed(&folded_id, false);
        reg.set_project_section(&sec_folded_id, sec_folded_path, Some("Work"));
        reg.toggle_section_collapsed("Work");

        assert!(entry_visible_in_mini_rail(&reg, &open_id, open_path, None));
        assert!(!entry_visible_in_mini_rail(&reg, &folded_id, folded_path, None));
        assert!(!entry_visible_in_mini_rail(&reg, &sec_folded_id, sec_folded_path, None));
        assert!(!entry_visible_in_mini_rail(&reg, &open_id, open_path, Some(folded_path)));
    }
}
