//! Compact, scannable inspector for active session context usage & live model remaining quota.
use chrono::Utc;
use gpui::{prelude::*, *};
use kar::{CompactionStatus, ContextUsage, ManualCompactionReport};

use crate::{
    types::{ProviderQuotaState, ProviderQuotaWindow, format_tokens_compact},
    ui_primitives::{
        FS_CONTROL, FS_META, FS_TAG, LH_CONTROL, LH_META, R_PILL, StudioPalette, UiLocale,
        tnum_features,
    },
};

pub(super) fn fraction(usage: &ContextUsage) -> Option<f32> {
    let percent = usage.percent.filter(|value| value.is_finite());
    let ratio = percent.map(|value| value / 100.).or_else(|| {
        let limit = usage.context_window.filter(|limit| *limit > 0)?;
        Some(usage.tokens? as f64 / limit as f64)
    })?;
    Some(ratio.clamp(0., 1.) as f32)
}

pub(super) fn short_model_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((_, tail)) = trimmed.rsplit_once('/')
        && !tail.trim().is_empty()
    {
        return tail.trim().to_owned();
    }
    trimmed.to_owned()
}

fn compact_tokens(n: u64) -> String {
    format_tokens_compact(n.min(i64::MAX as u64) as i64)
}

fn localize_quota_label(raw: &str, loc: UiLocale) -> String {
    if loc != UiLocale::Zh {
        return raw.trim().to_owned();
    }
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "5h" | "5-hour" | "5 hours" | "5 hour" | "session" | "current session" => {
            "5 小时额度".into()
        }
        "7d" | "weekly" | "week" | "7 days" | "all models" => "本周额度".into(),
        "daily" | "1d" | "24h" | "day" => "今日额度".into(),
        "monthly" | "30d" | "month" => "本月额度".into(),
        _ => raw.trim().to_owned(),
    }
}

fn format_reset_countdown(iso: &str, loc: UiLocale) -> Option<String> {
    let ts = chrono::DateTime::parse_from_rfc3339(iso.trim()).ok()?;
    let secs = (ts.with_timezone(&Utc) - Utc::now()).num_seconds();
    if secs <= 60 {
        return Some(loc.pick("即将重置", "Resets soon").into());
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days >= 1 {
        let rem_h = hours % 24;
        Some(match loc {
            UiLocale::Zh if rem_h > 0 => format!("{days}天{rem_h}小时后重置"),
            UiLocale::Zh => format!("{days}天后重置"),
            UiLocale::En if rem_h > 0 => format!("Resets in {days}d {rem_h}h"),
            UiLocale::En => format!("Resets in {days}d"),
        })
    } else if hours >= 1 {
        let rem_m = mins % 60;
        Some(match loc {
            UiLocale::Zh if rem_m > 0 => format!("{hours}小时{rem_m}分后重置"),
            UiLocale::Zh => format!("{hours}小时后重置"),
            UiLocale::En if rem_m > 0 => format!("Resets in {hours}h {rem_m}m"),
            UiLocale::En => format!("Resets in {hours}h"),
        })
    } else {
        Some(match loc {
            UiLocale::Zh => format!("{mins}分钟后重置"),
            UiLocale::En => format!("Resets in {mins}m"),
        })
    }
}

pub(super) fn inspector(
    usage: Option<&ContextUsage>,
    compaction: Option<&ManualCompactionReport>,
    loc: UiLocale,
    s: &StudioPalette,
) -> Div {
    let ratio = usage.and_then(fraction);
    let used = usage.and_then(|u| u.tokens);
    let limit = usage.and_then(|u| u.context_window).filter(|n| *n > 0);
    let heading = loc.pick("上下文", "Context");

    let summary_right = match (used, limit, ratio) {
        (Some(u), Some(l), Some(r)) => Some(format!(
            "{} / {} · {:.0}%",
            compact_tokens(u),
            compact_tokens(l),
            r * 100.
        )),
        (Some(u), Some(l), None) => Some(format!("{} / {}", compact_tokens(u), compact_tokens(l))),
        (Some(u), None, Some(r)) => Some(format!("{} · {:.0}%", compact_tokens(u), r * 100.)),
        (None, _, Some(r)) => Some(format!("{:.0}%", r * 100.)),
        (Some(u), None, None) => Some(compact_tokens(u)),
        _ => None,
    };

    let mut panel = div()
        .min_w_0()
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .text_size(s.font_size(FS_CONTROL))
                .line_height(s.line_height(LH_CONTROL))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(heading),
                )
                .when_some(summary_right, |row, txt| {
                    row.child(
                        div()
                            .font_features(tnum_features())
                            .text_size(s.font_size(FS_META))
                            .text_color(s.muted)
                            .child(txt),
                    )
                }),
        );

    if let Some(ratio) = ratio {
        let ink = if ratio >= 0.9 {
            s.pro.amber_ink
        } else {
            s.pro.accent_info
        };
        let meter = div()
            .id("context-capacity-meter")
            .role(Role::Meter)
            .aria_label(heading)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value((ratio * 100.) as f64)
            .w_full()
            .h(px(4.))
            .rounded_full()
            .overflow_hidden()
            .bg(s.line_soft)
            .child(div().h_full().w(relative(ratio.max(0.015))).rounded_full().bg(ink));
        panel = panel.child(meter);
    }

    panel
        .when(ratio.is_none() && used.is_none() && limit.is_none(), |p| {
            p.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .line_height(s.line_height(LH_META))
                    .text_color(s.muted)
                    .child(loc.pick("智能体尚未上报用量", "No usage reported yet")),
            )
        })
        .when_some(compaction, |p, report| {
            let status = match &report.status {
                CompactionStatus::Dispatched => loc.pick("已请求压缩", "Compaction requested"),
                CompactionStatus::Accepted => loc.pick("压缩中…", "Compacting…"),
                CompactionStatus::Completed { .. } => {
                    loc.pick("已完成上下文压缩", "Context compacted")
                }
                CompactionStatus::Aborted { .. } => loc.pick("压缩已取消", "Compaction canceled"),
                CompactionStatus::Rejected { .. } => loc.pick("压缩请求被拒绝", "Compaction declined"),
                CompactionStatus::Failed { .. } => loc.pick("压缩失败", "Compaction failed"),
                CompactionStatus::Unconfirmed { .. } => {
                    loc.pick("压缩结果未确认", "Compaction unconfirmed")
                }
            };
            p.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(status),
            )
        })
}

