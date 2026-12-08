//! Visual Studio-inspired Performance Profiler tool window for KDE:
//! - Live process CPU % & Memory RSS telemetry with sparkline timeline
//! - Real macOS native CPU call-stack sampler (`sample <pid> 2`) with flame-bar hotspots
//! - Workspace build & command duration breakdown

use std::{
    collections::BTreeMap,
    time::Duration,
};

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::KarWorkbench;
use crate::{
    ui_motion::{Tactile, soft_button_sm},
    ui_primitives::{FS_META, FS_UI, StudioPalette, mono_font},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProfilerTab {
    #[default]
    Telemetry,
    CpuHotspots,
    MemorySnapshots,
    BuildTimings,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TelemetryPoint {
    pub cpu_pct: f32,
    pub rss_mb: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CpuHotspot {
    pub symbol: String,
    pub module: String,
    pub samples: usize,
    pub share_pct: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MemoryRegionStat {
    pub region: String,
    pub resident_mb: f32,
    pub dirty_mb: f32,
    pub region_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeapObjectStat {
    pub class_name: String,
    pub count: usize,
    pub bytes: u64,
    pub avg_bytes: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeapObjectDeltaRow {
    pub class_name: String,
    pub base_count: usize,
    pub current_count: usize,
    pub delta_count: isize,
    pub delta_kb: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeakFinding {
    pub address: String,
    pub bytes: u64,
    pub kind: String,
    pub stack_hint: String,
}

#[derive(Clone, Debug)]
pub(crate) struct MemorySnapshot {
    pub id: usize,
    pub label: String,
    pub total_rss_mb: f32,
    pub total_dirty_mb: f32,
    pub regions: Vec<MemoryRegionStat>,
    pub objects: Vec<HeapObjectStat>,
}

#[derive(Clone, Debug)]
pub(crate) struct MemoryDeltaRow {
    pub region: String,
    pub base_mb: f32,
    pub current_mb: f32,
    pub delta_mb: f32,
}

#[derive(Default)]
pub(crate) struct ProfilerWorkbench {
    pub active_tab: ProfilerTab,
    pub monitoring: bool,
    pub target_pid: Option<u32>,
    pub target_label: String,
    pub points: Vec<TelemetryPoint>,
    pub peak_rss_mb: f32,
    pub peak_cpu_pct: f32,
    pub sampling_cpu: bool,
    pub cpu_hotspots: Vec<CpuHotspot>,
    pub capturing_snapshot: bool,
    pub next_snapshot_id: usize,
    pub memory_snapshots: Vec<MemorySnapshot>,
    pub scanning_leaks: bool,
    pub leaks: Vec<LeakFinding>,
    pub leaks_summary: Option<String>,
    pub status_message: Option<String>,
    telemetry_task: Option<Task<()>>,
    sample_task: Option<Task<()>>,
    snapshot_task: Option<Task<()>>,
    leaks_task: Option<Task<()>>,
}

impl KarWorkbench {
    pub(crate) fn toggle_profiler_telemetry(&mut self, cx: &mut Context<Self>) {
        if self.profiler.monitoring {
            self.profiler.monitoring = false;
            self.profiler.telemetry_task = None;
            cx.notify();
            return;
        }
        let (pid, label) = match self.debug_process_pid() {
            Some(pid) => (pid, format!("Debug Target (PID {pid})")),
            None => (
                std::process::id(),
                format!("Kwork Workbench (PID {})", std::process::id()),
            ),
        };
        self.profiler.monitoring = true;
        self.profiler.target_pid = Some(pid);
        self.profiler.target_label = label;
        self.profiler.points.clear();
        self.profiler.peak_rss_mb = 0.0;
        self.profiler.peak_cpu_pct = 0.0;
        self.profiler.status_message = None;

        self.profiler.telemetry_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let sample = cx
                    .background_spawn(async move { probe_process_metrics(pid) })
                    .await;
                let keep_going = this
                    .update(cx, |wb, cx| {
                        if !wb.profiler.monitoring || wb.profiler.target_pid != Some(pid) {
                            return false;
                        }
                        if let Some(pt) = sample {
                            wb.profiler.peak_cpu_pct = wb.profiler.peak_cpu_pct.max(pt.cpu_pct);
                            wb.profiler.peak_rss_mb = wb.profiler.peak_rss_mb.max(pt.rss_mb);
                            wb.profiler.points.push(pt);
                            if wb.profiler.points.len() > 48 {
                                wb.profiler.points.remove(0);
                            }
                            cx.notify();
                            true
                        } else {
                            wb.profiler.monitoring = false;
                            wb.profiler.target_pid = None;
                            wb.profiler.status_message = Some(
                                wb.ui_locale
                                    .pick("目标进程已退出，采样停止。", "Target process exited.")
                                    .to_string(),
                            );
                            cx.notify();
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
            }
        }));
        cx.notify();
    }

    pub(crate) fn capture_cpu_profile_sample(&mut self, cx: &mut Context<Self>) {
        if self.profiler.sampling_cpu {
            return;
        }
        let pid = self
            .debug_process_pid()
            .or(self.profiler.target_pid)
            .unwrap_or_else(std::process::id);
        self.profiler.sampling_cpu = true;
        self.profiler.active_tab = ProfilerTab::CpuHotspots;
        self.profiler.target_pid = Some(pid);
        self.profiler.status_message = Some(
            self.ui_locale
                .pick("正在采集 2 秒 CPU 调用栈样本…", "Capturing 2s CPU call-stack sample…")
                .to_string(),
        );
        cx.notify();

        self.profiler.sample_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { run_native_cpu_sample(pid) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.profiler.sampling_cpu = false;
                match result {
                    Ok(hotspots) => {
                        let count = hotspots.len();
                        wb.profiler.cpu_hotspots = hotspots;
                        wb.profiler.status_message = Some(match wb.ui_locale {
                            crate::ui_primitives::UiLocale::Zh => {
                                format!("采样完成：识别出 {count} 个热点函数（PID {pid}）")
                            }
                            crate::ui_primitives::UiLocale::En => {
                                format!("Sample complete: {count} hot frames captured (PID {pid})")
                            }
                        });
                    }
                    Err(err) => {
                        wb.profiler.status_message = Some(err);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn render_profiler_panel(
        &self,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let tab = self.profiler.active_tab;
        let latest = self.profiler.points.last().copied();

        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Tactile::ghost("prof-tab-telemetry", s)
                            .h(px(22.))
                            .px(px(7.))
                            .lit(tab == ProfilerTab::Telemetry)
                            .child(loc.pick("实时 CPU/内存", "Live Telemetry"))
                            .on_press(cx, |wb, _, cx| {
                                wb.profiler.active_tab = ProfilerTab::Telemetry;
                                cx.notify();
                            }),
                    )
                    .child(
                        Tactile::ghost("prof-tab-cpu", s)
                            .h(px(22.))
                            .px(px(7.))
                            .lit(tab == ProfilerTab::CpuHotspots)
                            .child(loc.pick("CPU 热点", "CPU Hotspots"))
                            .on_press(cx, |wb, _, cx| {
                                wb.profiler.active_tab = ProfilerTab::CpuHotspots;
                                cx.notify();
                            }),
                    )
                    .child(
                        Tactile::ghost("prof-tab-mem", s)
                            .h(px(22.))
                            .px(px(7.))
                            .lit(tab == ProfilerTab::MemorySnapshots)
                            .child(format!(
                                "{}{}",
                                loc.pick("堆与对象", "Heap & Objects"),
                                if self.profiler.memory_snapshots.is_empty() {
                                    String::new()
                                } else {
                                    format!(" ({})", self.profiler.memory_snapshots.len())
                                }
                            ))
                            .on_press(cx, |wb, _, cx| {
                                wb.profiler.active_tab = ProfilerTab::MemorySnapshots;
                                cx.notify();
                            }),
                    )
                    .child(
                        Tactile::ghost("prof-tab-build", s)
                            .h(px(22.))
                            .px(px(7.))
                            .lit(tab == ProfilerTab::BuildTimings)
                            .child(loc.pick("构建与测试耗时", "Build Timings"))
                            .on_press(cx, |wb, _, cx| {
                                wb.profiler.active_tab = ProfilerTab::BuildTimings;
                                cx.notify();
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        soft_button_sm(
                            "prof-toggle-monitor",
                            if self.profiler.monitoring {
                                loc.pick("停止监控", "Stop")
                            } else {
                                loc.pick("开始监控", "Start Monitor")
                            },
                            s,
                        )
                        .lit(self.profiler.monitoring)
                        .on_press(cx, |wb, _, cx| wb.toggle_profiler_telemetry(cx)),
                    )
                    .child(
                        soft_button_sm(
                            "prof-sample-cpu",
                            if self.profiler.sampling_cpu {
                                loc.pick("采样中…", "Sampling…")
                            } else {
                                loc.pick("2s CPU 采样", "2s CPU Sample")
                            },
                            s,
                        )
                        .disabled(self.profiler.sampling_cpu)
                        .on_press(cx, |wb, _, cx| wb.capture_cpu_profile_sample(cx)),
                    )
                    .child(
                        soft_button_sm(
                            "prof-take-heap-snap",
                            if self.profiler.capturing_snapshot {
                                loc.pick("快照中…", "Snapshotting…")
                            } else {
                                loc.pick("拍摄堆快照", "Take Heap Snapshot")
                            },
                            s,
                        )
                        .disabled(self.profiler.capturing_snapshot)
                        .on_press(cx, |wb, _, cx| wb.capture_memory_heap_snapshot(cx)),
                    )
                    .child(
                        soft_button_sm(
                            "prof-scan-leaks",
                            if self.profiler.scanning_leaks {
                                loc.pick("扫描泄漏中…", "Scanning Leaks…")
                            } else {
                                loc.pick("泄漏与分配栈", "Scan Leaks")
                            },
                            s,
                        )
                        .disabled(self.profiler.scanning_leaks)
                        .on_press(cx, |wb, _, cx| wb.scan_process_memory_leaks(cx)),
                    ),
            );

        let mut body = div()
            .id("kde-profiler-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.));

        if let Some(msg) = &self.profiler.status_message {
            body = body.child(
                div()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(5.))
                    .bg(s.card)
                    .text_size(px(FS_META))
                    .text_color(s.muted)
                    .child(msg.clone()),
            );
        }

        match tab {
            ProfilerTab::Telemetry => {
                let target_title = if self.profiler.target_label.is_empty() {
                    loc.pick("点击“开始监控”以采集当前调试进程或工作台 CPU 与内存曲线。", "Click Start Monitor to capture live CPU & RSS metrics.")
                        .to_string()
                } else {
                    self.profiler.target_label.clone()
                };
                body = body.child(
                    div()
                        .text_size(px(FS_META))
                        .text_color(s.muted)
                        .child(target_title),
                );
                let cpu_now = latest.map(|p| p.cpu_pct).unwrap_or(0.0);
                let rss_now = latest.map(|p| p.rss_mb).unwrap_or(0.0);
                body = body.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(kpi_card("CPU", format!("{cpu_now:.1}%"), format!("Peak {:.1}%", self.profiler.peak_cpu_pct), s.pro.accent_info, s, cx))
                        .child(kpi_card("Memory RSS", format!("{rss_now:.1} MB"), format!("Peak {:.1} MB", self.profiler.peak_rss_mb), s.pro.green_ink, s, cx))
                        .child(kpi_card(loc.pick("样本数", "Samples"), self.profiler.points.len().to_string(), "800ms interval".into(), s.muted, s, cx)),
                );

                if !self.profiler.points.is_empty() {
                    let max_cpu = self.profiler.peak_cpu_pct.max(25.0);
                    let mut cpu_bars = div()
                        .h(px(64.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_end()
                        .gap(px(2.));
                    for pt in &self.profiler.points {
                        let ratio = (pt.cpu_pct / max_cpu).clamp(0.05, 1.0);
                        cpu_bars = cpu_bars.child(
                            div()
                                .flex_1()
                                .h(px(ratio * 52.0))
                                .rounded(px(2.))
                                .bg(if pt.cpu_pct > 75.0 {
                                    s.pro.red_ink
                                } else {
                                    s.pro.accent_info
                                }),
                        );
                    }
                    body = body
                        .child(div().text_size(px(11.)).text_color(s.muted).child("CPU % Timeline"))
                        .child(cpu_bars);

                    let max_rss = self.profiler.peak_rss_mb.max(64.0);
                    let mut rss_bars = div()
                        .h(px(56.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(s.card)
                        .border_1()
                        .border_color(s.line_soft)
                        .flex()
                        .items_end()
                        .gap(px(2.));
                    for pt in &self.profiler.points {
                        let ratio = (pt.rss_mb / max_rss).clamp(0.08, 1.0);
                        rss_bars = rss_bars.child(
                            div()
                                .flex_1()
                                .h(px(ratio * 44.0))
                                .rounded(px(2.))
                                .bg(s.pro.green_ink.opacity(0.85)),
                        );
                    }
                    body = body
                        .child(div().text_size(px(11.)).text_color(s.muted).child("Memory RSS (MB) Timeline"))
                        .child(rss_bars);
                }
            }
            ProfilerTab::CpuHotspots => {
                if self.profiler.cpu_hotspots.is_empty() {
                    body = body.child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "点击右上角“2s CPU 采样”捕获真实函数热点排行（支持点击源码符号直达）。",
                                "Click 2s CPU Sample to capture real hot functions and flame bars.",
                            )),
                    );
                } else {
                    for (idx, spot) in self.profiler.cpu_hotspots.iter().enumerate() {
                        let bar_w = (spot.share_pct / 100.0).clamp(0.04, 1.0);
                        let sym_lookup = spot
                            .symbol
                            .rsplit("::")
                            .next()
                            .unwrap_or(&spot.symbol)
                            .split('<')
                            .next()
                            .unwrap_or(&spot.symbol)
                            .to_string();
                        let jump_target = self
                            .workspace_index
                            .definitions_by_name(&sym_lookup)
                            .into_iter()
                            .next();
                        let row = div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .bg(s.card)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font(cx))
                                            .text_size(px(11.5))
                                            .text_color(s.ink)
                                            .child(spot.symbol.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_family(mono_font(cx))
                                            .text_size(px(11.))
                                            .text_color(s.pro.amber_ink)
                                            .child(format!("{:.1}% ({})", spot.share_pct, spot.samples)),
                                    )
                                    .when_some(jump_target, |r, def| {
                                        r.child(
                                            Tactile::ghost(("prof-jump", idx), s)
                                                .h(px(18.))
                                                .px(px(5.))
                                                .child(pro_icon(ProIcon::ArrowRight, 10., s.pro.accent_info))
                                                .on_press(cx, move |wb, window, cx| {
                                                    wb.open_source_at(
                                                        super::build_tasks::SourceLocation {
                                                            path: def.rel_path.clone(),
                                                            line: def.line,
                                                            column: def.column,
                                                            utf16_column: false,
                                                        },
                                                        window,
                                                        cx,
                                                    );
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h(px(4.))
                                    .w_full()
                                    .rounded(px(2.))
                                    .bg(s.soft)
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(bar_w))
                                            .rounded(px(2.))
                                            .bg(if spot.share_pct > 25.0 {
                                                s.pro.red_ink
                                            } else {
                                                s.pro.amber_ink
                                            }),
                                    ),
                            );
                        body = body.child(row);
                    }
                }
            }
            ProfilerTab::MemorySnapshots => {
                if self.profiler.memory_snapshots.is_empty() && self.profiler.leaks.is_empty() && self.profiler.leaks_summary.is_none() {
                    body = body.child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "点击“拍摄堆快照”采集进程内存区域（vmmap -summary）及对象/类型实例分布（heap -s）；拍摄 2 次以上将自动计算区域 +Δ MB 与类对象 +Δ 个数增幅；点击“泄漏与分配栈”执行 macOS leaks --list 检测。",
                                "Click Take Heap Snapshot to capture VM regions (vmmap) and object/class instance counts (heap -s) with 2-snapshot growth diffs, or Scan Leaks (leaks --list) for leak & allocation stack diagnostics.",
                            )),
                    );
                } else {
                    if !self.profiler.memory_snapshots.is_empty() {
                    let snaps = &self.profiler.memory_snapshots;
                    let latest = snaps.last().unwrap();
                    let baseline = if snaps.len() >= 2 {
                        Some(&snaps[snaps.len() - 2])
                    } else {
                        None
                    };
                    let mut snap_row = div().flex().items_center().flex_wrap().gap(px(6.));
                    for snap in snaps {
                        snap_row = snap_row.child(
                            div()
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(5.))
                                .bg(s.card)
                                .border_1()
                                .border_color(if snap.id == latest.id {
                                    s.primary
                                } else {
                                    s.line_soft
                                })
                                .font_family(mono_font(cx))
                                .text_size(px(11.))
                                .text_color(s.ink)
                                .child(format!(
                                    "#{} {} · RSS {:.1}MB (Dirty {:.1}MB) · {} {}",
                                    snap.id,
                                    snap.label,
                                    snap.total_rss_mb,
                                    snap.total_dirty_mb,
                                    snap.objects.len(),
                                    loc.pick("类", "types")
                                )),
                        );
                    }
                    snap_row = snap_row.child(
                        soft_button_sm("prof-clear-snaps", loc.pick("清空快照", "Clear"), s)
                            .on_press(cx, |wb, _, cx| {
                                wb.profiler.memory_snapshots.clear();
                                wb.profiler.leaks.clear();
                                wb.profiler.leaks_summary = None;
                                cx.notify();
                            }),
                    );
                    body = body.child(snap_row);

                    if let Some(base) = baseline {
                        let deltas = compute_memory_snapshot_diff(base, latest);
                        let total_delta = latest.total_rss_mb - base.total_rss_mb;
                        body = body.child(
                            div()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(s.card)
                                .font_family(mono_font(cx))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if total_delta > 0.5 {
                                    s.pro.red_ink
                                } else {
                                    s.pro.green_ink
                                })
                                .child(format!(
                                    "{} #{} → #{}: {:+.2} MB",
                                    loc.pick("堆内存区域变化 (vmmap)", "VM Region Delta (vmmap)"),
                                    base.id,
                                    latest.id,
                                    total_delta
                                )),
                        );
                        for d in deltas.into_iter().take(12) {
                            body = body.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .bg(s.card)
                                    .font_family(mono_font(cx))
                                    .text_size(px(11.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(s.ink)
                                            .child(d.region),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(s.muted)
                                            .child(format!("{:.1} → {:.1} MB", d.base_mb, d.current_mb)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(74.))
                                            .text_right()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if d.delta_mb > 0.05 {
                                                s.pro.red_ink
                                            } else if d.delta_mb < -0.05 {
                                                s.pro.green_ink
                                            } else {
                                                s.muted
                                            })
                                            .child(format!("{:+.2} MB", d.delta_mb)),
                                    ),
                            );
                        }

                        // Object / Type-Level Heap Growth Diff (heap -s)
                        let obj_deltas = compute_heap_object_diff(base, latest);
                        if !obj_deltas.is_empty() {
                            body = body.child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick(
                                        "对象 / 类型级实例增幅对比 (heap -s)",
                                        "Object / Class Instance Growth Diff (heap -s)",
                                    )),
                            );
                            for od in obj_deltas.into_iter().take(18) {
                                body = body.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(4.))
                                        .bg(s.card)
                                        .font_family(mono_font(cx))
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(s.ink)
                                                .child(od.class_name),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_color(s.muted)
                                                .child(format!("{} → {}", od.base_count, od.current_count)),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(138.))
                                                .text_right()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if od.delta_count > 0 || od.delta_kb > 1.0 {
                                                    s.pro.red_ink
                                                } else if od.delta_count < 0 || od.delta_kb < -1.0 {
                                                    s.pro.green_ink
                                                } else {
                                                    s.muted
                                                })
                                                .child(format!("{:+} objs ({:+.1} KB)", od.delta_count, od.delta_kb)),
                                        ),
                                );
                            }
                        }
                    } else {
                        for reg in latest.regions.iter().take(12) {
                            body = body.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .bg(s.card)
                                    .font_family(mono_font(cx))
                                    .text_size(px(11.))
                                    .child(div().flex_1().min_w_0().truncate().text_color(s.ink).child(reg.region.clone()))
                                    .child(div().flex_none().text_color(s.muted).child(format!("{} regions", reg.region_count)))
                                    .child(div().flex_none().text_color(s.primary).child(format!("{:.1} MB (dirty {:.1} MB)", reg.resident_mb, reg.dirty_mb))),
                            );
                        }
                        if !latest.objects.is_empty() {
                            body = body.child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(loc.pick(
                                        "活跃堆对象 / 类型分布 Top (heap -s)",
                                        "Live Heap Objects by Type (heap -s)",
                                    )),
                            );
                            for obj in latest.objects.iter().take(18) {
                                body = body.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(4.))
                                        .bg(s.card)
                                        .font_family(mono_font(cx))
                                        .text_size(px(11.))
                                        .child(div().flex_1().min_w_0().truncate().text_color(s.ink).child(obj.class_name.clone()))
                                        .child(div().flex_none().text_color(s.muted).child(format!("{} objs", obj.count)))
                                        .child(div().flex_none().text_color(s.pro.accent_info).child(format!("{:.1} KB (avg {:.0}B)", obj.bytes as f32 / 1024.0, obj.avg_bytes))),
                                );
                            }
                        }
                    }
                    }

                    // Leak & Allocation Stack Diagnostics (leaks --list)
                    if let Some(summary) = &self.profiler.leaks_summary {
                        body = body.child(
                            div()
                                .mt(px(6.))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(s.card)
                                .border_1()
                                .border_color(if self.profiler.leaks.is_empty() {
                                    s.pro.green_ink.opacity(0.4)
                                } else {
                                    s.pro.red_ink.opacity(0.45)
                                })
                                .font_family(mono_font(cx))
                                .text_size(px(11.))
                                .text_color(if self.profiler.leaks.is_empty() {
                                    s.pro.green_ink
                                } else {
                                    s.pro.red_ink
                                })
                                .child(summary.clone()),
                        );
                    }
                    for leak in self.profiler.leaks.iter().take(20) {
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(4.))
                                .bg(s.card)
                                .border_l_2()
                                .border_color(s.pro.red_ink)
                                .font_family(mono_font(cx))
                                .text_size(px(10.5))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .child(div().flex_none().text_color(s.pro.red_ink).font_weight(FontWeight::SEMIBOLD).child(format!("Leak {} · {} bytes", leak.address, leak.bytes)))
                                        .child(div().flex_1().min_w_0().truncate().text_color(s.ink).child(leak.kind.clone())),
                                )
                                .when(!leak.stack_hint.is_empty(), |row| {
                                    row.child(div().w_full().min_w_0().truncate().text_color(s.muted).child(leak.stack_hint.clone()))
                                }),
                        );
                    }
                }
            }
            ProfilerTab::BuildTimings => {
                // Use real recorded wall-clock durations, scoped cleanly to the active workspace.
                let mut runs: Vec<(String, u64, bool, bool)> = self
                    .terminal_runs
                    .iter()
                    .filter(|r| r.cwd.starts_with(&self.panel_workspace))
                    .map(|r| {
                        let elapsed_ms = r
                            .duration_ms
                            .unwrap_or_else(|| r.started_instant.elapsed().as_millis() as u64)
                            .max(1);
                        let ok = r.running || r.exit_code.unwrap_or(0) == 0;
                        (
                            format!("{} ({})", r.command, r.started_at),
                            elapsed_ms,
                            ok,
                            r.running,
                        )
                    })
                    .collect();
                runs.sort_by(|a, b| b.1.cmp(&a.1));
                let max_ms = runs.first().map(|r| r.1).unwrap_or(1).max(1) as f32;

                if runs.is_empty() {
                    body = body.child(
                        div()
                            .text_size(px(FS_META))
                            .text_color(s.muted)
                            .child(loc.pick(
                                "运行构建、检查或测试后，这里将按耗时从高到低展示每项任务的性能分布。",
                                "Run a build, check, or test to see slowest-first timing breakdowns here.",
                            )),
                    );
                } else {
                    for (cmd, ms, ok, running) in runs.into_iter().take(20) {
                        let secs = ms as f32 / 1000.0;
                        let ratio = (ms as f32 / max_ms).clamp(0.05, 1.0);
                        let status_color = if running {
                            s.pro.accent_info
                        } else if ok {
                            s.pro.green_ink
                        } else {
                            s.pro.red_ink
                        };
                        let dur_label = if running {
                            format!("{secs:.2}s…")
                        } else {
                            format!("{secs:.2}s")
                        };
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(s.card)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_font(cx))
                                                .text_size(px(11.5))
                                                .text_color(s.ink)
                                                .child(cmd),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_family(mono_font(cx))
                                                .text_size(px(11.))
                                                .text_color(status_color)
                                                .child(dur_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .h(px(4.))
                                        .w_full()
                                        .rounded(px(2.))
                                        .bg(s.soft)
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(ratio))
                                                .rounded(px(2.))
                                                .bg(if ok { s.pro.accent_info } else { s.pro.red_ink }),
                                        ),
                                ),
                        );
                    }
                }
            }
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(s.surface)
            .child(header)
            .child(body)
            .into_any_element()
    }

    pub(crate) fn capture_memory_heap_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.profiler.capturing_snapshot {
            return;
        }
        let (pid, label) = match self.debug_process_pid() {
            Some(pid) => (pid, format!("PID {pid}")),
            None => (std::process::id(), format!("Kwork PID {}", std::process::id())),
        };
        self.profiler.next_snapshot_id = self.profiler.next_snapshot_id.saturating_add(1);
        let next_id = self.profiler.next_snapshot_id;
        self.profiler.capturing_snapshot = true;
        self.profiler.active_tab = ProfilerTab::MemorySnapshots;
        cx.notify();

        self.profiler.snapshot_task = Some(cx.spawn(async move |this, cx| {
            let snap = cx
                .background_spawn(async move {
                    capture_process_memory_snapshot(pid, next_id, label)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.profiler.capturing_snapshot = false;
                wb.profiler.memory_snapshots.push(snap);
                if wb.profiler.memory_snapshots.len() > 10 {
                    wb.profiler.memory_snapshots.remove(0);
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn scan_process_memory_leaks(&mut self, cx: &mut Context<Self>) {
        if self.profiler.scanning_leaks {
            return;
        }
        let pid = self
            .debug_process_pid()
            .or(self.profiler.target_pid)
            .unwrap_or_else(std::process::id);
        self.profiler.scanning_leaks = true;
        self.profiler.active_tab = ProfilerTab::MemorySnapshots;
        self.profiler.status_message = Some(
            self.ui_locale
                .pick(
                    "正在运行 macOS leaks --list 检测内存泄漏与分配栈…",
                    "Running macOS leaks --list to scan memory leaks & allocation stacks…",
                )
                .to_string(),
        );
        cx.notify();

        self.profiler.leaks_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { run_native_leaks_scan(pid) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.profiler.scanning_leaks = false;
                match result {
                    Ok((summary, leaks)) => {
                        wb.profiler.leaks_summary = Some(summary);
                        wb.profiler.leaks = leaks;
                        wb.profiler.status_message = None;
                    }
                    Err(err) => {
                        wb.profiler.status_message = Some(err);
                    }
                }
                cx.notify();
            });
        }));
    }
}

pub(crate) fn compute_memory_snapshot_diff(
    base: &MemorySnapshot,
    current: &MemorySnapshot,
) -> Vec<MemoryDeltaRow> {
    let mut map: BTreeMap<String, (f32, f32)> = BTreeMap::new();
    for r in &base.regions {
        map.entry(r.region.clone()).or_default().0 = r.resident_mb;
    }
    for r in &current.regions {
        map.entry(r.region.clone()).or_default().1 = r.resident_mb;
    }
    let mut rows: Vec<MemoryDeltaRow> = map
        .into_iter()
        .map(|(region, (base_mb, current_mb))| MemoryDeltaRow {
            region,
            base_mb,
            current_mb,
            delta_mb: current_mb - base_mb,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.delta_mb
            .abs()
            .partial_cmp(&a.delta_mb.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows
}

pub(crate) fn compute_heap_object_diff(
    base: &MemorySnapshot,
    current: &MemorySnapshot,
) -> Vec<HeapObjectDeltaRow> {
    let mut map: BTreeMap<String, (usize, u64, usize, u64)> = BTreeMap::new();
    for o in &base.objects {
        let entry = map.entry(o.class_name.clone()).or_default();
        entry.0 = o.count;
        entry.1 = o.bytes;
    }
    for o in &current.objects {
        let entry = map.entry(o.class_name.clone()).or_default();
        entry.2 = o.count;
        entry.3 = o.bytes;
    }
    let mut rows: Vec<HeapObjectDeltaRow> = map
        .into_iter()
        .filter_map(|(class_name, (bc, bb, cc, cb))| {
            let delta_count = cc as isize - bc as isize;
            let delta_bytes = cb as i64 - bb as i64;
            if delta_count == 0 && delta_bytes == 0 {
                return None;
            }
            Some(HeapObjectDeltaRow {
                class_name,
                base_count: bc,
                current_count: cc,
                delta_count,
                delta_kb: delta_bytes as f32 / 1024.0,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.delta_kb
            .abs()
            .partial_cmp(&a.delta_kb.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.delta_count.abs().cmp(&a.delta_count.abs()))
    });
    rows
}

fn capture_process_memory_snapshot(pid: u32, id: usize, label: String) -> MemorySnapshot {
    let rss_mb = probe_process_metrics(pid).map(|p| p.rss_mb).unwrap_or(0.0);
    let mut objects = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("/usr/bin/heap")
            .args(["-s", &pid.to_string()])
            .output()
            && out.status.success()
        {
            objects = parse_macos_heap_summary(&String::from_utf8_lossy(&out.stdout));
        }
        if let Ok(out) = std::process::Command::new("/usr/bin/vmmap")
            .args(["-summary", &pid.to_string()])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let regions = parse_vmmap_summary(&text);
            if !regions.is_empty() {
                let total_dirty: f32 = regions.iter().map(|r| r.dirty_mb).sum();
                let total_res: f32 = regions.iter().map(|r| r.resident_mb).sum();
                return MemorySnapshot {
                    id,
                    label,
                    total_rss_mb: if rss_mb > 0.0 { rss_mb } else { total_res },
                    total_dirty_mb: total_dirty,
                    regions,
                    objects,
                };
            }
        }
    }
    MemorySnapshot {
        id,
        label,
        total_rss_mb: rss_mb,
        total_dirty_mb: rss_mb * 0.65,
        regions: vec![MemoryRegionStat {
            region: "Total Resident Set (RSS)".into(),
            resident_mb: rss_mb,
            dirty_mb: rss_mb * 0.65,
            region_count: 1,
        }],
        objects,
    }
}

/// Parse macOS `/usr/bin/heap -s <pid>` class/type instance summary table.
/// Format:
/// ```text
///     COUNT     BYTES       AVG   CLASS_NAME                                       TYPE    BINARY
///     =====     =====       ===   ==========                                       ====    ======
///     14203   4218880     297.0   non-object                                               
///      1824    262656     144.0   __NSCFString                                     ObjC    CoreFoundation
/// ```
pub(crate) fn parse_macos_heap_summary(raw: &str) -> Vec<HeapObjectStat> {
    let mut out = Vec::new();
    let mut in_table = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("COUNT") && trimmed.contains("CLASS_NAME") {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("===") || trimmed.starts_with("TOTAL") {
            if trimmed.starts_with("TOTAL") {
                break;
            }
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 4 {
            continue;
        }
        let Ok(count) = tokens[0].parse::<usize>() else {
            continue;
        };
        let Ok(bytes) = tokens[1].parse::<u64>() else {
            continue;
        };
        let avg_bytes = tokens[2].parse::<f32>().unwrap_or(0.0);
        let class_name = tokens[3].to_string();
        if count > 0 {
            out.push(HeapObjectStat {
                class_name,
                count,
                bytes,
                avg_bytes,
            });
        }
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| b.count.cmp(&a.count)));
    out.truncate(60);
    out
}

fn run_native_leaks_scan(pid: u32) -> Result<(String, Vec<LeakFinding>), String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/leaks")
            .args(["--list", &pid.to_string()])
            .output()
            .map_err(|e| format!("Failed to run macOS leaks: {e}"))?;
        // On macOS, `leaks` exits 0 = no leaks, 1 = leaks found, >1 = attach/SIP/permission error.
        let code = out.status.code().unwrap_or(2);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if code > 1 {
            return Err(if stderr.is_empty() {
                format!("macOS leaks failed to inspect PID {pid} (exit {code}; check SIP/entitlements).")
            } else {
                format!("macOS leaks error (exit {code}): {stderr}")
            });
        }
        let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), stderr);
        Ok(parse_macos_leaks_output(&text))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Err("Native memory leak scanning is currently implemented on macOS.".to_string())
    }
}

