//! GitHub Primer Octicon SVG primitives, status badges, DiffStat bars, and
//! human-friendly relative timestamps for the Issues & Pull Requests workspaces.

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::pro_symbol;

use crate::ui_primitives::{FS_TAG, R_PILL, StudioPalette, UiLocale};

// ── Authentic GitHub Primer Octicons (16×16 viewBox) ─────────────────────────

const OCTICON_ISSUE_OPENED: &str = r#"<path d="M8 9.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Z" fill="currentColor"></path><path d="M8 0a8 8 0 1 1 0 16A8 8 0 0 1 8 0ZM1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 0 0-13 0Z" fill="currentColor"></path>"#;

const OCTICON_ISSUE_CLOSED: &str = r#"<path d="M11.28 6.78a.75.75 0 0 0-1.06-1.06L7.25 8.69 5.78 7.22a.75.75 0 0 0-1.06 1.06l2 2a.75.75 0 0 0 1.06 0l3.5-3.5Z" fill="currentColor"></path><path d="M16 8A8 8 0 1 1 0 8a8 8 0 0 1 16 0Zm-1.5 0a6.5 6.5 0 1 0-13 0 6.5 6.5 0 0 0 13 0Z" fill="currentColor"></path>"#;

const OCTICON_ISSUE_SKIPPED: &str = r#"<path d="M0 8a8 8 0 1 1 16 0A8 8 0 0 1 0 8Zm1.5 0a6.5 6.5 0 1 0 13 0 6.5 6.5 0 0 0-13 0Zm9.78-2.22-5.5 5.5a.749.749 0 0 1-1.275-.326.749.749 0 0 1 .215-.734l5.5-5.5a.751.751 0 0 1 1.042.018.751.751 0 0 1 .018 1.042Z" fill="currentColor"></path>"#;

const OCTICON_GIT_PR: &str = r#"<path d="M1.5 3.25a2.25 2.25 0 1 1 3 2.122v5.256a2.251 2.251 0 1 1-1.5 0V5.372A2.25 2.25 0 0 1 1.5 3.25Zm5.677-.177L9.573.677A.25.25 0 0 1 10 .854V2.5h1A2.5 2.5 0 0 1 13.5 5v5.628a2.251 2.251 0 1 1-1.5 0V5a1 1 0 0 0-1-1h-1v1.646a.25.25 0 0 1-.427.177L7.177 3.427a.25.25 0 0 1 0-.354ZM3.75 2.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm0 9.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm8.25.75a.75.75 0 1 0 1.5 0 .75.75 0 0 0-1.5 0Z" fill="currentColor"></path>"#;

const OCTICON_GIT_PR_DRAFT: &str = r#"<path d="M3.25 1A2.25 2.25 0 0 1 4 5.372v5.256a2.251 2.251 0 1 1-1.5 0V5.372A2.251 2.251 0 0 1 3.25 1Zm9.5 5.5a.75.75 0 0 1 .75.75v3.378a2.251 2.251 0 1 1-1.5 0V7.25a.75.75 0 0 1 .75-.75Zm0 5.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm-9.5-9.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm0 9.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5ZM8.5 3.25a.75.75 0 1 1-1.5 0 .75.75 0 0 1 1.5 0Zm4.25 0a.75.75 0 1 1-1.5 0 .75.75 0 0 1 1.5 0Z" fill="currentColor"></path>"#;

const OCTICON_GIT_MERGE: &str = r#"<path d="M5.45 5.154A4.25 4.25 0 0 0 9.25 7.5h1.378a2.251 2.251 0 1 1 0 1.5H9.25A5.734 5.734 0 0 1 5 7.123v3.505a2.25 2.25 0 1 1-1.5 0V5.372a2.25 2.25 0 1 1 1.95-.218ZM4.25 13.5a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5Zm8.5-4.5a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5ZM5 3.25a.75.75 0 1 0-1.5 0 .75.75 0 0 0 1.5 0Z" fill="currentColor"></path>"#;

