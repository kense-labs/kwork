//! Native conversation timeline, file review, decisions and writing controls.

mod context_usage;

pub(crate) mod activity;
mod composer_activity;
mod composer_controls;
mod message_time;
mod reply_stream;
mod reading_anchor;
mod turn_outline;
mod thread_details;
mod turn_rail;
pub(crate) mod turn_navigation;
pub(crate) mod turn_steps;
pub(crate) mod questions;

use std::path::{Path, PathBuf};
use std::time::Duration;


use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use kar::{
    ApprovalMode, ChangeKind as ToolChangeKind, PendingRequest, PermissionDecision, PolicyOption,
    RequestKind, TaskStatus,
    chat::{
        AttachmentKind, ChangeKind as CheckpointChangeKind, ChatTurn, Item, Role as KarRole,
        TurnStatus,
    },
    observe::Tool,
};
use kui::{
    components::{
        ai_mascot::{AiMascot, MascotStatus},
        code_suggestion::{Decision as PatchDecision, Hunk as PatchHunk, PatchReview},
        hold_to_confirm::{HoldEvent, HoldToConfirm},
        morph_loader::MorphLoader,
        pro_chrome::{
            pro_fold, pro_presence, pro_progress_ring, pro_spring_f32, pro_view_transition_fill,
        },
    },
    primitives::{
        editor::{EditEvent, Editor, InputMode},
        glyph::Glyph,
        ops_surface::{Fold, arrive},
        pro_icons::{ProIcon, pro_icon, pro_symbol},
    },
};
use uuid::Uuid;

use crate::{
    kar_bridge::{KarCommand, UndoTarget},
    studio_hub::parse_unified_diff_hunks,
    types::{
        ChatAccessMode, DiffLine, FeedConnectionState, OfficeKind, ProviderReadiness, ProviderStatusInfo,
        SelectionLocator, SelectionTarget, describe_failure, format_tokens_compact,
        parse_diff, runtime_display_name, strip_selection_envelope,
        unwrap_shell_command,
    },
    ui_motion::{
        copy_text_button, copy_with_hint,
        MenuPlacement, Tactile, disclosure_body, disclosure_line, icon_button,
        icon_button_sm, menu_caption,
        menu_check, menu_divider, menu_hint, menu_host, menu_icon_item, menu_item,
        soft_button, soft_button_sm, text_button, text_button_sm,
    },
    ui_primitives::{
        CTRL_H, CTRL_SM_H, DotTone, FS_CHAT_TOOL, FS_CONTROL, FS_META, FS_READ, FS_TAG, FS_UI,
        HEADER_H, ICON, ICON_SM, ICON_XS, LH_CHAT_TOOL, LH_CONTROL, LH_META, LH_READ, LH_UI,
        R_CARD, R_CTRL, R_HERO, R_PILL, R_SM, R_XS, ROW_H, StudioPalette, UiLocale,
        THREAD_PAD, TITLEBAR_BUTTON_GAP, TITLEBAR_EDGE_INSET, card_box, clean_display_doc_name, frosted_card, mono_font,
        render_bg_layers_icon,
        render_file_diff_icon, render_folder_icon, render_git_branch_icon,
        render_office_chip,
        render_runtime_mark, render_schedule_repeat_icon,
        render_skills_puzzle_icon, render_square_menu_icon, render_status,
        render_steer_merge_icon, search_input_box, tnum_features,
    },
    ui_settings::SettingsTab,
    workbench::{
        KarWorkbench, Menu, Notice, NoticeAction, NoticeTone, QueuedPrompt, WorkspaceLayoutMode,
    },
};

/// Most lines of a tool's output or a file change shown before it is cut short.
const DETAIL_MAX_LINES: usize = 24;

fn approval_icon(mode: ApprovalMode, s: &StudioPalette) -> (ProIcon, Hsla) {
    if crate::prefs::is_approval_allow(mode) {
        (ProIcon::Bolt, s.pro.accent_info)
    } else if mode == ApprovalMode::Deny {
        (ProIcon::Lock, s.pro.amber_ink)
    } else {
        (ProIcon::Shield, s.muted)
    }
}

struct PinnedDisplay {
    title: String,
    badge: String,
    excerpt: String,
    tooltip: String,
    is_mono_badge: bool,
    is_error_badge: bool,
}

fn clean_web_host(raw: &str) -> String {
    let stripped = raw
        .trim()
        .strip_prefix("https://")
        .or_else(|| raw.trim().strip_prefix("http://"))
        .unwrap_or(raw.trim());
    let host = stripped
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if let Some(rest) = host.strip_prefix("www.")
        && rest.contains('.')
    {
        return rest.to_owned();
    }
    host.to_owned()
}

fn looks_like_hashed_css_class(cls: &str) -> bool {
    if cls.is_empty() || cls.len() > 14 || cls.contains("__") {
        return true;
    }
    if cls.starts_with("css-") || cls.starts_with("sc-") || cls.starts_with("emotion-") {
        return true;
    }
    if let Some((_, suffix)) = cls.split_once('_')
        && (suffix.len() >= 4 || suffix.chars().any(|c| c.is_ascii_digit()))
    {
        return true;
    }
    let digits = cls.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = cls.chars().filter(|c| c.is_ascii_alphabetic()).count();
    digits >= 2 && letters >= 1
}

fn format_single_dom_tag(raw: &str) -> String {
    let cleaned = raw.trim().trim_start_matches('<').trim_end_matches('>');
    if cleaned.is_empty() {
        return String::new();
    }
    let tag = cleaned
        .split(['#', '.', ':', '['])
        .next()
        .unwrap_or("")
        .trim();
    if tag.is_empty() {
        return cleaned.to_owned();
    }
    if let Some((_, after_hash)) = cleaned.split_once('#') {
        let id = after_hash
            .split(['.', ':', '['])
            .next()
            .unwrap_or("")
            .trim();
        if !id.is_empty() && id.len() <= 18 {
            return format!("<{tag}#{id}>");
        }
        return format!("<{tag}>");
    }
    if let Some((_, after_dot)) = cleaned.split_once('.') {
        let first_cls = after_dot
            .split(['.', ':', '['])
            .next()
            .unwrap_or("")
            .trim();
        if !first_cls.is_empty() && !looks_like_hashed_css_class(first_cls) {
            return format!("<{tag}.{first_cls}>");
        }
    }
    format!("<{tag}>")
}

fn compact_dom_tag(tag_name: &str, selector: &str) -> String {
    let trimmed = tag_name.trim();
    if trimmed == "console.error" {
        return "Console 报错".into();
    }
    if trimmed.contains("处网页标注") {
        return trimmed.to_owned();
    }
    if let Some((component, rest)) = trimmed.split_once(" · ") {
        let formatted = format_single_dom_tag(rest);
        if !formatted.is_empty() {
            return format!("{component} · {formatted}");
        }
    }
    let formatted = format_single_dom_tag(trimmed);
    if !formatted.is_empty() {
        return formatted;
    }
    let last_seg = selector
        .rsplit(['>', ' '])
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or("");
    format_single_dom_tag(last_seg)
}

fn pinned_target_display(target: &SelectionTarget, loc: UiLocale) -> PinnedDisplay {
    let raw_place = target.locator.target_label();
    let normalized_excerpt = target
        .excerpt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let click_hint = loc.pick("点击在右侧面板定位此引用", "Click to locate in side panel");

    match &target.locator {
        SelectionLocator::WebElement {
            url,
            page_title,
            selector,
            tag_name,
            ..
        } => {
            let host = clean_web_host(if url.trim().is_empty() {
                &target.doc_name
            } else {
                url
            });
            let title = if !host.is_empty() {
                host
            } else if !page_title.trim().is_empty() {
                page_title.trim().to_owned()
            } else {
                target.doc_name.clone()
            };
            let is_error_badge = tag_name == "console.error";
            let is_multi_note = tag_name.contains("处网页标注");
            let badge = compact_dom_tag(tag_name, selector);
            let excerpt = if normalized_excerpt.is_empty()
                || normalized_excerpt == selector.trim()
                || normalized_excerpt == tag_name.trim()
                || normalized_excerpt == raw_place
            {
                String::new()
            } else {
                normalized_excerpt
            };
            let full_source = if url.trim().is_empty() {
                target.doc_name.as_str()
            } else {
                url.trim()
            };
            let tooltip = if raw_place.is_empty() {
                format!("{full_source} · {click_hint}")
            } else {
                format!("{full_source} · {raw_place} — {click_hint}")
            };
            PinnedDisplay {
                title,
                badge,
                excerpt,
                tooltip,
                is_mono_badge: !is_error_badge && !is_multi_note,
                is_error_badge,
            }
        }
        SelectionLocator::CodeLines { .. } => {
            let title = Path::new(&target.doc_name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| target.doc_name.clone());
            let tooltip = format!("{} · {raw_place} — {click_hint}", target.doc_name);
            PinnedDisplay {
                title,
                badge: raw_place,
                excerpt: normalized_excerpt,
                tooltip,
                is_mono_badge: true,
                is_error_badge: false,
            }
        }
        _ => {
            let title = clean_display_doc_name(&target.doc_name);
            let tooltip = format!("{title} · {raw_place} — {click_hint}");
            PinnedDisplay {
                title,
                badge: raw_place,
                excerpt: normalized_excerpt,
                tooltip,
                is_mono_badge: false,
                is_error_badge: false,
            }
        }
    }
}

fn render_pinned_lead_badge(
    target: &SelectionTarget,
    is_error: bool,
    s: &StudioPalette,
) -> AnyElement {
    if target.is_code() {
        div()
            .size(px(18.))
            .flex_none()
            .rounded(px(5.))
            .bg(s.pro.purple.opacity(0.14))
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(ProIcon::Code, 11., s.pro.purple))
            .into_any_element()
    } else if target.is_web() {
        let (bg, icon, color) = if is_error {
            (s.pro.red_soft, ProIcon::AlertTriangle, s.pro.red_ink)
        } else {
            (s.pro.accent_soft, ProIcon::Globe, s.pro.accent_info)
        };
        div()
            .size(px(18.))
            .flex_none()
            .rounded(px(5.))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .child(pro_icon(icon, 11., color))
            .into_any_element()
    } else {
        render_office_chip(target.kind, s).into_any_element()
    }
}

impl KarWorkbench {
    pub(crate) fn pending_decisions(&self) -> impl Iterator<Item = &PendingRequest> {
        self.projected.pending_requests.iter().filter(|request| {
            self.access_mode.is_writable()
                && matches!(request.kind, RequestKind::Permission | RequestKind::Question)
        })
    }

