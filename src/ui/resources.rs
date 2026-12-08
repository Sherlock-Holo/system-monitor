//! 资源监控视图（对齐图 1 风格与图 6 偏好项）：
//! 1) CPU 多核实时曲线（支持平滑/折线切换、堆栈面积图切换、图例悬停高亮对应核心）
//! 2) 内存和交换空间双线曲线 + 环形迷你仪表盘
//! 3) 网络收发速率自适应曲线 + 方向徽标与累计流量
//! 4) 磁盘读写速率可折叠分区
//!
//! 四组时序曲线均通过 `RollingChart` 合并为单画布 + 视图级 GPU 平移实现 60/120 FPS
//! 匀速推进，避免多画布逐帧重光栅化造成的 CPU 与纹理内存开销。

use std::rc::Rc;

use nsh_base::plot::{AppearKey, ColorScale, OrdinalScale, pie, plot};
use nsh_core::element::{RowAccessor, RowText, Rows};
use nsh_core::geometry::Radians;
use nsh_core::prelude::*;

use super::controls::{Controls, LegendSize};
use super::icons::IconKind;
use super::motion::MotionTokens;
use super::palette::Palette;
use super::rolling_chart::{
    ChartCurveMode, ChartSeries, ChartYTick, RollingChart, RollingChartFrame, RollingChartSpec,
};
use crate::state::AppController;
use crate::sys::TelemetryFormat;

/// 资源页纵向高度预算与各分组测量状态。
#[derive(Clone)]
struct ResourcesLayout {
    viewport_w: Signal<f32>,
    viewport_h: Signal<f32>,
    cpu_header_h: Signal<f32>,
    mem_header_h: Signal<f32>,
    net_header_h: Signal<f32>,
    disk_header_h: Signal<f32>,
    cpu_footer_h: Signal<f32>,
    mem_footer_h: Signal<f32>,
    net_footer_h: Signal<f32>,
    disk_footer_h: Signal<f32>,
    x_footer_h: Signal<f32>,
}

impl ResourcesLayout {
    fn new() -> Self {
        Self {
            viewport_w: signal(0.0),
            viewport_h: signal(0.0),
            cpu_header_h: signal(31.0),
            mem_header_h: signal(31.0),
            net_header_h: signal(31.0),
            disk_header_h: signal(31.0),
            cpu_footer_h: signal(24.0),
            mem_footer_h: signal(46.0),
            net_footer_h: signal(36.0),
            disk_footer_h: signal(15.0),
            x_footer_h: signal(16.0),
        }
    }

    fn measure_height(target: Signal<f32>) -> impl Fn(&Bounds<Points>) + 'static {
        move |b: &Bounds<Points>| {
            let next = b.size.height.0.max(0.0);

            if (target.get_untracked() - next).abs() > 0.5 {
                target.set(next);
            }
        }
    }

    fn measure_viewport(&self) -> impl Fn(&Bounds<Points>) + 'static {
        let w_sig = self.viewport_w;
        let h_sig = self.viewport_h;

        move |b: &Bounds<Points>| {
            let next_w = b.size.width.0.max(0.0);
            let next_h = b.size.height.0.max(0.0);

            if (w_sig.get_untracked() - next_w).abs() > 0.5 {
                w_sig.set(next_w);
            }

            if (h_sig.get_untracked() - next_h).abs() > 0.5 {
                h_sig.set(next_h);
            }
        }
    }

    fn width_deduction(right_gutter: Points) -> f32 {
        // 外层 `px_3` (24) + 卡片边框 (2) + 内容 `px_3` (24) + 图表 `pl_2` (8) = 58pt。
        58.0 + right_gutter.0
    }

    /// 各分组独占的绘图区高度：收起期间冻结为收起前高度，避免收起动画过程中无意义重绘画布。
    fn section_chart_height(chart_h: Memo<Points>, open: Signal<bool>) -> Memo<Points> {
        let frozen = stored(untracked(|| chart_h.get()));

        computed(move || {
            if open.get() {
                let next = chart_h.get();
                frozen.replace(next);
                next
            } else {
                frozen.get()
            }
        })
    }

    fn chart_height(&self, controller: AppController) -> Memo<Points> {
        let layout = self.clone();

        computed(move || {
            let avail = layout.viewport_h.get();

            if avail <= 1.0 {
                return px(ResourcesView::DEFAULT_CHART_HEIGHT);
            }

            let open_flags = [
                controller.cpu_open.get(),
                controller.mem_open.get(),
                controller.net_open.get(),
                controller.disk_open.get(),
            ];
            let headers = [
                layout.cpu_header_h.get(),
                layout.mem_header_h.get(),
                layout.net_header_h.get(),
                layout.disk_header_h.get(),
            ];
            let footers = [
                layout.cpu_footer_h.get(),
                layout.mem_footer_h.get(),
                layout.net_footer_h.get(),
                layout.disk_footer_h.get(),
            ];
            let x_h = layout.x_footer_h.get();

            let mut expanded_count = 0usize;
            let mut fixed_h = ResourcesView::OUTER_PAD_Y + ResourcesView::OUTER_GAP * 3.0;

            for i in 0..4 {
                fixed_h += headers[i] + ResourcesView::CARD_BORDER_Y;

                if open_flags[i] {
                    expanded_count += 1;
                    fixed_h += ResourcesView::BODY_CHROME_Y + x_h + footers[i];
                }
            }

            if expanded_count == 0 {
                return px(ResourcesView::MIN_CHART_HEIGHT);
            }

            // 预留 1pt 浮点取整余量，避免内容恰等于视口高度时触发多余滚动条。
            let remaining = (avail - fixed_h - 1.0).max(0.0);
            let per_chart = (remaining / expanded_count as f32)
                .floor()
                .max(ResourcesView::MIN_CHART_HEIGHT);

            px(per_chart)
        })
    }
}