const OCTICON_GIT_PR_CLOSED: &str = r#"<path d="M3.25 1A2.25 2.25 0 0 1 4 5.372v5.256a2.251 2.251 0 1 1-1.5 0V5.372A2.251 2.251 0 0 1 3.25 1Zm9.5 14a2.25 2.25 0 1 1 0-4.5 2.25 2.25 0 0 1 0 4.5Zm-9.5-12.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm0 9.5a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5Zm9.5 0a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5ZM14.78 1.22a.75.75 0 0 1 0 1.06L13.56 3.5l1.22 1.22a.75.75 0 1 1-1.06 1.06L12.5 4.56l-1.22 1.22a.75.75 0 0 1-1.06-1.06L11.44 3.5l-1.22-1.22a.75.75 0 0 1 1.06-1.06L12.5 2.44l1.22-1.22a.75.75 0 0 1 1.06 0Z" fill="currentColor"></path>"#;

const OCTICON_COMMENT: &str = r#"<path d="M1 2.75C1 1.784 1.784 1 2.75 1h10.5c.966 0 1.75.784 1.75 1.75v7.5A1.75 1.75 0 0 1 13.25 12H9.06l-2.573 2.573A1.458 1.458 0 0 1 4 13.543V12H2.75A1.75 1.75 0 0 1 1 10.25Zm1.75-.25a.25.25 0 0 0-.25.25v7.5c0 .138.112.25.25.25h2a.75.75 0 0 1 .75.75v2.19l2.72-2.72a.749.749 0 0 1 .53-.22h4.5a.25.25 0 0 0 .25-.25v-7.5a.25.25 0 0 0-.25-.25Z" fill="currentColor"></path>"#;

const OCTICON_FILE_DIFF: &str = r#"<path d="M1 1.75C1 .784 1.784 0 2.75 0h7.586c.464 0 .909.184 1.237.513l2.914 2.914c.329.328.513.773.513 1.237v9.586A1.75 1.75 0 0 1 13.25 16H2.75A1.75 1.75 0 0 1 1 14.25Zm1.75-.25a.25.25 0 0 0-.25.25v12.5c0 .138.112.25.25.25h10.5a.25.25 0 0 0 .25-.25V4.664a.25.25 0 0 0-.073-.177l-2.914-2.914a.25.25 0 0 0-.177-.073ZM8 3.25a.75.75 0 0 1 .75.75v1.5h1.5a.75.75 0 0 1 0 1.5h-1.5v1.5a.75.75 0 0 1-1.5 0V7h-1.5a.75.75 0 0 1 0-1.5h1.5V4A.75.75 0 0 1 8 3.25Zm-3 8a.75.75 0 0 1 .75-.75h4.5a.75.75 0 0 1 0 1.5h-4.5a.75.75 0 0 1-.75-.75Z" fill="currentColor"></path>"#;

const OCTICON_CHECK_CIRCLE: &str = r#"<path d="M8 16A8 8 0 1 1 8 0a8 8 0 0 1 0 16Zm3.78-9.72a.751.751 0 0 0-.018-1.042.751.751 0 0 0-1.042-.018L6.75 9.19 5.28 7.72a.751.751 0 0 0-1.042.018.751.751 0 0 0-.018 1.042l2 2a.75.75 0 0 0 1.06 0Z" fill="currentColor"></path>"#;

const OCTICON_X_CIRCLE: &str = r#"<path d="M2.343 13.657A8 8 0 1 1 13.658 2.343 8 8 0 0 1 2.343 13.657ZM6.03 4.97a.751.751 0 0 0-1.042.018.751.751 0 0 0-.018 1.042L6.94 8 4.97 9.97a.749.749 0 0 0 .326 1.275.749.749 0 0 0 .734-.215L8 9.06l1.97 1.97a.749.749 0 0 0 1.275-.326.749.749 0 0 0-.215-.734L9.06 8l1.97-1.97a.749.749 0 0 0-.326-1.275.749.749 0 0 0-.734.215L8 6.94Z" fill="currentColor"></path>"#;