    pub(crate) fn render_chat_pane(
        &mut self,
        pane_left: f32,
        pane_w: f32,
        revealed_dock_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, bool) {
        let s = StudioPalette::get(cx);

        let view_only = !self.access_mode.is_writable()
            && !matches!(self.access_mode, ChatAccessMode::NoneSelected);
        let mut decisions = self.pending_decisions();
        let decision = decisions.next().cloned();
        let pending_count = usize::from(decision.is_some()) + decisions.count();
        let question_cursor = decision.as_ref()
            .filter(|request| request.kind == RequestKind::Question)
            .map(|request| request.cursor.clone());
        let last_question = window.use_keyed_state("chat-presented-question", cx, |_, _| None);
        let reveal_question = last_question.update(cx, |previous, _| {
            let changed = *previous != question_cursor;
            *previous = question_cursor;
            changed && previous.is_some()
        });
        let activity = composer_activity::current(
            &self.access_mode,
            &self.projected,
            !self.queued_prompts.is_empty(),
            self.prompt_attempts.values(),
            &self.connection_state,
        );
        let on_start_screen = activity.is_none()
            && self.projected.turns.is_empty()
            && self.active_briefs.is_empty()
            && self.queued_prompts.is_empty()
            && decision.is_none()
            && !view_only;
        let is_working = self.turn_in_progress();

        let show_review_rail = !on_start_screen
            && self.layout_mode == WorkspaceLayoutMode::ChatFocus
            && pane_w >= 720.
            && self
                .turn_review
                .as_ref()
                .is_some_and(|review| Some(review.key.chat) == self.current_chat_id());
        let review_width = if show_review_rail {
            (pane_w * (1. - self.split_ratio)).clamp(300., pane_w - 300.)
        } else { 0. };
        let center_w = pane_w - review_width;

        let thread_w = self.prefs.chat_width_mode.width_for_pane(center_w);
        let height_fits = window.use_keyed_state("thread-detail-height-fits", cx, |_, _| false);
        let margin = thread_details::margin_width(
            center_w, thread_w, f32::from(s.font_size(FS_UI)) / FS_UI, self.thread_details_margin_available,
        ).filter(|_| *height_fits.read(cx));
        self.set_thread_details_space(margin.is_some());
        let reveal = self.thread_details_reveal(window, cx);
        let header = self.render_chat_header(
            pane_left,
            pane_w,
            revealed_dock_width,
            on_start_screen,
            &s,
            window,
            cx,
        );
        let matches = if self.chat_search_open {
            matching_turn_indices(&self.projected.turns, &self.chat_search_query.trim().to_lowercase())
        } else {
            Vec::new()
        };
        let active_match = (!matches.is_empty()).then(|| self.chat_search_match_ix % matches.len());
        let find_bar = self.render_chat_find_bar(thread_w, &matches, &s, window, cx);
        let share_bar = self.render_share_bar(thread_w, &s, window, cx);
        let writing_width = (center_w - 2. * chat_lane_gutter(center_w, window)).min(thread_w);
        let composer_status = self.render_composer_status(activity, writing_width, &s, window, cx);
        let notice = self.render_notice(thread_w, &s, cx);

        let active_match_turn_ix = active_match.map(|index| matches[index]);

        let stage = if on_start_screen {
            self.render_start_stage(center_w, composer_status, &s, window, cx)
                .into_any_element()
        } else {
            let mut rows = Vec::new();
            if self.projected.turns.is_empty()
                && self.active_briefs.is_empty()
                && self.queued_prompts.is_empty()
                && decision.is_none()
                && activity.is_none()
            {
                rows.push(self.render_waiting_for_content(&s));
            } else {
                for (turn_idx, turn) in self.projected.turns.iter().enumerate() {
                    let is_active_match = active_match_turn_ix == Some(turn_idx);
                    let turn_matched = matches.binary_search(&turn_idx).is_ok();
                    let rendered = self
                        .render_turn(turn_idx, turn, !show_review_rail, &s, window, cx)
                        .when(turn_matched, |d| {
                            d.relative()
                                .when(is_active_match, |d| {
                                    d.rounded(px(R_CARD)).bg(s.pro.accent_soft.opacity(0.32))
                                })
                                .child(div().absolute().left(px(-6.)).top_0().bottom_0().w(px(2.))
                                    .bg(if is_active_match { s.primary } else { s.primary.opacity(0.38) }))
                        });
                    if self.is_settled_chat_turn(turn.id) {
                        rows.push(rendered.into_any_element());
                    } else {
                        rows.push(
                            arrive(
                                rendered,
                                ElementId::Name(format!("turn-in-{}", turn.id).into()),
                                0,
                                6.,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                }
                if let Some(briefs_el) = self.render_brief_cards_for_chat(&s, window, cx) {
                    rows.push(briefs_el.into_any_element());
                }
                if self.creating_chat.is_some()
                    && let Some(queued) = self.queued_prompts.front().cloned()
                {
                    rows.push(
                        arrive(self.render_queued_turn(&queued, &s, window, cx), "turn-in-queued", 0, 6., cx)
                            .into_any_element(),
                    );
                }
                if let Some(tasks_el) = self.render_active_tasks(&s, window, cx) {
                    rows.push(tasks_el.into_any_element());
                }
            }

            let scroll_remaining =
                f32::from(self.chat_scroll.max_offset().y) + f32::from(self.chat_scroll.offset().y);
            let show_jump_bottom = scroll_remaining > CTRL_H && !self.projected.turns.is_empty();

            let (question, approval) = if let Some(request) = decision {
                let permission = request.kind == RequestKind::Permission;
                let cursor = request.cursor.clone();
                let card = self.render_decision_card(request, pending_count, center_w < 460., &s, window, cx);
                let animated_card = arrive(
                    card,
                    ElementId::Name(
                        format!("decision-in-{}-{}", cursor.stream_id, cursor.after_seq).into(),
                    ),
                    0,
                    6.,
                    cx,
                );
                let lane = chat_content_lane(center_w, thread_w, window);
                if permission {
                    // Keep the request reachable while the user reads earlier turns.
                    // Long command lines and policy lists scroll inside the approval area.
                    let panel = lane.id(SharedString::from(format!("approval-{}-{}", cursor.stream_id, cursor.after_seq)))
                        .role(Role::Region)
                        .aria_label(self.ui_locale.pick("待授权请求", "Pending approval"))
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .max_h(relative(if center_w < 460. { 0.46 } else { 0.38 }))
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(animated_card);
                    (None, Some(panel))
                } else {
                    (Some(lane.flex_none().pb(px(8.)).child(animated_card)), None)
                }
            } else {
                (None, None)
            };
            if reveal_question {
                self.chat_scroll.scroll_to_item(rows.len());
            }
            let foot = chat_content_lane(center_w, thread_w, window)
                .relative()
                .pt(px(8.))
                .pb(px(20.))
                .flex_none()
                .child(if view_only {
                    div()
                        .children(composer_status)
                        .when(self.recoverable_archived_plan(), |row| row.child(
                            Tactile::soft("resume-archived-proposal", &s)
                                .h(px(CTRL_H))
                                .px(px(12.))
                                .radius(R_CTRL)
                                .child(self.ui_locale.pick("在工作区继续这份计划", "Continue this plan in the workspace"))
                                .on_press(cx, |this, w, cx| this.recover_archived_plan(w, cx))))
                        .child(self.render_view_only_bar(&s, cx))
                        .into_any_element()
                } else {
                    let slash_popup = self.slash_popup(&s, window, cx);
                    self.render_composer(
                        center_w, composer_status, slash_popup, &s, window, cx,
                    )
                    .into_any_element()
                });

            // Each turn is a direct scroll child so its anchor follows live Markdown layout,
            // expanded tool details, window resizing and variable-height attachments.
            let rail_inset = turn_rail::leading_inset(self.sidebar_open);
            let rail = self.render_turn_navigation(center_w, rail_inset, &s, window, cx);
            let show_rail = rail.is_some();
            let gutter = chat_lane_gutter(center_w, window);
            let lane_margin = ((center_w - thread_w) / 2. - gutter).max(0.);
            let rail_padding = (rail_inset + turn_rail::CONTENT_CLEARANCE - lane_margin).max(gutter);
            // Markdown can gain a line after the final feed event has been delivered.
            // Read the previous layout immediately before the scroll view measures its new height.
            let tail = self.projected.turns.last().map(|turn| turn.id);
            let live_tail = window.use_keyed_state("recent-live-tail", cx, |_, _| None);
            let follow_layout = live_tail.update(cx, |recent, _| {
                if is_working {
                    *recent = tail.map(|id| (id, std::time::Instant::now()));
                }
                recent.is_some_and(|(id, at)| Some(id) == tail && at.elapsed() < Duration::from_secs(2))
            }) && pending_count == 0 && !self.chat_search_open && !self.chat_follow_paused;
            let geometry = (self.current_chat_id(), center_w);
            let previous = window.use_keyed_state("thread-reading-geometry", cx, |_, _| geometry);
            let (previous_chat, previous_width) =
                previous.update(cx, |last, _| std::mem::replace(last, geometry));
            let same_thread = previous_chat == geometry.0;
            let last_seen_tail = window.use_keyed_state("last-seen-tail-turn", cx, |_, _| tail);
            let tail_appended = last_seen_tail.update(cx, |prev, _| {
                let changed = same_thread && tail.is_some() && *prev != tail;
                *prev = tail;
                changed
            });
            if tail_appended && !self.chat_follow_paused && pending_count == 0 {
                let scroll_handle = self.chat_scroll.clone();
                let view = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    scroll_handle.scroll_to_bottom();
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }
            let reflow = same_thread && (previous_width - center_w).abs() > 0.01;
            let anchor = (reflow && scroll_remaining > 1. && !reveal_question)
                .then(|| reading_anchor::ReadingAnchor::capture(&self.chat_scroll)).flatten();
            let handle = self.chat_scroll.clone();
            let count = rows.len();
            let measured_scroll_h = f32::from(self.chat_scroll.bounds().size.height);
            let timeline_viewport_h = if measured_scroll_h > 1. {
                measured_scroll_h
            } else {
                (f32::from(window.viewport_size().height) - HEADER_H - 180.).max(0.)
            };
            let last_turn_min_h = if count > 1 && question.is_none() {
                last_turn_canvas_min_height(timeline_viewport_h)
            } else {
                0.
            };
            let scroll = div()
                .id("kar-timeline-scroll")
                .track_scroll(&self.chat_scroll)
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.chat_selection_drag_start = Some(ev.position);
                        if this.chat_selection_popover.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                        let start = this.chat_selection_drag_start.take().unwrap_or(ev.position);
                        let end = ev.position;
                        let anchor = point(
                            px((f32::from(start.x) + f32::from(end.x)) * 0.5),
                            start.y.min(end.y),
                        );
                        let view = cx.entity().downgrade();
                        window.defer(cx, move |window, cx| {
                            let selected = gpui_kit::base::TextSelection::selected_text(window, cx);
                            let trimmed = selected.trim().to_owned();
                            let _ = view.update(cx, |this, cx| {
                                if trimmed.is_empty() {
                                    if this.chat_selection_popover.take().is_some() {
                                        cx.notify();
                                    }
                                } else {
                                    this.chat_selection_popover =
                                        Some(crate::workbench::ChatSelectionPopover {
                                            text: trimmed,
                                            anchor,
                                        });
                                    cx.notify();
                                }
                            });
                        });
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                        let Some(start) = this.chat_selection_drag_start.take() else {
                            return;
                        };
                        let end = ev.position;
                        let anchor = point(
                            px((f32::from(start.x) + f32::from(end.x)) * 0.5),
                            start.y.min(end.y),
                        );
                        let view = cx.entity().downgrade();
                        window.defer(cx, move |window, cx| {
                            let selected = gpui_kit::base::TextSelection::selected_text(window, cx);
                            let trimmed = selected.trim().to_owned();
                            let _ = view.update(cx, |this, cx| {
                                if trimmed.is_empty() {
                                    if this.chat_selection_popover.take().is_some() {
                                        cx.notify();
                                    }
                                } else {
                                    this.chat_selection_popover =
                                        Some(crate::workbench::ChatSelectionPopover {
                                            text: trimmed,
                                            anchor,
                                        });
                                    cx.notify();
                                }
                            });
                        });
                    }),
                )
                .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                    this.turn_navigation.cancel_jump();
                    if this.chat_selection_popover.take().is_some() {
                        cx.notify();
                    }
                    let dy = event.delta.pixel_delta(window.line_height()).y;
                    if dy > px(0.) && this.chat_scroll.max_offset().y > px(1.) {
                        this.chat_follow_paused = true;
                    } else if dy < px(0.) && this.chat_follow_paused {
                        let view = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if this.chat_scroll.max_offset().y + this.chat_scroll.offset().y <= px(1.) {
                                    this.chat_follow_paused = false;
                                    cx.notify();
                                }
                            });
                        });
                    }
                }))
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    let is_last = index + 1 == count;
                    let row = chat_content_lane(center_w, thread_w, window)
                        .flex_none()
                        .pt(px(if index == 0 { 24. } else { 32. }))
                        .when(is_last, |d| {
                            d.pb(px(32.)).when(last_turn_min_h > 0., |d| {
                                d.min_h(px(last_turn_min_h)).flex().flex_col()
                            })
                        })
                        .when(show_rail, |d| d.pl(px(rail_padding)))
                        .child(row).into_any_element();
                    match &anchor {
                        Some(anchor) => anchor.track(index, row),
                        None => row,
                    }
                }))
                .children(question);
            let center_lane = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .when(follow_layout || reflow, |d| d.child(canvas(
                            move |viewport, window, _| {
                                if let Some(anchor) = anchor {
                                    anchor.restore(viewport, &handle, window);
                                } else if handle.max_offset().y + handle.offset().y <= px(1.) {
                                    handle.scroll_to_bottom();
                                }
                            },
                            |_, _, _, _| {},
                        ).absolute().inset_0()))
                        .child(scroll)
                        .child(timeline_top_fade(self.chat_scroll.clone(), crate::ui_primitives::material::reading_surface(&s)))
                        .children(rail)
                        .when(show_jump_bottom, |lane| lane.child(self.jump_to_latest(activity.is_some(), &s, window, cx))),
                )
                .children(approval)
                .child(foot);

            center_lane.into_any_element()
        };
        let stage = self.thread_body_with_details(stage, margin, height_fits, reveal, &s, window, cx);
        let stage = if show_review_rail && let Some(review) = self.turn_review.as_ref() {
            div()
                .size_full()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(stage))
                .child(
                    div()
                        .w(px(review_width))
                        .h_full()
                        .flex_none()
                        .border_l_1()
                        .border_color(s.line_soft)
                        .child(self.render_file_review(review, true, &s, cx)),
                )
                .into_any_element()
        } else {
            stage
        };

        let selection_popover = self.render_chat_selection_popover(&s, window, cx);
        let drop_ring = s.pro.accent_info;
        let pane = div()
            .id("kar-chat-drop-zone")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(drop_ring.opacity(0.035))
            })
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                if inside {
                    let paths = ev.drag(cx).paths().to_vec();
                    if this.chat_file_drag_over.as_ref() != Some(&paths) {
                        this.chat_file_drag_over = Some(paths);
                        cx.notify();
                    }
                } else if this.chat_file_drag_over.take().is_some() {
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.chat_file_drag_over = None;
                this.handle_dropped_paths(paths.paths(), window, cx);
            }))
            .child(header)
            .child(find_bar)
            .child(share_bar)
            .child(notice)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(pro_view_transition_fill(
                        "kar-chat-stage",
                        if on_start_screen { "start" } else { "thread" },
                        stage,
                    )),
            )
            .child(selection_popover)
            .into_any_element();
        (pane, show_review_rail)
    }

    /// Codex-style floating capsule above highlighted text inside the chat timeline:
    /// `[ 添加到对话 | 复制 ]` (`[ Add to chat | Copy ]`).
    fn render_chat_selection_popover(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_selection = gpui_kit::base::TextSelection::has_selection(window, cx);
        let live = has_selection
            .then_some(self.chat_selection_popover.as_ref())
            .flatten()
            .filter(|p| !p.text.trim().is_empty());
        let retained = window.use_keyed_state(
            "chat-selection-popover-retained",
            cx,
            |_, _| None::<crate::workbench::ChatSelectionPopover>,
        );
        if let Some(pop) = live {
            let needs_update = retained
                .read(cx)
                .as_ref()
                .is_none_or(|prev| prev.text != pop.text || prev.anchor != pop.anchor);
            if needs_update {
                let next = pop.clone();
                retained.update(cx, |slot, _| *slot = Some(next));
            }
        }
        let open = live.is_some();
        let popover = retained.read(cx).clone();
        let loc = self.ui_locale;
        let s = *s;
        let half_w = match loc {
            UiLocale::Zh => 76.,
            UiLocale::En => 84.,
        };
        let add_label = loc.pick("添加到对话", "Add to chat");
        let copy_label = loc.pick("复制", "Copy");
        let weak_dismiss = cx.weak_entity();
        let weak_add = cx.weak_entity();
        let weak_copy = cx.weak_entity();

        pro_presence("chat-selection-popover", open, 0.12, 0.09, move |amount| {
            let Some(popover) = popover else {
                return div().into_any_element();
            };
            let text_for_add = popover.text.clone();
            let text_for_copy = popover.text;
            let anchor = popover.anchor;
            let flip_below = f32::from(anchor.y) < 88.;
            let travel = 4. * (1. - amount);
            let pos = if flip_below {
                point(anchor.x - px(half_w), anchor.y + px(22. - travel))
            } else {
                point(anchor.x - px(half_w), anchor.y - px(12. - travel))
            };
            let corner = if flip_below {
                Anchor::TopLeft
            } else {
                Anchor::BottomLeft
            };
            let bg = if s.dark {
                s.card.blend(white().opacity(0.06))
            } else {
                s.card
            };
            let border = if s.dark {
                white().opacity(0.14)
            } else {
                black().opacity(0.10)
            };
            let divider = if s.dark {
                white().opacity(0.12)
            } else {
                black().opacity(0.10)
            };
            let hover_fill = if s.dark {
                white().opacity(0.09)
            } else {
                black().opacity(0.06)
            };

            let add_text = text_for_add.clone();
            let copy_text = text_for_copy.clone();
            let dismiss_entity = weak_dismiss.clone();
            let add_entity = weak_add.clone();
            let copy_entity = weak_copy.clone();

            let capsule = div()
                .id("chat-selection-capsule")
                .h(px(34.))
                .px(px(4.))
                .rounded_full()
                .bg(bg.opacity(0.97))
                .border_1()
                .border_color(border)
                .shadow(vec![BoxShadow {
                    color: black().opacity(if s.dark { 0.42 } else { 0.14 }),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(18.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .flex()
                .items_center()
                .gap(px(2.))
                .opacity(amount)
                .when(open, |d| {
                    d.occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            gpui_kit::component::GlobalState::suppress_text_selection(cx);
                            cx.stop_propagation();
                        })
                        .on_mouse_down_out(move |_, _, cx| {
                            if let Some(ent) = dismiss_entity.upgrade() {
                                ent.update(cx, |this, cx| {
                                    if this.chat_selection_popover.take().is_some() {
                                        cx.notify();
                                    }
                                });
                            }
                        })
                })
                .child(
                    div()
                        .id("chat-sel-add-to-chat")
                        .h(px(26.))
                        .px(px(11.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .text_size(s.font_size(FS_CONTROL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .when(open, |d| {
                            d.cursor_pointer()
                                .hover(move |h| h.bg(hover_fill))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    gpui_kit::component::GlobalState::suppress_text_selection(cx);
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, window, cx| {
                                    let quoted = add_text
                                        .lines()
                                        .map(|line| format!("> {line}"))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    let block = format!("{quoted}\n\n");
                                    gpui_kit::base::TextSelection::clear(window, cx);
                                    if let Some(ent) = add_entity.upgrade() {
                                        ent.update(cx, |this, cx| {
                                            this.chat_selection_popover = None;
                                            this.composer_editor.update(cx, |ed, cx| {
                                                let cur = ed.value().to_owned();
                                                let next = if cur.trim().is_empty() {
                                                    block.clone()
                                                } else if cur.ends_with("\n\n") {
                                                    format!("{cur}{block}")
                                                } else if cur.ends_with('\n') {
                                                    format!("{cur}\n{block}")
                                                } else {
                                                    format!("{cur}\n\n{block}")
                                                };
                                                ed.set_value(next, window, cx);
                                                ed.focus(window, cx);
                                            });
                                            cx.notify();
                                        });
                                    }
                                })
                        })
                        .child(add_label),
                )
                .child(div().w(px(1.)).h(px(15.)).bg(divider))
                .child(
                    div()
                        .id("chat-sel-copy")
                        .h(px(26.))
                        .px(px(11.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .text_size(s.font_size(FS_CONTROL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .when(open, |d| {
                            d.cursor_pointer()
                                .hover(move |h| h.bg(hover_fill))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    gpui_kit::component::GlobalState::suppress_text_selection(cx);
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                    gpui_kit::base::TextSelection::clear(window, cx);
                                    if let Some(ent) = copy_entity.upgrade() {
                                        ent.update(cx, |this, cx| {
                                            this.chat_selection_popover = None;
                                            this.notify_toast(
                                                this.ui_locale
                                                    .pick("已复制选中内容", "Copied selection"),
                                                cx,
                                            );
                                            cx.notify();
                                        });
                                    }
                                })
                        })
                        .child(copy_label),
                );

            div()
                .absolute()
                .size_0()
                .child(
                    deferred(
                        anchored()
                            .position(pos)
                            .anchor(corner)
                            .snap_to_window_with_margin(Edges::all(px(12.)))
                            .child(capsule),
                    )
                    .with_priority(110),
                )
                .into_any_element()
        })
    }

    fn jump_to_latest(
        &self,
        generating: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = *s;
        let loader = generating.then(|| {
            window
                .use_keyed_state("jump-generating-indicator", cx, |_, cx| {
                    cx.new(|_| MorphLoader::new("jump-dots").with_size(20.).decorative(true))
                })
                .read(cx)
                .clone()
        });
        let label = self.ui_locale.pick("回到最新消息", "Jump to latest message");
        div()
            .absolute()
            .left(relative(0.5))
            .ml(px(-20.))
            .bottom(px(4.))
            .occlude()
            .child(
                Tactile::ghost("chat-jump-bottom", s)
                    .w(px(40.)).h(px(36.)).justify_center().radius(R_PILL)
                    .fills(transparent_black(), white().opacity(0.))
                    .aria(label)
                    .hover_glyph(move |reveal| {
                        let arrow = if loader.is_some() { reveal } else { 1. };
                        let layer = || {
                            div().absolute().inset_0().flex().items_center().justify_center()
                        };
                        div().relative().w(px(40. - 8. * arrow)).h(px(CTRL_H)).rounded_full()
                            .bg(palette.card).border_1().border_color(palette.line)
                            .when_some(loader.filter(|_| arrow < 1.), |d, loader| {
                                d.child(layer().opacity(1. - arrow).text_color(palette.muted).child(loader))
                            })
                            .child(layer().opacity(arrow).child(pro_icon(ProIcon::ArrowDown, 18., palette.ink)))
                            .into_any_element()
                    })
                    .on_press(cx, |this, window, cx| {
                        this.turn_navigation.cancel_jump();
                        this.chat_follow_paused = false;
                        this.chat_scroll.scroll_to_bottom();
                        let view = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        });
                        cx.notify();
                    }),
            )
    }

    fn render_chat_header(
        &self,
        pane_left: f32,
        pane_w: f32,
        revealed_dock_width: f32,
        on_start_screen: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let chat_id = self.current_chat_id();
        let title: String = match &self.access_mode {
            ChatAccessMode::DemoShowcase => loc
                .pick(
                    "重连时自动同步离线队列修改",
                    "Sync offline edits on reconnect",
                )
                .into(),
            ChatAccessMode::HttpReadOnly { .. } => {
                loc.pick("共享的对话", "Shared live thread").into()
            }
            ChatAccessMode::RemoteController { host_name, .. } => {
                format!("{} {host_name}", loc.pick("远端：", "Remote:"))
            }
            _ => chat_id
                .and_then(|id| self.chat_list.iter().find(|e| e.info.id == id))
                .map(|e| {
                    if e.turn_count == 0 && e.title == "新对话" {
                        loc.pick("新对话", "New thread").to_owned()
                    } else {
                        e.title.clone()
                    }
                })
                .or_else(|| {
                    self.queued_prompts
                        .front()
                        .map(|q| q.text.lines().next().unwrap_or_default().to_owned())
                })
                .unwrap_or_else(|| loc.pick("新对话", "New thread").into()),
        };
        let assoc_badge = chat_id.and_then(|id| self.client_reducer.association_for(&id).cloned());
        let remote_active = self.active_http_server_url.is_some()
            || self.remote_telemetry.listen_url.is_some()
            || matches!(self.access_mode, ChatAccessMode::RemoteController { .. });
        let status = self.chat_status();
        let pointer_controls = !window.last_input_was_keyboard() && !window.last_input_was_touch();
        let has_own_chat = matches!(
            self.access_mode,
            ChatAccessMode::WriteController { .. }
                | ChatAccessMode::LocalReadOnlySubscriber { .. }
                | ChatAccessMode::ArchivedReadOnly { .. }
        );

        let left_pad = self.workspace_titlebar_inset(window);
        // Leave room for the thread title and the panel controls when the sidebar tools move here.
        // Snap the leading edge once in window coordinates, as the rail and the
        // space vacated by its controls animate in opposite directions.
        let scale = window.scale_factor();
        let snap = |x: f32| (x * scale).round() / scale;
        let title_inset = snap(pane_left + left_pad) - snap(pane_left);
        let title_lane = pane_w - title_inset;
        let compact_at = if on_start_screen { 232. } else { 272. };
        let project_room = (title_lane - compact_at).max(0.);
        let compact_crumb = project_room == 0.;
        let crumb_gap = if compact_crumb {
            6.
        } else {
            (4. + project_room).min(7.)
        };

        let right_pad = TITLEBAR_EDGE_INSET + (CTRL_SM_H + TITLEBAR_BUTTON_GAP - revealed_dock_width).max(0.);
        let terminal = icon_button_sm("chat-toggle-bottom-terminal", ProIcon::PanelBottom,
                loc.pick("底部集成终端  ⇧⌘T", "Toggle bottom terminal  ⇧⌘T"), s)
            .expanded(self.bottom_terminal_open)
            .on_press(cx, |this, _, cx| this.toggle_bottom_terminal(cx));
        if self.thread_details_open && !self.thread_details_margin_available {
            let left = left_pad;
            let controls_w = pane_w - left - right_pad - 2. * (CTRL_SM_H + TITLEBAR_BUTTON_GAP);
            return crate::ui_primitives::titlebar_row(window)
                .pl(px(left))
                .pr(px(right_pad))
                .gap(px(TITLEBAR_BUTTON_GAP))
                .child(self.details_titlebar_controls(controls_w, s, cx))
                .child(self.thread_details_toggle(s, cx))
                .child(terminal);
        }

        let ws = self.effective_workspace_dir();
        let proj_name = if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            "kar-studio".to_owned()
        } else {
            chat_id
                .and_then(|cid| self.project_registry.project_for_chat(&ws, cid))
                .map(|p| p.name.as_str())
                .or_else(|| ws.file_name().and_then(|name| name.to_str()))
                .map_or("Kwork", crate::studio_hub::project_display_name)
                .to_owned()
        };

        let new_in_project = loc.pick("在此项目中新建对话", "New thread in this project");
        let project_crumb = Tactile::ghost("chat-project-crumb", s)
            .flex_none()
            .h(px(CTRL_SM_H))
            .min_w(px(24.))
            .when(compact_crumb, |b| {
                b.w(px(24.)).justify_center().child(render_folder_icon(16., s.muted))
            })
            .when(!compact_crumb, |b| b.px(px(4.)))
            .tip(new_in_project)
            .aria(format!("{new_in_project} · {proj_name}"))
            .when(!compact_crumb, |b| {
                b.child(
                    div()
                        .min_w_0()
                        .max_w(px((16. + project_room).min(160.)))
                        .truncate()
                        .text_size(s.font_size(FS_UI))
                        .text_color(s.muted)
                        .child(proj_name),
                )
            })
            .on_press(cx, move |this, win, cx| {
                this.select_project_and_new_chat(ws.clone(), win, cx)
            });

        // Keep a short conversation name legible without overlapping the folder crumb
        // or right-side action pills at narrow split widths.
        let title_for_rename = title.clone();
        let title_el: AnyElement = if let Some(cid) = chat_id.filter(|_| has_own_chat) {
            Tactile::ghost("chat-header-rename", s)
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .h(px(CTRL_SM_H))
                .px(px(4.))
                .tip(loc.pick("点击重命名对话", "Click to rename thread"))
                .child(
                    div()
                        .debug_selector(|| "chat-header-title".into())
                        .min_w_0()
                        .truncate()
                        .text_size(s.font_size(FS_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ink)
                        .child(title),
                )
                .on_press(cx, move |this, window, cx| {
                    this.open_rename_chat_dialog(cid, &title_for_rename, window, cx);
                })
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "chat-header-title".into())
                .min_w_0()
                .flex_shrink(1.0)
                .truncate()
                .text_size(s.font_size(FS_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.ink)
                .child(title)
                .into_any_element()
        };

        let compact_right_pills = pane_w < 520.;

        crate::ui_primitives::titlebar_row(window)
            .relative()
            .when(!on_start_screen, |d| {
                d.border_b_1().border_color(s.line_soft)
            })
            .pl(px(title_inset))
            .pr(px(right_pad))
            .justify_between()
            .gap(px(if compact_right_pills { 6. } else { 12. }))
            .child(
                div()
                    .group("chat-title-actions")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(crumb_gap))
                    .child(
                        div()
                            .debug_selector(|| "chat-project-crumb".into())
                            .when(compact_crumb, |d| d.flex_none())
                            .when(!compact_crumb, |d| d.min_w_0())
                            .flex()
                            .items_center()
                            .child(project_crumb)
                            .when(!compact_crumb, |crumb| {
                                crumb.child(
                                    div()
                                        .ml(px(crumb_gap.min(project_room)))
                                        .max_w(px(project_room))
                                        .overflow_hidden()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .text_color(s.faint)
                                        .child("/"),
                                )
                            }),
                    )
                    .child(title_el)
                    .when_some(assoc_badge, |d, assoc| {
                        d.child(
                            Tactile::soft("chat-assoc-pill", s)
                                .flex_none()
                                .whitespace_nowrap()
                                .h(px(21.))
                                .px(px(7.))
                                .radius(R_PILL)
                                .gap(px(4.))
                                .text_size(s.font_size(FS_TAG))
                                .text_color(s.pro.accent_info)
                                .child(render_schedule_repeat_icon(11., s.pro.accent_info))
                                .child(assoc.label)
                                .on_press(cx, |this, _, cx| {
                                    this.open_settings(SettingsTab::Schedules, cx)
                                }),
                        )
                    })
                    .when(!on_start_screen, |row| {
                        let actions = loc.pick("对话与接力选项", "Thread actions");
                        let open = self.open_menu == Some(Menu::ChatMore);
                        // In tight headers the status itself opens the thread menu, leaving
                        // the space normally reserved for its hover icon to the title.
                        let icon_slot = if status.is_some() {
                            project_room.min(CTRL_SM_H + crumb_gap)
                        } else {
                            CTRL_SM_H
                        };
                        let glyph = div()
                            .w(px(icon_slot))
                            .flex_none()
                            .overflow_hidden()
                            .child(
                                div()
                                    .size(px(CTRL_SM_H))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(pro_icon(ProIcon::MoreHorizontal, 14., s.muted)),
                            )
                            .when(pointer_controls && !open, |d| {
                                d.opacity(0.).group_hover("chat-title-actions", |style| style.opacity(1.))
                            });
                        let button = Tactile::inline("chat-more", s)
                            .h(px(CTRL_SM_H))
                            .radius(crate::ui_primitives::R_SM)
                            .aria(status.map_or_else(|| actions.to_owned(), |(label, _)| format!("{label} · {actions}")))
                            .tip(actions)
                            .child(glyph)
                            .when_some(status, |b, (label, tone)| b.child(render_status(label, tone, s)))
                            .on_press(cx, |wb, _, cx| wb.toggle_menu(Menu::ChatMore, cx));
                        row.child(menu_host(button, self.render_chat_more_menu(s, cx)))
                    })
                    .when_some(status.filter(|_| on_start_screen), |row, (label, tone)| {
                        row.child(render_status(label, tone, s))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when_some(self.presence_stack.clone(), |d, ps| {
                        d.child(div().mr(px(4.)).child(ps))
                    })
                    .when_some(
                        self.detected_dev_ports
                            .first()
                            .copied()
                            .filter(|_| self.prefs.auto_show_dev_preview_pill),
                        |d, port| {
                            d.child(
                                Tactile::soft("chat-localhost-preview-pill", s)
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .fills(s.pro.accent_soft, s.pro.accent_soft)
                                    .radius(R_CTRL)
                                    .h(px(CTRL_SM_H))
                                    .px(px(if compact_right_pills { 7. } else { 10. }))
                                    .gap(px(5.))
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.pro.accent_info)
                                    .tip(format!(
                                        "{} · localhost:{port}",
                                        loc.pick(
                                            "打开本地运行中的预览地址",
                                            "Open live localhost preview",
                                        )
                                    ))
                                    .child(pro_icon(ProIcon::Globe, 13., s.pro.accent_info))
                                    .when(!compact_right_pills, |b| {
                                        b.child(format!("localhost:{port}"))
                                    })
                                    .on_press(cx, move |this, win, cx| {
                                        let url = format!("http://localhost:{port}");
                                        this.open_url_in_browser(&url, false, win, cx);
                                    }),
                            )
                        },
                    )
                    .when(remote_active, |d| {
                        d.child(
                            Tactile::soft("chat-remote-live-pill", s)
                                .flex_none()
                                .whitespace_nowrap()
                                .fills(s.pro.green_soft, s.pro.green_soft)
                                .radius(R_CTRL)
                                .h(px(CTRL_SM_H))
                                .px(px(if compact_right_pills { 6. } else { 9. }))
                                .gap(px(5.))
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.pro.green_ink)
                                .tip(loc.pick("远端设备已配对", "Remote device paired"))
                                .child(crate::ui_motion::isolated_pulse_beacon(
                                    "chat-remote-live-beacon",
                                    s.pro.green,
                                    5.,
                                    true,
                                ))
                                .when(!compact_right_pills, |b| {
                                    b.child(loc.pick("已配对", "Paired"))
                                })
                                .on_press(cx, |this, _, cx| {
                                    this.open_settings(SettingsTab::Remote, cx)
                                }),
                        )
                    })
                    .when(!on_start_screen || self.chat_search_open, |d| {
                        d.child(
                            icon_button_sm(
                                "chat-toggle-find",
                                ProIcon::Search,
                                loc.pick("对话内查找  ⌘F", "Find in thread  ⌘F"),
                                s,
                            )
                            .lit(self.chat_search_open)
                            .on_press(cx, |this, _, cx| {
                                this.chat_search_open = !this.chat_search_open;
                                cx.notify();
                            }),
                        )
                    })
                    .child(self.thread_details_toggle(s, cx))
                    .child(terminal),
            )

    }

    pub(crate) fn thread_details_toggle(&self, s: &StudioPalette, cx: &mut Context<Self>) -> Tactile {
        let label = self.ui_locale.pick("会话环境与 Git 详情卡", "Thread environment and Git details");
        Tactile::ghost("chat-toggle-details-card", s)
            .flex_none()
            .size(px(CTRL_SM_H))
            .justify_center()
            .lit(self.thread_details_open)
            .expanded(self.thread_details_open)
            .aria(label)
            .tip(label)
            .child(render_square_menu_icon(15.5, if self.thread_details_open { s.ink } else { s.muted }))
            .on_press(cx, |this, _, cx| this.toggle_thread_details(cx))
    }

    fn render_details_open_in_menu(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let ws = self.effective_workspace_dir();
        let ws_copy = ws.display().to_string();
        let host = match &self.access_mode {
            ChatAccessMode::RemoteController { host_name, .. } => host_name.clone(),
            ChatAccessMode::DemoShowcase => "MacStudio".into(),
            _ => loc.pick("本机", "Local computer").to_owned(),
        };
        let branch_opt = self.git_snapshot.is_repo.then(|| {
            if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
                "feat/offline-sync".to_owned()
            } else {
                self.current_chat_id()
                    .and_then(|id| self.project_registry.worktree_for(id))
                    .map(|wt| wt.branch.clone())
                    .or_else(|| self.git_snapshot.current_branch.clone())
                    .unwrap_or_else(|| "HEAD".to_owned())
            }
        });
        let env_caption = match &branch_opt {
            Some(branch) => format!("{host} · {branch}"),
            None => host,
        };
        let mut rows: Vec<AnyElement> = vec![menu_caption(env_caption, s).into_any_element()];
        if let Some(branch) = branch_opt {
            rows.push(
                menu_item(
                    "det-switch-branch",
                    Some(render_git_branch_icon(ICON, s.muted)),
                    format!("{} ({branch})", loc.pick("切换 Git 分支", "Switch Git branch")),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.open_menu = Some(Menu::DetailsBranch);
                    cx.notify();
                })
                .into_any_element(),
            );
        }
        rows.extend([
            menu_icon_item(
                "det-open-kde",
                ProIcon::Code,
                loc.pick("在 KDE 工作台打开", "Open in KDE Workbench"),
                s,
            )
            .on_press(cx, |this, win, cx| {
                this.open_menu = None;
                this.set_desktop_mode(crate::prefs::DesktopMode::Ide, win, cx);
            })
            .into_any_element(),
            menu_icon_item(
                "det-run-scripts",
                ProIcon::Play,
                loc.pick("运行项目脚本…", "Run project script…"),
                s,
            )
            .on_press(cx, |this, _, cx| {
                this.open_menu = Some(Menu::DetailsScripts);
                cx.notify();
            })
            .into_any_element(),
            menu_item(
                "det-open-office",
                Some(pro_icon(ProIcon::PageDoc, ICON, s.muted)),
                loc.pick("打开本地 Office 文档…", "Open Office document…"),
                s,
            )
            .child(menu_hint("⌘O", s))
            .on_press(cx, |this, win, cx| {
                this.open_menu = None;
                this.pick_documents(win, cx);
            })
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_icon_item(
                "det-copy-path",
                ProIcon::Copy,
                loc.pick("复制工作区目录路径", "Copy workspace path"),
                s,
            )
            .on_press(cx, move |this, _, cx| {
                this.open_menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(ws_copy.clone()));
                this.notify_toast(
                    loc.pick("工作区路径已复制", "Workspace path copied"),
                    cx,
                );
            })
            .into_any_element(),
        ]);
        self.render_menu(Menu::DetailsOpenIn, MenuPlacement::BelowEnd, 232., rows, s, cx)
    }

    fn render_details_scripts_menu(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let mut rows: Vec<AnyElement> = vec![
            menu_caption(
                loc.pick("在底部终端运行脚本", "Run in bottom terminal"),
                s,
            )
            .into_any_element(),
        ];
        for (ix, (label, cmd)) in [
            ("cargo check", "cargo check"),
            ("cargo test", "cargo test"),
            ("git status -sb", "git status -sb"),
            ("ls -la", "ls -la"),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(
                menu_icon_item(("det-script", ix), ProIcon::Terminal, label, s)
                    .on_press(cx, move |this, win, cx| {
                        this.open_menu = None;
                        this.set_bottom_terminal_open(true, cx);
                        this.run_terminal_command_str(cmd, win, cx);
                    })
                    .into_any_element(),
            );
        }
        self.render_menu(Menu::DetailsScripts, MenuPlacement::BelowEnd, 212., rows, s, cx)
    }

    fn render_chat_more_menu(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let sharing = self.active_http_server_url.is_some();
        let writable = matches!(self.access_mode, ChatAccessMode::WriteController { .. });
        let idle = !self.turn_in_progress();
        let can_compact =
            writable && idle && self.projected.can_compact && self.projected.turns.len() >= 2;
        let can_goals = writable && self.projected.can_goals;
        let chat_id = self.current_chat_id();
        let is_pinned = chat_id.is_some_and(|cid| self.project_registry.is_pinned(cid));
        let current_title = chat_id
            .and_then(|id| self.chat_list.iter().find(|e| e.info.id == id))
            .map(|e| e.title.clone())
            .unwrap_or_default();
        let del_title = if current_title.is_empty() {
            "当前对话".to_owned()
        } else {
            current_title.clone()
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(usage_summary) = self.usage_summary_line() {
            rows.push(menu_caption(usage_summary, s).into_any_element());
            rows.push(menu_divider(s).into_any_element());
        }

        if let Some(cid) = chat_id {
            let title_clone = current_title;
            rows.push(
                menu_icon_item(
                    "chat-more-pin",
                    ProIcon::Pin,
                    if is_pinned {
                        "取消置顶对话"
                    } else {
                        "置顶此对话"
                    },
                    s,
                )
                .on_press(cx, move |this, _, cx| {
                    this.open_menu = None;
                    this.toggle_pin_chat(cid, cx);
                })
                .into_any_element(),
            );
            rows.push(
                menu_icon_item("chat-more-rename", ProIcon::Note, "重命名对话…", s)
                    .on_press(cx, move |this, window, cx| {
                        this.open_rename_chat_dialog(cid, &title_clone, window, cx);
                    })
                    .into_any_element(),
            );
            rows.push(menu_divider(s).into_any_element());
        }

        rows.push(
            menu_icon_item("chat-more-handoff", ProIcon::ExternalArrow, "跨智能体接力切换…", s)
                .on_press(cx, |this, _, cx| this.toggle_handoff_sheet(cx))
                .into_any_element(),
        );
        if self.supports_side_question() {
        rows.push(
            menu_icon_item("chat-more-side-q", ProIcon::Sparkles, "旁路快问（不入上下文）…", s)
                .on_press(cx, |this, _, cx| this.toggle_side_question_sheet(cx))
                .into_any_element(),
        );
        }

        if self.projected.can_compact {
            rows.push(
                menu_icon_item("chat-more-compact", ProIcon::Memory, "整理上下文", s)
                    .disabled(!can_compact)
                    .on_press(cx, |this, _, cx| {
                        this.open_menu = None;
                        this.bridge.send(KarCommand::CompactChat);
                        cx.notify();
                    })
                    .into_any_element(),
            );
        }
        if can_goals {
            rows.push(
                menu_icon_item("chat-more-goal", ProIcon::Tasks, "设定对话目标…", s)
                    .on_press(cx, |this, window, cx| this.open_goal_dialog(window, cx))
                    .into_any_element(),
            );
        }
        rows.push(menu_divider(s).into_any_element());

        rows.push(
            menu_icon_item("chat-more-remote", ProIcon::Link, "远端短码双向配对…", s)
                .on_press(cx, |this, _, cx| {
                    this.open_settings(SettingsTab::Remote, cx);
                })
                .into_any_element(),
        );
        rows.push(if sharing {
            menu_icon_item("chat-more-unshare", ProIcon::Globe, "停止共享链接", s)
                .on_press(cx, |this, _, cx| this.stop_sharing(cx))
                .into_any_element()
        } else {
            menu_icon_item("chat-more-share", ProIcon::Globe, "生成只读共享链接", s)
                .on_press(cx, |this, _, cx| this.start_sharing(cx))
                .into_any_element()
        });
        rows.push(
            menu_icon_item("chat-more-settings", ProIcon::Sliders, "设置与控制中心", s)
                .child(menu_hint("⌘,", s))
                .on_press(cx, |this, _, cx| {
                    this.open_settings(SettingsTab::Agents, cx);
                })
                .into_any_element(),
        );

        if let Some(cid) = chat_id {
            rows.push(menu_divider(s).into_any_element());
            rows.push(
                menu_icon_item("chat-more-delete", ProIcon::Trash, "删除此对话", s)
                    .disabled(!idle)
                    .on_press(cx, move |this, _, cx| {
                        this.open_menu = None;
                        this.stage_deferred_chat_delete(cid, del_title.clone(), cx);
                    })
                    .into_any_element(),
            );
        }

        self.render_menu(Menu::ChatMore, MenuPlacement::BelowEnd, 232., rows, s, cx)
    }

    fn context_ratio(&self) -> Option<f32> {
        self.projected
            .context_usage
            .as_ref()
            .and_then(context_usage::fraction)
    }

    fn usage_summary_line(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(ratio) = self.context_ratio() {
            let label = self.ui_locale.pick("上下文", "Context");
            parts.push(format!("{label} {:.0}%", ratio * 100.));
        } else if let Some(used) = self.projected.context_usage.as_ref().and_then(|u| u.tokens) {
            parts.push(format!(
                "{used} {}",
                self.ui_locale.pick("上下文词元", "context tokens")
            ));
        }
        if let Some(last) = self.projected.usage.last()
            && let Some(tot) = last
                .usage
                .with_children
                .as_ref()
                .or(last.usage.total.as_ref())
        {
            let total_io = tot.input.saturating_add(tot.output);
            if total_io > 0 {
                parts.push(format!(
                    "{} {}",
                    format_tokens_compact(total_io),
                    self.ui_locale.pick("词元", "tokens")
                ));
            }
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn chat_status(&self) -> Option<(&'static str, DotTone)> {
        let loc = self.ui_locale;
        match &self.connection_state {
            FeedConnectionState::Reconnecting { .. } => {
                return Some((loc.pick("正在重连", "Reconnecting"), DotTone::Warning));
            }
            FeedConnectionState::Disconnected { .. } => {
                return Some((loc.pick("已断开", "Disconnected"), DotTone::Danger));
            }
            FeedConnectionState::Connecting { .. } => {
                return Some((loc.pick("正在连接", "Connecting"), DotTone::Info));
            }
            _ => {}
        }
        match &self.access_mode {
            ChatAccessMode::LocalReadOnlySubscriber { .. }
            | ChatAccessMode::HttpReadOnly { .. } => {
                Some((loc.pick("实时同步", "Live"), DotTone::Info))
            }
            ChatAccessMode::RemoteController { role, .. } => Some((
                if role.can_mutate() {
                    loc.pick("双向配对", "Paired")
                } else {
                    loc.pick("远端观察", "Read-only")
                },
                DotTone::Success,
            )),
            ChatAccessMode::ArchivedReadOnly { .. } => {
                Some((loc.pick("归档只读", "Archived"), DotTone::Neutral))
            }
            _ => None,
        }
    }

    fn step_chat_search(&mut self, previous: bool, cx: &mut Context<Self>) {
        let query = self.chat_search_query.trim().to_lowercase();
        let matches = matching_turn_indices(&self.projected.turns, &query);
        let count = matches.len();
        if count == 0 {
            return;
        }
        let current = self.chat_search_match_ix % count;
        self.chat_search_match_ix = if previous {
            current.checked_sub(1).unwrap_or(count - 1)
        } else {
            (current + 1) % count
        };
        self.chat_scroll.scroll_to_item(matches[self.chat_search_match_ix]);
        cx.notify();
    }

    fn render_chat_find_bar(
        &self,
        thread_w: f32,
        matches: &[usize],
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const BAR_HEIGHT: f32 = 46.;
        #[derive(Clone)]
        struct ChatFindBarState {
            editor: Entity<Editor>,
            wired: bool,
            return_focus: Option<FocusHandle>,
            match_count: usize,
        }

        let loc = self.ui_locale;
        let open = self.chat_search_open;
        let state = window.use_keyed_state("kar-chat-find-state", cx, |win, cx| {
            let editor = cx.new(|cx| {
                let mut ed = Editor::new("对话内查找", InputMode::Search, win, cx);
                ed.set_placeholder(loc.pick("在当前对话记录中查找…", "Find in thread…"));
                ed.font_size = FS_UI;
                ed
            });
            ChatFindBarState {
                editor,
                wired: false,
                return_focus: None,
                match_count: 0,
            }
        });
        let cur_state = state.read(cx).clone();
        let editor = cur_state.editor;
        self.chat_find_composing
            .set(open && editor.read(cx).is_composing());
        if !cur_state.wired {
            state.update(cx, |st, _| st.wired = true);
            cx.subscribe_in(
                &editor,
                window,
                |this, ed_ent, ev: &EditEvent, _win, cx| match ev {
                    EditEvent::Changed => {
                        this.chat_search_query = ed_ent.read(cx).value().to_owned();
                        this.chat_search_match_ix = 0;
                        let q_lc = this.chat_search_query.trim().to_lowercase();
                        if !q_lc.is_empty() {
                            let matches = matching_turn_indices(&this.projected.turns, &q_lc);
                            if let Some(&first_turn_ix) = matches.first() {
                                this.chat_scroll.scroll_to_item(first_turn_ix);
                            }
                        }
                        cx.notify();
                    }
                    EditEvent::Submitted => this.step_chat_search(false, cx),
                    EditEvent::Escape => {
                        this.chat_search_open = false;
                        cx.notify();
                    }
                    _ => {}
                },
            )
            .detach();
        }
        if open != cur_state.return_focus.is_some() {
            editor.update(cx, |ed, _| ed.disabled = !open);
            if open {
                let origin = window.focused(cx).unwrap_or_else(|| self.focus_handle.clone());
                state.update(cx, |st, _| st.return_focus = Some(origin));
                let focus = editor.read(cx).focus.clone();
                let view = cx.weak_entity();
                window.defer(cx, move |win, cx| {
                    if view.upgrade().is_some_and(|wb| wb.read(cx).chat_search_open) {
                        focus.focus(win, cx);
                    }
                });
            } else if let Some(origin) = state.update(cx, |st, _| st.return_focus.take()) {
                origin.focus(window, cx);
            }
        }
        let reveal = pro_spring_f32("kar-chat-find-reveal", f32::from(open), 0.16, window, cx)
            .clamp(0., 1.);
        if !open && reveal <= 0.001 {
            return div().h_0().into_any_element();
        }

        // Keep the counter and controls in place until their exit finishes.
        let match_count = if open { matches.len() } else { cur_state.match_count };
        if open && match_count != cur_state.match_count {
            state.update(cx, |st, _| st.match_count = match_count);
        }
        let cur_ix = if match_count == 0 {
            0
        } else {
            (self.chat_search_match_ix % match_count) + 1
        };
        let counter_label = if self.chat_search_query.trim().is_empty() {
            String::new()
        } else if match_count == 0 {
            loc.pick("无匹配", "0 matches").to_owned()
        } else {
            format!("{cur_ix} / {match_count}")
        };
        let focused = editor.read(cx).focus.is_focused(window);

        let bar = div()
            .w_full()
            .h(px(BAR_HEIGHT))
            .flex_none()
            .max_w(px(thread_w))
            .mx_auto()
            .px(px(THREAD_PAD))
            .pt(px(6.))
            .pb(px(2.))
            .child(
                card_box(s)
                    .h(px(38.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        search_input_box("chat-find-input-box", editor.clone(), focused, true, s)
                            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, win, cx| {
                                if ev.keystroke.key == "enter"
                                    && ev.keystroke.modifiers == Modifiers::shift()
                                    && !editor.read(cx).is_composing()
                                {
                                    this.step_chat_search(true, cx);
                                    win.prevent_default();
                                    cx.stop_propagation();
                                }
                            }))
                            .flex_1()
                            .min_w_0()
                            .border_0()
                            .bg(transparent_black()),
                    )
                    .when(!counter_label.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .text_size(s.font_size(FS_META))
                                .text_color(if match_count == 0 {
                                    s.pro.red_ink
                                } else {
                                    s.muted
                                })
                                .font_features(tnum_features())
                                .child(counter_label),
                        )
                    })
                    .child(
                        icon_button_sm(
                            "chat-find-prev",
                            ProIcon::ChevronUp,
                            loc.pick("上一处匹配  ⇧↵", "Previous match  ⇧↵"),
                            s,
                        )
                        .disabled(match_count == 0)
                        .when(!open && match_count > 0, |b| b.inert())
                        .on_press(cx, |this, _, cx| this.step_chat_search(true, cx)),
                    )
                    .child(
                        icon_button_sm(
                            "chat-find-next",
                            ProIcon::ChevronDown,
                            loc.pick("下一处匹配  ↵", "Next match  ↵"),
                            s,
                        )
                        .disabled(match_count == 0)
                        .when(!open && match_count > 0, |b| b.inert())
                        .on_press(cx, |this, _, cx| this.step_chat_search(false, cx)),
                    )
                    .child(
                        icon_button_sm(
                            "chat-find-close",
                            ProIcon::Close,
                            loc.pick("关闭查找  Esc", "Close find  Esc"),
                            s,
                        )
                        .when(!open, |b| b.inert())
                        .on_press(cx, |this, _, cx| {
                            this.chat_search_open = false;
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element();

        div()
            .w_full()
            .h(px(BAR_HEIGHT * reveal))
            .flex_none()
            .overflow_hidden()
            .opacity(reveal)
            .child(bar)
            .into_any_element()
    }

    fn render_share_bar(
        &self,
        thread_w: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live_url = self.active_http_server_url.clone();
        let open = live_url.is_some();
        let retained = window.use_keyed_state("kar-share-bar-last-url", cx, |_, _| None::<String>);
        if let Some(ref u) = live_url
            && retained.read(cx).as_deref() != Some(u.as_str())
        {
            let next = u.clone();
            retained.update(cx, |slot, _| *slot = Some(next));
        }
        let url = live_url.or_else(|| retained.read(cx).clone());
        let bar = url.map(|url| {
            let to_copy = url.clone();
            div()
                .w_full()
                .max_w(px(thread_w))
                .mx_auto()
                .px(px(THREAD_PAD))
                .pt(px(6.))
                .pb(px(2.))
                .child(
                    div()
                        .h(px(ROW_H))
                        .pl(px(12.))
                        .pr(px(4.))
                        .rounded(px(R_CTRL))
                        .bg(s.soft)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(6.)).flex_none().rounded_full().bg(s.pro.green))
                        .child(
                            div()
                                .flex_none()
                                .text_size(s.font_size(FS_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child("正在共享"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(url),
                        )
                        .child(text_button_sm("share-copy", "复制链接", s).on_press(
                            cx,
                            move |this, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(to_copy.clone()));
                                this.notify_toast("链接已复制", cx);
                            },
                        ))
                        .child(
                            text_button_sm("share-stop", "停止", s)
                                .on_press(cx, |this, _, cx| this.stop_sharing(cx)),
                        ),
                )
                .into_any_element()
        });
        pro_fold("kar-share-bar", open, 42., 0., move || {
            bar.unwrap_or_else(|| div().into_any_element())
        })
    }

    fn render_notice(
        &self,
        thread_w: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block = self
            .notice
            .clone()
            .map(|notice| self.render_notice_block(thread_w, notice, s, cx));
        pro_fold("kar-notice", self.notice_open, 72., 0., move || {
            block.unwrap_or_else(|| div().into_any_element())
        })
    }

    fn render_notice_block(
        &self,
        thread_w: f32,
        notice: Notice,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (fill, mark, title_ink) = match notice.tone {
            NoticeTone::Info => (s.soft, s.muted, s.ink),
            NoticeTone::Warning => (s.pro.amber_soft, s.pro.amber_ink, s.ink),
            NoticeTone::Error => (s.pro.red_soft, s.pro.red, s.ink),
        };
        div()
            .w_full()
            .max_w(px(thread_w))
            .mx_auto()
            .px(px(THREAD_PAD))
            .pt(px(8.))
            .pb(px(4.))
            .child(
                div()
                    .w_full()
                    .pl(px(12.))
                    .pr(px(4.))
                    .py(px(8.))
                    .rounded(px(R_CARD))
                    .bg(fill)
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().pt(px(3.)).flex_none().child(pro_icon(
                        if notice.tone == NoticeTone::Info {
                            ProIcon::Bell
                        } else {
                            ProIcon::AlertTriangle
                        },
                        ICON_SM,
                        mark,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(2.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(s.font_size(FS_UI))
                                    .line_height(s.line_height(LH_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(title_ink)
                                    .child(notice.title),
                            )
                            .when(!notice.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .line_height(s.line_height(LH_META))
                                        .text_color(s.text)
                                        .child(notice.detail),
                                )
                            }),
                    )
                    .when(notice.action == NoticeAction::ShowAgents, |d| {
                        d.child(text_button("notice-agents", "查看智能体", s).on_press(
                            cx,
                            |this, _, cx| {
                                this.open_settings(SettingsTab::Agents, cx);
                            },
                        ))
                    })
                    .when(notice.action == NoticeAction::ChooseProject, |d| {
                        d.child(text_button("notice-project", "选择项目", s)
                            .on_press(cx, |this, window, cx| this.pick_workspace(window, cx)))
                    })
                    .child(
                        icon_button("notice-dismiss", ProIcon::Close, "知道了", s)
                            .on_press(cx, |this, _, cx| this.dismiss_notice(cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_start_stage(
        &self,
        pane_w: f32,
        composer_status: Option<AnyElement>,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let loc = self.ui_locale;
        let thread_w = self.prefs.chat_width_mode.width_for_pane(pane_w);
        let workspace = self.effective_workspace_dir();
        let project = self
            .project_registry
            .projects
            .iter()
            .find(|project| project.root_path == workspace)
            .map(|project| project.name.clone())
            .or_else(|| {
                workspace
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| workspace.display().to_string());
        let project =
            crate::studio_hub::project_display_name(&project).replace(['\n', '\r', '\t'], " ");
        let content_w = (pane_w - 2. * chat_lane_gutter(pane_w, window)).clamp(1., thread_w);
        let title_size = f32::from(s.font_size((content_w / 24.).clamp(18., 22.)));
        let title_line = (title_size * 1.38).ceil();
        let short = f32::from(window.viewport_size().height) <= 544.;
        let can_switch = !self.chat_is_open();
        let full_title = match loc {
            crate::ui_primitives::UiLocale::Zh => format!("要在 {project} 中构建什么？"),
            crate::ui_primitives::UiLocale::En => format!("What should we build in {project}?"),
        };
        let run = window.text_style().to_run(full_title.len());
        let title_width = window
            .text_system()
            .shape_line(full_title.into(), px(title_size), &[run], None)
            .width();
        let inline = f32::from(title_width) + 32. <= content_w;
        let label_size = if inline { title_size } else { f32::from(s.font_size(FS_READ)) };
        let label_line = if inline { title_line } else { f32::from(s.line_height(LH_READ)) };
        let picker = Tactile::ghost("draft-project", s)
            .h(px(label_line + 8.))
            .max_w(px(content_w))
            .px(px(4.))
            .gap(px(4.))
            .text_size(px(label_size))
            .line_height(px(label_line))
            .font_weight(FontWeight::MEDIUM)
            .ink(s.ink, s.ink)
            .aria(format!(
                "{} · {project}",
                loc.pick("切换项目", "Switch project")
            ))
            .child(
                div()
                    .max_w(px((content_w - 38.).max(1.)))
                    .truncate()
                    .child(project),
            )
            .when(can_switch, |button| {
                button.child(pro_icon(ProIcon::ChevronDown, 12., s.muted))
            });
        let project_picker = if can_switch {
            menu_host(
                picker.on_press(cx, |this, _, cx| {
                    this.toggle_menu(Menu::ComposerProject, cx)
                }),
                self.render_composer_project_menu(s, window, cx),
            )
            .into_any_element()
        } else {
            picker.inert().into_any_element()
        };
        let heading = div()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(title_size))
            .line_height(px(title_line))
            .font_weight(FontWeight::NORMAL)
            .text_color(s.ink);
        let heading = if self.pinned_target.is_some() {
            heading.child(loc.pick("讨论选中内容", "Discuss selection"))
        } else if inline {
            heading
                .child(
                    div()
                        .mr(px(2.))
                        .child(loc.pick("要在", "What should we build in")),
                )
                .child(project_picker)
                .child(loc.pick("中构建什么？", "?"))
        } else {
            heading
                .flex_col()
                .gap(px(3.))
                .child(loc.pick("我们要构建什么？", "What should we build?"))
                .child(project_picker)
        };

        let recent = self
            .chat_list
            .iter()
            .filter(|entry| entry.turn_count > 0 && entry.info.workspace == workspace)
            .filter(|entry| !self.settled_chats.contains(&entry.info.id))
            .max_by_key(|entry| entry.last_activity_ms);
        let secondary = if let Some(entry) = recent {
            let id = entry.info.id;
            Tactile::ghost("home-resume", s)
                .tip(entry.title.clone())
                .child(loc.pick("或继续上次的对话", "or resume the last thread"))
                .on_press(cx, move |this, win, cx| this.open_chat(id, win, cx))
        } else {
            Tactile::ghost("home-files", s)
                .child(loc.pick("或浏览工作区文件", "or browse workspace files"))
                .on_press(cx, |this, _, cx| this.open_files_dock_tab(cx))
        };
        let dropzone = self.file_dropzone.clone();
        let slash_popup = self.slash_popup(s, window, cx);
        let browsing_commands = slash_popup.is_some();
        let planning = self.planning_has_panel();
        let composer =
            self.render_composer(pane_w, composer_status, slash_popup, s, window, cx);
        let content = chat_content_lane(pane_w, thread_w, window)
            .flex_none()
            .flex()
            .flex_col()
            .when(!planning, |col| {
                col.child(heading.when(browsing_commands, |title| title.invisible()))
            })
            .when_some(self.planning_topic(), |col, topic| {
                let visible_lines = if short { 2. } else { 6. };
                col.child(
                    div().w_full().flex().justify_end().child(
                        div().max_w(relative(0.86)).px(px(12.)).py(px(7.))
                            .rounded(px(R_CARD)).bg(s.hover).child(
                                div().id("planned-task-scroll").max_h(px(20. * visible_lines))
                                    .overflow_y_scroll()
                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                    .text_size(s.font_size(FS_UI)).line_height(s.line_height(20.))
                                    .text_color(s.ink).child(topic.to_owned())
                            )
                    )
                )
            })
            .when(!short && !planning, |col| {
                col.child(
                    div().when(browsing_commands, |hint| hint.invisible()).mt(px(4.)).flex().justify_center().child(
                        secondary
                            .h(px(CTRL_SM_H))
                            .px(px(8.))
                            .text_size(s.font_size(FS_CONTROL))
                            .ink(s.muted, s.ink),
                    ),
                )
            })
            .child(div().mt(px(if short { 10. } else { 16. })).child(composer))
            .child(pro_fold(
                "kar-start-dropzone-fold",
                self.start_dropzone_open,
                184.,
                0.,
                move || div().w_full().pt(px(8.)).child(dropzone).into_any_element(),
            ));

        div()
            .id("kar-start-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .min_h_full()
                    .py(px(if short { 10. } else { 16. }))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().flex_grow(0.72))
                    .child(content)
                    .child(div().flex_grow(1.)),
            )
    }

    fn render_waiting_for_content(&self, s: &StudioPalette) -> AnyElement {
        let (title, detail) = match &self.access_mode {
            ChatAccessMode::HttpReadOnly { .. } => {
                ("正在等待新内容", "对话一有进展，就会实时出现在这里。")
            }
            ChatAccessMode::ArchivedReadOnly { reason, .. } => {
                ("这个历史对话暂无消息记录", reason.as_str())
            }
            _ => ("这个对话还没有内容", "它正在另一个窗口里进行，内容会同步到这里。"),
        };
        div()
            .w_full()
            .min_h(px(320.))
            .px(px(THREAD_PAD))
            .py(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .child(
                div()
                    .text_size(s.font_size(FS_READ))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(title),
            )
            .child(
                div()
                    .text_size(s.font_size(FS_UI))
                    .line_height(s.line_height(LH_UI))
                    .text_color(s.muted)
                    .child(detail.to_owned()),
            )
            .into_any_element()
    }

    // ── Two-Tier Composer (`AssistantHomeScreen` KUI architecture) ───────────

    fn render_view_only_bar(&self, s: &StudioPalette, cx: &mut Context<Self>) -> AnyElement {
        let locale = self.ui_locale;
        let (icon, text) = match &self.access_mode {
            ChatAccessMode::HttpReadOnly { .. } => (
                ProIcon::Link,
                locale
                    .pick(
                        "正在通过共享链接实时查看对话",
                        "Viewing live updates through a shared link",
                    )
                    .to_owned(),
            ),
            ChatAccessMode::RemoteController { .. } => (
                ProIcon::Eye,
                locale
                    .pick(
                        "已作为观察者与主机配对，可实时查看对话",
                        "Paired as a viewer. Conversation updates appear live.",
                    )
                    .to_owned(),
            ),
            ChatAccessMode::ArchivedReadOnly { reason, .. } => (
                ProIcon::Clock,
                locale
                    .pick(reason.as_str(), "Viewing saved conversation history")
                    .to_owned(),
            ),
            _ => (
                ProIcon::Eye,
                locale
                    .pick(
                        "另一窗口正在控制此对话，此处实时同步",
                        "Another window controls this conversation. Updates appear live.",
                    )
                    .to_owned(),
            ),
        };
        div()
            .w_full()
            .min_h(px(46.))
            .pl(px(16.))
            .pr(px(10.))
            .py(px(10.))
            .rounded(px(R_HERO))
            .bg(s.soft)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .text_size(s.font_size(FS_UI))
            .line_height(s.line_height(LH_UI))
            .text_color(s.muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(pro_icon(icon, ICON_SM, s.muted))
                    .child(div().min_w_0().truncate().child(text)),
            )
            .child(
                if let ChatAccessMode::ArchivedReadOnly {chat_id,..} = self.access_mode
                    && self.projected.info.as_ref().is_some_and(|info| info.workspace.is_dir()) {
                    soft_button("view-only-retry", locale.pick("重新连接", "Reconnect"), s)
                        .on_press(cx, move |this, window, cx| this.open_chat(chat_id, window, cx))
                } else {
                    soft_button("view-only-new-chat", locale.pick("开启新对话", "New thread"), s)
                        .on_press(cx, |this, window, cx| this.start_new_chat(window, cx))
                }
            )
            .into_any_element()
    }

    /// Returns the active Codex-style follow-up prompt suggestion shown as ghost placeholder
    /// inside an empty composer after a completed assistant turn.
    pub(crate) fn active_followup_suggestion(&self, cx: &Context<Self>) -> Option<&str> {
        if !self.prefs.prompt_suggestions_enabled
            || self.turn_in_progress()
            || !self.access_mode.is_writable()
            || self.projected.turns.is_empty()
            || !self.projected.pending_requests.is_empty()
            || !self.queued_prompts.is_empty()
            || self.composer_dictation().is_some()
            || !self.composer_editor.read(cx).value().is_empty()
        {
            return None;
        }
        self.live_prompt_suggestion
            .as_ref()
            .map(|s| s.text.trim())
            .filter(|text| !text.is_empty())
    }

    /// Materialize the muted follow-up suggestion into real editable foreground text inside the
    /// composer (matching Codex's ghost-suggestion accept interaction).
    pub(crate) fn accept_followup_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = self.active_followup_suggestion(cx).map(str::to_owned) else {
            return false;
        };
        self.live_prompt_suggestion = None;
        self.composer_editor.update(cx, |ed, cx| {
            ed.set_value(text, window, cx);
            ed.focus(window, cx);
        });
        cx.notify();
        true
    }

    fn render_composer(
        &self,
        pane_w: f32,
        composer_status: Option<AnyElement>,
        slash_popup: Option<AnyElement>,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let desired_mode = match self.prefs.send_shortcut {
            crate::prefs::SendShortcutMode::Enter => InputMode::InlineMulti,
            crate::prefs::SendShortcutMode::ModEnter => InputMode::Multi,
        };
        if self.composer_editor.read(cx).mode != desired_mode {
            self.composer_editor
                .update(cx, |ed, _| ed.mode = desired_mode);
        }
        let target_composer_fs = f32::from(s.font_size(FS_READ));
        if (self.composer_editor.read(cx).font_size - target_composer_fs).abs() > 0.05 {
            self.composer_editor.update(cx, |editor, _| {
                editor.font_size = target_composer_fs;
            });
        }
        let active_suggestion = self.active_followup_suggestion(cx).map(str::to_owned);
        let desired_placeholder: SharedString = match active_suggestion.as_deref() {
            Some(sugg) => sugg.to_owned().into(),
            None => self.active_composer_placeholder().into(),
        };
        self.composer_editor.update(cx, |editor, _| {
            editor.set_placeholder(desired_placeholder);
        });
        let mut visible_draft = self.composer_editor.read(cx).value().to_owned();
        let has_draft = !visible_draft.trim().is_empty() || !self.pending_attachments.is_empty();
        let dictation = self.composer_dictation();
        let suffix = crate::workbench::speech_suffix(&visible_draft, dictation.unwrap_or_default());
        self.composer_editor.update(cx, |editor, cx| editor.set_dictation_preview(&suffix, cx));
        visible_draft.push_str(&suffix);
        // The Git split can halve the writing width. Measure the same shaped text
        // that GPUI paints so wrapped CJK drafts remain visible while editing.
        let thread_w = self.prefs.chat_width_mode.width_for_pane(pane_w);
        let card_width = (pane_w - 2. * chat_lane_gutter(pane_w, window)).min(thread_w);
        let input_width = (card_width - 26.).max(60.);
        let measure_text = if visible_draft.is_empty() {
            active_suggestion.as_deref().unwrap_or("")
        } else {
            visible_draft.as_str()
        };
        let max_measured_lines = if visible_draft.is_empty() { 4 } else { 10 };
        let lines = if measure_text.is_empty() {
            2
        } else if measure_text.len() > 4096 {
            max_measured_lines
        } else {
            let run = window.text_style().to_run(measure_text.len());
            window
                .text_system()
                .shape_text(
                    measure_text.to_owned().into(),
                    s.font_size(FS_READ),
                    &[run],
                    Some(px(input_width)),
                    Some(max_measured_lines),
                )
                .map(|rows| {
                    rows.iter()
                        .map(|r| r.wrap_boundaries().len() + 1)
                        .sum::<usize>()
                })
                .unwrap_or_else(|_| measure_text.lines().count())
                .clamp(2, max_measured_lines)
        };
        // Keep the transcript and pending requests reachable beside a long draft.
        // The editor scrolls internally once it takes a third of the chat height.
        let window_h = f32::from(window.viewport_size().height);
        let drawer_h = self.bottom_terminal_anim.get(window, cx).min(window_h);
        let editor_line = f32::from(s.font_size(FS_READ)) + 7.75;
        let max_field_h = ((window_h - drawer_h - HEADER_H) / 3.).max(2. * editor_line);
        let field_h = pro_spring_f32(
            "kar-composer-height",
            (lines as f32 * editor_line).min(max_field_h),
            0.16,
            window,
            cx,
        );

        let chat_open = self.chat_is_open();
        let turn_running = self.turn_in_progress();
        let can_send = has_draft
            && dictation.is_none()
            && !self.plan_input_blocked()
            && self.creating_chat.is_none()
            && (!turn_running || chat_open);

        let start = MenuPlacement::AboveStart;
        let end = MenuPlacement::AboveEnd;

        let live_pinned = self.pinned_target.clone();
        let pinned_open = live_pinned.is_some();
        let retained_pinned = window.use_keyed_state(
            "composer-pinned-last-target",
            cx,
            |_, _| None::<crate::types::SelectionTarget>,
        );
        if let Some(ref target) = live_pinned {
            let next = target.clone();
            retained_pinned.update(cx, |slot, _| *slot = Some(next));
        }
        let pinned = live_pinned
            .or_else(|| retained_pinned.read(cx).clone())
            .map(|target| self.render_pinned_chip(target, s, cx));
        let pinned_fold = pro_fold(
            "composer-pinned-fold",
            pinned_open,
            36.,
            0.,
            move || pinned.unwrap_or_else(|| div().into_any_element()),
        );

        let attachments_bar = self.render_attachment_tray(s, window, cx);
        let bg_cmds_bar = self
            .client_reducer
            .background_commands
            .values()
            .any(|cmd| self.projected.turns.iter().any(|t| t.id == cmd.turn_id))
            .then(|| self.render_background_commands_strip(s, cx));
        let queued_bar = self.render_queued_messages_panel(s, window, cx);

        let loc = self.ui_locale;
        let compact_bar = pane_w < 600.;

        let runtime_id = if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            "claude".to_owned()
        } else {
            self.effective_runtime()
        };
        let cur_approval = self.effective_chat_approvals();
        let is_full_auto = crate::prefs::is_approval_allow(cur_approval);
        let is_auto_deny = cur_approval == ApprovalMode::Deny;
        let (perm_icon, perm_icon_col) = approval_icon(cur_approval, s);
        let perm_pill = menu_host(
            Tactile::ghost("cmp-options", s)
                .h(px(CTRL_H))
                .px(px(8.))
                .radius(R_CTRL)
                .gap(px(5.))
                .text_size(s.font_size(FS_CONTROL))
                .when(is_full_auto, |b| {
                    b.fills(s.pro.accent_soft.opacity(0.65), s.pro.accent_soft)
                        .ink(s.pro.accent_info, s.pro.accent_info)
                })
                .when(is_auto_deny, |b| {
                    b.fills(s.pro.amber_soft.opacity(0.65), s.pro.amber_soft)
                        .ink(s.pro.amber_ink, s.pro.amber_ink)
                })
                .when(!is_full_auto && !is_auto_deny, |b| b.ink(s.muted, s.ink))
                .lit(self.open_menu == Some(Menu::ComposerApproval))
                .aria(loc.pick("对话执行权限模式", "Conversation permission mode"))
                .when(self.open_menu != Some(Menu::ComposerApproval), |button| {
                    button.tip(if chat_open {
                        loc.pick("点击随时切换当前对话的权限模式", "Switch permission mode for this conversation")
                    } else {
                        loc.pick("设置新对话的执行权限模式", "Set permission mode for new conversations")
                    })
                })
                .child(pro_icon(perm_icon, 14.5, perm_icon_col))
                .when(
                    card_width >= if self.is_plan_mode_active() { 450. } else { 380. },
                    |b| b.child(loc.approval_label(cur_approval)),
                )
                .child(pro_icon(ProIcon::ChevronDown, 11., s.muted))
                .on_press(cx, |this, _, cx| {
                    this.toggle_menu(Menu::ComposerApproval, cx)
                }),
            self.render_approval_menu(start, s, cx),
        );

        let model = if chat_open {
            self.projected
                .info
                .as_ref()
                .and_then(|i| i.model.as_deref())
        } else {
            self.selected_model.as_deref()
        };
        let add_menu = match self.open_menu {
            Some(Menu::ComposerSkills) => self.render_skills_menu(end, s, cx),
            _ => self.render_add_menu(end, s, cx),
        };

        let ctx_ratio = self.context_ratio();
        let usage = self.projected.context_usage.as_ref();
        let ctx_label = ctx_ratio
            .map(|r| format!("{:.0}%", r * 100.))
            .unwrap_or_else(|| loc.pick("上下文", "Context").into());
        let mut context_rows = Vec::new();
        let active_rt_id = self.active_or_selected_runtime_id().to_owned();
        let active_model_str = self
            .projected
            .info
            .as_ref()
            .filter(|info| Some(info.id) == self.current_chat_id())
            .and_then(|i| i.model.as_deref())
            .or(self.selected_model.as_deref())
            .map(str::to_owned);
        if self.open_menu == Some(Menu::ContextUsage) {
            if let Some(info) = self
                .projected
                .info
                .as_ref()
                .filter(|info| Some(info.id) == self.current_chat_id())
            {
                let model_title = info
                    .model
                    .as_deref()
                    .map(context_usage::short_model_display)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| runtime_display_name(&info.runtime));
                let mut sub_parts = Vec::new();
                if !crate::aster::is_aster(&info.runtime) {
                    sub_parts.push(runtime_display_name(&info.runtime));
                }
                if let Some(level) = info.settings.effort.as_deref() {
                    sub_parts.push(effort_label(level, loc).to_owned());
                }
                let id_full = info.id.to_string();
                let id_short = id_full.get(..8).unwrap_or(&id_full).to_owned();
                let header = div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(s.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(model_title),
                            )
                            .when(!sub_parts.is_empty(), |col| {
                                col.child(
                                    div()
                                        .truncate()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(sub_parts.join(" · ")),
                                )
                            }),
                    )
                    .child(
                        Tactile::ghost("copy-session-id", s)
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(22.))
                            .px(px(6.))
                            .radius(R_SM)
                            .gap(px(4.))
                            .tip(loc.pick("复制会话 ID", "Copy chat ID"))
                            .child(pro_icon(ProIcon::Copy, 11., s.muted))
                            .child(
                                div()
                                    .font_family(mono_font(cx))
                                    .font_features(tnum_features())
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child(id_short),
                            )
                            .on_press(cx, move |this, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(id_full.clone()));
                                this.close_menu(cx);
                                this.notify_toast(loc.pick("已复制会话 ID", "Chat ID copied"), cx);
                            }),
                    );
                context_rows.push(header.into_any_element());
                context_rows.push(menu_divider(s).into_any_element());
            }
            context_rows.push(
                context_usage::inspector(usage, self.projected.manual_compaction.as_ref(), loc, s)
                    .into_any_element(),
            );
            context_rows.push(menu_divider(s).into_any_element());
            let quota_state = self
                .providers
                .iter()
                .find(|p| p.id == active_rt_id)
                .map(|p| p.quota_state.clone())
                .unwrap_or(crate::types::ProviderQuotaState::Unknown);
            let supports_quota = matches!(
                active_rt_id.as_str(),
                "codex" | "claude" | "grok" | "antigravity" | "factory" | "kimi"
            );
            let refresh_btn = supports_quota.then(|| {
                Tactile::ghost("refresh-model-quota", s)
                    .flex_none()
                    .size(px(20.))
                    .justify_center()
                    .radius(R_SM)
                    .tip(loc.pick("刷新剩余用量", "Refresh quota"))
                    .child(pro_icon(ProIcon::Refresh, 11.5, s.muted))
                    .on_press(cx, |this, _, cx| {
                        this.refresh_active_provider_quota_if_stale(true, cx);
                    })
                    .into_any_element()
            });
            context_rows.push(
                context_usage::quota_section(
                    &quota_state,
                    active_model_str.as_deref(),
                    refresh_btn,
                    loc,
                    s,
                )
                .into_any_element(),
            );
        }
        if self.projected.can_compact
            && !turn_running
            && matches!(self.access_mode, ChatAccessMode::WriteController { .. })
        {
            context_rows.push(menu_divider(s).into_any_element());
            context_rows.push(
                menu_icon_item(
                    "compact-context",
                    ProIcon::Sparkles,
                    loc.pick("压缩上下文", "Compact context"),
                    s,
                )
                .on_press(cx, |this, _, cx| {
                    this.close_menu(cx);
                    this.bridge.send(KarCommand::CompactChat);
                })
                .into_any_element(),
            );
        }
        let show_ctx = usage.is_some()
            || self.projected.can_compact
            || self.open_menu == Some(Menu::ContextUsage);
        let show_ctx_label = card_width >= 430. || ctx_ratio.is_none();
        let ctx_control = show_ctx.then(|| {
            menu_host(
                Tactile::ghost("cmp-context-inspector-btn", s)
                    .flex_none()
                    .h(px(CTRL_H))
                    .px(px(if show_ctx_label { 7. } else { 6. }))
                    .gap(px(5.))
                    .lit(self.open_menu == Some(Menu::ContextUsage))
                    .aria(loc.pick("上下文与模型剩余用量", "Context & model quota"))
                    .when(self.open_menu != Some(Menu::ContextUsage), |button| {
                        button.tip(format!(
                            "{} · {ctx_label}",
                            loc.pick("上下文与模型剩余用量", "Context & model quota")
                        ))
                    })
                    .font_features(tnum_features())
                    .text_size(s.font_size(FS_CONTROL))
                    .ink(s.muted, s.ink)
                    .when_some(ctx_ratio, |row, r| {
                        row.child(pro_progress_ring(r, 13., 2., s.ink, s.line_strong))
                    })
                    .when(show_ctx_label, |row| row.child(ctx_label))
                    .on_press(cx, |this, _, cx| {
                        let opening = this.open_menu != Some(Menu::ContextUsage);
                        this.toggle_menu(Menu::ContextUsage, cx);
                        if opening {
                            this.refresh_active_provider_quota_if_stale(false, cx);
                        }
                    }),
                self.render_menu(Menu::ContextUsage, start, 264., context_rows, s, cx),
            )
        });

        let can_switch_perm = self.access_mode.is_writable()
            || matches!(self.access_mode, ChatAccessMode::NoneSelected);
        let plan_active = self.is_plan_mode_active();
        let plan_switching = self.aster_switching();
        let plan_control: Option<AnyElement> = if plan_active || plan_switching {
            let amber = crate::ui_primitives::grok_amber(s.dark);
            let amber_bg = if s.dark {
                amber.opacity(0.20)
            } else {
                amber.opacity(0.11)
            };
            let amber_bg_hover = crate::ui_primitives::grok_amber_bg_hover(s.dark);
            let can_exit = !plan_switching && !self.turn_in_progress() && self.can_toggle_plan_mode();
            let pill_label = if plan_switching {
                loc.pick("切换中…", "Switching…")
            } else {
                loc.pick("计划", "Plan")
            };
            Some(
                div()
                    .id("cmp-plan-pill")
                    .h(px(28.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .rounded_full()
                    .bg(amber_bg)
                    .when(!s.dark, |d| d.border_1().border_color(amber.opacity(0.16)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.5))
                    .tooltip(move |win, cx| {
                        Tooltip::new(loc.pick(
                            "计划模式已开启 · 先规划再实施（⇧⇥ 切换）",
                            "Plan mode active · Plan before editing (⇧⇥ to toggle)",
                        ))
                        .build(win, cx)
                    })
                    .child(crate::ui_primitives::render_plan_todo_icon(14.5, amber))
                    .child(
                        div()
                            .text_size(s.font_size(FS_CONTROL))
                            .line_height(s.line_height(LH_CONTROL))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(amber)
                            .child(pill_label),
                    )
                    .child(
                        Tactile::ghost("cmp-plan-exit", s)
                            .size(px(20.))
                            .radius(R_PILL)
                            .flex_none()
                            .justify_center()
                            .fills(transparent_black(), amber_bg_hover)
                            .disabled(!can_exit)
                            .aria(loc.pick("退出计划模式", "Exit plan mode"))
                            .tip(loc.pick("退出计划模式  ⇧⇥", "Exit plan mode  ⇧⇥"))
                            .child(pro_icon(ProIcon::Close, 11.5, amber.opacity(0.68)))
                            .on_press(cx, |this, win, cx| {
                                this.toggle_plan_mode(win, cx);
                            }),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        let left = if self.active_voice_rec.is_some() {
            self.render_recording_controls(card_width, s, window, cx)
        } else if dictation.is_some() {
            div().flex_none().flex().items_center().gap(px(4.)).px(px(6.))
                .text_size(s.font_size(FS_META)).text_color(s.muted)
                .child(loc.pick("正在整理听写…", "Finishing dictation…"))
                .child(icon_button_sm("cmp-discard-transcription", ProIcon::Close,
                    loc.pick("放弃这次听写", "Discard dictation"), s)
                    .on_press(cx, |this, window, cx| {
                        this.discard_voice_dictation(cx);
                        this.composer_editor.read(cx).focus.clone().focus(window, cx);
                    }))
        } else {
            div()
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(if card_width < 400. { 2. } else { 4. }))
                .child(
                    Tactile::ghost("cmp-add", s)
                        .flex_none()
                        .size(px(CTRL_H))
                        .justify_center()
                        .tip(loc.pick("添加文件或图片附件", "Attach files or images"))
                        .child(pro_icon(ProIcon::Paperclip, 16., s.muted))
                        .on_press(cx, |this, win, cx| this.pick_attachments(win, cx)),
                )
                .child(
                    icon_button(
                        "cmp-voice-mic",
                        ProIcon::Mic,
                        loc.pick("语音听写  ⇧⌘V", "Dictate  ⇧⌘V"),
                        s,
                    )
                    .flex_none()
                    .on_press(cx, |this, win, cx| {
                        this.toggle_voice_dictation(win, cx);
                        this.composer_editor.read(cx).focus.clone().focus(win, cx);
                    }),
                )
                .when_some(plan_control, |d, p| d.child(p))
                .when(can_switch_perm, |d| d.child(perm_pill))
                .when_some(ctx_control, |d, c| d.child(c))
        };

        let effort_word = if chat_open {
            self.projected
                .info
                .as_ref()
                .and_then(|info| info.settings.effort.as_deref())
        } else {
            self.selected_effort()
        };
        let catalogue = self.providers.iter().find(|provider| provider.id == runtime_id);
        let display_agent = if matches!(self.access_mode, ChatAccessMode::DemoShowcase) {
            "Claude Opus 4.6".to_owned()
        } else if let Some(id) = model {
            catalogue
                .and_then(|p| p.models.iter().find(|entry| entry.id == id))
                .map_or_else(|| id.to_owned(), |entry| entry.label.clone())
        } else {
            catalogue
                .filter(|_| !chat_open)
                .and_then(|p| p.models.iter().find(|entry| entry.is_default))
                .map_or_else(
                    || {
                        if crate::aster::is_aster(&runtime_id) {
                            if chat_open {
                                loc.pick("默认模型", "Default model").to_owned()
                            } else {
                                loc.pick("选择模型", "Select model").to_owned()
                            }
                        } else {
                            runtime_display_name(&runtime_id)
                        }
                    },
                    |entry| entry.label.clone(),
                )
        };
        let agent_button = Tactile::ghost("cmp-agent", s)
            .min_w_0()
            .max_w_full()
            .h(px(CTRL_H))
            .px(px(if card_width < 380. { 6. } else { 8. }))
            .radius(R_CTRL)
            .gap(px(if card_width < 380. { 4. } else { 6. }))
            .text_size(s.font_size(FS_CONTROL))
            .child(render_runtime_mark(&runtime_id, 16., s, cx))
            .aria(display_agent.clone())
            .when(card_width >= 360., |b| b.child(
                div()
                    .min_w_0()
                    .max_w(px(if card_width < 440. { 96. } else { 240. }))
                    .truncate()
                    .text_color(s.text)
                    .child(display_agent),
            ))
            .when_some(effort_word.filter(|_| !compact_bar), |b, level| {
                b.child(div().flex_none().whitespace_nowrap().text_color(s.muted).child(effort_label(level, loc).to_owned()))
            });

        let agent_control = if chat_open || matches!(self.access_mode, ChatAccessMode::DemoShowcase)
        {
            agent_button
                .inert()
                .tip(loc.pick("当前对话使用的智能体与推理档位", "Active model & effort"))
                .into_any_element()
        } else {
            menu_host(
                agent_button
                    .child(pro_icon(ProIcon::ChevronDown, 12., s.muted))
                    .lit(self.open_menu == Some(Menu::ComposerAgent))
                    .on_press(cx, |this, _, cx| this.toggle_menu(Menu::ComposerAgent, cx)),
                if self.open_menu == Some(Menu::ComposerEffort) {
                    self.render_effort_menu(Menu::ComposerEffort, end, s, cx)
                } else {
                    self.render_agent_menu(s, window, cx)
                },
            )
            .flex_shrink(1.)
            .min_w_0()
            .into_any_element()
        };

        let action_disc = |id| {
            Tactile::ghost(id, s)
                .size(px(CTRL_H))
                .face_inset(1.5)
                .radius(R_PILL)
                .flex_none()
                .justify_center()
        };
        let primary_action: AnyElement = if turn_running && !has_draft {
            action_disc("cmp-stop")
                .fills(s.pro.red, s.pro.red_ink)
                .tip(loc.pick("停止当前执行", "Stop generation"))
                .child(div().size(px(9.)).rounded(px(R_XS)).bg(s.on_brand_action))
                .on_press(cx, |this, _, _| this.bridge.send(KarCommand::AbortTurn))
                .into_any_element()
        } else {
            action_disc("cmp-send")
                .fills(s.brand_action, s.brand_action)
                .lit_fill(s.brand_action)
                .lit(can_send)
                .disabled(!can_send)
                .tip(if turn_running {
                    match self.prefs.follow_up_mode {
                        crate::prefs::FollowUpMode::Queue => {
                            loc.pick("加入排队，待当前轮完成后自动发送", "Queue follow-up after active turn")
                        }
                        crate::prefs::FollowUpMode::Steer => {
                            loc.pick("实时汇入当前轮引导智能体", "Steer active turn immediately")
                        }
                    }
                } else {
                    match self.prefs.send_shortcut {
                        crate::prefs::SendShortcutMode::Enter => loc.pick("发送  ↵", "Send  ↵"),
                        crate::prefs::SendShortcutMode::ModEnter => loc.pick("发送  ⌘↵", "Send  ⌘↵"),
                    }
                })
                .child(pro_icon(ProIcon::ArrowUp, 15., s.on_brand_action))
                .on_press(cx, |this, window, cx| {
                    this.submit_composer_prompt(window, cx)
                })
                .into_any_element()
        };

        let right = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(5.))
            .child(agent_control)
            .child(menu_host(
                icon_button(
                    "cmp-more",
                    ProIcon::MoreHorizontal,
                    loc.pick("更多输入选项", "More composer controls"),
                    s,
                )
                .lit(matches!(
                    self.open_menu,
                    Some(Menu::ComposerAdd | Menu::ComposerSkills)
                ))
                .on_press(cx, |this, _, cx| this.toggle_menu(Menu::ComposerAdd, cx)),
                add_menu,
            ))
            .child(primary_action);

        let editor_focus = self.composer_editor.read(cx).focus.clone();
        let editor_focused = editor_focus.is_focused(window);
        let composer_drop_ring = s.pro.accent_info;
        let active_file_drag = cx
            .has_active_drag()
            .then_some(self.chat_file_drag_over.as_deref())
            .flatten();
        let drag_overlay_open = active_file_drag.is_some();
        let drag_label: SharedString = match active_file_drag {
            Some([single]) => {
                let name = single
                    .file_name()
                    .unwrap_or(single.as_os_str())
                    .to_string_lossy();
                match loc {
                    UiLocale::Zh => format!("松开以添加 {name}").into(),
                    UiLocale::En => format!("Drop to attach {name}").into(),
                }
            }
            Some(many) if many.len() > 1 => match loc {
                UiLocale::Zh => format!("松开以添加 {} 个文件", many.len()).into(),
                UiLocale::En => format!("Drop {} files to attach", many.len()).into(),
            },
            _ => loc
                .pick("松开以添加文件到对话", "Drop files to attach")
                .into(),
        };
        let drag_palette = *s;
        let drag_overlay = pro_presence(
            "composer-file-drop-overlay",
            drag_overlay_open,
            0.14,
            0.10,
            move |amount| {
                let bg = if drag_palette.dark {
                    drag_palette.card.blend(drag_palette.pro.accent_info.opacity(0.10))
                } else {
                    drag_palette.card.blend(drag_palette.pro.accent_info.opacity(0.06))
                };
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(12.))
                    .bg(bg.opacity(0.94 * amount))
                    .border_2()
                    .border_color(drag_palette.pro.accent_info.opacity(0.72 * amount))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .opacity(amount)
                    .child(
                        div()
                            .mt(px(4. * (1. - amount)))
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(R_PILL))
                            .bg(drag_palette.pro.accent_soft.opacity(0.9))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(pro_icon(ProIcon::Upload, 15., drag_palette.pro.accent_info))
                            .child(
                                div()
                                    .max_w(px(280.))
                                    .truncate()
                                    .text_size(drag_palette.font_size(FS_CONTROL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(drag_palette.ink)
                                    .child(drag_label.clone()),
                            ),
                    )
                    .into_any_element()
            },
        );
        let write_card = crate::ui_primitives::frosted_composer(s)
            .id("kar-composer-drop-zone")
            .relative()
            .when(editor_focused && !drag_overlay_open, |card| {
                card.border_color(s.ink.opacity(0.24))
            })
            .when(drag_overlay_open, |card| {
                card.border_color(composer_drop_ring.opacity(0.72))
            })
            .drag_over::<ExternalPaths>(move |card, _, _, _| {
                card.border_color(composer_drop_ring)
                    .bg(composer_drop_ring.opacity(0.06))
            })
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
                if ev.bounds.contains(&ev.event.position) {
                    let paths = ev.drag(cx).paths().to_vec();
                    if this.chat_file_drag_over.as_ref() != Some(&paths) {
                        this.chat_file_drag_over = Some(paths);
                        cx.notify();
                    }
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.chat_file_drag_over = None;
                this.handle_dropped_paths(paths.paths(), window, cx);
                cx.stop_propagation();
            }))
            .w_full()
            .pt(px(11.))
            .pb(px(6.))
            .flex()
            .flex_col()
            .child(pinned_fold)
            .child(attachments_bar)
            .child(
                div()
                    .w_full()
                    .h(px(field_h))
                    .px(px(12.))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        gpui_kit::component::GlobalState::suppress_text_selection(cx);
                        editor_focus.focus(window, cx);
                    })
                    .child(self.composer_editor.clone()),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .mt(px(6.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(5.))
                    .child(left)
                    .child(right),
            )
            .child(drag_overlay);

        let is_draft = !chat_open && !matches!(self.access_mode, ChatAccessMode::DemoShowcase);
        div()
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when_some(bg_cmds_bar, |d, b| d.child(b))
            .when_some(queued_bar, |d, q| d.child(q))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, win, cx| {
                let editor = this.composer_editor.read(cx);
                let mods = ev.keystroke.modifiers;
                if ev.keystroke.key == "tab"
                    && mods.shift
                    && !mods.platform
                    && !mods.control
                    && !mods.alt
                    && this.composer_dictation().is_none()
                    && editor.focus_handle(cx).is_focused(win)
                    && !editor.is_composing()
                    && this.can_toggle_plan_mode()
                {
                    this.toggle_plan_mode(win, cx);
                    win.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if matches!(ev.keystroke.key.as_str(), "enter" | "tab")
                    && !mods.shift
                    && !mods.platform
                    && !mods.control
                    && !mods.alt
                    && !this.is_slash_picker_open(cx)
                    && editor.focus_handle(cx).is_focused(win)
                    && !editor.is_composing()
                    && this.accept_followup_suggestion(win, cx)
                {
                    win.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                this.navigate_slash_picker(ev, win, cx);
            }))
            .children(composer_status)
            .children(self.render_planning_panel(pane_w, window, s, cx))
            .children(self.render_aster_plan_ready_card(s, window, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(write_card)
                    .children(slash_popup),
            )
            .when(is_draft, |d| {
                let wt = self.new_chat_use_worktree;
                let local_label = loc.pick("当前工作目录", "Current checkout");
                let tree_label = loc.pick("独立分支副本", "Isolated worktree");
                let mode_label = if wt { tree_label } else { local_label };
                let mode_button = Tactile::ghost("cmp-worktree-mode", s)
                    .h(px(CTRL_SM_H))
                    .px(px(8.))
                    .radius(R_SM)
                    .gap(px(6.))
                    .text_size(s.font_size(FS_META))
                    .ink(s.muted, s.ink)
                    .aria(mode_label)
                    .child(render_folder_icon(13.5, s.muted))
                    .child(mode_label);
                let mode = if self.git_snapshot.is_repo || wt {
                    let choices = [local_label, tree_label]
                        .into_iter()
                        .enumerate()
                        .map(|(index, label)| {
                            let worktree = index == 1;
                            menu_item(("cmp-workspace-mode", index), None, label, s)
                                .when(worktree == wt, |b| b.child(menu_check(s)))
                                .on_press(cx, move |this, _, cx| {
                                    this.set_new_chat_worktree(worktree, cx);
                                    this.close_menu(cx);
                                })
                                .into_any_element()
                        })
                        .collect();
                    menu_host(
                        mode_button
                            .lit(self.open_menu == Some(Menu::ComposerWorkspaceMode))
                            .on_press(cx, |this, _, cx| {
                                this.toggle_menu(Menu::ComposerWorkspaceMode, cx)
                            }),
                        self.render_menu(Menu::ComposerWorkspaceMode, start, 196., choices, s, cx),
                    )
                    .into_any_element()
                } else {
                    mode_button.inert().into_any_element()
                };
                d.child(
                    div()
                        .w_full()
                        .pt(px(8.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(s.font_size(FS_META))
                        .child(mode)
                        .child(div().flex_1())
                        .when(self.git_snapshot.is_repo && pane_w >= 400., |row| {
                            let branch = self
                                .git_snapshot
                                .current_branch
                                .as_deref()
                                .unwrap_or("HEAD");
                            let trigger = Tactile::ghost("draft-branch", s)
                                .h(px(CTRL_SM_H))
                                .px(px(8.))
                                .radius(R_SM)
                                .gap(px(5.))
                                .text_size(s.font_size(FS_META))
                                .ink(s.muted, s.ink)
                                .child(render_git_branch_icon(13.5, s.muted))
                                .child(
                                    div()
                                        .max_w(px((pane_w * 0.24).clamp(60., 200.)))
                                        .truncate()
                                        .child(branch.to_owned()),
                                );
                            if self.layout_mode == WorkspaceLayoutMode::ChatFocus {
                                row.child(menu_host(
                                    trigger
                                        .tip(loc.pick("切换分支", "Switch branch"))
                                        .lit(self.open_menu == Some(Menu::ComposerBranch))
                                        .on_press(cx, |this, _, cx| {
                                            this.toggle_menu(Menu::ComposerBranch, cx)
                                        }),
                                    self.render_git_branch_menu(
                                        Menu::ComposerBranch,
                                        &self.git_snapshot,
                                        branch,
                                        end,
                                        s,
                                        cx,
                                    ),
                                ))
                            } else {
                                row.child(
                                    trigger
                                        .tip(loc.pick(
                                            "在 Git 面板查看分支",
                                            "View branch in Git panel",
                                        ))
                                        .on_press(cx, |this, _, cx| {
                                            this.open_git_workbench_tab(cx)
                                        }),
                                )
                            }
                        }),
                )
            })
    }

    fn render_composer_project_menu(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let open = self.open_menu == Some(Menu::ComposerProject);
        let nav = window.use_keyed_state("home-project-navigation", cx, |_, cx| HomeProjectMenu {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            cursor: 0,
            open: false,
            focus_on_mount: false,
        });
        let was_open = nav.read(cx).open;
        if !open && !was_open {
            return self.render_menu(
                Menu::ComposerProject,
                MenuPlacement::BelowStart,
                232.,
                Vec::new(),
                s,
                cx,
            );
        }
        let cur_norm = self.cached_canonical_path(&self.config.workspace_dir);
        let current = self.project_registry.projects.iter().position(|project| {
            self.cached_canonical_path(&project.root_path) == cur_norm
        });
        let count = self.project_registry.projects.len();
        if was_open != open {
            nav.update(cx, |state, cx| {
                state.open = open;
                if open {
                    state.focus_on_mount = true;
                    state.cursor = current.unwrap_or(0);
                    state.reveal(count);
                } else if state.focus.contains_focused(window, cx) {
                    self.composer_editor
                        .read(cx)
                        .focus
                        .clone()
                        .focus(window, cx);
                }
            });
        }
        let cursor = nav.read(cx).cursor.min(count);
        let caption = menu_caption(loc.pick("切换活跃项目", "Switch project"), s)
            .pt(px(4.))
            .line_height(s.line_height(LH_META));
        let mut rows = vec![caption.into_any_element()];

        for (ix, proj) in self.project_registry.projects.iter().enumerate() {
            rows.push(
                menu_item(
                    ("cmp-proj-item", ix),
                    Some(render_folder_icon(15., s.text)),
                    crate::studio_hub::project_display_name(&proj.name).to_owned(),
                    s,
                )
                .lit(ix == cursor)
                .when(Some(ix) == current, |r| r.child(menu_check(s)))
                .on_press(cx, move |this, win, cx| {
                    this.choose_home_project(ix, current, win, cx)
                })
                .into_any_element(),
            );
        }

        rows.push(menu_divider(s).into_any_element());
        rows.push(
            menu_icon_item(
                "cmp-proj-pick",
                ProIcon::Plus,
                loc.pick("添加并选择其他文件夹…", "Choose another folder…"),
                s,
            )
            .lit(cursor == count)
            .on_press(cx, move |this, win, cx| {
                this.choose_home_project(count, current, win, cx)
            })
            .into_any_element(),
        );

        let mounted = nav.clone();
        let forward = nav.clone();
        let backward = nav.clone();
        let list = div()
            .id("home-project-options")
            .key_context(HOME_PROJECT_KEY_CONTEXT)
            .track_focus(&nav.read(cx).focus)
            .track_scroll(&nav.read(cx).scroll)
            .max_h(px(
                (f32::from(window.viewport_size().height) - 48.).clamp(36., 306.)
            ))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .children(rows)
            .on_action(cx.listener(move |_, _: &NextHomeProject, _, cx| {
                forward.update(cx, |state, _| state.advance(1, count));
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(move |_, _: &PreviousHomeProject, _, cx| {
                backward.update(cx, |state, _| state.advance(count, count));
                cx.stop_propagation();
                cx.notify();
            }))
            .when(open, |list| {
                list.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, win, cx| {
                            if mounted.read(cx).focus_on_mount {
                                mounted.update(cx, |state, _| state.focus_on_mount = false);
                                win.defer(cx, move |win, cx| {
                                    let state = mounted.read(cx);
                                    if state.open {
                                        state.focus.clone().focus(win, cx);
                                    }
                                });
                            }
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, win, cx| {
                if this.open_menu != Some(Menu::ComposerProject) {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                let index = nav.read(cx).cursor.min(count);
                let next = match key {
                    "home" => 0,
                    "end" => count,
                    "enter" | "space" => {
                        this.choose_home_project(index, current, win, cx);
                        win.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    _ => return,
                };
                nav.update(cx, |state, _| {
                    state.cursor = next;
                    state.reveal(count);
                });
                win.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }));
        self.render_menu(
            Menu::ComposerProject,
            MenuPlacement::BelowStart,
            232.,
            vec![list.into_any_element()],
            s,
            cx,
        )
    }

    fn choose_home_project(
        &mut self,
        index: usize,
        current: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.composer_editor
            .read(cx)
            .focus
            .clone()
            .focus(window, cx);
        if let Some(project) = self.project_registry.projects.get(index) {
            if Some(index) != current {
                self.select_project_and_new_chat(project.root_path.clone(), window, cx);
            }
        } else {
            self.pick_workspace(window, cx);
        }
        cx.notify();
    }

    fn render_background_commands_strip(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now_ms = crate::remote_link::now_epoch_ms();
        let mut col = div()
            .w_full()
            .px(px(6.))
            .py(px(4.))
            .flex()
            .flex_col()
            .gap(px(4.));
        for (ix, bg) in self
            .client_reducer
            .background_commands
            .values()
            .filter(|cmd| self.projected.turns.iter().any(|t| t.id == cmd.turn_id))
            .enumerate()
        {
            let cid = bg.tool_id.clone();
            let cid_dismiss = bg.tool_id.clone();
            let elapsed_secs = now_ms.saturating_sub(bg.started_ms) / 1000;
            let follow_up = bg.follow_up_requested;
            let finished = bg.completed;
            let badge_txt = if finished {
                "后台已完成".to_owned()
            } else {
                format!("后台跟踪 · {elapsed_secs}s")
            };
            col = col.child(
                div()
                    .h(px(ROW_H))
                    .pl(px(10.))
                    .pr(px(6.))
                    .rounded(px(R_CTRL))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(render_bg_layers_icon(
                                ICON_SM,
                                if finished {
                                    s.pro.green
                                } else {
                                    s.pro.accent_info
                                },
                            ))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(R_PILL))
                                    .bg(if finished {
                                        s.pro.green_soft
                                    } else {
                                        s.pro.accent_soft
                                    })
                                    .font_features(tnum_features())
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if finished {
                                        s.pro.green_ink
                                    } else {
                                        s.pro.accent_info
                                    })
                                    .child(badge_txt),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font(cx))
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.ink)
                                    .child(bg.command_summary.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                soft_button_sm(
                                    ("bg-cmd-followup", ix),
                                    if follow_up {
                                        "结束汇报：开"
                                    } else {
                                        "结束汇报：关"
                                    },
                                    s,
                                )
                                .lit(follow_up)
                                .on_press(cx, move |this, _, cx| {
                                    if let Some(cmd) =
                                        this.client_reducer.background_commands.get_mut(&cid)
                                    {
                                        cmd.follow_up_requested = !cmd.follow_up_requested;
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                icon_button_sm(
                                    ("bg-cmd-dismiss", ix),
                                    ProIcon::Close,
                                    self.ui_locale.pick("收起后台命令条", "Dismiss background command"),
                                    s,
                                )
                                .on_press(cx, move |this, _, cx| {
                                    this.client_reducer.background_commands.remove(&cid_dismiss);
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        }
        col.into_any_element()
    }

    /// Antigravity-style Queued Messages card docked above the composer while an agent is working.
    fn render_queued_messages_panel(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const SVG_PENCIL_EDIT: &str = concat!(
            r##"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
            r##"<path d="m15 5 4 4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
        );

        let local_items: Vec<&QueuedPrompt> = if self.creating_chat.is_none() {
            self.queued_prompts.iter().collect()
        } else {
            Vec::new()
        };
        let backend_items = &self.projected.queued_inputs;
        let total_count = local_items.len() + backend_items.len();
        if total_count == 0 {
            return None;
        }

        let loc = self.ui_locale;
        let expanded = self.queued_messages_expanded;
        let can_steer = self.projected.can_steer;
        let only_backend_steering = local_items.is_empty() && can_steer && !self.access_mode.is_remote_paired();
        let subtitle = if only_backend_steering {
            loc.pick("正在汇入当前任务", "Steering active turn")
        } else {
            loc.pick("智能体完成后自动发送", "Sends after agent finishes working")
        };

        let preview_lines = |raw: &str, attach_count: usize| -> (String, Option<String>) {
            let cleaned = strip_selection_envelope(raw).trim();
            let lines: Vec<&str> = cleaned
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            match lines.as_slice() {
                [] => {
                    let fallback = match loc {
                        UiLocale::Zh if attach_count > 0 => format!("已附带 {attach_count} 个文件"),
                        UiLocale::En if attach_count == 1 => "1 attachment".to_owned(),
                        UiLocale::En if attach_count > 1 => format!("{attach_count} attachments"),
                        UiLocale::Zh => "排队消息".to_owned(),
                        UiLocale::En => "Queued message".to_owned(),
                    };
                    (fallback, None)
                }
                [first] => ((*first).to_owned(), None),
                [first, second] => ((*first).to_owned(), Some((*second).to_owned())),
                [first, second, ..] => ((*first).to_owned(), Some(format!("{second}…"))),
            }
        };

        let mut rows: Vec<AnyElement> = Vec::with_capacity(total_count);
        let mut estimated_h = 0.0f32;

        for (ix, item) in local_items.iter().enumerate() {
            let item_id = item.id;
            let (line1, line2) = preview_lines(&item.text, item.attachments.len());
            let has_second_line = line2.is_some();
            estimated_h += if has_second_line { 52. } else { 42. };

            let thumbs = (!item.attachments.is_empty()).then(|| {
                let mut strip = div().flex_none().flex().items_center().gap(px(4.));
                let shown = item.attachments.len().min(3);
                for path in item.attachments.iter().take(shown) {
                    let tile = if composer_controls::is_image_attachment(path) {
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .bg(s.soft)
                            .border_1()
                            .border_color(s.line_soft)
                            .child(img(path.clone()).size_full().object_fit(ObjectFit::Cover))
                    } else {
                        let icon_el: AnyElement = if let Some(kind) = OfficeKind::for_path(path) {
                            render_office_chip(kind, s).into_any_element()
                        } else if composer_controls::is_code_attachment(path) {
                            pro_icon(ProIcon::Code, 13., s.pro.accent_info).into_any_element()
                        } else {
                            pro_icon(ProIcon::PageDoc, 13., s.muted).into_any_element()
                        };
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(s.soft)
                            .border_1()
                            .border_color(s.line_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el)
                    };
                    strip = strip.child(tile);
                }
                if item.attachments.len() > shown {
                    strip = strip.child(
                        div()
                            .h(px(28.))
                            .px(px(6.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(s.soft)
                            .border_1()
                            .border_color(s.line_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.muted)
                            .child(format!("+{}", item.attachments.len() - shown)),
                    );
                }
                strip
            });

            let send_now_btn = icon_button_sm(
                ("queued-send-now", ix),
                ProIcon::ArrowRight,
                loc.pick("立即发送", "Send now"),
                s,
            )
            .on_press(cx, move |this, _, cx| {
                this.send_queued_prompt_now(item_id, cx);
            });

            let edit_btn = Tactile::ghost(("queued-edit", ix), s)
                .size(px(CTRL_SM_H))
                .flex_none()
                .radius(R_CTRL)
                .justify_center()
                .ink(s.muted, s.ink)
                .aria(loc.pick("编辑消息", "Edit message"))
                .tip(loc.pick("取回到输入框编辑", "Edit in composer"))
                .child(pro_symbol("0 0 24 24", SVG_PENCIL_EDIT, ICON_XS, s.muted))
                .on_press(cx, move |this, window, cx| {
                    this.edit_queued_prompt(item_id, window, cx);
                });

            let delete_btn = icon_button_sm(
                ("queued-remove", ix),
                ProIcon::Trash,
                loc.pick("删除此条排队消息", "Remove queued message"),
                s,
            )
            .ink(s.muted, s.pro.red_ink)
            .on_press(cx, move |this, _, cx| {
                this.remove_queued_prompt(item_id, cx);
            });

            rows.push(
                arrive(
                    div()
                        .w_full()
                        .px(px(12.))
                        .py(px(7.))
                        .when(ix > 0, |d| d.border_t_1().border_color(s.line_soft.opacity(0.6)))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .when_some(thumbs, |row, t| row.child(t))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .text_color(s.ink)
                                        .child(line1),
                                )
                                .when_some(line2, |col, second| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .text_color(s.ink.opacity(0.86))
                                            .child(second),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(send_now_btn)
                                .child(edit_btn)
                                .child(delete_btn),
                        ),
                    (ElementId::Uuid(item_id), "queued-local-row"),
                    0,
                    4.,
                    cx,
                ),
            );
        }

        let edit_backend_tip = if self.access_mode.is_remote_paired() {
            loc.pick("复制到草稿（原消息保留在主机队列中）", "Copy to draft (remains queued on host)")
        } else {
            loc.pick("取回到输入框继续修改", "Return to composer to edit")
        };

        for (ix, item) in backend_items.iter().enumerate() {
            let input_id = item.id;
            let (line1, line2) = preview_lines(&item.text, 0);
            let has_second_line = line2.is_some();
            estimated_h += if has_second_line { 52. } else { 42. };
            let can_withdraw =
                self.access_mode.is_writable() && item.status == kar::chat::InputStatus::Pending;
            let row_ix = local_items.len() + ix;

            let status_badge = if self.access_mode.is_remote_paired()
                && item.status == kar::chat::InputStatus::Sending
            {
                Some(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(R_PILL))
                        .bg(s.pro.accent_soft)
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.accent_info)
                        .child(loc.pick("发送中", "Sending")),
                )
            } else if can_steer && !self.access_mode.is_remote_paired() {
                Some(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(R_PILL))
                        .bg(s.pro.accent_soft)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.accent_info)
                        .child(render_steer_merge_icon(11., s.pro.accent_info))
                        .child(loc.pick("汇入", "Steer")),
                )
            } else {
                None
            };

            let edit_btn = Tactile::ghost(("queued-backend-edit", ix), s)
                .size(px(CTRL_SM_H))
                .flex_none()
                .radius(R_CTRL)
                .justify_center()
                .ink(s.muted, s.ink)
                .disabled(!can_withdraw)
                .aria(loc.pick("编辑消息", "Edit message"))
                .tip(edit_backend_tip)
                .child(pro_symbol("0 0 24 24", SVG_PENCIL_EDIT, ICON_XS, s.muted))
                .on_press(cx, move |this, window, cx| {
                    this.withdraw_or_edit_queued_input(input_id, true, window, cx);
                });

            let delete_btn = icon_button_sm(
                ("queued-backend-remove", ix),
                ProIcon::Trash,
                loc.pick("撤回排队消息", "Withdraw queued message"),
                s,
            )
            .ink(s.muted, s.pro.red_ink)
            .disabled(!can_withdraw)
            .on_press(cx, move |this, window, cx| {
                this.withdraw_or_edit_queued_input(input_id, false, window, cx);
            });

            rows.push(
                arrive(
                    div()
                        .w_full()
                        .px(px(12.))
                        .py(px(7.))
                        .when(row_ix > 0, |d| d.border_t_1().border_color(s.line_soft.opacity(0.6)))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .when_some(status_badge, |row, badge| row.child(badge))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(s.font_size(FS_CONTROL))
                                        .text_color(s.ink)
                                        .child(line1),
                                )
                                .when_some(line2, |col, second| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(s.font_size(FS_CONTROL))
                                            .text_color(s.ink.opacity(0.86))
                                            .child(second),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(edit_btn)
                                .child(delete_btn),
                        ),
                    (ElementId::Uuid(input_id), "queued-backend-row"),
                    0,
                    4.,
                    cx,
                ),
            );
        }

        let body_h = (estimated_h + 6.).min(216.);
        let fold = Fold::get("composer-queued-messages-fold", expanded, body_h, 0.18, window, cx);
        let body = fold.mounted().then(|| {
            fold.wrap(
                0.,
                div()
                    .id("composer-queued-messages-list")
                    .w_full()
                    .max_h(px(216.))
                    .overflow_y_scroll()
                    .pb(px(4.))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
        });

        let header_hover = if s.dark {
            white().opacity(0.04)
        } else {
            black().opacity(0.03)
        };
        let card = frosted_card(s)
            .w_full()
            .mb(px(8.))
            .rounded(px(12.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("composer-queued-messages-header")
                    .w_full()
                    .h(px(36.))
                    .px(px(12.))
                    .cursor_pointer()
                    .hover(move |h| h.bg(header_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queued_messages_expanded = !this.queued_messages_expanded;
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick("排队消息", "Queued Messages")),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(18.))
                                    .h(px(18.))
                                    .px(px(5.))
                                    .rounded_full()
                                    .bg(s.soft)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(s.font_size(FS_TAG))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(total_count.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(s.font_size(FS_META))
                                    .text_color(s.muted)
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(pro_icon(
                                if expanded {
                                    ProIcon::ChevronDown
                                } else {
                                    ProIcon::ChevronUp
                                },
                                13.,
                                s.muted,
                            )),
                    ),
            )
            .when_some(body, |d, b| d.child(b));

        Some(arrive(card, "composer-queued-messages-card", 0, 6., cx))
    }

    fn render_pinned_chip(
        &self,
        target: SelectionTarget,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let display = pinned_target_display(&target, loc);
        let lead_badge = render_pinned_lead_badge(&target, display.is_error_badge, s);
        let chip_bg = if s.dark {
            white().opacity(0.05)
        } else {
            black().opacity(0.035)
        };
        let chip_border = if s.dark {
            white().opacity(0.09)
        } else {
            black().opacity(0.08)
        };
        let (badge_bg, badge_fg) = if display.is_error_badge {
            (s.pro.red_soft, s.pro.red_ink)
        } else if target.is_web() {
            (
                if s.dark {
                    s.pro.accent_info.opacity(0.14)
                } else {
                    s.pro.accent_soft
                },
                s.pro.accent_info,
            )
        } else if target.is_code() {
            (s.pro.purple.opacity(0.14), s.pro.purple)
        } else {
            (
                if s.dark {
                    white().opacity(0.07)
                } else {
                    black().opacity(0.055)
                },
                s.text,
            )
        };

        div()
            .w_full()
            .min_w_0()
            .px(px(10.))
            .pb(px(6.))
            .flex()
            .items_center()
            .child(
                div()
                    .max_w_full()
                    .min_w_0()
                    .h(px(28.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .flex()
                    .items_center()
                    .child(
                        Tactile::ghost("cmp-pinned", s)
                            .flex_initial()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .pl(px(5.))
                            .pr(px(7.))
                            .gap(px(6.))
                            .radius(7.)
                            .tip(display.tooltip)
                            .child(lead_badge)
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink(1.)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(s.font_size(FS_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(display.title),
                            )
                            .when(!display.badge.is_empty(), |row| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .flex_shrink(0.5)
                                        .max_w(px(164.))
                                        .h(px(18.))
                                        .px(px(5.))
                                        .rounded(px(4.))
                                        .overflow_hidden()
                                        .bg(badge_bg)
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .when(display.is_mono_badge, |d| {
                                                    d.font_family(mono_font(cx))
                                                })
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(badge_fg)
                                                .child(display.badge),
                                        ),
                                )
                            })
                            .when(!display.excerpt.is_empty(), |row| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .flex_shrink(3.)
                                        .max_w(px(220.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(s.font_size(FS_TAG))
                                        .text_color(s.muted)
                                        .child(display.excerpt),
                                )
                            })
                            .on_press(cx, move |this, window, cx| {
                                this.jump_to_selection_target(&target, window, cx)
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .h(px(14.))
                            .w(px(1.))
                            .bg(chip_border),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(3.))
                            .flex()
                            .items_center()
                            .child(
                                Tactile::ghost("cmp-pinned-clear", s)
                                    .size(px(20.))
                                    .radius(5.)
                                    .justify_center()
                                    .ink(s.muted, s.ink)
                                    .tip(loc.pick("移除引用", "Remove reference"))
                                    .child(pro_icon(ProIcon::Close, 11., s.muted))
                                    .on_press(cx, |this, _, cx| {
                                        this.pinned_target = None;
                                        cx.notify();
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_add_menu(
        &self,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_doc = self.active_office_tab.is_some();
        let has_live_browser = self
            .browser
            .active_tab()
            .is_some_and(|t| !t.url.is_empty());
        let loc = self.ui_locale;
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.can_toggle_plan_mode() {
            let plan_active = self.is_plan_mode_active();
            let amber = crate::ui_primitives::grok_amber(s.dark);
            rows.push(
                menu_item(
                    "cmp-add-plan-mode",
                    Some(crate::ui_primitives::render_plan_todo_icon(
                        ICON_SM,
                        if plan_active { amber } else { s.muted },
                    )),
                    if plan_active {
                        loc.pick("退出计划模式", "Exit Plan mode")
                    } else {
                        loc.pick("计划模式", "Plan mode")
                    },
                    s,
                )
                .lit(plan_active)
                .child(menu_hint("⇧⇥", s))
                .when(plan_active, |r| r.child(menu_check(s)))
                .on_press(cx, |this, win, cx| {
                    this.open_menu = None;
                    this.toggle_plan_mode(win, cx);
                })
                .into_any_element(),
            );
            rows.push(menu_divider(s).into_any_element());
        }
        rows.extend([
            menu_icon_item(
                "cmp-add-selection",
                ProIcon::Pin,
                loc.pick("引用当前文档选区", "Quote document selection"),
                s,
            )
            .disabled(!has_doc)
            .on_press(cx, |this, window, cx| {
                this.bind_active_selection_to_chat(window, cx)
            })
            .into_any_element(),
            menu_icon_item(
                "cmp-add-web-inspect",
                ProIcon::Globe,
                if has_live_browser {
                    loc.pick("点选网页元素", "Pick web element")
                } else {
                    loc.pick("打开内置浏览器", "Open built-in browser")
                },
                s,
            )
            .on_press(cx, move |this, _, cx| {
                this.open_menu = None;
                this.open_browser_dock_tab(cx);
                if has_live_browser {
                    this.toggle_browser_inspect_mode(cx);
                }
            })
            .into_any_element(),
            menu_item(
                "cmp-add-skills",
                Some(render_skills_puzzle_icon(ICON, s.muted)),
                loc.pick("插入技能或指令", "Insert skill or command"),
                s,
            )
            .on_press(cx, |this, _, cx| this.toggle_menu(Menu::ComposerSkills, cx))
            .into_any_element(),
            menu_divider(s).into_any_element(),
            menu_item(
                "cmp-add-open",
                Some(render_folder_icon(ICON, s.muted)),
                loc.pick("打开文档…", "Open document…"),
                s,
            )
            .child(menu_hint("⌘O", s))
            .on_press(cx, |this, window, cx| this.pick_documents(window, cx))
            .into_any_element(),
        ]);
        if self.chat_is_open() {
            rows.push(
                menu_icon_item(
                    "cmp-current-permissions",
                    ProIcon::Shield,
                    loc.pick("本次对话权限", "Chat permissions"),
                    s,
                )
                .when_some(self.projected.info.as_ref(), |r, info| {
                    r.child(menu_hint(loc.approval_label(info.approvals), s))
                })
                .on_press(cx, |wb, _, cx| wb.toggle_menu(Menu::ComposerApproval, cx))
                .into_any_element(),
            );
        }
        self.render_menu(Menu::ComposerAdd, placement, 244., rows, s, cx)
    }

    fn render_skills_menu(
        &self,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !self.workspace_inventory.skills.is_empty() {
            rows.push(menu_caption("工作区技能 ($skill)", s).into_any_element());
            for (ix, sk) in self
                .workspace_inventory
                .skills
                .iter()
                .filter(|sk| sk.enabled)
                .take(6)
                .enumerate()
            {
                let (zh_title, _) = crate::studio_hub::localized_skill_presentation(
                    &sk.name,
                    &sk.description,
                    self.ui_locale,
                );
                let token = format!("${} ", sk.name);
                let id_hint = format!("${}", sk.name);
                rows.push(
                    menu_item(
                        SharedString::from(format!("cmp-sk-{ix}")),
                        Some(render_skills_puzzle_icon(ICON_SM, s.muted)),
                        zh_title,
                        s,
                    )
                    .child(menu_hint(id_hint, s))
                    .on_press(cx, move |this, win, cx| {
                        this.open_menu = None;
                        this.inject_token_into_composer(&token, win, cx);
                    })
                    .into_any_element(),
                );
            }
            rows.push(menu_divider(s).into_any_element());
        }
        rows.push(
            menu_icon_item("cmp-open-slash", ProIcon::Bolt,
                self.ui_locale.pick("浏览对话指令…", "Browse chat commands…"), s)
                .on_press(cx, |this, win, cx| this.open_slash_picker(win, cx))
                .into_any_element(),
        );
        self.render_menu(Menu::ComposerSkills, placement, 244., rows, s, cx)
    }

    fn render_approval_menu(
        &self,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let open = self.chat_is_open();
        let active_mode = self.effective_chat_approvals();
        let mut rows: Vec<AnyElement> = vec![
            menu_caption(
                if open {
                    loc.pick("当前对话权限", "Chat permissions")
                } else {
                    loc.pick("新对话权限", "New chat permissions")
                },
                s,
            )
            .into_any_element(),
        ];

        for (ix, candidate) in crate::prefs::all_approval_modes().into_iter().enumerate() {
            let selected = candidate == active_mode;
            let label = loc.approval_label(candidate);
            let (icon, color) = approval_icon(candidate, s);
            rows.push(
                menu_item(("approval-opt", ix), Some(pro_icon(icon, ICON, color)), label, s)
                    .lit(selected)
                    .when(selected, |row| {
                        row.aria(format!("{label}{}", loc.pick("，已选中", ", selected")))
                            .child(menu_check(s))
                    })
                    .on_press(cx, move |wb, _, cx| {
                        wb.set_active_or_new_chat_approvals(candidate, cx);
                        wb.close_menu(cx);
                    })
                    .into_any_element(),
            );
        }

        if open
            && let Some(native_mode) = self
                .projected
                .info
                .as_ref()
                .and_then(|i| i.settings.acp_mode.as_deref())
        {
            rows.push(menu_divider(s).into_any_element());
            rows.push(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .truncate()
                    .text_size(s.font_size(FS_TAG))
                    .text_color(s.muted)
                    .child(format!(
                        "{} · {native_mode}",
                        loc.pick("智能体模式", "Agent mode")
                    ))
                    .into_any_element(),
            );
        }
        rows.push(menu_divider(s).into_any_element());
        rows.push(
            menu_icon_item(
                "approval-new-chat-settings",
                ProIcon::Sliders,
                loc.pick("默认权限设置…", "Edit defaults…"),
                s,
            )
            .on_press(cx, |wb, _, cx| wb.open_settings(SettingsTab::Agents, cx))
            .into_any_element(),
        );
        // Give larger type enough room for the longest label and the selection check.
        let width = 64. + 8. * f32::from(s.font_size(FS_CONTROL));
        self.render_menu(Menu::ComposerApproval, placement, width, rows, s, cx)
    }

    pub(crate) fn render_effort_menu(
        &self,
        menu: Menu,
        placement: MenuPlacement,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = Vec::new();
        for (i, value) in std::iter::once(None)
            .chain(self.offered_efforts().iter().map(|v| Some(v.as_str())))
            .enumerate()
        {
            let chosen = value == self.selected_effort();
            let label = value
                .unwrap_or(self.ui_locale.pick("使用模型默认值", "Model default"))
                .to_owned();
            let value = value.map(str::to_owned);
            rows.push(
                menu_item(("effort-level", i), None, label, s)
                    .when(chosen, |d| d.child(menu_check(s)))
                    .on_press(cx, move |this, _, cx| {
                        this.reasoning_effort = value.clone();
                        this.save_agent_choice(cx);
                        this.open_menu = None;
                        cx.notify();
                    })
                    .into_any_element(),
            );
        }
        self.render_menu(menu, placement, 192., rows, s, cx)
    }

    fn render_agent_menu(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_menu == Some(Menu::ComposerAgent);
        let loc = self.ui_locale;
        let bench = cx.weak_entity();
        let search = window.use_keyed_state("composer-model-search", cx, |win, cx| {
            ModelPickerSearch::new(bench.clone(), win, cx)
        });
        if search.read(cx).open != open {
            search.update(cx, |view, cx| {
                view.open = open;
                if open {
                    view.provider = self.selected_runtime.clone();
                    self.request_model_catalog(&view.provider);
                    view.editor.update(cx, |editor, cx| {
                        editor.set_placeholder(loc.pick("搜索模型…", "Search models…"));
                        editor.set_value("", window, cx);
                    });
                    view.query.clear();
                    view.follow_selected_model();
                    view.focus_on_mount = true;
                } else if view.editor.read(cx).focus.is_focused(window) {
                    // Window-level Escape also closes popovers before the focused field sees the event.
                    self.composer_editor
                        .read(cx)
                        .focus
                        .clone()
                        .focus(window, cx);
                }
            });
        }
        let runtime = search.read(cx).provider.clone();
        let provider = self.providers.iter().find(|p| p.id == runtime);
        let options = self.picker_models(&runtime, &search.read(cx).query);
        // On a cold start the selected model may arrive after the menu is already open.
        if open && search.read(cx).following_selection {
            let selected = self.selected_model.as_ref().filter(|_| runtime == self.selected_runtime);
            if let Some(index) = options.iter().position(|(model, _)| model.as_ref() == selected) {
                search.update(cx, |view, _| view.highlight(index, true));
            }
        }
        let cursor = search.read(cx).cursor.min(options.len().saturating_sub(1));
        let preview = options.get(cursor).map(|(model, _)| model);
        let scroll = search.read(cx).scroll.clone();
        let field = search.read(cx).editor.clone();
        let width = (f32::from(window.viewport_size().width) - 20.).min(554.);
        let top_margin = if cfg!(target_os = "macos") && width < 480. {
            44.
        } else {
            10.
        };
        let height = (f32::from(window.viewport_size().height) - top_margin - 10.).min(393.);
        let ready = provider.is_some_and(ProviderStatusInfo::is_ready);
        let mut installed: Vec<_> = self
            .providers
            .iter()
            .filter(|p| p.readiness() != ProviderReadiness::NotInstalled)
            .collect();
        installed.sort_by_key(|p| (!crate::aster::is_aster(&p.id), p.readiness()));
        let show_rail = installed.iter().any(|p| !crate::aster::is_aster(&p.id));

        let mut rail = div()
            .id("picker-agents")
            .flex_none()
            .w(px(44.))
            .h_full()
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .items_center()
            .p(px(5.))
            .gap(px(4.))
            .border_r_1()
            .border_color(s.line_soft);
        for (i, p) in installed.into_iter().enumerate() {
            let selected = p.id == runtime;
            let name = p.display_name();
            let id = p.id.clone();
            let search = search.clone();
            rail = rail.child(
                Tactile::ghost(("cmp-agent-option", i), s)
                    .size(px(32.))
                    .flex_none()
                    .justify_center()
                    .lit(selected)
                    .tip(name.clone())
                    .aria(name)
                    .child(render_runtime_mark(&id, 18., s, cx))
                    .on_press(cx, move |this, win, cx| {
                        search.update(cx, |view, cx| {
                            view.provider.clone_from(&id);
                            view.query.clear();
                            this.request_model_catalog(&id);
                            view.follow_selected_model();
                            view.editor.update(cx, |editor, cx| {
                                editor.set_value("", win, cx);
                                editor.focus(win, cx);
                            });
                            cx.notify();
                        });
                    }),
            );
        }
        let input = div()
            .h(px(43.))
            .flex_none()
            .mx(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(pro_icon(ProIcon::Search, 15., s.muted))
            .child(div().flex_1().min_w_0().h(px(30.)).child(field));
        let mut list = div()
            .id("picker-models")
            .role(Role::ListBox)
            .size_full()
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .track_scroll(&scroll)
            .px(px(6.))
            .py(px(MODEL_LIST_PAD));
        for (index, (model, label)) in options.iter().enumerate() {
            let chosen = runtime == self.selected_runtime && model == &self.selected_model;
            let model = model.clone();
            let runtime = runtime.clone();
            let search = search.clone();
            list = list.child(
                div()
                    .id(("cmp-model-opt", index))
                    .role(Role::ListBoxOption)
                    .aria_selected(chosen)
                    .aria_label(label.clone())
                    .w_full()
                    .h(px(MODEL_ROW_H))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .cursor_pointer()
                    .text_color(if cursor == index || chosen {
                        s.ink
                    } else {
                        s.text
                    })
                    .child(render_runtime_mark(&runtime, 15., s, cx))
                    .child(div().min_w_0().flex_1().truncate().child(label.clone()))
                    .when(chosen, |row| {
                        row.child(pro_icon(ProIcon::Check, 13., s.text))
                    })
                    .on_mouse_move(move |_, _, cx| {
                        if search.read(cx).cursor != index {
                            search.update(cx, |view, cx| {
                                view.highlight(index, false);
                                cx.notify();
                            });
                        }
                    })
                    .on_click(cx.listener(move |this, _, win, cx| {
                        let effort = (this.selected_runtime == runtime)
                            .then(|| this.reasoning_effort.clone())
                            .flatten();
                        this.apply_model_picker(&runtime, model.clone(), effort, win, cx);
                    })),
            );
        }
        let catalog_notice = provider
            .filter(|_| open && ready)
            .and_then(|provider| self.model_catalog_notice(provider, s, cx));
        if let Some(notice) = catalog_notice {
            list = list.child(notice);
        } else if options.is_empty() {
            let message = match provider.map(ProviderStatusInfo::readiness) {
                Some(ProviderReadiness::NeedsLogin) => {
                    loc.pick("此智能体需要登录。", "Sign in to use this agent.")
                }
                Some(ProviderReadiness::Broken) => {
                    loc.pick("此智能体无法启动。", "This agent could not start.")
                }
                _ if ready => loc.pick("没有匹配的模型", "No matching models"),
                _ if self.providers_probing => {
                    loc.pick("正在检查本地智能体…", "Checking local agents…")
                }
                _ => loc.pick("请选择已安装的智能体", "Select an installed agent"),
            };
            list = list.child(div().p(px(10.)).text_color(s.muted).child(message));
        }
        let model_list = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(input)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(open && preview.is_some(), |d| {
                        d.child(model_cursor_band(cursor, &scroll, s.pro.pink, window, cx))
                    })
                    .child(list)
                    .child(model_scroll_fade(scroll, s.card)),
            );
        let model = preview.cloned().flatten();
        let levels = provider.map_or(&[][..], |p| p.effort_levels(model.as_deref()));
        let effort = self
            .selected_effort()
            .filter(|effort| {
                runtime == self.selected_runtime && levels.iter().any(|level| level == effort)
            })
            .map(str::to_owned);
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .when(show_rail, |d| d.child(rail))
            .child(model_list);
        // Keep the list in place when neighboring models offer different reasoning controls.
        if provider.is_some_and(|p| {
            ready
                && crate::types::runtime_supports_effort(&p.id)
                && p.models.iter().any(|model| !model.effort_levels.is_empty())
        }) {
            let mut detail = div()
                .id("picker-reasoning")
                .w(px(if width < 480. { 110. } else { 192. }))
                .h_full()
                .flex_none()
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .px(px(8.))
                .bg(s.tray)
                .border_l_1()
                .border_color(s.line_soft)
                .child(
                    div()
                        .h(px(43.))
                        .flex()
                        .items_center()
                        .px(px(5.))
                        .text_color(s.muted)
                        .text_size(s.font_size(FS_META))
                        .child(loc.pick("思考深度", "Reasoning")),
                );
            for (i, level) in preview
                .map(|_| None)
                .into_iter()
                .chain(levels.iter().map(|v| Some(v.as_str())))
                .enumerate()
            {
                let default_label = if width < 480. {
                    loc.pick("默认", "Default")
                } else {
                    loc.pick("模型默认", "Model default")
                };
                let label = level
                    .map_or(default_label, |value| effort_label(value, loc))
                    .to_owned();
                let chosen = level == effort.as_deref();
                let value = level.map(str::to_owned);
                let runtime = runtime.clone();
                let model = model.clone();
                detail = detail.child(
                    Tactile::ghost(("cmp-effort-opt", i), s)
                        .w_full()
                        .disabled(levels.is_empty())
                        .h(px(32.))
                        .gap(px(4.))
                        .px(px(5.))
                        .aria(label.clone())
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .when(chosen, |row| {
                            row.child(pro_icon(ProIcon::Check, 13., s.text))
                        })
                        .on_press(cx, move |this, win, cx| {
                            this.apply_model_picker(
                                &runtime,
                                model.clone(),
                                value.clone(),
                                win,
                                cx,
                            );
                        }),
                );
            }
            body = body.child(detail);
        }
        let footer = div()
            .flex_none()
            .h(px(44.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(s.line_soft)
            .child(
                Tactile::ghost("cmp-agent-all", s)
                    .flex_none()
                    .whitespace_nowrap()
                    .h(px(28.))
                    .px(px(7.))
                    .gap(px(6.))
                    .child(pro_icon(ProIcon::Settings, 14., s.muted))
                    .child(loc.pick("管理智能体", "Manage agents"))
                    .on_press(cx, |this, _, cx| this.toggle_provider_sheet(cx)),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .pr(px(5.))
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("↑↓ 浏览   ↵ 选择", "↑↓ Browse   ↵ Select")),
            );
        let s = *s;
        pro_presence(Menu::ComposerAgent.id(), open, 0.16, 0.12, move |amount| {
            let surface = crate::ui_primitives::frosted_panel(&s)
                .id("composer-model-picker")
                .role(Role::Dialog)
                .w(px(width))
                .h(px(height))
                .overflow_hidden()
                .flex()
                .flex_col()
                .opacity(amount)
                .text_size(s.font_size(FS_CONTROL))
                .text_color(s.text)
                .child(body)
                .child(footer)
                // The animated layer must mount the editor before transferring focus from its trigger.
                .when(open, |d| {
                    let bench = bench.clone();
                    d.occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down_out(move |_, _, cx| {
                            let _ = bench.update(cx, |this, cx| {
                                this.dismiss_menu(Menu::ComposerAgent, cx)
                            });
                        })
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |_, _, win, cx| {
                                    if search.read(cx).focus_on_mount {
                                        search.update(cx, |v, _| v.focus_on_mount = false);
                                        win.defer(cx, move |win, cx| {
                                            let search = search.read(cx);
                                            if search.open {
                                                search.editor.read(cx).focus.clone().focus(win, cx);
                                            }
                                        });
                                    }
                                },
                            )
                            .absolute()
                            .size_0(),
                        )
                });
            div()
                .absolute()
                .right_0()
                .top_0()
                .size_0()
                .when(open, |d| {
                    d.child(
                        deferred(
                            div()
                                .absolute()
                                .size_0()
                                .child(kantor_ui::overlay::shield()),
                        )
                        .with_priority(110),
                    )
                })
                .child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(0.), px(-6. + 4. * (1. - amount))))
                            .snap_to_window_with_margin(Edges {
                                top: px(top_margin),
                                ..Edges::all(px(10.))
                            })
                            .child(surface),
                    )
                    .with_priority(110),
                )
                .into_any_element()
        })
    }

    fn apply_model_picker(
        &mut self,
        runtime: &str,
        model: Option<String>,
        effort: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self
            .providers
            .iter()
            .find(|p| p.id == runtime && p.is_ready())
        else {
            return;
        };
        if model.as_ref().is_some_and(|id| {
            !provider.models.iter().any(|entry| &entry.id == id)
                && !self.prefs.has_custom_model(runtime, id)
        })
        {
            return;
        }
        self.select_runtime_by_id(runtime, cx);
        self.selected_model = model;
        self.reasoning_effort = effort.filter(|level| self.offered_efforts().contains(level));
        self.save_agent_choice(cx);
        self.close_model_picker(window, cx);
    }

    fn close_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.composer_editor
            .read(cx)
            .focus
            .clone()
            .focus(window, cx);
    }

    // ── Thread ──────────────────────────────────────────────────────────────

    fn render_queued_turn(
        &self,
        queued: &QueuedPrompt,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut asked = div().w_full().flex().flex_col().items_end().gap(px(8.));
        if let Some(target) = queued.target.clone() {
            asked = asked.child(self.render_target_reference("queued", target, s, cx));
        }
        asked.child(user_bubble(
            "queued",
            &queued.text,
            None,
            self.prefs.time_format_24h,
            self.ui_locale,
            s,
            window,
            cx,
        ))
    }

    fn composer_mascot_view(
        &self,
        pose: MascotStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AiMascot> {
        let loc = self.ui_locale;
        // Keep the animated views as children so their frame notifications stay local.
        let mascot = window
            .use_keyed_state("composer-assistant-mascot", cx, |_, cx| {
                cx.new(|_| {
                    AiMascot::new(loc.pick("助手", "Assistant"))
                        .with_size(24.)
                        .with_status(pose)
                        .follow_pointer(false)
                })
            })
            .read(cx)
            .clone();
        if mascot.read(cx).status() != pose {
            mascot.update(cx, |view, cx| view.set_status(pose, cx));
        }
        mascot
    }

    fn composer_mascot(
        &self,
        activity: composer_activity::Activity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<AiMascot>, String) {
        use composer_activity::Activity;
        let loc = self.ui_locale;
        let (pose, label) = match activity {
            Activity::Starting => {
                let agent = runtime_display_name(&self.selected_runtime);
                let label = match loc {
                    UiLocale::Zh => format!("正在启动 {agent}"),
                    UiLocale::En => format!("Starting {agent}"),
                };
                (MascotStatus::Listening, label)
            }
            Activity::Thinking => (
                MascotStatus::Thinking,
                loc.pick("正在思考", "Thinking").into(),
            ),
            Activity::Working => (
                MascotStatus::Thinking,
                loc.pick("正在处理", "Working").into(),
            ),
            Activity::Replying => (
                MascotStatus::Writing,
                loc.pick("正在回复", "Replying").into(),
            ),
        };
        (self.composer_mascot_view(pose, window, cx), label)
    }

    fn current_aster_goal(&self) -> Option<crate::aster::AsterGoalSummary> {
        let info = self.projected.info.as_ref()?;
        if !crate::aster::is_aster(&info.runtime) || self.projected.chat_id != Some(info.id) {
            return None;
        }
        let goal = crate::aster::extract_active_goal_from_turns(&self.projected.turns)?;
        if goal.status == "complete"
            && self
                .dismissed_completed_goals
                .get(&info.id)
                .is_some_and(|(obj, ts)| obj == &goal.objective && *ts == Some(goal.started_ms))
        {
            return None;
        }
        Some(goal)
    }

    fn render_composer_status(
        &self,
        activity: Option<composer_activity::Activity>,
        writing_width: f32,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use crate::kar_bridge::GoalAction;

        let goal = self.visible_composer_goal();
        let aster_goal = if goal.is_none() {
            self.current_aster_goal()
        } else {
            None
        };
        let has_goal = goal.is_some() || aster_goal.is_some();
        if activity.is_none() && !has_goal {
            return None;
        }
        let loc = self.ui_locale;
        let amber = crate::ui_primitives::grok_amber(s.dark);
        let amber_bg = crate::ui_primitives::grok_amber_bg(s.dark);
        let amber_border = crate::ui_primitives::grok_amber_border(s.dark);
        let width = writing_width * FS_CONTROL / f32::from(s.font_size(FS_CONTROL));
        let mut row = div()
            .id("composer-activity")
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(if has_goal { CTRL_SM_H } else { 24. }))
            .pl(px(6.))
            .pr(px(4.))
            .mb(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(if width < 420. { 6. } else { 10. }))
            .text_size(s.font_size(FS_CONTROL))
            .text_color(s.muted);

        // Left slot: strictly `[小bot] 正在思考… 0:14` when active, completely preserved!
        if let Some(activity) = activity {
            let (mascot, label) = self.composer_mascot(activity, window, cx);
            let shimmer = activity::shimmer(
                "composer-activity-label".into(),
                label.clone().into(),
                FS_CONTROL,
                window,
                cx,
            );
            let aster_planning_now = self.aster_in_plan();
            let left_activity = div()
                .id("composer-activity-left")
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(7.))
                .role(Role::Status)
                .aria_label(label)
                .child(div().flex_none().size(px(24.)).child(mascot))
                .child(div().min_w_0().overflow_hidden().child(shimmer))
                .when(aster_planning_now, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .h(px(20.))
                            .px(px(6.))
                            .rounded_full()
                            .bg(amber_bg)
                            .border_1()
                            .border_color(amber_border)
                            .flex()
                            .items_center()
                            .text_size(s.font_size(FS_TAG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(amber)
                            .child(loc.pick("规划中", "Planning")),
                    )
                })
                .children(
                    self.projected
                        .turns
                        .last()
                        .filter(|turn| {
                            turn.status == TurnStatus::Running
                                && turn.started_ms > 0
                                && composer_activity::selected_projection(
                                    &self.access_mode,
                                    &self.projected,
                                )
                        })
                        .map(|turn| {
                            message_time::live_clock(turn.id, turn.started_ms, window, cx)
                        }),
                );
            row = row.child(left_activity);
        } else {
            row = row.child(div().flex_none());
        }

        // Right slot: compact amber `/goal` indicator and controls, anchored on the right side
        // so it never displaces or crowds the little bot status text on the left.
        let goal_pill = || {
            div()
                .flex_none()
                .h(px(21.))
                .px(px(6.5))
                .rounded_full()
                .bg(amber_bg)
                .border_1()
                .border_color(amber_border)
                .flex()
                .items_center()
                .gap(px(4.))
                .child(crate::ui_primitives::render_goal_target_icon(11.5, amber))
                .child(
                    div()
                        .text_size(s.font_size(FS_TAG))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(amber)
                        .child("/goal"),
                )
        };

        if let Some(g) = goal {
            let mut right = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.));
            if let Some((used, limit)) = g
                .tokens_used
                .zip(g.token_budget.flatten())
                .filter(|(_, n)| *n > 0)
            {
                right = right.child(pro_progress_ring(
                    (used as f64 / limit as f64).min(1.) as f32,
                    13.,
                    2.,
                    amber,
                    s.line_strong,
                ));
            }
            let compact_objective: String = g
                .objective
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            right = right.child(goal_pill()).when(
                activity.is_none() || width >= 440.,
                |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .flex_shrink(1.)
                            .truncate()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.text)
                            .child(compact_objective),
                    )
                },
            );
            if activity.is_none() || g.status != "active" {
                let status = self.goal_status_label(&g.status);
                right = right.child(
                    div()
                        .flex_none()
                        .text_size(s.font_size(FS_META))
                        .text_color(if g.status == "complete" {
                            s.pro.green_ink
                        } else {
                            s.muted
                        })
                        .child(status),
                );
            }
            if activity.is_none()
                && width >= 480.
                && let Some(seconds) = g.time_used_seconds.filter(|n| *n > 0)
            {
                right = right.child(
                    div()
                        .flex_none()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(worked_duration(seconds.saturating_mul(1000), loc)),
                );
            }
            if let Some(id) = self.current_chat_id().filter(|_| self.can_set_chat_goal()) {
                let toggle = match g.status.as_str() {
                    "active" => Some((
                        GoalAction::Pause,
                        ProIcon::Pause,
                        loc.pick("暂停目标", "Pause goal"),
                    )),
                    "paused" | "blocked" | "budgetLimited" | "usageLimited" => Some((
                        GoalAction::Resume,
                        ProIcon::ArrowRight,
                        loc.pick("继续目标", "Resume goal"),
                    )),
                    _ => None,
                };
                if let Some((action, icon, label)) = toggle {
                    right = right.child(
                        icon_button_sm("goal-toggle", icon, label, s)
                            .disabled(self.goal_request_pending(id))
                            .on_press(cx, move |this, _, cx| {
                                this.request_chat_goal(id, action.clone(), cx);
                            }),
                    );
                }
                right = right.child(
                    text_button_sm("goal-edit", loc.pick("管理", "Manage"), s)
                        .aria(loc.pick("管理目标", "Manage goal"))
                        .on_press(cx, move |this, win, cx| {
                            if this.current_chat_id() == Some(id) {
                                this.open_goal_dialog(win, cx);
                            }
                        }),
                );
                if g.status == "complete" {
                    let dismiss_fp = (g.objective.clone(), g.updated_at.map(f64::to_bits));
                    right = right.child(
                        icon_button_sm(
                            "goal-dismiss-complete",
                            ProIcon::Close,
                            loc.pick("隐藏已完成目标", "Dismiss completed goal"),
                            s,
                        )
                        .on_press(cx, move |this, _, cx| {
                            this.dismissed_completed_goals.insert(id, dismiss_fp.clone());
                            cx.notify();
                        }),
                    );
                }
            }
            row = row.child(right);
        } else if let Some(ag) = aster_goal {
            let aster_objective: String = ag
                .objective
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let mut right = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(goal_pill())
                .child(
                    div()
                        .min_w_0()
                        .flex_shrink(1.)
                        .truncate()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.text)
                        .child(if aster_objective.is_empty() {
                            loc.pick("持续目标模式", "Goal mode").to_owned()
                        } else {
                            aster_objective
                        }),
                );
            if activity.is_none() || !ag.running {
                let status = self.goal_status_label(ag.status);
                right = right.child(
                    div()
                        .flex_none()
                        .text_size(s.font_size(FS_META))
                        .text_color(if ag.status == "complete" {
                            s.pro.green_ink
                        } else {
                            s.muted
                        })
                        .child(status),
                );
            }
            if activity.is_none()
                && width >= 480.
                && let Some(end) = ag.finished_ms
                && ag.started_ms > 0
                && end > ag.started_ms
            {
                right = right.child(
                    div()
                        .flex_none()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(worked_duration(end - ag.started_ms, loc)),
                );
            }
            if ag.status == "complete"
                && let Some(id) = self.current_chat_id()
            {
                let dismiss_fp = (ag.objective.clone(), Some(ag.started_ms));
                right = right.child(
                    icon_button_sm(
                        "aster-goal-dismiss-complete",
                        ProIcon::Close,
                        loc.pick("隐藏已完成目标", "Dismiss completed goal"),
                        s,
                    )
                    .on_press(cx, move |this, _, cx| {
                        this.dismissed_completed_goals.insert(id, dismiss_fp.clone());
                        cx.notify();
                    }),
                );
            }
            row = row.child(right);
        }

        Some(arrive(row, "composer-status-arrive", 0, 4., cx).into_any_element())
    }

    fn render_target_reference(
        &self,
        key: &str,
        target: SelectionTarget,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Tactile {
        let display = pinned_target_display(&target, self.ui_locale);
        let lead_badge = render_pinned_lead_badge(&target, display.is_error_badge, s);
        let (badge_bg, badge_fg) = if display.is_error_badge {
            (s.pro.red_soft, s.pro.red_ink)
        } else if target.is_web() {
            (
                if s.dark {
                    s.pro.accent_info.opacity(0.14)
                } else {
                    s.pro.accent_soft
                },
                s.pro.accent_info,
            )
        } else if target.is_code() {
            (s.pro.purple.opacity(0.14), s.pro.purple)
        } else {
            (
                if s.dark {
                    white().opacity(0.07)
                } else {
                    black().opacity(0.055)
                },
                s.text,
            )
        };
        let border = if s.dark {
            white().opacity(0.09)
        } else {
            black().opacity(0.08)
        };
        Tactile::soft(SharedString::from(format!("turn-target-{key}")), s)
            .max_w(relative(0.85))
            .min_w_0()
            .h(px(28.))
            .rounded(px(8.))
            .radius(8.)
            .overflow_hidden()
            .outlined(border, border)
            .pl(px(5.))
            .pr(px(8.))
            .gap(px(6.))
            .tip(display.tooltip)
            .child(lead_badge)
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(s.font_size(FS_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(display.title),
            )
            .when(!display.badge.is_empty(), |row| {
                row.child(
                    div()
                        .min_w_0()
                        .flex_shrink(0.5)
                        .max_w(px(164.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .bg(badge_bg)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(display.is_mono_badge, |d| d.font_family(mono_font(cx)))
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(badge_fg)
                                .child(display.badge),
                        ),
                )
            })
            .on_press(cx, move |this, window, cx| {
                this.jump_to_selection_target(&target, window, cx)
            })
    }

    fn render_active_tasks(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut tasks = self.projected.tasks.iter().filter(|task| !task.status.is_terminal()).peekable();
        tasks.peek()?;
        let loc = self.ui_locale;
        let can_stop = self.projected.can_stop_task
            && matches!(self.access_mode, ChatAccessMode::WriteController { .. });
        let mut list = div().w_full().min_w_0().pl(px(4.)).flex().flex_col().items_start().gap(px(4.));
        for task in tasks {
            let id = task.id.clone();
            let group: SharedString = format!("live-task-{id}").into();
            let title = task.summary.as_deref().or(task.details.description.as_deref())
                .unwrap_or(loc.pick("后台任务", "Background task"));
            let label = match task.status {
                TaskStatus::Paused => format!("{} · {title}", loc.pick("已暂停", "Paused")),
                TaskStatus::Pending => format!("{} · {title}", loc.pick("等待中", "Pending")),
                _ => title.to_owned(),
            };
            let running = task.status == TaskStatus::Running;
            let mark = match task.status {
                TaskStatus::Paused => pro_icon(ProIcon::Pause, ICON_SM, s.muted),
                TaskStatus::Pending => pro_icon(ProIcon::Clock, ICON_SM, s.muted),
                _ => crate::ui_motion::isolated_spinner(
                    SharedString::from(format!("live-task-spin-{id}")),
                    ICON_SM,
                    s.muted,
                    window,
                    cx,
                ),
            };
            let name = if running {
                activity::shimmer(format!("{group}-shimmer").into(), label.into(), FS_UI, window, cx)
                    .into_any_element()
            } else {
                div().truncate().text_size(s.font_size(FS_UI)).text_color(s.muted).child(label)
                    .into_any_element()
            };
            let stop = loc.pick("停止", "Stop");
            let row = div().group(group.clone()).max_w_full().min_w_0().flex().items_center().gap(px(8.))
                .child(mark)
                .child(div().min_w_0().overflow_hidden().child(name))
                .when(can_stop, |row| row.child(
                    div().flex_none().when(!window.last_input_was_keyboard() && !window.last_input_was_touch(), |d| {
                        d.opacity(0.).group_hover(group.clone(), |style| style.opacity(1.))
                    }).child(Tactile::inline(SharedString::from(format!("{group}-stop")), s)
                        .aria(stop).h(px(CTRL_SM_H)).px(px(5.)).text_size(s.font_size(FS_META))
                        .ink(s.muted, s.ink).child(stop)
                        .on_press(cx, move |this, _, _| {
                            this.bridge.send(KarCommand::StopTask { task_id: id.clone() });
                        }))
                ));
            list = list.child(arrive(row, group, 0, 3., cx));
        }
        Some(list.into_any_element())
    }

    fn render_turn(
        &self,
        turn_index: usize,
        turn: &ChatTurn,
        inline_review: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let turn_id = turn.id;
        let action_group: SharedString = format!("turn-actions-hover-{turn_id}").into();
        let running = turn.status == TurnStatus::Running;

        // ── What was asked (target + attachments + user bubbles) ────────────
        let mut asked = div().w_full().flex().flex_col().items_end().gap(px(8.));
        if let Some(target) = self.turn_targets.get(&turn_id).cloned() {
            asked = asked.child(self.render_target_reference(&turn_id.to_string(), target, s, cx));
        }
        if !turn.attachments.is_empty() {
            let mut att_row = div()
                .max_w(relative(0.84))
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(6.));
            for att in &turn.attachments {
                att_row = att_row.child(
                    div()
                        .max_w_full()
                        .min_w_0()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(R_CTRL))
                        .bg(s.soft)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(s.font_size(FS_META))
                        .text_color(s.text)
                        .child(div().flex_none().child(pro_icon(
                            if att.kind == AttachmentKind::Image {
                                ProIcon::Sparkles
                            } else {
                                ProIcon::Paperclip
                            },
                            ICON_XS,
                            s.muted,
                        )))
                        .child(div().min_w_0().truncate().child(att.name.clone())),
                );
            }
            asked = asked.child(att_row);
        }

        let mut first_ask = String::new();
        let chat_id = self.projected.chat_id;
        for input in user_inputs(turn) {
            let capture =
                input.id.and_then(|id| self.client_reducer.turn_captures.get(&id)).filter(|c| {
                    chat_id.is_some() && c.chat_id == chat_id && Some(c.turn_id) == input.id
                });
            let clean = input
                .id
                .and_then(|id| self.prompt_attempts.get(&id))
                .filter(|attempt| chat_id.is_some() && attempt.chat_id == chat_id)
                .map(|attempt| attempt.raw_user_text.as_str())
                .unwrap_or_else(|| {
                    let target = capture
                        .and_then(|c| c.target_selection.as_ref())
                        .or_else(|| input.id.and_then(|id| self.turn_targets.get(&id)));
                    let attachments = if input.primary {
                        turn.attachments.as_slice()
                    } else {
                        input
                            .id
                            .and_then(|id| turn.steered_attachments.get(&id))
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                    };
                    original_user_text(input.text, target, attachments)
                });
            if clean.trim().is_empty() {
                continue;
            }
            if first_ask.is_empty() {
                first_ask = clean.to_owned();
            }
            let sent_at = if input.primary {
                Some(turn.pi_input_timestamp_ms.filter(|ms| *ms != 0).unwrap_or(turn.started_ms))
            } else {
                capture.map(|c| c.captured_at_ms)
            };
            if input.primary
                && (capture.is_some_and(|c| c.approved_plan) || self.current_plan_was_approved(chat_id, turn_id))
                && let Some((_, proposal)) = clean.split_once("\n\n")
            {
                asked = asked.child(self.render_approved_plan_turn(turn_id, proposal, s, cx));
                continue;
            }
            asked = asked.child(user_bubble(
                &format!("{turn_id}-{}", input.index),
                clean,
                sent_at,
                self.prefs.time_format_24h,
                self.ui_locale,
                s,
                window,
                cx,
            ));
        }

        // ── What the agent did (`Worked for Xs >` + Prose/Tables + Copy + Changed Files) ─
        let loc = self.ui_locale;
        let ended = turn.finished_ms.filter(|&end| !running && end >= turn.started_ms);
        let finish_time = ended.and_then(|ms| message_time::local_fmt(ms, self.prefs.time_format_24h));
        let duration = ended.filter(|_| turn.started_ms > 0).map(|end| {
            worked_duration(end - turn.started_ms, loc)
        });
        let mut parts = div()
            .group(action_group.clone())
            .w_full()
            .min_w_0()
            .pl(px(4.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(14.));
        let mut has_parts = false;
        let mut touched: Vec<(String, &'static str)> = Vec::new();

        let root = self.projected.info.as_ref().map(|info| info.native_id.as_str());
        let turn_steps = turn_steps::TurnSteps::new(turn, root);
        for entry in &turn.items {
            if let Item::Tool { activity, .. } = &entry.item {
                if let Some(result) = &activity.result {
                    for change in &result.file_changes {
                        touched.push((
                            change.path.clone(),
                            match change.kind {
                                ToolChangeKind::Added => "新增",
                                ToolChangeKind::Deleted => "删除",
                                ToolChangeKind::Modified | ToolChangeKind::Unknown => "修改",
                            },
                        ));
                    }
                }
            }
        }
        let work_grp_key = (turn_id, 900_000);
        // Honor user's `default_collapse_tools` setting while still letting individual turns toggle.
        let work_grp_open = self.part_is_open(work_grp_key, !self.prefs.default_collapse_tools);
        let work_fold = Fold::get(
            SharedString::from(format!("turn-steps-body-{turn_id}")),
            work_grp_open,
            120.,
            0.20,
            window,
            cx,
        );
        let mut has_work = false;
        let mut work_rows = Vec::new();
        let mut reply_rows = Vec::new();

        let turn_has_tools = turn
            .items
            .iter()
            .any(|entry| matches!(entry.item, Item::Tool { .. }));
        let multiple_answer_parts = turn_steps.has_multiple_answers();
        let mut ix = 0;
        let mut branch_end = 0;
        let mut branch: Option<(Fold, Vec<AnyElement>, bool)> = None;
        loop {
            if ix == branch_end
                && let Some((fold, rows, is_step)) = branch.take()
                && fold.mounted()
            {
                let content = div()
                    .w_full()
                    .min_w_0()
                    .pl(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(rows);
                let lane = if is_step { &mut work_rows } else { &mut reply_rows };
                lane.push(fold.wrap(0., content).into_any_element());
            }
            let Some(entry) = turn.items.get(ix) else { break };
            let item = &entry.item;
            let source = &entry.source;
            let is_subagent = turn_steps.is_child(turn, ix);
            if (matches!(item, Item::Message { role: KarRole::User, .. }) && !is_subagent)
                || matches!(item, Item::Message { text, .. } if text.trim().is_empty())
            {
                ix += 1;
                continue;
            }
            let is_step = activity::is_activity_fold_item(turn, &turn_steps, ix);
            if is_step {
                has_work = true;
                if !work_fold.mounted() {
                    ix += 1;
                    continue;
                }
            }
            let rows = if is_step { &mut work_rows } else { &mut reply_rows };
            if is_subagent && ix >= branch_end {
                branch_end = ix + turn.items[ix..].iter().take_while(|e| e.source == *source).count();
                let path = turn_steps.branch_path(turn, source);
                let (header, fold) = activity::branch_header(turn_id, ix, &path, loc, s, window, cx);
                rows.push(header);
                branch = Some((fold, Vec::new(), is_step));
            }
            let rows = if let Some((fold, children, _)) = branch.as_mut() {
                if !fold.mounted() {
                    ix = branch_end;
                    continue;
                }
                children
            } else {
                rows
            };
            let has_later_stream_item = has_later_visible_turn_item(&turn.items, ix, source);
            match item {
                Item::Message { role: role @ (KarRole::User | KarRole::Reasoning), text, complete, .. } => {
                    let fallback_label = match role {
                        KarRole::User => loc.pick("子任务指令", "Delegated task"),
                        _ => loc.pick("思考过程", "Thinking"),
                    };
                    let (label, body) = if *role == KarRole::Reasoning {
                        if let Some((heading, rest)) = activity::reasoning_summary(text) {
                            (heading.to_owned(), rest)
                        } else {
                            let trimmed = text.trim();
                            let first_line = trimmed.lines().next().unwrap_or("").trim();
                            let short_line: String = first_line.chars().take(54).collect();
                            let title = if short_line.is_empty() {
                                fallback_label.to_owned()
                            } else if first_line.chars().count() > 54 {
                                format!("{fallback_label} · {short_line}…")
                            } else {
                                format!("{fallback_label} · {short_line}")
                            };
                            (title, trimmed)
                        }
                    } else {
                        (fallback_label.to_owned(), text.trim())
                    };
                    let step_active = running && !*complete && !has_later_stream_item;
                    rows.push(
                        self.render_step_text(
                            (turn_id, ix),
                            body,
                            &label,
                            step_active,
                            !turn_has_tools,
                            s,
                            window,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                Item::Message {
                    role: KarRole::Assistant,
                    text,
                    complete,
                    ..
                } => {
                    let msg_group: SharedString = format!("reply-actions-{turn_id}-{ix}").into();
                    let mut show_message_copy =
                        *complete && (is_step || running || multiple_answer_parts);
                    if show_message_copy && might_start_with_code(text) {
                        let shape = window.use_keyed_state(
                            SharedString::from(format!("reply-shape-{turn_id}-{ix}")),
                            cx,
                            |_, _| (text.clone(), is_single_code_message(text)),
                        );
                        if &shape.read(cx).0 != text {
                            shape.update(cx, |shape, _| {
                                *shape = (text.clone(), is_single_code_message(text))
                            });
                        }
                        show_message_copy = !shape.read(cx).1;
                    }
                    let message = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(self.render_assistant_markdown_blocks(
                            turn_id,
                            ix,
                            text,
                            !*complete && running && !has_later_stream_item,
                            s,
                            cx,
                        ));
                    rows.push(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .group(msg_group.clone())
                            .child(message)
                            .when(show_message_copy, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .ml(px(4.))
                                        .when(
                                            !window.last_input_was_keyboard()
                                                && !window.last_input_was_touch(),
                                            |d| {
                                                d.opacity(0.).group_hover(msg_group, |hover| {
                                                    hover.opacity(1.)
                                                })
                                            },
                                        )
                                        .child(copy_text_button(
                                            format!("message-copy-{turn_id}-{ix}"),
                                            loc.pick("复制这条消息", "Copy this message"),
                                            text.clone().into(),
                                            window,
                                            cx,
                                        )),
                                )
                            })
                            .into_any_element(),
                    );
                }
                Item::Tool { .. } => {
                    let source = &turn.items[ix].source;
                    let mut calls: Vec<(usize, &Tool)> = Vec::new();
                    let mut next_ix = ix;
                    while let Some(Item::Tool { activity, .. }) = turn
                        .items
                        .get(next_ix)
                        .filter(|item| &item.source == source)
                        .map(|item| &item.item)
                    {
                        calls.push((next_ix, activity));
                        next_ix += 1;
                    }
                    rows.push(
                        self.render_tool_run(turn_id, &calls, running, s, window, cx)
                            .into_any_element(),
                    );
                    ix = next_ix - 1;
                }
                Item::Retry { status } => {
                    let label = loc.pick("自动重试", "Automatic retry");
                    let note = match (status.attempt, status.max_attempts) {
                        (Some(a), Some(m)) => format!("{label} {a}/{m}"),
                        (Some(a), None) => format!("{label} {a}"),
                        _ => label.to_owned(),
                    };
                    let full = match status.reason.as_deref().filter(|r| !r.trim().is_empty()) {
                        Some(r) => format!("{note} · {r}"),
                        None => note,
                    };
                    rows.push(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(pro_icon(ProIcon::Refresh, ICON_XS, s.muted))
                            .child(div().min_w_0().truncate().child(full))
                            .into_any_element(),
                    );
                }
                Item::Compaction { report } => {
                    let label = match report.state.as_str() {
                        "started" => loc.pick("开始压缩上下文", "Started context compaction"),
                        "completed" => loc.pick("上下文已压缩", "Context compacted"),
                        "failed" => loc.pick("上下文压缩失败", "Context compaction failed"),
                        "aborted" => loc.pick("上下文压缩已停止", "Context compaction stopped"),
                        _ => loc.pick("上下文压缩", "Context compaction"),
                    };
                    rows.push(
                        div()
                            .w_full()
                            .min_h(px(26.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(s.font_size(FS_CONTROL))
                            .text_color(s.muted)
                            .child(pro_icon(ProIcon::Note, ICON_SM, s.muted))
                            .child(label)
                            .into_any_element(),
                    );
                }
                Item::Diff { diff, .. } => {
                    rows.push(
                        self.render_diff((turn_id, ix), diff, s, cx)
                            .into_any_element(),
                    );
                }
                Item::RequestError { error } => {
                    let is_unconfirmed = error.status == kar::RequestDeliveryStatus::Unconfirmed;
                    let badge = if is_unconfirmed {
                        "送达结果未确认 · 未自动重放"
                    } else {
                        "交互答复未送达"
                    };
                    let (bg, icon_color) = if is_unconfirmed {
                        (s.pro.amber_soft, s.pro.amber)
                    } else {
                        (s.pro.red_soft, s.pro.red)
                    };
                    rows.push(
                        div()
                            .w_full()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(R_CARD))
                            .bg(bg)
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(div().pt(px(2.)).flex_none().child(pro_icon(
                                ProIcon::AlertTriangle,
                                ICON_SM,
                                icon_color,
                            )))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(s.font_size(FS_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.ink)
                                            .child(badge),
                                    )
                                    .when(!error.reason.trim().is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(s.font_size(FS_META))
                                                .text_color(s.text)
                                                .child(error.reason.trim().to_owned()),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    );
                }
            }
            ix += 1;
        }

        let show_work_disclosure = has_work || (running && reply_rows.is_empty());
        if show_work_disclosure {
            has_parts = true;
            let runtime = self.projected.info.as_ref().map_or("", |i| i.runtime.as_str());
            let headline = activity::turn_work_headline(turn, &turn_steps, runtime, running, loc);
            let mut process = div().w_full().min_w_0().flex().flex_col().items_start();
            let headline_el: AnyElement = if headline.active {
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .child(activity::shimmer(
                        SharedString::from(format!("turn-work-shimmer-{turn_id}")),
                        headline.label.clone().into(),
                        FS_CHAT_TOOL,
                        window,
                        cx,
                    ))
                    .into_any_element()
            } else {
                div()
                    .min_w_0()
                    .truncate()
                    .child(headline.label.clone())
                    .into_any_element()
            };
            let toggle = Tactile::inline(SharedString::from(format!("worked-grp-{turn_id}")), s)
                .aria(format!(
                    "{} · {}",
                    headline.label,
                    loc.pick("思考与执行过程", "Thinking and activity")
                ))
                .expanded(work_grp_open)
                .ml(px(-5.))
                .px(px(5.))
                .max_w_full()
                .h(px(26.))
                .gap(px(5.))
                .font_features(tnum_features())
                .text_size(s.font_size(FS_CHAT_TOOL))
                .line_height(s.line_height(LH_CHAT_TOOL))
                .ink(s.muted, s.ink)
                .child(headline_el)
                .when(has_work, |btn| {
                    btn.child(activity::chevron(
                        format!("turn-chevron-{turn_id}").into(),
                        work_grp_open,
                        s.faint,
                        window,
                        cx,
                    ))
                })
                .on_press(cx, move |this, _, cx| {
                    if has_work {
                        this.part_open.insert(work_grp_key, !work_grp_open);
                        cx.notify();
                    }
                });
            process = process.child(toggle);
            if has_work && work_fold.mounted() {
                // Keep the expanded activity disclosure at its natural height inside the main
                // chat timeline so expanded tool details (JsonViewer, diffs, logs) are never
                // sliced off by a 320px nested scroll trap.
                let content = div()
                    .id(SharedString::from(format!("turn-work-scroll-{turn_id}")))
                    .w_full()
                    .min_w_0()
                    .pl(px(14.))
                    .pr(px(4.))
                    .pt(px(4.))
                    .pb(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(work_rows);
                process = process.child(work_fold.wrap(0., content));
            }
            parts = parts.child(process);
        } else if let Some(label) = duration {
            has_parts = true;
            parts = parts.child(
                div()
                    .min_h(px(CTRL_SM_H))
                    .flex()
                    .items_center()
                    .font_features(tnum_features())
                    .text_size(s.font_size(FS_UI))
                    .text_color(s.muted)
                    .child(label),
            );
        }
        has_parts |= !reply_rows.is_empty();
        parts = parts.children(reply_rows);

        // ── Gather turn changed files ───────────────────────────────────────
        let checkpoint = turn.checkpoint.as_ref();
        let local = matches!(
            self.access_mode,
            ChatAccessMode::WriteController { .. }
                | ChatAccessMode::LocalReadOnlySubscriber { .. }
                | ChatAccessMode::ArchivedReadOnly { .. }
        );
        let has_after_tree = checkpoint.is_some_and(|cp| cp.after_tree.is_some());
        let aster_session = self.projected.info.as_ref().is_some_and(|info| crate::aster::is_aster(&info.runtime));
        let runtime_file = |path: &Path| aster_session && crate::aster::runtime_artifact(path);
        let has_checkpoint_changes = checkpoint.is_some_and(|cp| cp.files.iter().any(|c| !runtime_file(&c.path)));
        let reviewable = local && has_after_tree;
        let mut files = Vec::new();
        if let Some(cp) = checkpoint {
            for change in &cp.files {
                if runtime_file(&change.path) { continue; }
                let verb = match change.kind {
                    CheckpointChangeKind::Added => "新增",
                    CheckpointChangeKind::Modified => "修改",
                    CheckpointChangeKind::Deleted => "删除",
                };
                files.push((change.path.clone(), verb, reviewable));
            }
        }
        for (path, verb) in touched {
            let path = PathBuf::from(path);
            if !runtime_file(&path) && !files.iter().any(|(seen, _, _)| seen == &path) {
                files.push((path, verb, false));
            }
        }

        // ── What went wrong, in plain words ─────────────────────────────────
        if let Some(failure) = turn.failure.as_ref() {
            has_parts = true;
            let copy = describe_failure(failure);
            parts = parts.child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(R_CARD))
                    .bg(s.pro.red_soft)
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().pt(px(3.)).flex_none().child(pro_icon(
                        ProIcon::AlertTriangle,
                        ICON_SM,
                        s.pro.red,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .text_size(s.font_size(FS_UI))
                            .line_height(s.line_height(LH_UI))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.ink)
                                    .child(copy.title),
                            )
                            .when(!copy.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .line_height(s.line_height(LH_META))
                                        .text_color(s.text)
                                        .child(copy.detail),
                                )
                            })
                            .when_some(copy.hint, |d, hint| {
                                d.child(
                                    div()
                                        .text_size(s.font_size(FS_META))
                                        .text_color(s.muted)
                                        .child(hint),
                                )
                            }),
                    ),
            );
        }

        // ── Actions for the completed turn ──────────────────────────────────────
        let stopped = match turn.status {
            TurnStatus::Interrupted | TurnStatus::Aborted => Some(loc.pick("已停止", "Stopped")),
            TurnStatus::Failed if turn.failure.is_none() => Some(loc.pick("未完成", "Incomplete")),
            _ => None,
        };
        let writable_real = matches!(self.access_mode, ChatAccessMode::WriteController { .. })
            && !self.projected.is_demo;
        let idle = !self.turn_in_progress();
        let can_retry = matches!(
            turn.status,
            TurnStatus::Failed | TurnStatus::Interrupted | TurnStatus::Aborted
        ) && writable_real;
        let can_fork =
            !running && idle && writable_real && self.projected.can_fork && has_after_tree;
        let can_rollback_after = !running && idle && writable_real && has_after_tree;
        let can_undo_turn =
            !running && idle && writable_real && has_checkpoint_changes && turn_index == 0;
        let current_cid = self.current_chat_id();

        let copy_button = (!running)
            .then(|| self.copy_buttons.get(&turn_id).cloned())
            .flatten();

        let can_rewind_context = !running && idle && writable_real
            && self.projected.pending_requests.is_empty()
            && !self.projected.queued_inputs.iter().any(crate::kar_bridge::input_outstanding);
        let show_hold_rollback = (can_rollback_after && has_checkpoint_changes) || can_undo_turn;
        let show_extra_actions = show_hold_rollback || can_rewind_context;
        let turn_menu = Menu::TurnActions(turn_id);
        let turn_menu_open = self.open_menu == Some(turn_menu);

        let mut turn_menu_rows: Vec<AnyElement> = Vec::new();
        if let Some(chat_id) = current_cid.filter(|_| can_rewind_context) {
            let turns = &self.projected.turns;
            let head = turns.last().expect("rendered turn").id;
            let (target, count) = if self.projected.info.as_ref().is_some_and(|info| info.process_only) {
                (UndoTarget::ArchiveAndRestart, turns.len())
            } else {
                UndoTarget::before(turns, turn_index)
            };
            let confirmation = window.use_keyed_state(
                SharedString::from(format!("confirm-undo-{chat_id}-{turn_id}-{head}")),
                cx,
                |_, _| false,
            );
            if !turn_menu_open && *confirmation.read(cx) {
                confirmation.update(cx, |pending, _| *pending = false);
            }
            let armed = *confirmation.read(cx);
            let (label, sub, confirm_title, confirm_sub) = match target {
                UndoTarget::ArchiveAndRestart => (
                    loc.pick("归档并重新开始", "Archive and start over").to_owned(),
                    loc.pick("保留原对话与文件，在当前工作区开启新对话", "Keep history & files, start fresh here").to_owned(),
                    loc.pick("再次点击确认归档并新建", "Click again to archive & restart").to_owned(),
                    loc.pick("点击外部或按 Esc 取消", "Click outside or Esc to cancel").to_owned(),
                ),
                UndoTarget::KeepThrough(_) => {
                    let earlier_cut = count > turns.len() - turn_index;
                    let label = if earlier_cut {
                        loc.pick("退回上一已完成轮", "Return to last completed turn")
                    } else {
                        loc.pick("撤回对话", "Undo messages")
                    }
                    .to_owned();
                    let sub = match loc {
                        UiLocale::Zh => format!("保留工作区文件，撤回 {count} 轮对话"),
                        UiLocale::En if count == 1 => "Keep workspace files · undo 1 turn".into(),
                        UiLocale::En => format!("Keep workspace files · undo {count} turns"),
                    };
                    let confirm_title = match loc {
                        UiLocale::Zh => format!("再次点击确认撤回 {count} 轮"),
                        UiLocale::En if count == 1 => "Click again to undo 1 turn".into(),
                        UiLocale::En => format!("Click again to undo {count} turns"),
                    };
                    let confirm_sub = loc.pick("点击外部或按 Esc 取消", "Click outside or Esc to cancel").to_owned();
                    (label, sub, confirm_title, confirm_sub)
                }
            };
            let title_text = if armed { confirm_title } else { label };
            let desc_text = if armed { confirm_sub } else { sub };
            let row = Tactile::ghost(format!("rewind-ctx-{turn_id}"), s)
                .w_full()
                .px(px(10.))
                .py(px(7.))
                .radius(R_SM)
                .gap(px(9.))
                .items_start()
                .when(armed, |btn| {
                    btn.fills(s.pro.red_soft, s.pro.red_soft.blend(s.pro.red_ink.opacity(0.10)))
                        .ink(s.pro.red_ink, s.pro.red_ink)
                })
                .when(!armed, |btn| btn.ink(s.ink, s.ink))
                .aria(title_text.clone())
                .child(
                    div()
                        .pt(px(2.))
                        .flex_none()
                        .child(pro_icon(
                            ProIcon::Undo,
                            14.,
                            if armed { s.pro.red_ink } else { s.muted },
                        )),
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
                                .text_size(s.font_size(FS_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if armed { s.pro.red_ink } else { s.ink })
                                .child(title_text),
                        )
                        .child(
                            div()
                                .text_size(s.font_size(FS_TAG))
                                .text_color(if armed {
                                    s.pro.red_ink.opacity(0.82)
                                } else {
                                    s.muted
                                })
                                .child(desc_text),
                        ),
                )
                .on_press(cx, move |this, _, cx| {
                    if !armed {
                        confirmation.update(cx, |pending, cx| {
                            *pending = true;
                            cx.notify();
                        });
                    } else {
                        confirmation.update(cx, |pending, _| *pending = false);
                        this.close_menu(cx);
                        this.bridge.send(KarCommand::UndoChatTurns {
                            chat_id,
                            expected_head: head,
                            target,
                        });
                    }
                    cx.notify();
                });
            turn_menu_rows.push(row.into_any_element());
        }

        if let Some(chat_id) = current_cid.filter(|_| show_hold_rollback) {
            if !turn_menu_rows.is_empty() {
                turn_menu_rows.push(menu_divider(s).into_any_element());
            }
            let before = can_undo_turn && !(can_rollback_after && has_checkpoint_changes);
            let caption = if before {
                loc.pick("按住约一秒，恢复到本轮开始前的文件", "Hold 1s to restore files before this turn")
            } else {
                loc.pick("按住约一秒，恢复到本轮结束时的文件", "Hold 1s to restore files after this turn")
            };
            let label = if before {
                loc.pick("按住撤销文件改动", "Hold to undo files")
            } else {
                loc.pick("按住恢复工作区文件", "Hold to restore files")
            };
            let hold = self.rollback_hold_buttons.borrow_mut().entry((chat_id, turn_id, before)).or_insert_with(|| {
                let btn = cx.new(|cx| HoldToConfirm::new(format!("hold-rb-{chat_id}-{turn_id}"), label, window, cx)
                    .with_duration(Duration::from_millis(950))
                    .with_done_label(loc.pick("已确认", "Confirmed"))
                    .with_icon(Glyph::Undo)
                    .compact()
                    .danger());
                cx.subscribe(&btn, move |this, btn, event: &HoldEvent, cx| {
                    if *event == HoldEvent::Confirmed {
                        if matches!(this.access_mode, ChatAccessMode::WriteController { chat_id: id } if id == chat_id)
                            && !this.turn_in_progress()
                            && this.open_menu == Some(Menu::TurnActions(turn_id))
                        {
                            this.close_menu(cx);
                            this.bridge.send(KarCommand::RollbackToTurn { chat_id, turn_id, before });
                        }
                        btn.update(cx, |b, cx| b.reset(cx));
                    }
                }).detach();
                btn
            }).clone();
            turn_menu_rows.push(
                div()
                    .w_full()
                    .px(px(8.))
                    .pt(px(5.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .px(px(2.))
                            .text_size(s.font_size(FS_TAG))
                            .text_color(s.muted)
                            .child(caption),
                    )
                    .child(hold)
                    .into_any_element(),
            );
        }

        if finish_time.is_some() || copy_button.is_some() || stopped.is_some() || can_retry || can_fork || show_extra_actions
        {
            has_parts = true;
            parts = parts.child(
                div()
                    .w_full()
                    .min_w_0()
                    .min_h(px(CTRL_SM_H))
                    .mt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .when(
                        !window.last_input_was_keyboard()
                            && !window.last_input_was_touch()
                            && stopped.is_none()
                            && !can_retry
                            && !turn_menu_open,
                        |row| {
                            row.opacity(0.)
                                .group_hover(action_group.clone(), |hover| hover.opacity(1.))
                        },
                    )
                    .when_some(stopped, |row, note| {
                        row.child(
                            div()
                                .px(px(4.))
                                .text_size(s.font_size(FS_META))
                                .text_color(s.muted)
                                .child(note),
                        )
                    })
                    .when(can_retry, |row| {
                        row.child(
                            text_button_sm(format!("retry-{turn_id}"), loc.pick("重试", "Retry"), s)
                                .on_press(cx, move |this, _, cx| {
                                    this.retry_turn_with_same_uuid(turn_id, first_ask.clone(), cx)
                                }),
                        )
                    })
                    .when_some(copy_button, |row, button| {
                        row.child(copy_with_hint(
                            format!("reply-copy-tip-{turn_id}"),
                            loc.pick("复制本轮回复", "Copy entire response"),
                            button,
                        ))
                    })
                    .when_some(can_fork.then_some(current_cid).flatten(), |row, chat_id| {
                        row.child(
                            icon_button_sm(
                                format!("fork-{turn_id}"),
                                ProIcon::GitBranch,
                                loc.pick("从此处分叉新对话", "Fork thread from here"),
                                s,
                            )
                            .on_press(cx, move |this, _, _| {
                                this.bridge.send(KarCommand::ForkChatAt {
                                    chat_id,
                                    turn_id,
                                    model_override: None,
                                });
                            }),
                        )
                    })
                    .when(show_extra_actions && !turn_menu_rows.is_empty(), |row| {
                        let more_tip = loc.pick("更多本轮操作", "More turn actions");
                        let trigger = Tactile::ghost(format!("turn-actions-{turn_id}"), s)
                            .size(px(CTRL_SM_H))
                            .flex_none()
                            .radius(R_CTRL)
                            .justify_center()
                            .ink(s.muted, s.ink)
                            .lit(turn_menu_open)
                            .expanded(turn_menu_open)
                            .aria(more_tip)
                            .when(!turn_menu_open, |b| b.tip(more_tip))
                            .child(pro_icon(ProIcon::MoreHorizontal, ICON_XS, s.muted))
                            .on_press(cx, move |this, _, cx| {
                                this.toggle_menu(turn_menu, cx);
                            });
                        row.child(menu_host(
                            trigger,
                            self.render_menu(
                                turn_menu,
                                MenuPlacement::AboveStart,
                                256.,
                                turn_menu_rows,
                                s,
                                cx,
                            ),
                        ))
                    })
                    .when_some(finish_time, |row, time| {
                        let agent = self.client_reducer.turn_captures.get(&turn_id)
                            .filter(|cap| cap.chat_id.is_some() && cap.chat_id == self.projected.chat_id)
                            .map(|cap| {
                                let name = runtime_display_name(&cap.runtime_id);
                                match cap.model.as_deref().filter(|model| !model.is_empty()) {
                                    Some(model) => format!("{name} · {model}"),
                                    None => name,
                                }
                            });
                        row.child(
                            message_time::label(
                                SharedString::from(format!("reply-time-{turn_id}")),
                                time,
                                s,
                                agent,
                            )
                            .mx(px(4.)),
                        )
                    }),
            );
        }

        // ── T3 Code Turn Changed Files Card (`3 changed files  +71 -2  ⌄  [± Open diff]`) ─
        if !files.is_empty() {
            has_parts = true;
            parts = parts.child(self.render_changed_files(turn_id, turn_index, files, s, cx));
        }
        if inline_review && let Some(review) = self
            .turn_review
            .as_ref()
            .filter(|r| r.key.turn == turn_id && Some(r.key.chat) == self.current_chat_id())
        {
            parts = parts.child(self.render_file_review(review, false, s, cx));
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(asked)
            .when(has_parts, |d| d.child(parts))
    }

    /// Keep the document intact so table, code and selection share one Markdown parse.
    pub(crate) fn render_assistant_markdown_blocks(
        &self,
        turn_id: Uuid,
        item_ix: usize,
        text: &str,
        streaming: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .text_size(s.font_size(FS_READ))
            .line_height(s.line_height(LH_READ))
            .text_color(s.ink.opacity(0.94))
            .child(reply_stream::ReplyMarkdown {
                turn_id,
                item_ix,
                source: text.to_owned().into(),
                streaming,
                muted: s.muted,
                copy_label: self.ui_locale.pick("复制代码", "Copy code"),
                workbench: cx.weak_entity(),
            })
    }

    fn part_is_open(&self, key: (Uuid, usize), default_open: bool) -> bool {
        self.part_open.get(&key).copied().unwrap_or(default_open)
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn render_step_text(
        &self,
        key: (Uuid, usize),
        text: &str,
        label: &str,
        active: bool,
        default_open: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.part_is_open(key, default_open);
        let body = reply_stream::ReasoningText {
            turn_id: key.0,
            step_ix: key.1,
            source: SharedString::from(text.to_owned()),
            active,
            font_size: s.font_size(FS_CHAT_TOOL),
            line_height: s.line_height(LH_CHAT_TOOL),
            color: s.muted,
        }
        .into_any_element();
        let visual_lines: f32 = text
            .split('\n')
            .map(|line| ((line.chars().count().max(1) as f32) / 40.).ceil())
            .sum::<f32>()
            .max(1.);
        let estimate = 28. + visual_lines * (LH_CONTROL + 2.);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(
                activity::activity_line(
                    SharedString::from(format!("think-{}-{}", key.0, key.1)),
                    label.to_owned(),
                    if active { activity::Phase::Running } else { activity::Phase::Ended },
                    open,
                    s,
                    window,
                    cx,
                )
                .on_press(cx, move |this, _, cx| {
                    this.part_open.insert(key, !open);
                    cx.notify();
                }),
            )
            .child(disclosure_body(
                SharedString::from(format!("think-body-{}-{}", key.0, key.1)),
                open,
                estimate,
                body,
                s,
            ))
    }

    fn render_diff(
        &self,
        key: (Uuid, usize),
        diff: &str,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = parse_diff(diff);
        let open = self.part_is_open(key, key.1 >= 999_000);
        let file = if view.file.is_empty() {
            "工作区文件变更".to_owned()
        } else {
            view.file.clone()
        };
        let label = format!("修改了 {file}　+{} −{}", view.added, view.removed);

        let parsed_hunks = if open {
            parse_unified_diff_hunks(diff)
        } else {
            Vec::new()
        };
        let shown = view.lines.len().min(DETAIL_MAX_LINES * 2);
        let code_size = crate::ui_primitives::effective_code_font_size(cx);
        let line_height = (code_size * 1.5).round();

        let body_el: AnyElement = if open && !parsed_hunks.is_empty() {
            let cache_k = format!("turn-patch-{}-{}", key.0, key.1);
            let file_for_pr = file.clone();
            let pr = self
                .patch_review_cache
                .borrow_mut()
                .entry(cache_k)
                .or_insert_with(|| {
                    let hunks = parsed_hunks
                        .iter()
                        .map(|h| PatchHunk {
                            line: h.start_line,
                            before: h.before.clone(),
                            after: h.after.clone(),
                            decision: PatchDecision::Pending,
                        })
                        .collect();
                    cx.new(|cx| {
                        PatchReview::new(
                            format!("turn-pr-{}-{}", key.0, key.1),
                            file_for_pr,
                            hunks,
                            cx,
                        ).read_only(mono_font(cx))
                    })
                })
                .clone();
            div().w_full().py(px(2.)).child(pr).into_any_element()
        } else {
            let mono = mono_font(cx);
            let mut body = div()
                .id(SharedString::from(format!("diff-scroll-{}-{}", key.0, key.1)))
                .w_full()
                .py(px(4.))
                .rounded(px(R_CTRL))
                .bg(s.soft)
                .overflow_x_scroll()
                .flex()
                .flex_col()
                .font_family(mono)
                .text_size(px(code_size))
                .line_height(px(line_height));
            for line in view.lines.iter().take(shown) {
                let (sign, text, ink, wash) = match line {
                    DiffLine::Added(text) => ("+", text, s.pro.green_ink, s.pro.green_soft),
                    DiffLine::Removed(text) => ("−", text, s.pro.red_ink, s.pro.red_soft),
                    DiffLine::Context(text) => (" ", text, s.muted, transparent_black()),
                };
                body = body.child(
                    div()
                        .w_full()
                        .min_w_full()
                        .px(px(12.))
                        .bg(wash)
                        .flex()
                        .gap(px(8.))
                        .text_color(ink)
                        .child(div().w(px(8.)).flex_none().child(sign))
                        .child(div().flex_1().min_w_0().whitespace_nowrap().child(text.clone())),
                );
            }
            if view.lines.len() > shown {
                body = body.child(
                    div()
                        .px(px(12.))
                        .pt(px(4.))
                        .font_features(tnum_features())
                        .text_color(s.faint)
                        .child(format!("还有 {} 行", view.lines.len() - shown)),
                );
            }
            body.into_any_element()
        };

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(
                disclosure_line(
                    SharedString::from(format!("diff-{}-{}", key.0, key.1)),
                    pro_icon(ProIcon::Code, ICON_SM, s.muted),
                    label,
                    open,
                    s,
                )
                .on_press(cx, move |this, _, cx| {
                    this.part_open.insert(key, !open);
                    cx.notify();
                }),
            )
            .child(disclosure_body(
                SharedString::from(format!("diff-body-{}-{}", key.0, key.1)),
                open,
                (shown as f32 * line_height + 36.).max(120.),
                body_el,
                s,
            ))
    }

    fn render_changed_files(
        &self,
        turn: Uuid,
        index: usize,
        files: Vec<(PathBuf, &'static str, bool)>,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let workspace = self.effective_workspace_dir();
        let count = files.len();
        let default_open = !self.bottom_terminal_open
            && (matches!(self.access_mode, ChatAccessMode::DemoShowcase)
                || (count <= 4 && index + 1 == self.projected.turns.len()));
        let open = self
            .expanded_turn_changes
            .get(&turn)
            .copied()
            .unwrap_or(default_open);

        let count_label = match loc {
            crate::ui_primitives::UiLocale::En => format!(
                "{count} {}",
                if count == 1 {
                    "changed file"
                } else {
                    "changed files"
                }
            ),
            crate::ui_primitives::UiLocale::Zh => format!("{count} 个文件变更"),
        };

        let mut rows_col = div()
            .w_full()
            .px(px(10.))
            .pb(px(8.))
            .pt(px(2.))
            .border_t_1()
            .border_color(s.line_soft)
            .flex()
            .flex_col()
            .gap(px(2.));

        for (ix, (path, verb, reviewable)) in files.into_iter().enumerate() {
            let name = path.display().to_string();
            let office = OfficeKind::for_path(&path);
            let full = workspace.join(&path);
            let can_open_local = !matches!(
                self.access_mode,
                ChatAccessMode::HttpReadOnly { .. } | ChatAccessMode::RemoteController { .. }
            ) && full.is_file();
            let verb_localized = match verb {
                "新增" => loc.pick("新增", "Added"),
                "删除" => loc.pick("删除", "Deleted"),
                _ => loc.pick("修改", "Modified"),
            };

            let leading_icon = match office {
                Some(kind) => crate::ui_primitives::render_office_chip(kind, s).into_any_element(),
                None => render_file_diff_icon(16., s.muted).into_any_element(),
            };

            let row_btn = Tactile::ghost(SharedString::from(format!("file-{turn}-{ix}")), s)
                .flex_1()
                .min_w_0()
                .h(px(36.))
                .px(px(8.))
                .gap(px(10.))
                .child(leading_icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(s.font_size(FS_UI))
                        .text_color(s.ink)
                        .child(name.clone()),
                )
                .when(office.is_some() && can_open_local, |btn| {
                    btn.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(s.font_size(FS_META))
                            .text_color(s.pro.accent_info)
                            .child(loc.pick("打开阅读", "Open")),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(verb_localized),
                );

            // Office & PDF documents always open directly in Kwrok's built-in Kantor Office editor
            // on click so generated articles/reports/sheets are immediately readable!
            if office.is_some() && can_open_local {
                let open_full = full.clone();
                let open_btn = row_btn
                    .aria(format!("在内置文档中打开 {name}"))
                    .tip(loc.pick("在右侧内置文档编辑器中打开阅读与编辑", "Open in built-in Office editor"))
                    .on_press(cx, move |this, window, cx| {
                        this.open_office_file_tab(open_full.clone(), false, None, window, cx);
                    });
                let mut line_row = div().w_full().flex().items_center().gap(px(4.)).child(open_btn);
                if reviewable && let Some(chat) = self.current_chat_id() {
                    let key = crate::turn_review::ReviewKey {
                        chat,
                        turn,
                        index,
                        path,
                    };
                    let active = self.turn_review.as_ref().is_some_and(|r| r.key == key);
                    line_row = line_row.child(
                        Tactile::ghost(SharedString::from(format!("file-diff-{turn}-{ix}")), s)
                            .h(px(28.))
                            .px(px(8.))
                            .lit(active)
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .tip(loc.pick("查看本轮大纲与文本变更", "View text summary"))
                            .child(loc.pick("大纲", "Diff"))
                            .on_press(cx, move |this, win, cx| {
                                if this.turn_review.as_ref().is_some_and(|r| r.key == key) {
                                    this.close_file_review(win, cx);
                                } else {
                                    this.open_checkpoint_review(key.clone());
                                }
                                cx.notify();
                            }),
                    );
                }
                rows_col = rows_col.child(line_row);
                continue;
            }

            let row_btn = row_btn.w_full();
            let row_btn = if reviewable && let Some(chat) = self.current_chat_id() {
                let key = crate::turn_review::ReviewKey {
                    chat,
                    turn,
                    index,
                    path,
                };
                let active = self.turn_review.as_ref().is_some_and(|r| r.key == key);
                row_btn
                    .lit(active)
                    .aria(format!("查看本轮差异 {name}"))
                    .on_press(cx, move |this, win, cx| {
                        if this.turn_review.as_ref().is_some_and(|r| r.key == key) {
                            this.close_file_review(win, cx);
                        } else {
                            this.open_checkpoint_review(key.clone());
                        }
                        cx.notify();
                    })
            } else if can_open_local {
                row_btn.on_press(cx, move |this, window, cx| {
                    if office.is_some() {
                        this.open_office_file_tab(full.clone(), false, None, window, cx);
                    } else {
                        this.open_workspace_code_tab(path.clone(), cx);
                    }
                })
            } else {
                row_btn.inert().tip(loc.pick(
                    "此文件没有可读取的本地差异",
                    "No local diff is available for this file",
                ))
            };
            rows_col = rows_col.child(row_btn);
        }

        frosted_card(s)
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                Tactile::ghost(
                    SharedString::from(format!("turn-files-fold-{turn}-button")),
                    s,
                )
                .h(px(ROW_H))
                .w_full()
                .px(px(14.))
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_features(tnum_features())
                        .text_size(s.font_size(FS_CONTROL))
                        .font_weight(FontWeight::MEDIUM)
                        .child(count_label),
                )
                .child(pro_icon(
                    if open {
                        ProIcon::ChevronUp
                    } else {
                        ProIcon::ChevronDown
                    },
                    14.,
                    s.muted,
                ))
                .on_press(cx, move |this, _, cx| {
                    this.expanded_turn_changes.insert(turn, !open);
                    cx.notify();
                }),
            )
            .child(pro_fold(
                SharedString::from(format!("turn-files-fold-{turn}")),
                open,
                count as f32 * 38. + 12.,
                0.,
                move || rows_col.into_any_element(),
            ))
    }

    pub(crate) fn close_file_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_review = None;
        if self.access_mode.is_writable() {
            self.composer_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
        }
        cx.notify();
    }

    fn render_file_review(
        &self,
        review: &crate::turn_review::FileReview,
        in_rail: bool,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = &review.key;
        let loc = self.ui_locale;
        let name = key.path.display().to_string();
        let label = match loc {
            crate::ui_primitives::UiLocale::Zh => format!("第 {} 轮差异", key.index + 1),
            crate::ui_primitives::UiLocale::En => format!("Turn {} diff", key.index + 1),
        };
        let office_full = OfficeKind::for_path(&key.path)
            .map(|_| self.effective_workspace_dir().join(&key.path))
            .filter(|p| {
                !matches!(
                    self.access_mode,
                    ChatAccessMode::HttpReadOnly { .. } | ChatAccessMode::RemoteController { .. }
                ) && p.is_file()
            });
        let mut panel = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .when(in_rail, |d| {
                d.h_full()
                    .bg(crate::ui_primitives::material::panel_surface(s))
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .when(!in_rail, |d| {
                d.rounded(px(12.)).border_1().border_color(s.line).bg(s.surface)
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .min_h(px(if in_rail { 44. } else { 32. }))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(s.line_soft)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(render_file_diff_icon(15., s.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(s.font_size(FS_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.ink)
                            .child(name.clone()),
                    )
                    .when_some(office_full, |hdr, full_path| {
                        hdr.child(
                            soft_button_sm(
                                "open-review-office-doc",
                                loc.pick("在内置文档中打开", "Open in Office"),
                                s,
                            )
                            .on_press(cx, move |this, win, cx| {
                                this.open_office_file_tab(full_path.clone(), false, None, win, cx);
                            }),
                        )
                    })
                    .child(div().text_size(s.font_size(FS_META)).text_color(s.muted).child(label))
                    .child(
                        icon_button(
                            "close-turn-file-diff",
                            ProIcon::Close,
                            loc.pick("收起差异", "Close diff"),
                            s,
                        )
                        .on_press(cx, |this, win, cx| this.close_file_review(win, cx)),
                    ),
            );
        match &review.patch {
            Some(Ok(lines)) if !lines.is_empty() => {
                let lines = lines.clone();
                let count = lines.len();
                let palette = *s;
                let mono = mono_font(cx);
                let code_size = crate::ui_primitives::effective_code_font_size(cx);
                let row_height = px((code_size * 1.6).round());
                panel = panel.child(
                    uniform_list(
                        SharedString::from(format!("review-lines-{}-{}", key.turn, name)),
                        count,
                        move |range, _, _| {
                            range
                                .map(|ix| {
                                    let line = &lines[ix];
                                    let (ink, bg) = match line.as_bytes().first() {
                                        Some(b'+') => {
                                            (palette.pro.green_ink, palette.pro.green_soft)
                                        }
                                        Some(b'-') => (palette.pro.red_ink, palette.pro.red_soft),
                                        Some(b'@') => (palette.muted, palette.soft),
                                        _ => (palette.text, palette.surface),
                                    };
                                    div()
                                        .px(px(9.))
                                        .h(row_height)
                                        .line_height(row_height)
                                        .text_size(px(code_size))
                                        .font_family(mono.clone())
                                        .whitespace_nowrap()
                                        .bg(bg)
                                        .text_color(ink)
                                        .child(line.clone())
                                })
                                .collect()
                        },
                    )
                    .when(in_rail, |d| d.flex_1().min_h_0())
                    .when(!in_rail, |d| d.h(row_height * count.min(10) as f32))
                    .w_full()
                    .with_horizontal_sizing_behavior(
                        gpui::ListHorizontalSizingBehavior::Unconstrained,
                    ),
                );
            }
            result => {
                let detail = match result {
                    None => "正在读取本轮检查点…",
                    Some(Err(err)) => err.as_str(),
                    _ => "此文件没有可显示的文本行。",
                };
                panel = panel.child(
                    div()
                        .px(px(9.))
                        .py(px(6.))
                        .text_size(s.font_size(FS_META))
                        .text_color(s.muted)
                        .child(detail.to_owned()),
                );
            }
        }
        let path = key.path.clone();
        let full = self.effective_workspace_dir().join(&path);
        let intro = match loc {
            crate::ui_primitives::UiLocale::Zh => {
                format!("关于第 {} 轮对 {} 的改动，", key.index + 1, name)
            }
            crate::ui_primitives::UiLocale::En => {
                format!("About the change to {} in turn {}, ", name, key.index + 1)
            }
        };
        panel.child(
            div()
                .px(px(6.))
                .py(px(6.))
                .flex_none()
                .border_t_1()
                .border_color(s.line_soft)
                .flex()
                .items_center()
                .justify_between()
                .child(div().when(full.is_file(), |d| {
                    d.child(
                        text_button(
                            "turn-review-source",
                            loc.pick("打开当前文件", "Open current file"),
                            s,
                        )
                        .on_press(cx, move |this, win, cx| {
                            if OfficeKind::for_path(&full).is_some() {
                                this.open_office_file_tab(full.clone(), false, None, win, cx);
                            } else {
                                this.open_workspace_code_tab(path.clone(), cx);
                            }
                        }),
                    )
                }))
                .when(self.access_mode.is_writable(), |d| {
                    d.child(
                        soft_button(
                            "follow-up-turn-file",
                            loc.pick("追问此改动", "Ask about this change"),
                            s,
                        )
                        .aria(loc.pick("追问此改动", "Ask about this change"))
                        .on_press(cx, move |this, win, cx| {
                            this.turn_review = None;
                            this.composer_editor.update(cx, |ed, cx| {
                                let draft = ed.value();
                                if !draft.starts_with(&intro) {
                                    ed.set_value(format!("{intro}{draft}"), win, cx);
                                }
                                ed.focus(win, cx);
                            });
                            cx.notify();
                        }),
                    )
                }),
        )
    }

    // ── Decisions (Permissions + Full Structured QuestionForm) ──────────────

    fn render_decision_card(
        &mut self,
        request: PendingRequest,
        total: usize,
        compact: bool,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let agent = runtime_display_name(&self.effective_runtime());
        let mono = mono_font(cx);
        let permission = request.kind == RequestKind::Permission;
        let heading = if permission {
            match loc {
                UiLocale::Zh => format!("{agent} 请求授权"),
                UiLocale::En => format!("{agent} requests approval"),
            }
        } else {
            format!("{} · {agent}", loc.pick("需要你的答复", "Input needed"))
        };

        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .text_size(s.font_size(FS_TAG))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(s.muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(if permission {
                        pro_icon(ProIcon::Shield, ICON_SM, s.pro.amber_ink)
                    } else {
                        crate::ui_primitives::render_plan_todo_icon(
                            ICON_SM,
                            crate::ui_primitives::grok_amber(s.dark),
                        )
                    })
                    .child(heading),
            )
            .when(total > 1, |d| {
                d.child(format!(
                    "+{} {}",
                    total - 1,
                    loc.pick("项待处理", "pending")
                ))
            });

        let card = frosted_card(s)
            .w_full()
            .min_h_0()
            .p(px(if compact { 8. } else if permission { 12. } else { 14. }))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(head);

        if request.kind == RequestKind::Question {
            let content = self.render_question_fields(
                div().w_full().flex().flex_col().gap(px(8.)),
                request,
                s,
                window,
                cx,
            );
            return card.child(content);
        }

        let controls = request.controls();
        let reason = request.body["reason"]
            .as_str()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned);
        let mut detail = div().w_full().flex().flex_col().gap(px(6.));
        if let Some(reason) = reason {
            detail = detail.child(decision_question(reason, s));
        }

        let mut facts = request_facts(&request, loc);
        if request.method == "item/permissions/requestApproval"
            && controls.resources.is_empty()
            && let Some(permissions) = request.body.get("permissions")
        {
            facts.push((loc.pick("权限", "Permissions"), permissions.to_string()));
        }
        for res in &controls.resources {
            let label = match res.id {
                kar::ResourceId::Read(_) => loc.pick("读取", "Read"),
                kar::ResourceId::Write(_) => loc.pick("写入", "Write"),
                kar::ResourceId::Network => loc.pick("网络", "Network"),
                kar::ResourceId::Entry(_) => loc.pick("文件权限", "File permission"),
            };
            facts.push((
                label,
                res.value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| res.value.to_string()),
            ));
        }
        if !facts.is_empty() {
            detail = detail.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(R_CTRL))
                    .bg(s.soft)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .children(facts.into_iter().map(|(label, value)| {
                        div()
                            .w_full()
                            .font_family(mono.clone())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(format!("{label}  {value}"))
                    })),
            );
        }

        let accepted = &controls.decisions;
        let first_of =
            |wanted: &[PermissionDecision]| wanted.iter().copied().find(|d| accepted.contains(d));
        let refuse = first_of(&[PermissionDecision::Deny, PermissionDecision::Cancel]);
        let allow = first_of(&[
            PermissionDecision::AllowOnce,
            PermissionDecision::AllowForTurn,
        ]);
        let allow_more = first_of(&[
            PermissionDecision::AllowForSession,
            PermissionDecision::AllowAlways,
        ]);
        let decide = |decision: PermissionDecision| {
            let req = request.clone();
            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.submit_permission_decision(req.clone(), decision, cx);
            }
        };

        let button_padding = if compact { 6. } else { 12. };
        let mut actions = div()
            .pt(px(2.))
            .w_full()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.));
        for (i, choice) in accepted.iter().copied().enumerate() {
            if ![refuse, allow, allow_more].contains(&Some(choice)) {
                actions = actions.child(
                    text_button_sm(("decision-alternative", i), permission_label(choice, loc), s)
                        .h(px(CTRL_H))
                        .px(px(button_padding))
                        .on_press(cx, decide(choice)),
                );
            }
        }
        if let Some(decision) = refuse {
            actions = actions.child(
                Tactile::soft("decision-refuse", s)
                    .fills(s.pro.red_soft, s.pro.red.opacity(0.22))
                    .h(px(CTRL_H))
                    .px(px(button_padding))
                    .radius(R_CTRL)
                    .justify_center()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.pro.red_ink)
                    .child(permission_label(decision, loc))
                    .on_press(cx, decide(decision)),
            );
        }
        let mut policy_rows = div().w_full().flex().flex_wrap().gap(px(6.));
        for (pix, pol) in controls.policies.iter().enumerate() {
            let label = policy_option_label(pol, pix, loc);
            let choice = pol.choice;
            let req = request.clone();
            policy_rows = policy_rows.child(
                Tactile::soft(("decision-policy", pix), s)
                    .h(px(CTRL_H))
                    .px(px(button_padding))
                    .radius(R_CTRL)
                    .justify_center()
                    .child(label)
                    .on_press(cx, move |this, _, cx| {
                        this.submit_policy_choice(req.clone(), choice, cx);
                    }),
            );
        }
        if let Some(decision) = allow_more {
            actions = actions.child(
                Tactile::soft("decision-allow-more", s)
                    .h(px(CTRL_H))
                    .px(px(button_padding))
                    .radius(R_CTRL)
                    .justify_center()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.ink)
                    .child(match decision {
                        PermissionDecision::AllowAlways => loc.pick("总是允许", "Allow always"),
                        _ => loc.pick("本次会话允许", "Allow session"),
                    })
                    .on_press(cx, decide(decision)),
            );
        }
        if let Some(decision) = allow {
            actions = actions.child(
                Tactile::primary("decision-allow", s)
                    .fills(s.primary, s.primary.opacity(0.9))
                    .h(px(CTRL_H))
                    .px(px(button_padding + 2.))
                    .radius(R_CTRL)
                    .justify_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.on_primary)
                    .child(permission_label(decision, loc))
                    .on_press(cx, decide(decision)),
            );
        }

        card.child(
            div()
                .id("approval-details")
                .min_h(px(24.))
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(detail.when(!controls.policies.is_empty(), |d| d.child(policy_rows))),
        )
        .child(actions)
    }

    fn claim_pending_request(
        &mut self,
        request: &PendingRequest,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = format!("{:?}:{}", request.cursor, request.id);
        if !self.submitted_request_ids.insert(key) {
            return false;
        }
        self.projected
            .pending_requests
            .retain(|r| !(r.cursor == request.cursor && r.id == request.id));
        cx.notify();
        true
    }

    pub(crate) fn submit_permission_decision(
        &mut self,
        request: PendingRequest,
        decision: PermissionDecision,
        cx: &mut Context<Self>,
    ) {
        if !self.claim_pending_request(&request, cx) {
            return;
        }
        self.bridge
            .send(KarCommand::DecidePermission { request, decision });
    }

    pub(crate) fn submit_policy_choice(
        &mut self,
        request: PendingRequest,
        choice: kar::PolicyChoice,
        cx: &mut Context<Self>,
    ) {
        if !self.claim_pending_request(&request, cx) {
            return;
        }
        self.bridge
            .send(KarCommand::SelectPolicy { request, choice });
    }

    pub(crate) fn submit_question_answer(
        &mut self,
        request: PendingRequest,
        reply: kar::QuestionReply,
        cx: &mut Context<Self>,
    ) {
        if !self.claim_pending_request(&request, cx) {
            return;
        }
        self.bridge
            .send(KarCommand::AnswerQuestion { request, reply });
    }

    pub(crate) fn handle_dropped_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut attached_files = 0usize;
        let mut inserted_dirs: Vec<String> = Vec::new();
        for path in paths {
            if path.is_file() {
                if !self.pending_attachments.contains(path) {
                    self.pending_attachments.push(path.clone());
                    attached_files += 1;
                }
            } else if path.is_dir() {
                inserted_dirs.push(path.display().to_string());
            }
        }
        if !inserted_dirs.is_empty() {
            let suffix = inserted_dirs
                .iter()
                .map(|p| format!("@{p}"))
                .collect::<Vec<_>>()
                .join(" ");
            self.composer_editor.update(cx, |ed, cx| {
                let cur = ed.value().to_owned();
                let next = if cur.trim().is_empty() {
                    format!("{suffix} ")
                } else if cur.ends_with(char::is_whitespace) {
                    format!("{cur}{suffix} ")
                } else {
                    format!("{cur} {suffix} ")
                };
                ed.set_value(next, window, cx);
                ed.focus(window, cx);
            });
        } else if attached_files > 0 {
            self.composer_editor
                .update(cx, |ed, cx| ed.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn handle_dropped_paths_in_office(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut fallback_chat = Vec::new();
        for path in paths {
            if OfficeKind::for_path(path).is_some() {
                self.open_office_file_tab(path.clone(), false, None, window, cx);
            } else {
                fallback_chat.push(path.clone());
            }
        }
        if !fallback_chat.is_empty() {
            self.handle_dropped_paths(&fallback_chat, window, cx);
        } else {
            cx.notify();
        }
    }
}

/// Returns `true` when any subsequent visible turn item on the same stream has already
/// appeared after `ix`, meaning the reasoning/message block at `ix` is no longer the live
/// streaming tail and must not keep displaying a blinking `▍` streaming cursor.
pub(crate) fn has_later_visible_turn_item(
    items: &[kar::chat::TimelineItem],
    ix: usize,
    source: &kar::observe::Agent,
) -> bool {
    items.get(ix + 1..).is_some_and(|rest| {
        rest.iter().any(|next| {
            if &next.source != source {
                return false;
            }
            match &next.item {
                Item::Message { text, .. } => !text.trim().is_empty(),
                _ => true,
            }
        })
    })
}

fn permission_label(decision: PermissionDecision, loc: UiLocale) -> &'static str {
    match decision {
        PermissionDecision::AllowOnce => loc.pick("允许一次", "Allow once"),
        PermissionDecision::AllowForTurn => loc.pick("本轮允许", "Allow for this turn"),
        PermissionDecision::AllowForSession => loc.pick("本次会话允许", "Allow for this session"),
        PermissionDecision::AllowAlways => loc.pick("总是允许", "Always allow"),
        PermissionDecision::Deny => loc.pick("拒绝", "Decline"),
        PermissionDecision::DenyAlways => loc.pick("总是拒绝", "Always decline"),
        PermissionDecision::Cancel => loc.pick("取消", "Cancel"),
    }
}

fn policy_option_label(pol: &PolicyOption, idx: usize, loc: UiLocale) -> String {
    pol.details["name"]
        .as_str()
        .or_else(|| pol.details["label"].as_str())
        .or_else(|| pol.details["title"].as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{} {}", loc.pick("策略", "Policy"), idx + 1))
}

fn timeline_top_fade(scroll: ScrollHandle, surface: Hsla) -> impl IntoElement {
    let glass = crate::ui_primitives::material::native_glass();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let opacity = (-f32::from(scroll.offset().y) / LH_READ).clamp(0., 1.);
            // Over translucent native glass, stacking a full-opacity surface drop-shadow
            // double-tints the top band darker than the rest of the pane; keep it feather-light.
            let effective = if glass { opacity * 0.24 } else { opacity };
            if effective > 0. {
                // A feather in the reading surface's own color only softens the scrolling
                // ink. A color gradient also dithers the empty pixels across the whole pane.
                let height = bounds.size.height;
                let feather = Bounds::new(
                    point(bounds.left() - height, bounds.top() - height),
                    size(bounds.size.width + 2. * height, 1.5 * height),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_drop_shadows(feather, Corners::default(), &[BoxShadow {
                        color: surface.opacity(effective),
                        blur_radius: height / 6.,
                        offset: Point::default(),
                        spread_radius: px(0.),
                        inset: false,
                    }]);
                });
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(px(LH_READ))
}

// The reference caps the content itself at 46rem, with the viewport gutters outside it.
fn chat_lane_gutter(width: f32, window: &Window) -> f32 {
    if f32::from(window.viewport_size().width) < 640. {
        12.
    } else {
        (12. + (width - 360.) * 0.12).clamp(12., 48.)
    }
}

fn chat_content_lane(width: f32, thread_w: f32, window: &Window) -> Div {
    let gutter = chat_lane_gutter(width, window);
    div()
        .w_full()
        .mx_auto()
        .max_w(px(thread_w + 2. * gutter))
        .px(px(gutter))
}

/// Minimum height reserved for the latest turn in a multi-turn conversation so a newly
/// sent prompt lifts into the upper reading viewport with spacious streaming room below
/// (matching Antigravity), rather than hugging the bottom composer. Once the reply grows
/// taller than this canvas, `min_h` naturally yields with zero extra bottom void.
fn last_turn_canvas_min_height(viewport_h: f32) -> f32 {
    if viewport_h <= 160. {
        return 0.;
    }
    (viewport_h - 96.).clamp(120., (viewport_h - 24.).max(120.))
}

fn turn_matches_search(turn: &ChatTurn, query_lc: &str) -> bool {
    if query_lc.is_empty() {
        return false;
    }
    turn.items.iter().any(|entry| match &entry.item {
        Item::Message { text, .. } => text.to_lowercase().contains(query_lc),
        Item::Diff { diff, .. } => diff.to_lowercase().contains(query_lc),
        Item::Tool { activity, .. } => {
            activity
                .name
                .as_deref()
                .is_some_and(|n| n.to_lowercase().contains(query_lc))
                || activity
                    .tool_name
                    .as_deref()
                    .is_some_and(|n| n.to_lowercase().contains(query_lc))
        }
        Item::RequestError { error } => format!("{error:?}").to_lowercase().contains(query_lc),
        _ => false,
    })
}

fn matching_turn_indices(turns: &[ChatTurn], query_lc: &str) -> Vec<usize> {
    if query_lc.is_empty() {
        return Vec::new();
    }
    turns
        .iter()
        .enumerate()
        .filter_map(|(ix, turn)| turn_matches_search(turn, query_lc).then_some(ix))
        .collect()
}

struct UserInput<'a> {
    index: usize,
    text: &'a str,
    id: Option<Uuid>,
    primary: bool,
}

fn user_inputs(turn: &ChatTurn) -> impl Iterator<Item = UserInput<'_>> {
    let mut needs_primary = !turn.native_continuation;
    turn.items.iter().enumerate().filter_map(move |(index, entry)| {
        let Item::Message { role: KarRole::User, text, provider_id, .. } = &entry.item else {
            return None;
        };
        // Older imports can lack a source ID or carry the session ID from before a resume.
        // An actual child path or registered ACP child identifies a delegated prompt.
        if !entry.source.path.is_empty()
            || entry
                .source
                .session_id
                .as_ref()
                .is_some_and(|id| turn.child_sessions.contains_key(id))
        {
            return None;
        }
        let native_id = provider_id.as_deref().and_then(|id| Uuid::parse_str(id).ok());
        let steered = native_id.is_some_and(|id| {
            turn.steered_inputs.contains_key(&id) || turn.steered_attachments.contains_key(&id)
        });
        let primary = needs_primary && !steered;
        if primary {
            needs_primary = false;
        }
        let id = if primary { Some(turn.id) } else { native_id };
        Some(UserInput { index, text, id, primary })
    })
}

fn original_user_text<'a>(
    text: &'a str,
    target: Option<&SelectionTarget>,
    attachments: &[kar::chat::Attachment],
) -> &'a str {
    let mut text = text;
    if !attachments.is_empty()
        && let Some((body, footer)) = text.rsplit_once("\n\nAttached files (JSON):\n")
        && let Ok(references) = serde_json::from_str::<Vec<serde_json::Value>>(footer)
    {
        let files = attachments.iter().filter(|a| a.kind == AttachmentKind::File);
        let matches = !references.is_empty()
            && files.clone().count() == references.len()
            && files.zip(&references).all(|(file, reference)| {
                let suffix =
                    std::path::PathBuf::from(file.id.to_string()).join("content").join(&file.name);
                reference["name"].as_str() == Some(&file.name)
                    && reference["mime"].as_str() == Some(&file.mime)
                    && reference["path"]
                        .as_str()
                        .is_some_and(|path| std::path::Path::new(path).ends_with(suffix))
            });
        if matches {
            text = body;
        }
    }
    target
        .and_then(|target| text.strip_prefix(&target.compose_prompt("")))
        .unwrap_or_else(|| strip_selection_envelope(text))
}

#[allow(clippy::too_many_arguments)]
fn user_bubble(
    key: &str,
    text: &str,
    sent_at: Option<u64>,
    use_24h: bool,
    loc: UiLocale,
    s: &StudioPalette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let group = SharedString::from(format!("user-message-{key}"));
    let hovered = window.use_keyed_state(group.clone(), cx, |_, _| false);
    let focus =
        window.use_keyed_state(SharedString::from(format!("{group}-focus")), cx, |_, cx| {
            cx.focus_handle()
        });
    let focus = focus.read(cx).clone();
    let keyboard_focus = window.last_input_was_keyboard() && focus.contains_focused(window, cx);
    let text = SharedString::from(text.to_owned());
    let bubble_content: AnyElement =
        if let Some(range) = crate::ui_primitives::leading_amber_command_range(&text) {
            StyledText::new(text.clone())
                .with_highlights([(
                    range,
                    HighlightStyle {
                        color: Some(crate::ui_primitives::grok_amber(s.dark)),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                )])
                .into_any_element()
        } else {
            text.clone().into_any_element()
        };
    let bubble = div()
        .min_w_0()
        .max_w_full()
        .px(px(14.))
        .py(px(9.))
        .rounded(px(12.))
        .bg(s.message_surface)
        .text_size(s.font_size(FS_READ))
        .line_height(s.line_height(LH_READ))
        .text_color(s.ink)
        .child(bubble_content);
    let actions = div()
        .id(SharedString::from(format!("user-message-actions-{key}")))
        .track_focus(&focus)
        .h(px(CTRL_SM_H))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .when(!keyboard_focus && !window.last_input_was_touch() && !*hovered.read(cx), |d| d.opacity(0.))
        .when_some(sent_at.and_then(|ms| message_time::local_fmt(ms, use_24h)), |row, time| {
            row.child(message_time::label(
                SharedString::from(format!("user-time-{key}")),
                time,
                s,
                None,
            ))
        })
        .child(copy_text_button(
            format!("user-copy-{key}"),
            loc.pick("复制我的消息", "Copy my message"),
            text,
            window,
            cx,
        ));
    div()
        .min_w_0()
        .max_w(relative(0.85))
        .id(group)
        .on_hover(move |inside, _, cx| {
            hovered.update(cx, |hovered, cx| {
                if *hovered != *inside {
                    *hovered = *inside;
                    cx.notify();
                }
            });
        })
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.))
        .child(bubble)
        .child(actions)
}

fn worked_duration(ms: u64, loc: UiLocale) -> String {
    let seconds = ms / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    match (loc, seconds) {
        (UiLocale::Zh, 0) => "用时不到 1秒".to_owned(),
        (UiLocale::En, 0) => "Under 1s".to_owned(),
        (UiLocale::Zh, 1..60) => format!("用时 {seconds}秒"),
        (UiLocale::En, 1..60) => format!("Took {seconds}s"),
        (UiLocale::Zh, 60..3600) => format!("用时 {minutes}分钟 {}秒", seconds % 60),
        (UiLocale::En, 60..3600) => format!("Took {minutes}m {}s", seconds % 60),
        (UiLocale::Zh, _) => format!("用时 {hours}小时 {}分钟 {}秒", minutes % 60, seconds % 60),
        (UiLocale::En, _) => format!("Took {hours}h {}m {}s", minutes % 60, seconds % 60),
    }
}

// Only code-shaped replies need the extra parse for the optional message action.
// The actual Markdown layout and code copy both use GPUI's complete GFM document.
fn might_start_with_code(text: &str) -> bool {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| {
            line.starts_with([' ', '\t']) || line.starts_with("```") || line.starts_with("~~~")
        })
}

fn is_single_code_message(text: &str) -> bool {
    use markdown::{ParseOptions, mdast::Node, to_mdast};
    matches!(to_mdast(text, &ParseOptions::gfm()), Ok(Node::Root(root)) if matches!(root.children.as_slice(), [Node::Code(_)]))
}

#[cfg(test)]
mod turn_display_tests {
    use super::{UiLocale, is_single_code_message, might_start_with_code, worked_duration};

    #[test]
    fn user_occurrences_keep_separate_identities_after_runtime_events() {
        use serde_json::json;
        let primary = uuid::Uuid::new_v4();
        let followup = uuid::Uuid::new_v4();
        let message = |session, role, id: Option<uuid::Uuid>| {
            json!({
                "source":{"session_id":session,"path":[]}, "kind":"message",
                "role":role, "text":"好", "provider_id":id, "complete":true
            })
        };
        let turn = serde_json::from_value(json!({
            "id":primary, "started_ms":10, "status":"completed",
            "child_sessions":{"worker":"root"}, "steered_inputs":{(followup.to_string()):"accepted"},
            "items":[message("root","reasoning",None), message("worker","user",None),
                     message("legacy-root","user",None), message("root","user",Some(followup))]
        })).unwrap();
        let inputs: Vec<_> = super::user_inputs(&turn)
            .map(|input| (input.index, input.id, input.text, input.primary))
            .collect();
        assert_eq!(inputs, [(2, Some(primary), "好", true), (3, Some(followup), "好", false)]);
    }

    #[test]
    fn only_the_recorded_attachment_footer_is_removed_from_user_text() {
        use serde_json::json;
        let id = uuid::Uuid::new_v4();
        let file = serde_json::from_value(json!({
            "id":id, "name":"a.txt", "mime":"text/plain", "bytes":1, "kind":"file", "sha256":"x"
        }))
        .unwrap();
        let original = "    preserve spaces\n\nAttached files (JSON):\n[]\n";
        let references = json!([{"name":"a.txt","mime":"text/plain","path":format!("/store/{id}/content/a.txt")}]);
        let with_files = format!("{original}\n\nAttached files (JSON):\n{references}");
        assert_eq!(super::original_user_text(&with_files, None, &[]), with_files);
        assert_eq!(super::original_user_text(&with_files, None, &[file]), original);
    }

    #[test]
    fn message_time_preserves_the_instant_and_skips_unknown_times() {
        let stamp = 1_763_963_000_000;
        let time = super::message_time::local(stamp).unwrap();
        let parsed = chrono::DateTime::parse_from_str(&time.full, "%Y-%m-%d %H:%M:%S %:z").unwrap();
        assert_eq!(parsed.timestamp_millis() as u64, stamp);
        assert_eq!(time.short, parsed.format("%H:%M").to_string());
        assert!(super::message_time::local(0).is_none());
        assert!(super::message_time::local(u64::MAX).is_none());
    }

    #[test]
    fn elapsed_time_uses_local_units_and_keeps_seconds() {
        assert_eq!(worked_duration(600, UiLocale::Zh), "用时不到 1秒");
        assert_eq!(worked_duration(853_900, UiLocale::Zh), "用时 14分钟 13秒");
        assert_eq!(worked_duration(3_602_000, UiLocale::En), "Took 1h 0m 2s");
    }

    #[test]
    fn single_code_messages_use_the_block_action_even_with_table_syntax() {
        for message in [
            "  ~~~markdown\n| 名 | 值 |\n| --- | --- |\n  ~~~",
            "````markdown\n```text\n| a | b |\n| --- | --- |\n```\n````",
            "\n    | a | b |\n    | --- | --- |\n",
        ] {
            assert!(might_start_with_code(message));
            assert!(is_single_code_message(message), "{message}");
        }
        assert!(!is_single_code_message(
            "~~~rs\nfn main() {}\n~~~\n\nMore context."
        ));
        assert!(!is_single_code_message("| a | b |\n| --- | --- |"));
    }
}

fn decision_question(text: String, s: &StudioPalette) -> Div {
    div()
        .text_size(s.font_size(FS_READ))
        .line_height(s.line_height(LH_READ))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.ink)
        .child(text)
}