/// 资源监控主视图。
pub struct ResourcesView;

impl ResourcesView {
    const LOG_PERCENT_TICKS: [f64; 7] = [0.0, 1.0, 5.0, 10.0, 25.0, 50.0, 100.0];
    const LOG_PERCENT_TICKS_COMPACT: [f64; 4] = [0.0, 5.0, 25.0, 100.0];
    const LINEAR_PERCENT_TICKS: [f64; 6] = [0.0, 20.0, 40.0, 60.0, 80.0, 100.0];
    const LINEAR_PERCENT_TICKS_COMPACT: [f64; 3] = [0.0, 50.0, 100.0];
    const PERCENT_Y_GUTTER: Points = px(48.0);
    const RATE_Y_GUTTER: Points = px(92.0);
    const OUTER_PAD_Y: f32 = 20.0;
    const OUTER_GAP: f32 = 8.0;
    const CARD_BORDER_Y: f32 = 2.0;
    const BODY_CHROME_Y: f32 = 22.0;
    const MIN_CHART_HEIGHT: f32 = 64.0;
    const DEFAULT_CHART_HEIGHT: f32 = 140.0;
    const COMPACT_TICKS_THRESHOLD: f32 = 96.0;

    pub fn render(controller: AppController) -> impl IntoElement {
        let layout = ResourcesLayout::new();
        let chart_h = layout.chart_height(controller.clone());

        scroll()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .on_layout(layout.measure_viewport())
            .child(
                view()
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .flex_col()
                    .gap_2()
                    .child(Self::cpu_section(
                        controller.clone(),
                        layout.clone(),
                        chart_h,
                    ))
                    .child(Self::memory_section(
                        controller.clone(),
                        layout.clone(),
                        chart_h,
                    ))
                    .child(Self::network_section(
                        controller.clone(),
                        layout.clone(),
                        chart_h,
                    ))
                    .child(Self::disk_section(controller, layout, chart_h)),
            )
    }

    fn cpu_section(
        controller: AppController,
        layout: ResourcesLayout,
        chart_h: Memo<Points>,
    ) -> impl IntoElement {
        let cpu_open = controller.cpu_open;
        let ctrl_open = controller.clone();
        let ctrl_toggle = controller.clone();
        let ctrl_summary = controller.clone();
        let ctrl_chart = controller.clone();
        let ctrl_legend = controller;

        let summary = view().flex_row().items_center().gap_3().child(
            Controls::numeric_text(
                move || {
                    ctrl_summary.resources.with(|r| {
                        format!("总计 {:.1}% · {} 核心", r.cpu_total_percent, r.core_count)
                    })
                },
                px(12.0),
            )
            .text_color(Palette::ink_muted),
        );

        let cpu_h = ResourcesLayout::section_chart_height(chart_h, cpu_open);

        let body = view()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .flex_col()
            .gap_1p5()
            .child(Self::cpu_chart(
                ctrl_chart,
                cpu_h,
                layout.viewport_w,
                layout.x_footer_h,
            ))
            .child(
                view()
                    .test_id("cpu-legend")
                    .w_full()
                    .flex_shrink_0()
                    .on_layout(ResourcesLayout::measure_height(layout.cpu_footer_h))
                    .child(Self::cpu_legend(ctrl_legend)),
            );

        Controls::collapsible_section(
            "CPU",
            move || ctrl_open.cpu_open.get(),
            move || ctrl_toggle.cpu_open.update(|v| *v = !*v),
            Some(layout.cpu_header_h),
            summary,
            body,
        )
        .test_id("cpu-card")
    }

