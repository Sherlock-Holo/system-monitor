//! 高性能单画布实时滚动时序图表组件（基于视图级 GPU 平移实现 60/120 FPS 匀速滚动，零逐帧光栅化）。

use std::rc::Rc;

use nsh_core::prelude::*;

use super::controls::Controls;
use super::motion::MotionTokens;
use super::palette::Palette;

const PLOT_PAD_Y: f32 = 8.0;
const CANVAS_BLEED_X: f32 = 4.0;

/// 曲线连接模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartCurveMode {
    Natural,
    Linear,
}

/// 单条时序曲线绘制规格。
#[derive(Clone, PartialEq)]
pub struct ChartSeries {
    pub stroke: AdaptiveColor,
    pub stroke_width: f32,
    pub fill: Option<AdaptiveColor>,
    pub points: Vec<(u64, f64)>,
}

/// 右侧 Y 轴刻度标签定义。
#[derive(Debug, Clone, PartialEq)]
pub struct ChartYTick {
    pub ratio: f64,
    pub label: SharedString,
}

/// 滚动时序图某一帧的全部渲染数据（随采样秒级刷新）。
#[derive(Clone, PartialEq)]
pub struct RollingChartFrame {
    pub latest_seq: u64,
    pub total_points: usize,
    pub curve: ChartCurveMode,
    pub y_ticks: Vec<ChartYTick>,
    pub series: Vec<ChartSeries>,
}

/// 滚动图表输入配置。
pub struct RollingChartSpec {
    pub height: Points,
    pub right_gutter: Points,
    pub accessibility_label: &'static str,
    pub interval_secs: Rc<dyn Fn() -> f64>,
    pub frame: Rc<dyn Fn() -> RollingChartFrame>,
    pub tooltip_text: Rc<dyn Fn(Option<usize>) -> String>,
    pub x_footer: AnyElement,
}

/// 高性能单画布 GPU 视图平移滚动时序图。
pub struct RollingChart;