fn request_facts(request: &PendingRequest, loc: UiLocale) -> Vec<(&'static str, String)> {
    let body = &request.body;
    let text_at = |paths: &[&[&str]]| -> Option<String> {
        paths.iter().find_map(|path| {
            let mut node = body;
            for key in *path {
                node = &node[*key];
            }
            match node {
                serde_json::Value::String(v) if !v.trim().is_empty() => Some(v.trim().to_owned()),
                serde_json::Value::Array(parts) if !parts.is_empty() => Some(
                    parts
                        .iter()
                        .filter_map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            }
        })
    };
    let mut facts = Vec::new();
    if let Some(command) = text_at(&[
        &["command"],
        &["input", "command"],
        &["toolCall", "rawInput", "command"],
    ]) {
        facts.push((loc.pick("命令", "Command"), unwrap_shell_command(&command)));
    }
    if let Some(file) = text_at(&[
        &["input", "file_path"],
        &["input", "path"],
        &["path"],
        &["toolCall", "rawInput", "path"],
    ]) {
        facts.push((loc.pick("文件", "File"), file));
    }
    if let Some(dir) = text_at(&[&["cwd"], &["input", "cwd"]]) {
        facts.push((loc.pick("位置", "Directory"), dir));
    }
    if facts.is_empty()
        && let Some(what) = request.display_text()
    {
        facts.push((loc.pick("操作", "Action"), what));
    }
    facts
}

const HOME_PROJECT_KEY_CONTEXT: &str = "HomeProjectPicker";
actions!(home_project, [NextHomeProject, PreviousHomeProject]);

pub(crate) fn init_project_picker_keys(cx: &mut App) {
    let context = Some(HOME_PROJECT_KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", NextHomeProject, context),
        KeyBinding::new("down", NextHomeProject, context),
        KeyBinding::new("shift-tab", PreviousHomeProject, context),
        KeyBinding::new("up", PreviousHomeProject, context),
    ]);
}