const OCTICON_PENDING_CIRCLE: &str = r#"<path d="M8 4a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z" fill="currentColor"></path><path d="M8 0a8 8 0 1 1 0 16A8 8 0 0 1 8 0ZM1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 0 0-13 0Z" fill="currentColor" opacity="0.45"></path>"#;

const OCTICON_REPO: &str = r#"<path d="M2 2.5A2.5 2.5 0 0 1 4.5 0h8.75a.75.75 0 0 1 .75.75v12.5a.75.75 0 0 1-.75.75h-2.5a.75.75 0 0 1 0-1.5h1.75v-2h-8a1 1 0 0 0-.714 1.7.75.75 0 1 1-1.072 1.05A2.495 2.495 0 0 1 2 11.5Zm10.5-1h-8a1 1 0 0 0-1 1v6.708A2.486 2.486 0 0 1 4.5 9h8ZM5 12.25a.25.25 0 0 1 .25-.25h3.5a.25.25 0 0 1 .25.25v3.25a.25.25 0 0 1-.4.2l-1.45-1.087a.249.249 0 0 0-.3 0L5.4 15.7a.25.25 0 0 1-.4-.2Z" fill="currentColor"></path>"#;

const OCTICON_COMMIT: &str = r#"<path d="M11.93 8.5a4.002 4.002 0 0 1-7.86 0H.75a.75.75 0 0 1 0-1.5h3.32a4.002 4.002 0 0 1 7.86 0h3.32a.75.75 0 0 1 0 1.5Zm-1.43-.75a2.5 2.5 0 1 0-5 0 2.5 2.5 0 0 0 5 0Z" fill="currentColor"></path>"#;

const OCTICON_SIDEBAR_RIGHT: &str = r#"<path d="M1.75 2h12.5c.966 0 1.75.784 1.75 1.75v8.5A1.75 1.75 0 0 1 14.25 14H1.75A1.75 1.75 0 0 1 0 12.25v-8.5C0 2.784.784 2 1.75 2ZM1.5 3.75v8.5c0 .138.112.25.25.25H10V3.5H1.75a.25.25 0 0 0-.25.25ZM11.5 3.5v9h2.75a.25.25 0 0 0 .25-.25v-8.5a.25.25 0 0 0-.25-.25Z" fill="currentColor"></path>"#;

const OCTICON_TABLE: &str = r#"<path d="M0 1.75C0 .784.784 0 1.75 0h12.5C15.216 0 16 .784 16 1.75v12.5A1.75 1.75 0 0 1 14.25 16H1.75A1.75 1.75 0 0 1 0 14.25ZM6.5 6.5v8h7.75a.25.25 0 0 0 .25-.25V6.5Zm8-1.5V1.75a.25.25 0 0 0-.25-.25H6.5V5Zm-13 1.5v7.75c0 .138.112.25.25.25H5v-8ZM5 5V1.5H1.75a.25.25 0 0 0-.25.25V5Z" fill="currentColor"></path>"#;

const OCTICON_BOARD: &str = r#"<path d="M1.75 1h12.5c.966 0 1.75.784 1.75 1.75v10.5A1.75 1.75 0 0 1 14.25 15H1.75A1.75 1.75 0 0 1 0 13.25V2.75C0 1.784.784 1 1.75 1ZM1.5 2.75v10.5c0 .138.112.25.25.25H5V2.5H1.75a.25.25 0 0 0-.25.25ZM6.5 2.5v11h3v-11Zm4.5 0v11h3.25a.25.25 0 0 0 .25-.25V2.75a.25.25 0 0 0-.25-.25Z" fill="currentColor"></path>"#;