fn select_display_windows<'a>(
    windows: &'a [ProviderQuotaWindow],
    active_model: Option<&str>,
) -> Vec<&'a ProviderQuotaWindow> {
    let model_short = active_model.map(|m| short_model_display(m).to_ascii_lowercase());
    let mut matched: Vec<&ProviderQuotaWindow> = Vec::new();
    let mut account: Vec<&ProviderQuotaWindow> = Vec::new();
    let mut others: Vec<&ProviderQuotaWindow> = Vec::new();
    for w in windows {
        match &w.model_scope {
            Some(scope) => {
                let s_low = scope.to_ascii_lowercase();
                if model_short
                    .as_ref()
                    .is_some_and(|m| s_low.contains(m) || m.contains(&s_low))
                {
                    matched.push(w);
                } else {
                    others.push(w);
                }
            }
            None => account.push(w),
        }
    }
    let mut out = Vec::with_capacity(3);
    for w in matched.into_iter().chain(account).chain(others) {
        if out.len() >= 3 {
            break;
        }
        out.push(w);
    }
    out
}

pub(super) fn quota_section(
    quota_state: &ProviderQuotaState,
    active_model: Option<&str>,
    refresh_btn: Option<AnyElement>,
    loc: UiLocale,
    s: &StudioPalette,
) -> Div {
    let plan_badge = match quota_state {
        ProviderQuotaState::Available { plan: Some(p), .. } if !p.trim().is_empty() => {
            Some(p.trim().to_owned())
        }
        _ => None,
    };

    let mut panel = div()
        .min_w_0()
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(s.font_size(FS_CONTROL))
                                .line_height(s.line_height(LH_CONTROL))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(loc.pick("模型剩余用量", "Model quota")),
                        )
                        .when_some(plan_badge, |r, p| {
                            r.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(R_PILL))
                                    .bg(s.soft)
                                    .text_size(px(FS_TAG))
                                    .text_color(s.muted)
                                    .child(p),
                            )
                        }),
                )
                .when_some(refresh_btn, |r, btn| r.child(btn)),
        );

    match quota_state {
        ProviderQuotaState::Available {
            rate_limited,
            windows,
            credits_balance,
            credits_unlimited,
            ..
        } => {
            let shown = select_display_windows(windows, active_model);
            if *rate_limited && shown.is_empty() {
                panel = panel.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.pro.red_ink)
                        .child(loc.pick("当前已达额度上限", "Rate limit reached")),
                );
            }
            for w in shown {
                let rem = if *rate_limited && w.remaining_pct == 0 {
                    0
                } else {
                    w.remaining_pct
                };
                let bar_color = if *rate_limited || rem <= 10 {
                    s.pro.red_ink
                } else if rem <= 30 {
                    s.pro.amber_ink
                } else {
                    s.pro.green_ink
                };
                let label = localize_quota_label(&w.label, loc);
                let rem_text = if *rate_limited && rem == 0 {
                    loc.pick("已达上限", "Limit reached").to_owned()
                } else {
                    match loc {
                        UiLocale::Zh => format!("剩余 {rem}%"),
                        UiLocale::En => format!("{rem}% left"),
                    }
                };
                let reset_note = w
                    .resets_at
                    .as_deref()
                    .and_then(|iso| format_reset_countdown(iso, loc));

                panel = panel.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .text_size(s.font_size(FS_META))
                                .line_height(s.line_height(LH_META))
                                .child(div().min_w_0().truncate().text_color(s.muted).child(label))
                                .child(
                                    div()
                                        .flex_none()
                                        .font_features(tnum_features())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(bar_color)
                                        .child(rem_text),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(s.line_soft)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative((rem as f32 / 100.0).clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(bar_color),
                                ),
                        )
                        .when_some(reset_note, |col, note| {
                            col.child(
                                div()
                                    .text_size(px(FS_TAG))
                                    .text_color(s.faint)
                                    .child(note),
                            )
                        }),
                );
            }
            if *credits_unlimited {
                panel = panel.child(
                    div()
                        .text_size(s.font_size(FS_META))
                        .text_color(s.pro.green_ink)
                        .child(loc.pick("无限额度", "Unlimited credits")),
                );
            } else if let Some(bal) = credits_balance.as_deref().filter(|b| !b.trim().is_empty()) {
                panel = panel.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(s.font_size(FS_META))
                        .child(div().text_color(s.muted).child(loc.pick("可用余额", "Balance")))
                        .child(
                            div()
                                .font_features(tnum_features())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.ink)
                                .child(bal.trim().to_owned()),
                        ),
                );
            }
        }
        ProviderQuotaState::Loading => {
            panel = panel.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("正在查询剩余用量…", "Checking remaining quota…")),
            );
        }
        ProviderQuotaState::ReauthRequired => {
            panel = panel.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.pro.amber_ink)
                    .child(loc.pick("需重新登录后查看额度", "Sign in again to view quota")),
            );
        }
        ProviderQuotaState::Unavailable => {
            panel = panel.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("暂未获取到剩余用量", "Quota temporarily unavailable")),
            );
        }
        ProviderQuotaState::Unsupported | ProviderQuotaState::Unknown => {
            panel = panel.child(
                div()
                    .text_size(s.font_size(FS_META))
                    .text_color(s.muted)
                    .child(loc.pick("当前智能体未开放剩余用量接口", "Quota not reported by this agent")),
            );
        }
    }

    panel
}