    fn cpu_chart(
        controller: AppController,
        chart_h: Memo<Points>,
        parent_width: Signal<f32>,
        x_footer_h: Signal<f32>,
    ) -> impl IntoElement {
        let chart_open = controller.cpu_open;
        let ctrl_int = controller.clone();
        let ctrl_frame = controller.clone();
        let ctrl_tip = controller.clone();
        let ctrl_x = controller;

        RollingChart::render(RollingChartSpec {
            open: chart_open,
            height: chart_h,
            parent_width,
            width_deduction: ResourcesLayout::width_deduction(Self::PERCENT_Y_GUTTER),
            right_gutter: Self::PERCENT_Y_GUTTER,
            accessibility_label: "CPU 各核心历史占用率曲线",
            interval_secs: Rc::new(move || ctrl_int.prefs.with(|p| p.resources_interval_secs)),
            frame: Rc::new(move || {
                let (pts, smooth, stacked) = ctrl_frame
                    .prefs
                    .with(|p| (p.chart_points.max(2), p.smooth_curves, p.cpu_stacked_area));
                let hl = ctrl_frame.highlighted_core.get();
                let compact = chart_h.get().0 < Self::COMPACT_TICKS_THRESHOLD;
                let y_ticks = Self::percent_ticks(false, compact);

                ctrl_frame.resources.with(|snap| {
                    let cores = snap.core_count.max(1);
                    let len = snap.history.len();
                    let mut acc = vec![0.0_f64; len];
                    let mut series = Vec::with_capacity(cores);

                    for core in 0..cores {
                        let base = Palette::cpu_core(core);
                        let color = match hl {
                            Some(target) if target != core => base.opacity(0.2),

                            _ => base,
                        };
                        let stroke_width = if hl == Some(core) { 2.5 } else { 1.5 };
                        let mut points = Vec::with_capacity(len);

                        for (i, pt) in snap.history.iter().enumerate() {
                            let raw = pt.cpu_cores.get(core).copied().unwrap_or(0.0);
                            let pct = if stacked {
                                let next = (acc[i] + raw / cores as f64).min(100.0);
                                acc[i] = next;
                                next
                            } else {
                                raw.clamp(0.0, 100.0)
                            };

                            points.push((pt.seq, pct / 100.0));
                        }

                        series.push(ChartSeries {
                            stroke: color,
                            stroke_width,
                            fill: stacked.then(|| color.opacity(0.32)),
                            points,
                        });
                    }

                    // 非堆积折线模式下若存在高亮核心，将其移至末尾最后绘制以置顶；
                    // 堆积面积模式需保持累积层叠顺序（高层级在内层，低层级覆盖在外层）。
                    series.reverse();

                    if !stacked
                        && let Some(target) = hl
                        && target < cores
                    {
                        let rev_idx = cores - 1 - target;
                        let item = series.remove(rev_idx);
                        series.push(item);
                    }

                    RollingChartFrame {
                        latest_seq: snap.latest_seq,
                        total_points: pts,
                        curve: Self::curve_mode(smooth),
                        y_ticks,
                        series,
                    }
                })
            }),
            tooltip_text: Rc::new(move |steps_from_right| {
                ctrl_tip.resources.with(|snap| {
                    let pt = steps_from_right
                        .and_then(|k| snap.history.len().checked_sub(1 + k))
                        .and_then(|i| snap.history.get(i));

                    match pt {
                        Some(p) => format!("总 CPU: {:.1}%", p.cpu_total),

                        None => "无采样数据".to_owned(),
                    }
                })
            }),
            x_footer: Self::time_x_footer(ctrl_x, x_footer_h).into_element(),
        })
    }