impl RollingChart {
    pub fn render(spec: RollingChartSpec) -> impl IntoElement {
        let viewport_w = signal(0.0_f32);
        let hovered_x = signal(None::<f32>);
        let tip_w = signal(0.0_f32);
        let slide_x = animated_value(0.0);
        let last_seq = stored(None::<u64>);

        let frame_sig = computed({
            let frame_fn = spec.frame.clone();

            move || (frame_fn)()
        });

        let seq_sig = computed(move || frame_sig.with(|f| f.latest_seq));
        let pts_sig = computed(move || frame_sig.with(|f| f.total_points.max(2)));
        let interval_fn = spec.interval_secs.clone();

        effect(move || {
            let seq = seq_sig.get();
            let pts = pts_sig.get();
            let w = viewport_w.get();
            let reduced = reduce_motion();
            let prev_seq = last_seq.get();

            if w <= 0.0 || seq == 0 || reduced {
                last_seq.replace(Some(seq));
                slide_x.set(0.0);
                return;
            }

            let step_px = w / (pts - 1) as f32;

            if prev_seq != Some(seq) {
                last_seq.replace(Some(seq));

                // 仅在触发新滚动时非追踪读取间隔，避免无关偏好项变更误触发重算。
                let interval = untracked(|| (interval_fn)());

                if let Some(timing) = MotionTokens::scroll_timing_ms(interval) {
                    slide_x.set(0.0);
                    drop(slide_x.timing_with(-step_px, timing));
                } else {
                    slide_x.set(0.0);
                }
            } else {
                // 视口宽度或图表点数变化时同步对齐静止偏移，使最新数据点始终紧贴右缘。
                slide_x.set(-step_px);
            }
        });

        let frame_for_canvas = frame_sig;
        let height_f32 = spec.height.0;

        // 以 `latest_seq` 为 key 同步替换单个合并画布：
        // 1) 每秒仅光栅化 1 次、每次仅 1 张画布；
        // 2) 在平移周期的 60/120 帧内 `Drawing` 完全静止，100% 命中 GPUI 瓦片缓存（零 CPU 光栅化）。
        let rolling_canvas = each(
            move || vec![seq_sig.get()],
            |seq| *seq,
            move |_, _| {
                let f = frame_for_canvas;

                canvas(move || {
                    let w = viewport_w.get();

                    if w <= 1.0 {
                        return Painter::new();
                    }

                    f.with(|frame| Self::paint_frame(frame, w, height_f32))
                })
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-CANVAS_BLEED_X))
                .w(move || {
                    let w = viewport_w.get();
                    let pts = pts_sig.get();
                    let step_px = if w > 0.0 { w / (pts - 1) as f32 } else { 0.0 };

                    px(w + step_px + CANVAS_BLEED_X * 2.0)
                })
                .pointer_events(PointerEvents::None)
                .bind_translate_x(&slide_x)
            },
        );

        let hovered_idx = computed(move || {
            let x = hovered_x.get()?;
            let w = viewport_w.get();

            if w <= 1.0 {
                return None;
            }

            let pts = pts_sig.get();
            let step_px = w / (pts - 1) as f32;

            if step_px <= 0.0 {
                return None;
            }

            let steps_from_right = ((w - x).max(0.0) / step_px).round() as usize;

            Some(steps_from_right)
        });

        let tooltip_fn = spec.tooltip_text;

        let plot_stage = view()
            .flex_1()
            .min_w(px(0.0))
            .h(spec.height)
            .relative()
            .overflow_hidden()
            .accessible(true)
            .role(AccessibilityRole::Image)
            .label(spec.accessibility_label)
            .on_layout(move |b: &Bounds<Points>| {
                let next_w = b.size.width.0.max(0.0);

                if (viewport_w.get_untracked() - next_w).abs() > 0.5 {
                    viewport_w.set(next_w);
                }
            })
            .on_mouse_move(move |ev: &MouseEvent| {
                let w = viewport_w.get_untracked();

                if w > 1.0 {
                    hovered_x.set(Some(ev.position.x.0.clamp(0.0, w)));
                }
            })
            .on_mouse_leave(move |_: &MouseEvent| {
                hovered_x.set(None);
            })
            .child(rolling_canvas)
            .child(when(
                move || hovered_x.get().is_some(),
                move || {
                    let cross = view()
                        .test_id("rolling-cross")
                        .absolute()
                        .top(px(PLOT_PAD_Y))
                        .bottom(px(PLOT_PAD_Y))
                        .left(move || px(hovered_x.get().unwrap_or(0.0)))
                        .w(px(1.0))
                        .bg(Palette::border_strong)
                        .pointer_events(PointerEvents::None);

                    let tip_box = view()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(Palette::popover)
                        .border_1()
                        .border_color(Palette::border)
                        .shadow_sm()
                        .on_layout(move |b: &Bounds<Points>| {
                            let next_tw = b.size.width.0.max(0.0);

                            if (tip_w.get_untracked() - next_tw).abs() > 0.5 {
                                tip_w.set(next_tw);
                            }
                        })
                        .child(
                            Controls::mono_text(
                                {
                                    let tooltip_fn = tooltip_fn.clone();

                                    move || (tooltip_fn)(hovered_idx.get())
                                },
                                px(11.5),
                            )
                            .whitespace_nowrap(),
                        );

                    let tip_anchor = view()
                        .test_id("rolling-tooltip")
                        .absolute()
                        .top(px(PLOT_PAD_Y))
                        .left(move || {
                            let x = hovered_x.get().unwrap_or(0.0);
                            let w = viewport_w.get();
                            let tw = tip_w.get().max(1.0);
                            let flip_left = w > 0.0 && x > w * 0.55;
                            let desired = if flip_left { x - tw - 8.0 } else { x + 8.0 };
                            let max_left = (w - tw - 4.0).max(4.0);

                            px(desired.clamp(4.0, max_left))
                        })
                        .pointer_events(PointerEvents::None)
                        .child(tip_box);

                    view()
                        .absolute()
                        .inset(px(0.0))
                        .pointer_events(PointerEvents::None)
                        .child(cross)
                        .child(tip_anchor)
                },
            ));

        let y_axis_col = view()
            .w(spec.right_gutter)
            .h(spec.height)
            .flex_shrink_0()
            .relative()
            .child(each(
                move || frame_sig.with(|f| f.y_ticks.clone()),
                |tick| (tick.label.clone(), tick.ratio.to_bits()),
                move |tick, _| {
                    let tick = tick.get_untracked();
                    let top_px = Self::y_for_ratio(tick.ratio, height_f32);

                    view()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(top_px - 7.0))
                        .h(px(14.0))
                        .pl_2()
                        .justify_center()
                        .child(
                            Controls::mono_text(tick.label, px(10.5))
                                .text_color(Palette::ink_muted)
                                .whitespace_nowrap(),
                        )
                },
            ));

        view()
            .w_full()
            .pl_2()
            .pb_1()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_stretch()
                    .child(plot_stage)
                    .child(y_axis_col),
            )
            .child(view().w_full().pr(spec.right_gutter).child(spec.x_footer))
    }

    fn y_for_ratio(ratio: f64, height: f32) -> f32 {
        let usable = (height - PLOT_PAD_Y * 2.0).max(1.0);
        let clamped = ratio.clamp(0.0, 1.0) as f32;

        PLOT_PAD_Y + (1.0 - clamped) * usable
    }

    fn paint_frame(frame: &RollingChartFrame, width: f32, height: f32) -> Painter {
        let pts = frame.total_points.max(2);
        let step_px = width / (pts - 1) as f32;
        let can_scroll = frame.latest_seq > 0 && !reduce_motion();
        let right_seq = if can_scroll {
            frame.latest_seq.saturating_sub(1)
        } else {
            frame.latest_seq
        };

        let x_for_seq = |seq: i64| -> f32 {
            let delta = (seq - right_seq as i64) as f32;

            CANVAS_BLEED_X + width + delta * step_px
        };

        let grid_color = color(Palette::border().opacity(0.65));
        let mut p = Painter::new()
            .stroke_color(grid_color)
            .line_width(1.0)
            .begin_path();

        // 水平参考线（精确对齐右侧 Y 轴刻度）。
        let max_x = CANVAS_BLEED_X + width + step_px;

        for tick in &frame.y_ticks {
            let y = Self::y_for_ratio(tick.ratio, height);

            p = p.move_to(CANVAS_BLEED_X, y).line_to(max_x, y);
        }

        // 垂直滚动参考线（允许冷启动阶段向负序号延伸，覆盖全视口左区并随画布匀速左移）。
        let grid_step = ((pts - 1) as f64 / 5.0).round().max(2.0) as i64;
        let right = frame.latest_seq as i64;
        let left = right - (pts as i64 - 1) - grid_step;
        let first_grid = left.div_euclid(grid_step) * grid_step;
        let mut g_seq = first_grid;

        while g_seq <= right + grid_step {
            let x = x_for_seq(g_seq);

            if x >= -CANVAS_BLEED_X && x <= max_x + CANVAS_BLEED_X {
                p = p.move_to(x, PLOT_PAD_Y).line_to(x, height - PLOT_PAD_Y);
            }

            g_seq += grid_step;
        }

        p = p.stroke();

        let bottom_y = height - PLOT_PAD_Y;

        for series in &frame.series {
            if series.points.is_empty() {
                continue;
            }

            let coords = series
                .points
                .iter()
                .map(|&(seq, ratio)| {
                    point(
                        px(x_for_seq(seq as i64)),
                        px(Self::y_for_ratio(ratio, height)),
                    )
                })
                .collect::<Vec<_>>();

            if let Some(fill_color) = series.fill {
                let first = coords[0];
                let last = coords[coords.len() - 1];

                p = p
                    .fill_color(color(fill_color))
                    .begin_path()
                    .move_to(first.x, first.y);
                p = Self::trace_curve(p, &coords, frame.curve, height);
                p = p
                    .line_to(last.x, px(bottom_y))
                    .line_to(first.x, px(bottom_y))
                    .close_path()
                    .fill();
            }

            let first = coords[0];

            p = p
                .stroke_color(color(series.stroke))
                .line_width(series.stroke_width)
                .begin_path()
                .move_to(first.x, first.y);
            p = Self::trace_curve(p, &coords, frame.curve, height).stroke();
        }

        p
    }

    fn trace_curve(
        mut p: Painter,
        points: &[Point<Points>],
        mode: ChartCurveMode,
        height: f32,
    ) -> Painter {
        let n = points.len();

        if n < 2 {
            return p;
        }

        match mode {
            ChartCurveMode::Linear => {
                for q in &points[1..] {
                    p = p.line_to(q.x, q.y);
                }
            }

            ChartCurveMode::Natural => {
                let min_y = PLOT_PAD_Y;
                let max_y = (height - PLOT_PAD_Y).max(PLOT_PAD_Y);

                for i in 0..n - 1 {
                    let p0 = points[i.saturating_sub(1)];
                    let (p1, p2) = (points[i], points[i + 1]);
                    let p3 = points[(i + 2).min(n - 1)];

                    let c1_y = (p1.y.0 + (p2.y.0 - p0.y.0) / 6.0).clamp(min_y, max_y);
                    let c2_y = (p2.y.0 - (p3.y.0 - p1.y.0) / 6.0).clamp(min_y, max_y);
                    let c1 = point(p1.x + (p2.x - p1.x) / 3.0, px(c1_y));
                    let c2 = point(p2.x - (p2.x - p1.x) / 3.0, px(c2_y));

                    p = p.bezier_curve_to(c1, c2, p2);
                }
            }
        }

        p
    }
}