#[cfg(test)]
mod tests {
    use super::{
        ProviderQuotaWindow, UiLocale, localize_quota_label, select_display_windows,
        short_model_display,
    };

    #[test]
    fn short_model_display_strips_provider_prefix() {
        assert_eq!(short_model_display("kimi-code/k3.1-pro"), "k3.1-pro");
        assert_eq!(short_model_display("claude-opus-4-6"), "claude-opus-4-6");
        assert_eq!(short_model_display("  org/model-v2  "), "model-v2");
    }

    #[test]
    fn localize_quota_label_maps_common_windows_in_zh() {
        assert_eq!(localize_quota_label("5h", UiLocale::Zh), "5 小时额度");
        assert_eq!(localize_quota_label("weekly", UiLocale::Zh), "本周额度");
        assert_eq!(localize_quota_label("daily", UiLocale::Zh), "今日额度");
        assert_eq!(localize_quota_label("5h", UiLocale::En), "5h");
    }

    #[test]
    fn select_display_windows_prefers_active_model_then_account() {
        let windows = vec![
            ProviderQuotaWindow {
                label: "weekly".into(),
                used_pct: 20,
                remaining_pct: 80,
                resets_at: None,
                model_scope: Some("other-model".into()),
            },
            ProviderQuotaWindow {
                label: "5h".into(),
                used_pct: 12,
                remaining_pct: 88,
                resets_at: None,
                model_scope: None,
            },
            ProviderQuotaWindow {
                label: "k3.1".into(),
                used_pct: 35,
                remaining_pct: 65,
                resets_at: None,
                model_scope: Some("k3.1-pro".into()),
            },
        ];
        let picked = select_display_windows(&windows, Some("kimi-code/k3.1-pro"));
        assert_eq!(picked.len(), 3);
        assert_eq!(picked[0].label, "k3.1");
        assert_eq!(picked[1].label, "5h");
        assert_eq!(picked[2].label, "weekly");
    }
}