    fn cpu_legend(controller: AppController) -> impl IntoElement {
        let cores_indices = computed({
            let controller = controller.clone();

            move || {
                let n = controller.resources.with(|r| r.core_count);

                (0..n).collect::<Vec<_>>()
            }
        });

        view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .gap_x_1p5()
            .gap_y_0p5()
            .child(each(
                cores_indices,
                |idx| *idx,
                move |idx, _| {
                    let core = idx.get_untracked();
                    let ctrl_hover = controller.clone();
                    let ctrl_leave = controller.clone();
                    let ctrl_val = controller.clone();
                    let ctrl_hl = controller.clone();

                    view()
                        .w(px(130.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .bg(move || {
                            if ctrl_hl.highlighted_core.get() == Some(core) {
                                Palette::active_item()
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .on_mouse_enter(move |_: &MouseEvent| {
                            ctrl_hover.highlighted_core.set(Some(core));
                        })
                        .on_mouse_leave(move |_: &MouseEvent| {
                            if ctrl_leave.highlighted_core.get_untracked() == Some(core) {
                                ctrl_leave.highlighted_core.set(None);
                            }
                        })
                        .child(Controls::legend_swatch(LegendSize::Lg, move || {
                            Palette::cpu_core(core)
                        }))
                        .child(
                            text(format!("CPU{}", core + 1))
                                .w(px(40.0))
                                .whitespace_nowrap()
                                .text_size(px(12.0))
                                .text_color(Palette::ink_body),
                        )
                        .child(
                            Controls::numeric_text(
                                move || {
                                    ctrl_val.resources.with(|snap| {
                                        let pct = snap
                                            .cpu_cores_percent
                                            .get(core)
                                            .copied()
                                            .unwrap_or(0.0);

                                        format!("{pct:.1}%")
                                    })
                                },
                                px(12.0),
                            )
                            .w(px(48.0))
                            .text_right()
                            .whitespace_nowrap(),
                        )
                },
            ))
    }

    fn memory_section(
        controller: AppController,
        layout: ResourcesLayout,
        chart_h: Memo<Points>,
    ) -> impl IntoElement {
        let mem_open = controller.mem_open;
        let ctrl_open = controller.clone();
        let ctrl_toggle = controller.clone();
        let ctrl_summary = controller.clone();
        let ctrl_chart = controller.clone();
        let ctrl_gauge = controller;

        let summary = view().flex_row().items_center().gap_3().child(
            Controls::numeric_text(
                move || {
                    let iec = ctrl_summary.prefs.with(|p| p.resources_iec);

                    ctrl_summary.resources.with(|r| {
                        format!(
                            "内存 {:.1}% · 交换 {:.1}% ({} / {})",
                            r.memory.used_percent(),
                            r.memory.swap_percent(),
                            TelemetryFormat::bytes(r.memory.used_bytes, iec),
                            TelemetryFormat::bytes(r.memory.total_bytes, iec)
                        )
                    })
                },
                px(12.0),
            )
            .text_color(Palette::ink_muted),
        );

        let mem_h = ResourcesLayout::section_chart_height(chart_h, mem_open);

        let body = view()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .flex_col()
            .gap_1p5()
            .child(Self::memory_chart(
                ctrl_chart,
                mem_h,
                layout.viewport_w,
                layout.x_footer_h,
            ))
            .child(
                view()
                    .test_id("memory-gauges")
                    .w_full()
                    .flex_shrink_0()
                    .on_layout(ResourcesLayout::measure_height(layout.mem_footer_h))
                    .child(Self::memory_gauges(ctrl_gauge)),
            );

        Controls::collapsible_section(
            "内存和交换空间",
            move || ctrl_open.mem_open.get(),
            move || ctrl_toggle.mem_open.update(|v| *v = !*v),
            Some(layout.mem_header_h),
            summary,
            body,
        )
        .test_id("mem-card")
    }

    fn memory_chart(
        controller: AppController,
        chart_h: Memo<Points>,
        parent_width: Signal<f32>,
        x_footer_h: Signal<f32>,
    ) -> impl IntoElement {
        let chart_open = controller.mem_open;
        let ctrl_int = controller.clone();
        let ctrl_frame = controller.clone();
        let ctrl_tip = controller.clone();
        let ctrl_x = controller;

        RollingChart::render(RollingChartSpec {
            open: chart_open,
            height: chart_h,
            parent_width,
            width_deduction: ResourcesLayout::width_deduction(Self::PERCENT_Y_GUTTER),
            right_gutter: Self::PERCENT_Y_GUTTER,
            accessibility_label: "内存和交换空间占用历史曲线",
            interval_secs: Rc::new(move || ctrl_int.prefs.with(|p| p.resources_interval_secs)),
            frame: Rc::new(move || {
                let (pts, smooth, log_scale) = ctrl_frame
                    .prefs
                    .with(|p| (p.chart_points.max(2), p.smooth_curves, p.memory_logarithmic));
                let compact = chart_h.get().0 < Self::COMPACT_TICKS_THRESHOLD;
                let y_ticks = Self::percent_ticks(log_scale, compact);

                let map_ratio = |pct: f64| {
                    let clamped = pct.clamp(0.0, 100.0);

                    if log_scale {
                        Self::map_log_percent(clamped) / 100.0
                    } else {
                        clamped / 100.0
                    }
                };

                ctrl_frame.resources.with(|snap| {
                    let mem_pts = snap
                        .history
                        .iter()
                        .map(|pt| (pt.seq, map_ratio(pt.mem_percent)))
                        .collect::<Vec<_>>();
                    let swap_pts = snap
                        .history
                        .iter()
                        .map(|pt| (pt.seq, map_ratio(pt.swap_percent)))
                        .collect::<Vec<_>>();

                    RollingChartFrame {
                        latest_seq: snap.latest_seq,
                        total_points: pts,
                        curve: Self::curve_mode(smooth),
                        y_ticks,
                        series: vec![
                            ChartSeries {
                                stroke: Palette::chart_mem(),
                                stroke_width: 2.0,
                                fill: Some(Palette::chart_mem().opacity(0.12)),
                                points: mem_pts,
                            },
                            ChartSeries {
                                stroke: Palette::chart_swap(),
                                stroke_width: 2.0,
                                fill: None,
                                points: swap_pts,
                            },
                        ],
                    }
                })
            }),
            tooltip_text: Rc::new(move |steps_from_right| {
                ctrl_tip.resources.with(|snap| {
                    let pt = steps_from_right
                        .and_then(|k| snap.history.len().checked_sub(1 + k))
                        .and_then(|i| snap.history.get(i));

                    match pt {
                        Some(p) => {
                            format!("内存 {:.1}% · 交换 {:.1}%", p.mem_percent, p.swap_percent)
                        }

                        None => "无采样数据".to_owned(),
                    }
                })
            }),
            x_footer: Self::time_x_footer(ctrl_x, x_footer_h).into_element(),
        })
    }

    fn memory_gauges(controller: AppController) -> impl IntoElement {
        let ctrl_mem = controller.clone();
        let ctrl_swap = controller;

        let mem_donut = Self::mini_donut(
            "内存使用率环形图",
            move || ctrl_mem.resources.with(|r| r.memory.used_percent()),
            Palette::chart_mem,
        );

        let swap_donut = Self::mini_donut(
            "交换空间使用率环形图",
            move || ctrl_swap.resources.with(|r| r.memory.swap_percent()),
            Palette::chart_swap,
        );

        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_8()
            .px_2()
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(mem_donut)
                    .child(
                        view()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                text("内存")
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::ink),
                            )
                            .child(Controls::numeric_text(
                                move || {
                                    let iec = ctrl_mem.prefs.with(|p| p.resources_iec);

                                    ctrl_mem.resources.with(|r| {
                                        format!(
                                            "{} ({:.1}%)，共 {}",
                                            TelemetryFormat::bytes(r.memory.used_bytes, iec),
                                            r.memory.used_percent(),
                                            TelemetryFormat::bytes(r.memory.total_bytes, iec)
                                        )
                                    })
                                },
                                px(12.5),
                            ))
                            .child(
                                Controls::numeric_text(
                                    move || {
                                        let iec = ctrl_mem.prefs.with(|p| p.resources_iec);

                                        ctrl_mem.resources.with(|r| {
                                            let base = format!(
                                                "缓存 {}",
                                                TelemetryFormat::bytes(r.memory.cached_bytes, iec)
                                            );

                                            if let (Some(limit), Some(curr)) = (
                                                r.memory.cgroup_limit_bytes,
                                                r.memory.cgroup_used_bytes,
                                            ) && limit < r.memory.total_bytes
                                            {
                                                format!(
                                                    "{base} · 容器限额 {} / 当前 {}",
                                                    TelemetryFormat::bytes(limit, iec),
                                                    TelemetryFormat::bytes(curr, iec)
                                                )
                                            } else {
                                                base
                                            }
                                        })
                                    },
                                    px(12.0),
                                )
                                .text_color(Palette::ink_muted),
                            ),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(swap_donut)
                    .child(
                        view()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                text("交换空间")
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::ink),
                            )
                            .child(Controls::numeric_text(
                                move || {
                                    let iec = ctrl_swap.prefs.with(|p| p.resources_iec);

                                    ctrl_swap.resources.with(|r| {
                                        format!(
                                            "{} ({:.1}%)，共 {}",
                                            TelemetryFormat::bytes(r.memory.swap_used_bytes, iec),
                                            r.memory.swap_percent(),
                                            TelemetryFormat::bytes(r.memory.swap_total_bytes, iec)
                                        )
                                    })
                                },
                                px(12.5),
                            )),
                    ),
            )
    }

    fn mini_donut(
        label: &'static str,
        percent_fn: impl Fn() -> f64 + Copy + 'static,
        accent: fn() -> AdaptiveColor,
    ) -> impl IntoElement {
        let rows = computed(move || {
            let used = percent_fn().clamp(0.5, 100.0);
            let free = (100.0 - used).max(0.01);

            Rows::from_columns(2, [("val".into(), vec![used, free])])
        });

        let color_scale = computed(move || {
            let active = color(accent());
            let track = color(Palette::bar_track());

            Some(ColorScale::from(OrdinalScale::new(
                ["used", "free"],
                [active, track],
            )))
        });

        plot()
            .data(rows)
            .color_scale(color_scale)
            .motion(MotionTokens::gauge_plot())
            .appear_generation(AppearKey::from(label))
            .interactive(false)
            .accessibility_label(label)
            .size(px(46.0))
            .child(
                pie()
                    .value(RowAccessor::key("val"))
                    .color(RowText::from_fn(|i| {
                        if i == 0 { "used".into() } else { "free".into() }
                    }))
                    .inner_radius(relative(0.54))
                    .outer_radius(relative(0.96))
                    .pad_angle(Radians(0.03))
                    .corner_radius(px(2.0)),
            )
    }

    fn network_section(
        controller: AppController,
        layout: ResourcesLayout,
        chart_h: Memo<Points>,
    ) -> impl IntoElement {
        let net_open = controller.net_open;
        let ctrl_open = controller.clone();
        let ctrl_toggle = controller.clone();
        let ctrl_summary = controller.clone();
        let ctrl_chart = controller.clone();
        let ctrl_footer = controller;

        let summary = view().flex_row().items_center().gap_3().child(
            Controls::numeric_text(
                move || {
                    let (iec, bits) = ctrl_summary
                        .prefs
                        .with(|p| (p.resources_iec, p.network_in_bits));

                    ctrl_summary.resources.with(|r| {
                        format!(
                            "↓ {}  ↑ {}",
                            TelemetryFormat::rate(r.net_rx_rate, iec, bits),
                            TelemetryFormat::rate(r.net_tx_rate, iec, bits)
                        )
                    })
                },
                px(12.0),
            )
            .text_color(Palette::ink_muted),
        );

        let net_h = ResourcesLayout::section_chart_height(chart_h, net_open);

        let body = view()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .flex_col()
            .gap_1p5()
            .child(Self::network_chart(
                ctrl_chart,
                net_h,
                layout.viewport_w,
                layout.x_footer_h,
            ))
            .child(
                view()
                    .test_id("network-footer")
                    .w_full()
                    .flex_shrink_0()
                    .on_layout(ResourcesLayout::measure_height(layout.net_footer_h))
                    .child(Self::network_footer(ctrl_footer)),
            );

        Controls::collapsible_section(
            "网络",
            move || ctrl_open.net_open.get(),
            move || ctrl_toggle.net_open.update(|v| *v = !*v),
            Some(layout.net_header_h),
            summary,
            body,
        )
        .test_id("net-card")
    }

    fn network_chart(
        controller: AppController,
        chart_h: Memo<Points>,
        parent_width: Signal<f32>,
        x_footer_h: Signal<f32>,
    ) -> impl IntoElement {
        let chart_open = controller.net_open;
        let ctrl_int = controller.clone();
        let ctrl_frame = controller.clone();
        let ctrl_tip = controller.clone();
        let ctrl_x = controller;

        RollingChart::render(RollingChartSpec {
            open: chart_open,
            height: chart_h,
            parent_width,
            width_deduction: ResourcesLayout::width_deduction(Self::RATE_Y_GUTTER),
            right_gutter: Self::RATE_Y_GUTTER,
            accessibility_label: "网络收发速率历史曲线",
            interval_secs: Rc::new(move || ctrl_int.prefs.with(|p| p.resources_interval_secs)),
            frame: Rc::new(move || {
                let (pts, smooth, iec, bits) = ctrl_frame.prefs.with(|p| {
                    (
                        p.chart_points.max(2),
                        p.smooth_curves,
                        p.resources_iec,
                        p.network_in_bits,
                    )
                });
                let steps = if chart_h.get().0 < Self::COMPACT_TICKS_THRESHOLD {
                    2
                } else {
                    4
                };

                ctrl_frame.resources.with(|snap| {
                    let peak = snap
                        .history
                        .iter()
                        .flat_map(|p| [p.net_rx_bytes_per_sec, p.net_tx_bytes_per_sec])
                        .fold(1024.0_f64, f64::max);
                    let y_max = (peak * 1.15).max(1024.0);

                    let y_ticks = (0..=steps)
                        .map(|i| {
                            let ratio = i as f64 / steps as f64;

                            ChartYTick {
                                ratio,
                                label: SharedString::from(TelemetryFormat::rate(
                                    y_max * ratio,
                                    iec,
                                    bits,
                                )),
                            }
                        })
                        .collect();

                    let rx_pts = snap
                        .history
                        .iter()
                        .map(|pt| (pt.seq, (pt.net_rx_bytes_per_sec.max(0.0) / y_max).min(1.0)))
                        .collect::<Vec<_>>();
                    let tx_pts = snap
                        .history
                        .iter()
                        .map(|pt| (pt.seq, (pt.net_tx_bytes_per_sec.max(0.0) / y_max).min(1.0)))
                        .collect::<Vec<_>>();

                    RollingChartFrame {
                        latest_seq: snap.latest_seq,
                        total_points: pts,
                        curve: Self::curve_mode(smooth),
                        y_ticks,
                        series: vec![
                            ChartSeries {
                                stroke: Palette::chart_net_rx(),
                                stroke_width: 2.0,
                                fill: Some(Palette::chart_net_rx().opacity(0.12)),
                                points: rx_pts,
                            },
                            ChartSeries {
                                stroke: Palette::chart_net_tx(),
                                stroke_width: 2.0,
                                fill: None,
                                points: tx_pts,
                            },
                        ],
                    }
                })
            }),
            tooltip_text: Rc::new(move |steps_from_right| {
                let (iec, bits) = ctrl_tip
                    .prefs
                    .with(|p| (p.resources_iec, p.network_in_bits));

                ctrl_tip.resources.with(|snap| {
                    let pt = steps_from_right
                        .and_then(|k| snap.history.len().checked_sub(1 + k))
                        .and_then(|i| snap.history.get(i));

                    match pt {
                        Some(p) => format!(
                            "接收 {} · 发送 {}",
                            TelemetryFormat::rate(p.net_rx_bytes_per_sec, iec, bits),
                            TelemetryFormat::rate(p.net_tx_bytes_per_sec, iec, bits)
                        ),

                        None => "无采样数据".to_owned(),
                    }
                })
            }),
            x_footer: Self::time_x_footer(ctrl_x, x_footer_h).into_element(),
        })
    }

    fn network_footer(controller: AppController) -> impl IntoElement {
        let ctrl_rx = controller.clone();
        let ctrl_tx = controller;

        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_8()
            .px_2()
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        view()
                            .size(px(34.0))
                            .rounded_full()
                            .bg(move || Palette::chart_net_rx().opacity(0.14))
                            .items_center()
                            .justify_center()
                            .child(IconKind::ArrowDown.render(px(18.0), Palette::chart_net_rx)),
                    )
                    .child(
                        view()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text("正在接收")
                                            .text_size(px(12.5))
                                            .text_color(Palette::ink_muted),
                                    )
                                    .child(Controls::numeric_text(
                                        move || {
                                            let (iec, bits) = ctrl_rx
                                                .prefs
                                                .with(|p| (p.resources_iec, p.network_in_bits));

                                            ctrl_rx.resources.with(|r| {
                                                TelemetryFormat::rate(r.net_rx_rate, iec, bits)
                                            })
                                        },
                                        px(12.5),
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text("总计已接收")
                                            .text_size(px(12.0))
                                            .text_color(Palette::ink_muted),
                                    )
                                    .child(Controls::numeric_text(
                                        move || {
                                            let iec = ctrl_rx.prefs.with(|p| p.resources_iec);

                                            ctrl_rx.resources.with(|r| {
                                                TelemetryFormat::bytes(r.net_rx_total, iec)
                                            })
                                        },
                                        px(12.0),
                                    )),
                            ),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        view()
                            .size(px(34.0))
                            .rounded_full()
                            .bg(move || Palette::chart_net_tx().opacity(0.14))
                            .items_center()
                            .justify_center()
                            .child(IconKind::ArrowUp.render(px(18.0), Palette::chart_net_tx)),
                    )
                    .child(
                        view()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text("正在发送")
                                            .text_size(px(12.5))
                                            .text_color(Palette::ink_muted),
                                    )
                                    .child(Controls::numeric_text(
                                        move || {
                                            let (iec, bits) = ctrl_tx
                                                .prefs
                                                .with(|p| (p.resources_iec, p.network_in_bits));

                                            ctrl_tx.resources.with(|r| {
                                                TelemetryFormat::rate(r.net_tx_rate, iec, bits)
                                            })
                                        },
                                        px(12.5),
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text("总计已发送")
                                            .text_size(px(12.0))
                                            .text_color(Palette::ink_muted),
                                    )
                                    .child(Controls::numeric_text(
                                        move || {
                                            let iec = ctrl_tx.prefs.with(|p| p.resources_iec);

                                            ctrl_tx.resources.with(|r| {
                                                TelemetryFormat::bytes(r.net_tx_total, iec)
                                            })
                                        },
                                        px(12.0),
                                    )),
                            ),
                    ),
            )
    }

    fn disk_section(
        controller: AppController,
        layout: ResourcesLayout,
        chart_h: Memo<Points>,
    ) -> impl IntoElement {
        let disk_open = controller.disk_open;
        let ctrl_open = controller.clone();
        let ctrl_toggle = controller.clone();
        let ctrl_summary = controller.clone();
        let ctrl_int = controller.clone();
        let ctrl_frame = controller.clone();
        let ctrl_tip = controller.clone();
        let ctrl_foot = controller.clone();
        let ctrl_x = controller;

        let summary = view().flex_row().items_center().gap_3().child(
            Controls::numeric_text(
                move || {
                    let iec = ctrl_summary.prefs.with(|p| p.resources_iec);

                    ctrl_summary.resources.with(|r| {
                        format!(
                            "读 {}  写 {}",
                            TelemetryFormat::rate(r.disk_read_rate, iec, false),
                            TelemetryFormat::rate(r.disk_write_rate, iec, false)
                        )
                    })
                },
                px(12.0),
            )
            .text_color(Palette::ink_muted),
        );

        let disk_h = ResourcesLayout::section_chart_height(chart_h, disk_open);

        let chart = RollingChart::render(RollingChartSpec {
            open: disk_open,
            height: disk_h,
            parent_width: layout.viewport_w,
            width_deduction: ResourcesLayout::width_deduction(Self::RATE_Y_GUTTER),
            right_gutter: Self::RATE_Y_GUTTER,
            accessibility_label: "磁盘读写速率历史曲线",
            interval_secs: Rc::new(move || ctrl_int.prefs.with(|p| p.resources_interval_secs)),
            frame: Rc::new(move || {
                let (pts, smooth, iec) = ctrl_frame
                    .prefs
                    .with(|p| (p.chart_points.max(2), p.smooth_curves, p.resources_iec));
                let steps = if disk_h.get().0 < Self::COMPACT_TICKS_THRESHOLD {
                    2
                } else {
                    4
                };

                ctrl_frame.resources.with(|snap| {
                    let peak = snap
                        .history
                        .iter()
                        .flat_map(|p| [p.disk_read_bytes_per_sec, p.disk_write_bytes_per_sec])
                        .fold(1024.0_f64, f64::max);
                    let y_max = (peak * 1.15).max(1024.0);

                    let y_ticks = (0..=steps)
                        .map(|i| {
                            let ratio = i as f64 / steps as f64;

                            ChartYTick {
                                ratio,
                                label: SharedString::from(TelemetryFormat::rate(
                                    y_max * ratio,
                                    iec,
                                    false,
                                )),
                            }
                        })
                        .collect();

                    let rd_pts = snap
                        .history
                        .iter()
                        .map(|pt| {
                            (
                                pt.seq,
                                (pt.disk_read_bytes_per_sec.max(0.0) / y_max).min(1.0),
                            )
                        })
                        .collect::<Vec<_>>();
                    let wr_pts = snap
                        .history
                        .iter()
                        .map(|pt| {
                            (
                                pt.seq,
                                (pt.disk_write_bytes_per_sec.max(0.0) / y_max).min(1.0),
                            )
                        })
                        .collect::<Vec<_>>();

                    RollingChartFrame {
                        latest_seq: snap.latest_seq,
                        total_points: pts,
                        curve: Self::curve_mode(smooth),
                        y_ticks,
                        series: vec![
                            ChartSeries {
                                stroke: Palette::chart_disk_read(),
                                stroke_width: 2.0,
                                fill: None,
                                points: rd_pts,
                            },
                            ChartSeries {
                                stroke: Palette::chart_disk_write(),
                                stroke_width: 2.0,
                                fill: None,
                                points: wr_pts,
                            },
                        ],
                    }
                })
            }),
            tooltip_text: Rc::new(move |steps_from_right| {
                let iec = ctrl_tip.prefs.with(|p| p.resources_iec);

                ctrl_tip.resources.with(|snap| {
                    let pt = steps_from_right
                        .and_then(|k| snap.history.len().checked_sub(1 + k))
                        .and_then(|i| snap.history.get(i));

                    match pt {
                        Some(p) => format!(
                            "读取 {} · 写入 {}",
                            TelemetryFormat::rate(p.disk_read_bytes_per_sec, iec, false),
                            TelemetryFormat::rate(p.disk_write_bytes_per_sec, iec, false)
                        ),

                        None => "无采样数据".to_owned(),
                    }
                })
            }),
            x_footer: Self::time_x_footer(ctrl_x, layout.x_footer_h).into_element(),
        });

        let body = view()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .flex_col()
            .gap_1p5()
            .child(chart)
            .child(
                view()
                    .test_id("disk-footer")
                    .flex_shrink_0()
                    .flex_row()
                    .items_center()
                    .gap_8()
                    .px_2()
                    .on_layout(ResourcesLayout::measure_height(layout.disk_footer_h))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(Controls::legend_swatch(
                                LegendSize::Sm,
                                Palette::chart_disk_read,
                            ))
                            .child(Controls::numeric_text(
                                move || {
                                    let iec = ctrl_foot.prefs.with(|p| p.resources_iec);

                                    ctrl_foot.resources.with(|r| {
                                        format!(
                                            "读取 {}（累计 {}）",
                                            TelemetryFormat::rate(r.disk_read_rate, iec, false),
                                            TelemetryFormat::bytes(r.disk_read_total, iec)
                                        )
                                    })
                                },
                                px(12.0),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(Controls::legend_swatch(
                                LegendSize::Sm,
                                Palette::chart_disk_write,
                            ))
                            .child(Controls::numeric_text(
                                move || {
                                    let iec = ctrl_foot.prefs.with(|p| p.resources_iec);

                                    ctrl_foot.resources.with(|r| {
                                        format!(
                                            "写入 {}（累计 {}）",
                                            TelemetryFormat::rate(r.disk_write_rate, iec, false),
                                            TelemetryFormat::bytes(r.disk_write_total, iec)
                                        )
                                    })
                                },
                                px(12.0),
                            )),
                    ),
            );

        Controls::collapsible_section(
            "磁盘",
            move || ctrl_open.disk_open.get(),
            move || ctrl_toggle.disk_open.update(|v| *v = !*v),
            Some(layout.disk_header_h),
            summary,
            body,
        )
        .test_id("disk-card")
    }

    fn time_x_footer(controller: AppController, x_footer_h: Signal<f32>) -> impl IntoElement {
        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .pt_0p5()
            .on_layout(ResourcesLayout::measure_height(x_footer_h))
            .children((0..6).map(move |i| {
                let c = controller.clone();

                text(move || {
                    let (pts, interval) = c
                        .prefs
                        .with(|p| (p.chart_points.max(2), p.resources_interval_secs));
                    let total_secs = (pts - 1) as f64 * interval;
                    let remaining_secs = (total_secs * (1.0 - i as f64 / 5.0)).round() as u32;

                    Self::format_relative_seconds(remaining_secs)
                })
                .whitespace_nowrap()
                .text_size(px(10.5))
                .text_color(Palette::ink_muted)
            }))
    }

    fn percent_ticks(log_scale: bool, compact: bool) -> Vec<ChartYTick> {
        if log_scale {
            let ticks = if compact {
                Self::LOG_PERCENT_TICKS_COMPACT.as_slice()
            } else {
                Self::LOG_PERCENT_TICKS.as_slice()
            };

            ticks
                .iter()
                .map(|&pct| ChartYTick {
                    ratio: Self::map_log_percent(pct) / 100.0,
                    label: SharedString::from(format!("{} %", pct as i32)),
                })
                .collect()
        } else {
            let ticks = if compact {
                Self::LINEAR_PERCENT_TICKS_COMPACT.as_slice()
            } else {
                Self::LINEAR_PERCENT_TICKS.as_slice()
            };

            ticks
                .iter()
                .map(|&pct| ChartYTick {
                    ratio: pct / 100.0,
                    label: SharedString::from(format!("{} %", pct as i32)),
                })
                .collect()
        }
    }

    fn curve_mode(smooth: bool) -> ChartCurveMode {
        if smooth {
            ChartCurveMode::Natural
        } else {
            ChartCurveMode::Linear
        }
    }

    fn map_log_percent(pct: f64) -> f64 {
        let clamped = pct.clamp(0.0, 100.0);

        ((1.0 + clamped).ln() / (101.0_f64).ln()) * 100.0
    }

    fn format_relative_seconds(secs: u32) -> String {
        if secs == 0 {
            "现在".to_owned()
        } else if secs.is_multiple_of(60) {
            format!("{} 分", secs / 60)
        } else if secs >= 60 {
            format!("{}分{}秒", secs / 60, secs % 60)
        } else {
            format!("{secs} 秒")
        }
    }
}