struct HomeProjectMenu {
    focus: FocusHandle,
    scroll: ScrollHandle,
    cursor: usize,
    open: bool,
    focus_on_mount: bool,
}

impl HomeProjectMenu {
    fn advance(&mut self, steps: usize, count: usize) {
        self.cursor = (self.cursor.min(count) + steps) % (count + 1);
        self.reveal(count);
    }

    fn reveal(&self, count: usize) {
        // The list starts with a caption and has a divider before the folder picker.
        self.scroll
            .scroll_to_item(self.cursor + 1 + usize::from(self.cursor == count));
    }
}

const MODEL_ROW_H: f32 = CTRL_H;
const MODEL_LIST_PAD: f32 = 5.;

fn model_cursor_band(
    cursor: usize,
    scroll: &ScrollHandle,
    rose: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let target = cursor as f32 * MODEL_ROW_H;
    let y = if kui::primitives::family::disabled_motion(cx) {
        target
    } else {
        pro_spring_f32("model-cursor-y", target, 0.24, window, cx)
    };
    let scroll = scroll.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let band = Bounds::new(
                bounds.origin + point(px(5.), px(MODEL_LIST_PAD + y) + scroll.offset().y),
                size((bounds.size.width - px(10.)).max(px(0.)), px(MODEL_ROW_H)),
            );
            let wash = linear_gradient(
                90.,
                linear_color_stop(rose.opacity(0.22), 0.),
                linear_color_stop(rose.opacity(0.), 1.),
            );
            window.paint_quad(fill(band, wash).corner_radii(px(6.)));
        },
    )
    .absolute()
    .inset_0()
}