const OCTICON_LIST: &str = r#"<path d="M2 4a1 1 0 1 0 0-2 1 1 0 0 0 0 2Zm3.75-1.5a.75.75 0 0 0 0 1.5h8.5a.75.75 0 0 0 0-1.5Zm0 5a.75.75 0 0 0 0 1.5h8.5a.75.75 0 0 0 0-1.5Zm0 5a.75.75 0 0 0 0 1.5h8.5a.75.75 0 0 0 0-1.5ZM3 8a1 1 0 1 1-2 0 1 1 0 0 1 2 0Zm-1 6a1 1 0 1 0 0-2 1 1 0 0 0 0 2Z" fill="currentColor"></path>"#;

const OCTICON_COPY: &str = r#"<path d="M0 6.75C0 5.784.784 5 1.75 5h1.5a.75.75 0 0 1 0 1.5h-1.5a.25.25 0 0 0-.25.25v7.5c0 .138.112.25.25.25h7.5a.25.25 0 0 0 .25-.25v-1.5a.75.75 0 0 1 1.5 0v1.5A1.75 1.75 0 0 1 9.25 16h-7.5A1.75 1.75 0 0 1 0 14.25Z" fill="currentColor"></path><path d="M5 1.75C5 .784 5.784 0 6.75 0h7.5C15.216 0 16 .784 16 1.75v7.5A1.75 1.75 0 0 1 14.25 11h-7.5A1.75 1.75 0 0 1 5 9.25Zm1.75-.25a.25.25 0 0 0-.25.25v7.5c0 .138.112.25.25.25h7.5a.25.25 0 0 0 .25-.25v-7.5a.25.25 0 0 0-.25-.25Z" fill="currentColor"></path>"#;

const OCTICON_LOCK: &str = r#"<path d="M4 4a4 4 0 0 1 8 0v2h.25c.966 0 1.75.784 1.75 1.75v5.5A1.75 1.75 0 0 1 12.25 15h-8.5A1.75 1.75 0 0 1 2 13.25v-5.5C2 6.784 2.784 6 3.75 6H4Zm8.25 3.5h-8.5a.25.25 0 0 0-.25.25v5.5c0 .138.112.25.25.25h8.5a.25.25 0 0 0 .25-.25v-5.5a.25.25 0 0 0-.25-.25ZM10.5 6V4a2.5 2.5 0 1 0-5 0v2Z" fill="currentColor"></path>"#;

const OCTICON_QUOTE: &str = r#"<path d="M1.75 2.5h10.5a.75.75 0 0 1 0 1.5H1.75a.75.75 0 0 1 0-1.5Zm4 5h8.5a.75.75 0 0 1 0 1.5h-8.5a.75.75 0 0 1 0-1.5Zm0 5h8.5a.75.75 0 0 1 0 1.5h-8.5a.75.75 0 0 1 0-1.5ZM2.5 7.75v6a.75.75 0 0 1-1.5 0v-6a.75.75 0 0 1 1.5 0Z" fill="currentColor"></path>"#;

pub fn issue_status_icon(
    state: &str,
    state_reason: Option<&str>,
    size: f32,
    s: &StudioPalette,
) -> AnyElement {
    if state == "open" {
        pro_symbol("0 0 16 16", OCTICON_ISSUE_OPENED, size, s.pro.green)
    } else if state_reason == Some("not_planned") {
        pro_symbol("0 0 16 16", OCTICON_ISSUE_SKIPPED, size, s.muted)
    } else {
        pro_symbol("0 0 16 16", OCTICON_ISSUE_CLOSED, size, s.pro.purple)
    }
}