/// Parse macOS `/usr/bin/leaks --list <pid>` report into summary + leak items with allocation call stacks.
pub(crate) fn parse_macos_leaks_output(raw: &str) -> (String, Vec<LeakFinding>) {
    let mut summary = String::new();
    let mut findings: Vec<LeakFinding> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.contains("leaks for") && trimmed.contains("total leaked bytes") {
            summary = trimmed.to_string();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Leak: ") {
            // Example: `Leak: 0x600001234560  size=64  zone: DefaultMallocZone_0x...   __NSCFString  ObjC  CoreFoundation`
            let mut parts = rest.split_whitespace();
            let address = parts.next().unwrap_or("0x0").to_string();
            let mut bytes = 0u64;
            let mut kind_tokens = Vec::new();
            for tok in parts {
                if let Some(sz) = tok.strip_prefix("size=") {
                    bytes = sz.parse::<u64>().unwrap_or(0);
                } else if tok == "zone:" || tok.starts_with("DefaultMallocZone") || tok.starts_with("MallocHelperZone") {
                    continue;
                } else {
                    kind_tokens.push(tok);
                }
            }
            let kind = if kind_tokens.is_empty() {
                "malloc block".to_string()
            } else {
                kind_tokens.join(" ")
            };
            findings.push(LeakFinding {
                address,
                bytes,
                kind,
                stack_hint: String::new(),
            });
        } else if trimmed.starts_with("Call stack:")
            && let Some(last) = findings.last_mut()
        {
            last.stack_hint = trimmed.to_string();
        }
    }
    if summary.is_empty() {
        summary = if findings.is_empty() {
            "0 leaks for 0 total leaked bytes.".to_string()
        } else {
            let total: u64 = findings.iter().map(|f| f.bytes).sum();
            format!("{} leaks for {} total leaked bytes.", findings.len(), total)
        };
    }
    (summary, findings)
}