fn model_scroll_fade(scroll: ScrollHandle, surface: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let remaining = f32::from(scroll.max_offset().y + scroll.offset().y);
            if remaining > 0. {
                window.paint_quad(fill(
                    bounds,
                    linear_gradient(
                        180.,
                        linear_color_stop(surface.opacity(0.), 0.),
                        linear_color_stop(surface.opacity((remaining / 12.).min(1.)), 1.),
                    ),
                ));
            }
        },
    )
    .absolute()
    .bottom_0()
    .left_0()
    .right_0()
    .h(px(12.))
}

/// Search state outlives repainting so keyboard focus and IME composition are retained.
struct ModelPickerSearch {
    editor: Entity<Editor>,
    provider: String,
    query: String,
    cursor: usize,
    following_selection: bool,
    open: bool,
    focus_on_mount: bool,
    scroll: ScrollHandle,
    _events: Subscription,
}

impl ModelPickerSearch {
    fn follow_selected_model(&mut self) {
        self.cursor = 0;
        self.following_selection = true;
        self.scroll.scroll_to_item(0);
    }

    fn highlight(&mut self, index: usize, scroll: bool) {
        self.following_selection = false;
        self.cursor = index;
        if scroll {
            self.scroll.scroll_to_item(index);
        }
    }

    fn new(bench: WeakEntity<KarWorkbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new("Search models", InputMode::Combobox, window, cx);
            editor.font_size = FS_CONTROL;
            editor
        });
        let events = cx.subscribe_in(
            &editor,
            window,
            move |view: &mut Self, editor, event, win, cx| {
                if !view.open {
                    return;
                }
                let Some(bench) = bench.upgrade() else {
                    return;
                };
                match event {
                    EditEvent::Changed => {
                        let query = editor.read(cx).value().trim().to_lowercase();
                        if query != view.query {
                            view.query = query;
                            view.highlight(0, true);
                        }
                    }
                    EditEvent::Navigate(_) | EditEvent::Submitted => {
                        let host = bench.read(cx);
                        let options = host.picker_models(&view.provider, &view.query);
                        if options.is_empty() {
                            return;
                        }
                        if let EditEvent::Navigate(down) = event {
                            let last = options.len() - 1;
                            let index = if *down {
                                (view.cursor + 1).min(last)
                            } else {
                                view.cursor.saturating_sub(1).min(last)
                            };
                            view.highlight(index, true);
                        } else if let Some((model, _)) = options.get(view.cursor.min(options.len() - 1)) {
                            let effort = (view.provider == host.selected_runtime)
                                .then(|| host.reasoning_effort.clone())
                                .flatten();
                            bench.update(cx, |host, cx| {
                                host.apply_model_picker(
                                    &view.provider,
                                    model.clone(),
                                    effort,
                                    win,
                                    cx,
                                )
                            });
                        }
                    }
                    EditEvent::Escape => {
                        bench.update(cx, |host, cx| host.close_model_picker(win, cx))
                    }
                    _ => return,
                }
                cx.notify();
            },
        );
        Self {
            editor,
            provider: String::new(),
            query: String::new(),
            cursor: 0,
            following_selection: false,
            open: false,
            focus_on_mount: false,
            scroll: ScrollHandle::new(),
            _events: events,
        }
    }
}