pub fn pr_status_icon(
    state: &str,
    draft: bool,
    merged: bool,
    size: f32,
    s: &StudioPalette,
) -> AnyElement {
    if merged {
        pro_symbol("0 0 16 16", OCTICON_GIT_MERGE, size, s.pro.purple)
    } else if draft && state == "open" {
        pro_symbol("0 0 16 16", OCTICON_GIT_PR_DRAFT, size, s.muted)
    } else if state == "open" {
        pro_symbol("0 0 16 16", OCTICON_GIT_PR, size, s.pro.green)
    } else {
        pro_symbol("0 0 16 16", OCTICON_GIT_PR_CLOSED, size, s.pro.red)
    }
}

pub fn ci_status_icon(status: &str, size: f32, s: &StudioPalette) -> AnyElement {
    match status {
        "success" => pro_symbol("0 0 16 16", OCTICON_CHECK_CIRCLE, size, s.pro.green),
        "failure" | "error" | "timed_out" | "action_required" => {
            pro_symbol("0 0 16 16", OCTICON_X_CIRCLE, size, s.pro.red)
        }
        "pending" | "in_progress" | "queued" => {
            pro_symbol("0 0 16 16", OCTICON_PENDING_CIRCLE, size, s.pro.amber)
        }
        "skipped" | "neutral" | "cancelled" => {
            pro_symbol("0 0 16 16", OCTICON_ISSUE_SKIPPED, size, s.faint)
        }
        _ => pro_symbol("0 0 16 16", OCTICON_PENDING_CIRCLE, size, s.faint),
    }
}

pub fn octicon_comment(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_COMMENT, size, color)
}

pub fn octicon_file_diff(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_FILE_DIFF, size, color)
}

pub fn octicon_repo(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_REPO, size, color)
}

pub fn octicon_commit(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_COMMIT, size, color)
}

pub fn octicon_sidebar_right(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_SIDEBAR_RIGHT, size, color)
}

pub fn octicon_list(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_LIST, size, color)
}

pub fn octicon_table(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_TABLE, size, color)
}

pub fn octicon_board(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_BOARD, size, color)
}

pub fn octicon_copy(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_COPY, size, color)
}

pub fn octicon_lock(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_LOCK, size, color)
}

pub fn octicon_quote(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_QUOTE, size, color)
}

pub fn octicon_check(size: f32, color: Hsla) -> AnyElement {
    pro_symbol("0 0 16 16", OCTICON_CHECK_CIRCLE, size, color)
}

// ── Label Pills with Dark/Light Contrast Guard ───────────────────────────────

pub fn parse_label_hex_color(hex: &str, fallback: Hsla) -> Hsla {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6
        && let Ok(v) = u32::from_str_radix(clean, 16)
    {
        return Hsla::from(rgb(v));
    }
    fallback
}

/// Renders a GitHub label pill with adaptive luminance so pale labels stay
/// crisp on light frosted glass and deep labels stay crisp on dark glass.
pub fn render_label_pill(name: &str, hex_color: &str, compact: bool, s: &StudioPalette) -> Div {
    let base = parse_label_hex_color(hex_color, s.muted);
    let fg = if s.dark {
        Hsla {
            l: base.l.max(0.68),
            s: base.s.min(0.85),
            a: 1.0,
            ..base
        }
    } else {
        Hsla {
            l: base.l.min(0.38),
            s: base.s.min(0.88),
            a: 1.0,
            ..base
        }
    };
    let bg_alpha = if s.dark { 0.18 } else { 0.14 };
    let border_alpha = if s.dark { 0.34 } else { 0.28 };
    div()
        .px(px(if compact { 6. } else { 7.5 }))
        .py(px(if compact { 1. } else { 1.5 }))
        .rounded(px(R_PILL))
        .bg(base.opacity(bg_alpha))
        .border_1()
        .border_color(base.opacity(border_alpha))
        .text_size(s.font_size(FS_TAG))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(name.to_owned())
}

// ── Deterministic Author Avatar Initials Badge ───────────────────────────────