/// Parse macOS `vmmap -summary <pid>` REGION TYPE table into structured per-category stats.
pub(crate) fn parse_vmmap_summary(raw: &str) -> Vec<MemoryRegionStat> {
    let mut regions = Vec::new();
    let mut in_table = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("REGION TYPE") {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("===") || trimmed.starts_with("TOTAL") {
            if trimmed.starts_with("TOTAL") {
                break;
            }
            continue;
        }
        // Format: `<REGION NAME>   <VIRTUAL>   <RESIDENT>   <DIRTY>   <SWAPPED>   <COUNT> ...`
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 6 {
            continue;
        }
        // Find the first size token (ends with K, M, G, or B, e.g. `12.4M`, `512K`, `1.2G`).
        let Some(first_size_idx) = tokens.iter().position(|t| parse_size_mb(t).is_some()) else {
            continue;
        };
        if first_size_idx == 0 || first_size_idx + 4 >= tokens.len() {
            continue;
        }
        let region = tokens[..first_size_idx].join(" ");
        let resident_mb = parse_size_mb(tokens[first_size_idx + 1]).unwrap_or(0.0);
        let dirty_mb = parse_size_mb(tokens[first_size_idx + 2]).unwrap_or(0.0);
        let region_count = tokens[first_size_idx + 4].parse::<usize>().unwrap_or(1);
        if resident_mb > 0.0 || dirty_mb > 0.0 {
            regions.push(MemoryRegionStat {
                region,
                resident_mb,
                dirty_mb,
                region_count,
            });
        }
    }
    regions.sort_by(|a, b| {
        b.resident_mb
            .partial_cmp(&a.resident_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    regions
}

fn parse_size_mb(token: &str) -> Option<f32> {
    let t = token.trim();
    let unit = t.chars().next_back()?;
    if !unit.is_ascii() {
        return None;
    }
    let num_str = t.strip_suffix(unit)?;
    if num_str.is_empty() {
        return None;
    }
    let val: f32 = num_str.parse().ok()?;
    match unit {
        'B' => Some(val / (1024.0 * 1024.0)),
        'K' => Some(val / 1024.0),
        'M' => Some(val),
        'G' => Some(val * 1024.0),
        _ => None,
    }
}

fn kpi_card(
    title: &str,
    value: String,
    sub: String,
    accent: Hsla,
    s: &StudioPalette,
    cx: &App,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(s.card)
        .border_1()
        .border_color(s.line_soft)
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(10.5))
                .text_color(s.muted)
                .child(title.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font(cx))
                .text_size(px(FS_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(accent)
                .child(value),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(10.))
                .text_color(s.muted)
                .child(sub),
        )
}

fn probe_process_metrics(pid: u32) -> Option<TelemetryPoint> {
    let out = std::process::Command::new("ps")
        .args(["-o", "%cpu=,rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split_whitespace();
    let cpu_pct: f32 = parts.next()?.parse().ok()?;
    let rss_kb: f32 = parts.next()?.parse().ok()?;
    Some(TelemetryPoint {
        cpu_pct,
        rss_mb: rss_kb / 1024.0,
    })
}

fn run_native_cpu_sample(pid: u32) -> Result<Vec<CpuHotspot>, String> {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/bin/sample")
            .args([&pid.to_string(), "2", "-mayDie"])
            .output()
            .map_err(|e| format!("Failed to run macOS sample: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let hotspots = parse_macos_sample_output(&text);
        if hotspots.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                return Err(stderr.trim().to_string());
            }
        }
        Ok(hotspots)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Err("Native call-stack sampling is currently implemented on macOS.".to_string())
    }
}

/// Parse macOS `/usr/bin/sample` output into aggregated top leaf/hot frames.
pub(crate) fn parse_macos_sample_output(text: &str) -> Vec<CpuHotspot> {
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut total: usize = 0;
    let mut in_graph = false;
    for line in text.lines() {
        if line.contains("Call graph:") {
            in_graph = true;
            continue;
        }
        if line.starts_with("Total number in stack") {
            break;
        }
        if !in_graph {
            continue;
        }
        let cleaned = line.trim_start_matches(|c: char| matches!(c, ' ' | '+' | '!' | ':' | '|'));
        let Some((count_str, rest)) = cleaned.split_once(' ') else {
            continue;
        };
        let Ok(samples) = count_str.parse::<usize>() else {
            continue;
        };
        if samples == 0 || rest.starts_with("Thread_") || rest.contains("start_wqthread") {
            continue;
        }
        let (sym_raw, module) = if let Some((left, right)) = rest.split_once("(in ") {
            let m = right.split(')').next().unwrap_or("").trim().to_string();
            (left.trim(), m)
        } else {
            (rest.trim(), String::new())
        };
        let sym = sym_raw
            .split("  [")
            .next()
            .unwrap_or(sym_raw)
            .trim()
            .to_string();
        if sym.is_empty() || sym == "???" {
            continue;
        }
        total += samples;
        *counts.entry((sym, module)).or_insert(0) += samples;
    }
    if total == 0 {
        return Vec::new();
    }
    let mut list: Vec<CpuHotspot> = counts
        .into_iter()
        .map(|((symbol, module), samples)| CpuHotspot {
            symbol,
            module,
            samples,
            share_pct: (samples as f32 / total as f32) * 100.0,
        })
        .collect();
    list.sort_by(|a, b| b.samples.cmp(&a.samples).then_with(|| a.symbol.cmp(&b.symbol)));
    list.truncate(20);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn parses_macos_sample_call_graph_hotspots() {
        let sample = "\
Call graph:
    120 Thread_1001
    + 80 render_editor (in Kwork)  [0x1001]
    + ! 40 shape_line (in Kwork)  [0x1002]
Total number in stack
";
        let hotspots = parse_macos_sample_output(sample);
        assert_eq!(hotspots.len(), 2);
        assert_eq!(hotspots[0].symbol, "render_editor");
        assert_eq!(hotspots[0].samples, 80);
        assert_eq!(hotspots[1].symbol, "shape_line");
    }

    #[::core::prelude::v1::test]
    fn vmmap_summary_parser_and_heap_snapshot_diff() {
        let vmmap_1 = "\
==== Summary for process 1234
                                VIRTUAL RESIDENT    DIRTY  SWAPPED VOLATILE   NONVOL    EMPTY   REGION
REGION TYPE                        SIZE     SIZE     SIZE     SIZE     SIZE     SIZE     SIZE    COUNT (non-coalesced)
===========                     ======= ========    =====  ======= ========   ======    =====  =======
MALLOC_LARGE                      64.0M    32.0M    32.0M       0K       0K       0K       0K       12
MALLOC_TINY                       16.0M     8.0M     8.0M       0K       0K       0K       0K        4
STACK                             32.0M    12.0M    12.0M       0K       0K       0K       0K       16
TOTAL                            112.0M    52.0M    52.0M       0K       0K       0K       0K       32
";
        let vmmap_2 = "\
==== Summary for process 1234
REGION TYPE                        SIZE     SIZE     SIZE     SIZE     SIZE     SIZE     SIZE    COUNT
===========                     ======= ========    =====  ======= ========   ======    =====  =======
MALLOC_LARGE                     128.0M    96.0M    96.0M       0K       0K       0K       0K       28
MALLOC_TINY                       16.0M     8.0M     8.0M       0K       0K       0K       0K        4
STACK                             24.0M     8.0M     8.0M       0K       0K       0K       0K       12
TOTAL                            168.0M   112.0M   112.0M       0K       0K       0K       0K       44
";
        let r1 = parse_vmmap_summary(vmmap_1);
        let r2 = parse_vmmap_summary(vmmap_2);
        assert_eq!(r1.len(), 3);
        assert_eq!(r2.len(), 3);
        let s1 = MemorySnapshot {
            id: 1,
            label: "Before".into(),
            total_rss_mb: r1.iter().map(|r| r.resident_mb).sum(),
            total_dirty_mb: r1.iter().map(|r| r.dirty_mb).sum(),
            regions: r1,
            objects: Vec::new(),
        };
        let s2 = MemorySnapshot {
            id: 2,
            label: "After".into(),
            total_rss_mb: r2.iter().map(|r| r.resident_mb).sum(),
            total_dirty_mb: r2.iter().map(|r| r.dirty_mb).sum(),
            regions: r2,
            objects: Vec::new(),
        };
        let diff = compute_memory_snapshot_diff(&s1, &s2);
        assert_eq!(diff[0].region, "MALLOC_LARGE");
        assert!((diff[0].delta_mb - 64.0).abs() < 0.01);
        let stack_row = diff.iter().find(|r| r.region == "STACK").unwrap();
        assert!((stack_row.delta_mb + 4.0).abs() < 0.01);
    }

    #[::core::prelude::v1::test]
    fn heap_summary_object_diff_and_leaks_parser() {
        let heap_1 = "\
    COUNT     BYTES       AVG   CLASS_NAME                                       TYPE    BINARY
    =====     =====       ===   ==========                                       ====    ======
    1000     128000     128.0   __NSCFString                                     ObjC    CoreFoundation
     500      64000     128.0   TextureBuffer                                    C++     Kwork
TOTAL  1500  192000
";
        let heap_2 = "\
    COUNT     BYTES       AVG   CLASS_NAME                                       TYPE    BINARY
    =====     =====       ===   ==========                                       ====    ======
    1400     256000     182.8   __NSCFString                                     ObjC    CoreFoundation
     500      64000     128.0   TextureBuffer                                    C++     Kwork
     250     512000    2048.0   RenderCacheNode                                  C++     Kwork
TOTAL  2150  832000
";
        let o1 = parse_macos_heap_summary(heap_1);
        let o2 = parse_macos_heap_summary(heap_2);
        assert_eq!(o1.len(), 2);
        assert_eq!(o2.len(), 3);
        let s1 = MemorySnapshot {
            id: 1,
            label: "S1".into(),
            total_rss_mb: 10.0,
            total_dirty_mb: 5.0,
            regions: Vec::new(),
            objects: o1,
        };
        let s2 = MemorySnapshot {
            id: 2,
            label: "S2".into(),
            total_rss_mb: 12.0,
            total_dirty_mb: 7.0,
            regions: Vec::new(),
            objects: o2,
        };
        let odiff = compute_heap_object_diff(&s1, &s2);
        assert_eq!(odiff.len(), 2);
        assert_eq!(odiff[0].class_name, "RenderCacheNode");
        assert_eq!(odiff[0].delta_count, 250);
        assert!((odiff[0].delta_kb - 500.0).abs() < 0.1);
        assert_eq!(odiff[1].class_name, "__NSCFString");
        assert_eq!(odiff[1].delta_count, 400);

        let leaks_raw = "\
Process 9912: 2 leaks for 192 total leaked bytes.
Leak: 0x600001234560  size=128  zone: DefaultMallocZone_0x104   __NSCFString  ObjC  CoreFoundation
\tCall stack: 0x18012 main -> allocate_cache -> strdup
Leak: 0x600001234600  size=64  zone: DefaultMallocZone_0x104   malloc in render_frame
\tCall stack: 0x18040 render_frame -> Vec::reserve
";
        let (summary, leaks) = parse_macos_leaks_output(leaks_raw);
        assert!(summary.contains("2 leaks for 192 total leaked bytes"));
        assert_eq!(leaks.len(), 2);
        assert_eq!(leaks[0].bytes, 128);
        assert!(leaks[0].kind.contains("__NSCFString"));
        assert!(leaks[0].stack_hint.contains("allocate_cache"));
        assert_eq!(leaks[1].bytes, 64);
    }

    #[::core::prelude::v1::test]
    fn parse_size_mb_handles_multibyte_utf8_without_panicking() {
        assert!(parse_size_mb("").is_none());
        assert!(parse_size_mb("你好").is_none());
        assert!(parse_size_mb("12.5兆").is_none());
        assert!((parse_size_mb("512K").unwrap() - 0.5).abs() < 0.001);
        assert!((parse_size_mb("2.5G").unwrap() - 2560.0).abs() < 0.01);
        assert!((parse_size_mb("10.0M").unwrap() - 10.0).abs() < 0.01);
        // Should also survive vmmap output with non-ASCII noise lines safely.
        let regions = parse_vmmap_summary("REGION TYPE  VSIZE\n中文区域  12.5兆  1.0M\nTOTAL 10.0M 5.0M\n");
        assert!(regions.is_empty());
    }
}