impl KarWorkbench {
    fn picker_models(&self, runtime: &str, query: &str) -> Vec<(Option<String>, String)> {
        let Some(provider) = self
            .providers
            .iter()
            .find(|p| p.id == runtime && p.is_ready())
        else {
            return Vec::new();
        };
        let selected = (runtime == self.selected_runtime)
            .then_some(self.selected_model.as_deref())
            .flatten();
        let loc = self.ui_locale;
        let is_builtin = crate::aster::is_aster(runtime);
        let default_label = if is_builtin {
            loc.pick("默认模型", "Default model")
        } else {
            loc.pick("智能体默认模型", "Agent default model")
        };
        let default_prefix = if is_builtin {
            loc.pick("默认", "Default")
        } else {
            loc.pick("智能体默认", "Agent default")
        };
        let mut choices = Vec::new();
        let has_default_entry = !is_builtin || !provider.models.is_empty();
        // Typing a model's own name should select that explicit model rather than the default alias.
        if has_default_entry
            && (query.is_empty() || default_label.to_lowercase().contains(query))
        {
            let label = provider
                .models
                .iter()
                .find(|model| model.is_default)
                .map(|model| format!("{default_prefix} · {}", model.label))
                .unwrap_or_else(|| default_label.to_owned());
            choices.push((None, label));
        }
        choices.extend(
            self.prefs
                .model_choices(runtime, &provider.models, selected, query, false, loc)
                .into_iter()
                .map(|(id, label)| (Some(id), label)),
        );
        choices
    }
}
fn effort_label(value: &str, loc: UiLocale) -> &str {
    match value {
        "minimal" => loc.pick("最低", "Minimal"),
        "low" => loc.pick("低", "Low"),
        "medium" => loc.pick("中", "Medium"),
        "high" => loc.pick("高", "High"),
        "xhigh" => loc.pick("超高", "Extra High"),
        "max" => loc.pick("最大", "Max"),
        "ultra" => loc.pick("极高", "Ultra"),
        value => value,
    }
}