pub fn render_avatar_badge(login: &str, side: f32, s: &StudioPalette) -> Div {
    let initial = login
        .trim_start_matches('@')
        .chars()
        .next()
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();
    let hash = login
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    let hue = ((hash % 12) as f32) / 12.0;
    let tint = hsla(hue, if s.dark { 0.42 } else { 0.48 }, if s.dark { 0.62 } else { 0.42 }, 1.0);
    div()
        .size(px(side))
        .flex_none()
        .rounded_full()
        .bg(tint.opacity(if s.dark { 0.22 } else { 0.14 }))
        .border_1()
        .border_color(tint.opacity(0.32))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((side * 0.54).clamp(9., 12.)))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tint)
        .child(initial)
}

// ── GitHub 5-Block Visual DiffStat ───────────────────────────────────────────

/// Renders GitHub's iconic 5-square proportional diffstat meter (`+add` green,
/// `-del` red, remaining neutral).
pub fn render_diffstat_blocks(additions: u64, deletions: u64, s: &StudioPalette) -> Div {
    let total = additions.saturating_add(deletions);
    let (green_n, red_n) = if total == 0 {
        (0usize, 0usize)
    } else if total <= 5 {
        (additions as usize, deletions as usize)
    } else {
        let mut g = ((additions as f64 / total as f64) * 5.0).round() as usize;
        let mut r = ((deletions as f64 / total as f64) * 5.0).round() as usize;
        if additions > 0 && g == 0 {
            g = 1;
        }
        if deletions > 0 && r == 0 {
            r = 1;
        }
        while g + r > 5 {
            if g >= r && g > 1 {
                g -= 1;
            } else if r > 1 {
                r -= 1;
            } else {
                break;
            }
        }
        (g, r)
    };
    let neutral_n = 5usize.saturating_sub(green_n + red_n);

    let mut row = div().flex().items_center().gap(px(1.5)).flex_none();
    for _ in 0..green_n {
        row = row.child(div().size(px(6.5)).rounded(px(1.5)).bg(s.pro.green));
    }
    for _ in 0..red_n {
        row = row.child(div().size(px(6.5)).rounded(px(1.5)).bg(s.pro.red));
    }
    for _ in 0..neutral_n {
        row = row.child(div().size(px(6.5)).rounded(px(1.5)).bg(s.line_strong));
    }
    row
}

// ── Relative Timestamp Formatter ─────────────────────────────────────────────

pub fn relative_time_label(iso: &str, loc: UiLocale) -> String {
    let trimmed = iso.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed == "now" {
        return loc.pick("刚刚", "just now").to_owned();
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let diff = now_secs.saturating_sub(dt.timestamp());
        if diff < 60 {
            return loc.pick("刚刚", "just now").to_owned();
        }
        if diff < 3600 {
            let m = diff / 60;
            return match loc {
                UiLocale::Zh => format!("{m} 分钟前"),
                UiLocale::En => format!("{m}m ago"),
            };
        }
        if diff < 86_400 {
            let h = diff / 3600;
            return match loc {
                UiLocale::Zh => format!("{h} 小时前"),
                UiLocale::En => format!("{h}h ago"),
            };
        }
        if diff < 86_400 * 30 {
            let d = diff / 86_400;
            return match loc {
                UiLocale::Zh => format!("{d} 天前"),
                UiLocale::En => format!("{d}d ago"),
            };
        }
        return trimmed.chars().take(10).collect();
    }
    trimmed.chars().take(10).collect()
}

pub fn format_duration_between(started: &str, completed: &str) -> Option<String> {
    let s = chrono::DateTime::parse_from_rfc3339(started.trim()).ok()?;
    let e = chrono::DateTime::parse_from_rfc3339(completed.trim()).ok()?;
    let secs = (e.timestamp() - s.timestamp()).max(0);
    if secs < 60 {
        Some(format!("{secs}s"))
    } else {
        Some(format!("{}m {}s", secs / 60, secs % 60))
    }
}
