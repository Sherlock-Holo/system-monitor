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
use nsh_core::element::desktop;
use nsh_core::element::{RowAccessor, RowText, Rows};
use nsh_core::geometry::Radians;
use nsh_core::prelude::*;

use super::controls::{Controls, LegendSize};
use super::icons::IconKind;
use super::metrics;
use super::motion::MotionTokens;
use super::palette::Palette;
use super::rolling_chart::{
    ChartCurveMode, ChartSeries, ChartYTick, RollingChart, RollingChartFrame, RollingChartSpec,
};
use crate::Manifest;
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
    /// **不变量**：预置值必须落在实测值 ±[`metrics::LINE_HEIGHT_DEADBAND_PT`] 之内。
    fn new(cores: usize, viewport_w: f32) -> Self {
        Self {
            // 预置各分组头部/页脚高度：这些值只用于首帧估算，避免首帧先按 0 排版再跳一次。
            //
            // 除 CPU 图例页脚外，其余页脚高度与数据无关；CPU 图例行数随核数与首帧宽度变
            //（图例为 `flex_wrap` 的定宽项），所以它的预置值由
            // [`ResourcesView::cpu_legend_footer_height`] 派生而不是常量。
            //
            // 首帧之后出现的偏差（例如用户把窗口拖窄导致图例多排一行）是**真实布局变化**，
            // 由 `on_layout` 正常写入，不属于预置值要吸收的量化噪声。
            //
            // 首帧偏差的实测代价：`chart_height()` 的 `fixed_h` 变 → 四张图高度全变 →
            // 首帧内多一轮四图布局 + 光栅化（实测画布挂载数不增加，NSH 在首帧呈现前吸收）。
            //
            // 改动 `collapsible_section` 的内边距/字号、或任一页脚的内容行高时，必须同步这些常量。
            viewport_w: signal(0.0),
            viewport_h: signal(0.0),
            cpu_header_h: signal(ResourcesView::PRESET_HEADER_H),
            mem_header_h: signal(ResourcesView::PRESET_HEADER_H),
            net_header_h: signal(ResourcesView::PRESET_HEADER_H),
            disk_header_h: signal(ResourcesView::PRESET_HEADER_H),
            cpu_footer_h: signal(ResourcesView::cpu_legend_footer_height(cores, viewport_w)),
            mem_footer_h: signal(ResourcesView::PRESET_MEM_FOOTER_H),
            net_footer_h: signal(ResourcesView::PRESET_NET_FOOTER_H),
            disk_footer_h: signal(ResourcesView::PRESET_DISK_FOOTER_H),
            x_footer_h: signal(ResourcesView::PRESET_X_FOOTER_H),
        }
    }

    /// 记录文本行高派生的实测高度：口径见 [`metrics::line_height_changed`]。
    fn measure_height(target: Signal<f32>) -> impl Fn(&Bounds<Points>) + 'static {
        move |b: &Bounds<Points>| {
            let next = b.size.height.0.max(0.0);

            if metrics::line_height_changed(target.get_untracked(), next) {
                target.set(next);
            }
        }
    }

    /// 记录连续几何量（视口宽高）：口径见 [`metrics::extent_changed`]。
    fn measure_size(w: Signal<f32>, h: Signal<f32>) -> impl Fn(&Bounds<Points>) + 'static {
        move |b: &Bounds<Points>| {
            let (next_w, next_h) = (b.size.width.0.max(0.0), b.size.height.0.max(0.0));

            if metrics::extent_changed(w.get_untracked(), next_w) {
                w.set(next_w);
            }

            if metrics::extent_changed(h.get_untracked(), next_h) {
                h.set(next_h);
            }
        }
    }

    fn measure_viewport(&self) -> impl Fn(&Bounds<Points>) + 'static {
        Self::measure_size(self.viewport_w, self.viewport_h)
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

    /// 折叠卡标题栏的预置高度（首帧估算用，见 [`ResourcesLayout::new`] 的不变量）。
    pub const PRESET_HEADER_H: f32 = Controls::COLLAPSIBLE_HEADER_HEIGHT;
    /// CPU 图例每项宽度（与 `cpu_legend` 的 `.w(px(130.0))` 一致）。
    const LEGEND_ITEM_W: f32 = 130.0;
    /// CPU 图例项间水平间距（`gap_x_1p5`）。
    const LEGEND_COL_GAP: f32 = 6.0;
    /// CPU 图例单行高度（12pt 文本 + `py_0p5`，0.9 下实测 18pt）。
    const LEGEND_ROW_H: f32 = 18.0;
    /// CPU 图例行间距的额外量：行高 18pt 之外，`gap_y_0p5` 的 2pt 与行内上下内边距的
    /// 0.5pt 余量（实测整距 20.5pt）。这个 0.5 没有解析来源，是从实测反推的：
    /// 改动图例项的 `py_0p5`/行高/`gap_y` 之后必须重测下面
    /// [`ResourcesView::cpu_legend_footer_height`] 的实测表。
    const LEGEND_ROW_GAP: f32 = 2.5;
    /// CPU 图例可用宽度 = 视口宽 − 卡片内容区两侧占宽（实测 52pt）。
    ///
    /// 构成可逐项复核（`legend_w = 1668 = 1720 − 52`）：
    /// 窗口壳边框 1×2 + 页面 `px_3` 12×2 + 卡片边框 1×2 + 卡片内容 `px_3` 12×2
    /// = 2 + 24 + 2 + 24 = 52pt。
    ///
    /// 开头那 2pt 只在 **Linux 且普通窗口**下存在：`shell.rs` 里 Linux 专用的
    /// `linux-window-chrome` 边框按 `state.mode == Normal` 在 1pt / 0pt 之间切
    ///（非 Linux 平台没有这层边框，最大化/全屏时也是 0）。预置值只服务首帧与重挂载，
    /// 那时窗口必然是窗口化且非最大化，所以这里按 2pt 取值；若将来把这个常量用到
    /// 别的形态（全屏、其它平台），该 2pt 必须按 0 计。
    const LEGEND_CHROME_W: f32 = 52.0;
    /// 内存卡页脚（两个环形仪表盘）的预置高度。
    pub const PRESET_MEM_FOOTER_H: f32 = 49.0;
    /// 网络卡页脚（两行速率 + 累计）的预置高度。
    pub const PRESET_NET_FOOTER_H: f32 = 34.0;
    /// 磁盘卡页脚（单行读写汇总）的预置高度。
    pub const PRESET_DISK_FOOTER_H: f32 = 14.0;
    /// x 轴刻度行的预置高度。
    pub const PRESET_X_FOOTER_H: f32 = 15.0;

    /// 预置宽度：优先取**当前窗口内容宽**，取不到（应用第一次挂载，环境里还没有
    /// `window_state`）再回退到 manifest 默认宽并按主显示器可用宽夹小。
    ///
    /// 两条路径都需要，因为资源页会被重挂载：`AppShell::main_body` 用 `each` 按 tab 做 key，
    /// 切到别的 tab 再切回来就是**新建**一份 `ResourcesLayout`，预置值会重新算一遍。
    /// 那时窗口可能早已被拖窄，若仍按 manifest 宽算，预置值必然偏离实测（840pt 下 24 核：
    /// 预置 39pt vs 实测 100pt）。`window_state().content_bounds` 是当前窗口的内容区，
    /// 重挂载时已经是实际值（实测：首次挂载读到 `None`，窗口拖窄后重挂载读到 `840`）。
    ///
    /// 首次挂载时改用 manifest 默认宽，并按主显示器可用宽夹小：真实 GPUI 窗口按
    /// `nsh.json` 的 `defaultSize` 居中开窗，`Bounds::centered` 取 `size.min(visible_bounds)`，
    /// 小屏首帧实宽是显示器宽而不是 1720；`displays()` 若尚未上报则退回 manifest 宽，
    /// 该情形由 `on_layout` 正常写入。不能用渲染期的 `window()`：headless 首帧按 manifest
    /// 的默认窗口宽排版，而 `window()` 已返回 `EngineConfig::viewport`，两者可能不同
    ///（实测 840 vs 1720），会在小窗首帧算出偏大的预置值。
    fn preset_viewport_width() -> f32 {
        let window_w =
            untracked(|| desktop::window_state().map(|state| state.content_bounds.size.width.0));
        let display_w = untracked(|| {
            let displays = desktop::displays();

            displays
                .iter()
                .find(|d| d.primary)
                .or_else(|| displays.first())
                .map(|d| d.visible_bounds.size.width.0)
        });

        Self::preset_width(window_w, Manifest::window_size().0 as f32, display_w)
    }

    /// 预置宽度的取值顺序（纯函数，便于单测）：
    /// 1. 当前窗口内容宽（重挂载时已是被拖窄后的实际值）；
    /// 2. 否则 manifest 默认宽按主显示器可用宽夹小；
    /// 3. 显示器未知或上报宽度不为正（`0`、负值：平台还没量出来）时用 manifest 宽。
    ///
    /// 第 1 支**刻意不夹显示器**：窗口宽本身就是实际布局宽（真实 GPUI 的窗口由
    /// `Bounds::centered` 夹在屏内），再夹一层只会把「用户把窗口拖到跨屏」这类真实
    /// 布局读窄。第 2 支要夹，是因为那里用的是 manifest 的期望宽、还没有真实窗口。
    fn preset_width(window_w: Option<f32>, manifest_w: f32, display_w: Option<f32>) -> f32 {
        if let Some(w) = window_w.filter(|w| *w > 0.0) {
            return w;
        }

        display_w
            .filter(|w| *w > 0.0)
            .map_or(manifest_w, |w| manifest_w.min(w))
    }

    /// CPU 卡页脚的预置高度：**随核数与预置视口宽派生**，不是一个常量。
    ///
    /// 图例是 `flex_wrap` 的定宽项（每项 130pt + 6pt 间距），行数 = ⌈核数 / 每行个数⌉，
    /// 而每行个数由可用宽度决定。宽度输入取 [`Self::preset_viewport_width`]：
    /// 已挂载过就取当前窗口内容宽；首次挂载取 manifest 默认宽（并按显示器夹小）；
    /// 用户之后拖窄窗口属于**真实布局变化**，由 `on_layout` 写入。
    ///
    /// 默认窗口宽（1720pt）实测（`legend_h`）：
    ///
    /// | 核数 | 行数 | 实测 |
    /// |---|---|---|
    /// | 1–12 | 1 | 18 |
    /// | 13–24 | 2 | 39 |
    /// | 25–36 | 3 | 59 |
    /// | 37–48 | 4 | 79 |
    /// | 49–60 | 5 | 100 |
    /// | 61–72 | 6 | 120 |
    ///
    /// 宽度变化实测（24 核）：1720 → 39（2 行）、1366 → 59（3 行）、1120 → 79（4 行，公式 79.5）、
    /// 840 → 100（5 行）。公式复现上表，误差 ≤ 0.5pt（落在
    /// [`metrics::LINE_HEIGHT_DEADBAND_PT`] 内），边界值由
    /// `tests::legend_footer_height_follows_the_wrapped_row_count` 与
    /// `tests::legend_footer_height_follows_the_preset_viewport_width` 钉住。
    pub fn cpu_legend_footer_height(cores: usize, viewport_w: f32) -> f32 {
        let avail = (viewport_w - Self::LEGEND_CHROME_W).max(Self::LEGEND_ITEM_W);
        let per_row = (((avail + Self::LEGEND_COL_GAP)
            / (Self::LEGEND_ITEM_W + Self::LEGEND_COL_GAP))
            .floor() as usize)
            .max(1);
        let rows = cores.max(1).div_ceil(per_row);

        Self::LEGEND_ROW_H
            + rows.saturating_sub(1) as f32 * (Self::LEGEND_ROW_H + Self::LEGEND_ROW_GAP)
    }

    pub fn render(controller: AppController) -> impl IntoElement {
        // 预置值由核数（图例行数）与预置视口宽共同派生：
        // 核数在 `new_live()` 里同步读 `/proc/stat` 置入初始快照，不依赖异步采样；
        // 宽度取当前窗口内容宽（重挂载时已是被拖窄后的实际值），首次挂载回退 manifest 宽。
        // 之后同一份布局对象的窗口尺寸变化是真实布局变化，由 `on_layout` 写入，不参与预置。
        let cores = untracked(|| controller.resources.with(|r| r.core_count));
        let viewport_w = Self::preset_viewport_width();
        let layout = ResourcesLayout::new(cores, viewport_w);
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
            .test_id("x-axis-footer")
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 实测值（默认窗口宽 1720pt 下 `cpu-legend` 的布局高），见
    /// [`ResourcesView::cpu_legend_footer_height`] 的表格。
    #[test]
    fn legend_footer_height_follows_the_wrapped_row_count() {
        for (cores, measured) in [
            (1, 18.0),
            (12, 18.0),
            (13, 39.0),
            (24, 39.0),
            (36, 59.0),
            (48, 79.0),
            (60, 100.0),
            (72, 120.0),
        ] {
            let preset = ResourcesView::cpu_legend_footer_height(cores, 1720.0);

            assert!(
                (preset - measured).abs() <= metrics::LINE_HEIGHT_DEADBAND_PT,
                "{cores} cores: preset {preset}pt must stay within {}pt of the measured {measured}pt",
                metrics::LINE_HEIGHT_DEADBAND_PT
            );
        }
    }

    /// 实测值：24 核在 1720 / 1366 / 1120 / 840 宽下的图例布局高。
    /// 1366 是真实小屏被 `centered` 夹小后的首帧宽；1120/840 是用户拖窄（或重挂载时窗口已窄）的宽度。
    #[test]
    fn legend_footer_height_follows_the_preset_viewport_width() {
        for (width, measured) in [
            (1720.0, 39.0),
            (1366.0, 59.0),
            (1120.0, 79.0),
            (840.0, 100.0),
        ] {
            let preset = ResourcesView::cpu_legend_footer_height(24, width);

            assert!(
                (preset - measured).abs() <= metrics::LINE_HEIGHT_DEADBAND_PT,
                "24 cores @ {width}pt: preset {preset}pt must stay within {}pt of the measured {measured}pt",
                metrics::LINE_HEIGHT_DEADBAND_PT
            );
        }
    }

    /// 预置宽度的取值顺序：当前窗口内容宽优先；其次 manifest 宽按显示器夹小；显示器未知或
    /// 宽度不为正时按 manifest 宽。资源页每次 tab 切换都会重挂载，这条顺序保证重挂载时
    /// 用的是已经拖窄过的窗口宽，而不是 manifest 的默认宽。
    #[test]
    fn preset_width_prefers_the_window_over_the_manifest() {
        let manifest = Manifest::window_size().0 as f32;

        // 重挂载：窗口已被拖窄到 840，显示器仍是 1920 —— 取窗口宽，不夹显示器、不回 manifest。
        assert_eq!(
            ResourcesView::preset_width(Some(840.0), manifest, Some(1920.0)),
            840.0
        );
        // 首次挂载：窗口模型还没上报内容宽，退到「manifest 按显示器夹小」。
        assert_eq!(
            ResourcesView::preset_width(None, manifest, Some(1366.0)),
            1366.0
        );
        assert_eq!(
            ResourcesView::preset_width(None, manifest, Some(1920.0)),
            manifest
        );
        // 显示器也没上报：manifest 宽。
        assert_eq!(ResourcesView::preset_width(None, manifest, None), manifest);
        // 上报的窗口宽 / 显示器宽不为正（平台还没量出来）：各自都不能被采用。
        assert_eq!(
            ResourcesView::preset_width(Some(0.0), manifest, Some(1920.0)),
            manifest
        );
        assert_eq!(
            ResourcesView::preset_width(Some(-1.0), manifest, Some(1920.0)),
            manifest
        );
        assert_eq!(
            ResourcesView::preset_width(None, manifest, Some(0.0)),
            manifest
        );
    }

    #[test]
    fn legend_footer_height_never_shrinks_below_one_row() {
        assert_eq!(
            ResourcesView::cpu_legend_footer_height(0, 1720.0),
            ResourcesView::LEGEND_ROW_H
        );
        assert_eq!(
            ResourcesView::cpu_legend_footer_height(0, 840.0),
            ResourcesView::LEGEND_ROW_H
        );
    }
}