#[cfg(test)]
mod streaming_tail_tests {
    use super::has_later_visible_turn_item;
    use kar::{
        chat::{Item, Role, TimelineItem},
        observe::Agent,
    };

    fn root_agent() -> Agent {
        Agent {
            session_id: Some("root".into()),
            path: Vec::new(),
        }
    }

    fn msg(role: Role, text: &str, complete: bool) -> TimelineItem {
        TimelineItem {
            source: root_agent(),
            item: Item::Message {
                role,
                text: text.into(),
                provider_id: None,
                complete,
            },
        }
    }

    #[test]
    fn reasoning_cursor_stops_as_soon_as_next_paragraph_or_reply_begins() {
        let src = root_agent();
        let items = vec![
            msg(Role::Reasoning, "Thinking step 1 that finished.", false),
            msg(Role::Assistant, "真正嵌进去。", false),
        ];
        // Reasoning item at index 0 is followed by non-empty Assistant reply -> NOT active tail!
        assert!(has_later_visible_turn_item(&items, 0, &src));
        // Tail Assistant item at index 1 has nothing after it -> still active tail!
        assert!(!has_later_visible_turn_item(&items, 1, &src));
    }

    #[test]
    fn trailing_whitespace_only_placeholder_does_not_suppress_active_reasoning() {
        let src = root_agent();
        let items = vec![
            msg(Role::Reasoning, "Still thinking...", false),
            msg(Role::Assistant, "   \n  ", false),
        ];
        assert!(!has_later_visible_turn_item(&items, 0, &src));
    }

    #[test]
    fn last_turn_canvas_reserves_breathing_room_and_scales_safely() {
        assert_eq!(super::last_turn_canvas_min_height(120.), 0.);
        assert_eq!(super::last_turn_canvas_min_height(800.), 704.);
        assert_eq!(super::last_turn_canvas_min_height(500.), 404.);
        assert!(super::last_turn_canvas_min_height(240.) >= 120.);
        assert!(super::last_turn_canvas_min_height(240.) < 240.);
    }

    #[test]
    fn pinned_web_chip_formats_clean_host_and_compacts_hashed_dom_classes() {
        let target = crate::types::SelectionTarget {
            tab_id: 1,
            file_path: None,
            doc_name: "www.baidu.com/s?wd=kwork&rsv_spt=1".into(),
            kind: crate::types::OfficeKind::Word,
            base_revision: None,
            locator: crate::types::SelectionLocator::WebElement {
                url: "https://www.baidu.com/s?wd=kwork&rsv_spt=1".into(),
                page_title: "kwork_百度搜索".into(),
                selector: "a.item-mid_vrw25.item-title.c-color-t".into(),
                tag_name: "a.item-mid_vrw25.item-title.c-color-t".into(),
                bounds_summary: "120x24".into(),
                computed_styles: String::new(),
                html_snippet: "<a class=\"item-mid_vrw25\">Kwork</a>".into(),
            },
            excerpt: "a.item-mid_vrw25.item-title.c-color-t".into(),
        };
        let d = super::pinned_target_display(&target, crate::ui_primitives::UiLocale::Zh);
        assert_eq!(d.title, "baidu.com");
        assert_eq!(d.badge, "<a>");
        assert!(d.excerpt.is_empty(), "Duplicate raw selector excerpt should be suppressed");
        assert!(d.is_mono_badge && !d.is_error_badge);
        assert!(d.tooltip.contains("www.baidu.com/s?wd=kwork"));
        assert!(d.tooltip.contains("<a.item-mid_vrw25.item-title.c-color-t>"));

        assert_eq!(super::compact_dom_tag("button#cta-deploy.primary", ""), "<button#cta-deploy>");
        assert_eq!(super::compact_dom_tag("h1.hero", ""), "<h1.hero>");
        assert_eq!(super::compact_dom_tag("Card · a.item-mid_vrw25", ""), "Card · <a>");
        assert_eq!(super::compact_dom_tag("console.error", ""), "Console 报错");
    }

    #[::core::prelude::v1::test]
    fn v015_message_time_respects_24h_and_12h_preference() {
        let sample_ms: u64 = 1_781_537_400_000;
        let t24 = super::message_time::local_fmt(sample_ms, true).expect("24h time");
        let t12 = super::message_time::local_fmt(sample_ms, false).expect("12h time");
        assert!(
            !t24.short.contains("AM") && !t24.short.contains("PM"),
            "24h time should not contain AM/PM: {}",
            t24.short
        );
        assert!(
            t12.short.contains("AM") || t12.short.contains("PM"),
            "12h time must contain AM/PM: {}",
            t12.short
        );
        assert!(super::message_time::local_fmt(0, true).is_none());
    }
}
