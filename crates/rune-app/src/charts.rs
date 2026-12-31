//! 自绘滚动时序图表（静态 `Shape` 画布 + `El::cache()` 离屏缓存 + `Tween::linear` 原生平滑平移）。
//!
//! 对齐 NSH 版 `RollingChart` 的观感与性能：
//! - 曲线用 Catmull-Rom 控制点的三次贝塞尔（`Path::cubic_to`）平滑描边，支持垂直渐变面积填充；
//! - 曲线形状只在每秒采样数据到达或宽度/主题变化时构建一次，整张画布由 `El::cache()` 缓存成
//!   离屏纹理；滚动动画绑定 Rune 原生 `Tween::linear` 到外层 `live_offset`，由渲染器时钟随显示器
//!   VSync 平滑推进，动画期间零 `poll()` 轮询、零视图重建、零子树重栅格化；
//! - 视口裁剪 `.clip_x()` 挂在静止的 `stage` 外框上，`cached` 保持整张画布宽 `canvas_w` 随
//!   `mover` 平移，既保证新数据从右缘连续滑入，又保证缓存签名跨帧稳定命中；
//! - 水平网格对齐右侧 Y 轴刻度，垂直网格随数据滚动；
//! - 悬停显示十字线、数据点与带毛玻璃/阴影令牌的浮层提示（`Live` 控位置、`LiveText` 更新文本）。

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Duration;

use rune::{
    Color, El, LineCap, Live, LiveText, Path, Shape, ShapeGradient, TextStyle, Tween, Tx, canvas,
    el, text,
};
use rune_kit::Kit;

use crate::State;
use crate::theme::ThemePalette;

const PAD_Y: f32 = 8.0;
const TIP_WIDTH: f32 = 190.0;

#[derive(Clone)]
pub struct ChartSeries {
    pub stroke: Color,
    pub stroke_width: f32,
    pub fill: Option<Color>,
    /// `(seq, ratio)`：ratio ∈ [0, 1]，0 在图表底部。
    pub points: Vec<(u64, f32)>,
}

#[derive(Clone, Default)]
pub struct ChartFrame {
    pub latest_seq: u64,
    /// 历史最早点的 seq（`points` 下标 0）。
    pub first_seq: u64,
    /// 图表 x 轴总点数（`chart_points`）。
    pub pts: usize,
    pub smooth: bool,
    /// 是否处于滚动模式（`latest_seq > 0` 且未开减少动效）。
    pub scroll: bool,
    /// Y 轴刻度线位置（0 底部，1 顶部）。
    pub y_ratios: Vec<f32>,
    pub series: Vec<ChartSeries>,
    /// 每个历史采样点（旧 → 新）的悬停提示文本；下标与 `points` 对齐。
    pub tips: Vec<String>,
}

#[derive(Clone)]
enum SlideTrack {
    Static(Live<[f32; 2]>),
    Animate(Tween<[f32; 2]>),
}

struct Local {
    frame: ChartFrame,
    /// 绘图区宽高（由 stage 的 on_layout 写入，或由父级估算值初始化）。
    width: f32,
    height: f32,
    width_dirty: bool,
    shape_rev: u64,
    anim_start: f64,
    anim_dur: f64,
    hover_x: Option<f32>,
    slide_static: Live<[f32; 2]>,
    slide_track: SlideTrack,
}

#[derive(Clone)]
pub struct RollingChart {
    local: Rc<RefCell<Local>>,
    cross: Live<[f32; 2]>,
    dots: Rc<RefCell<Vec<Live<[f32; 2]>>>>,
    hover_opacity: Live<f32>,
    tip_text: LiveText,
    tip_offset: Live<[f32; 2]>,
}

impl RollingChart {
    pub fn new(initial_width: f32) -> RollingChart {
        let slide_static = Live::new([0.0, 0.0]);
        RollingChart {
            local: Rc::new(RefCell::new(Local {
                frame: ChartFrame::default(),
                width: initial_width.max(0.0),
                height: 0.0,
                width_dirty: false,
                shape_rev: 1,
                anim_start: 0.0,
                anim_dur: 0.0,
                hover_x: None,
                slide_static: slide_static.clone(),
                slide_track: SlideTrack::Static(slide_static),
            })),
            cross: Live::new([0.0, 0.0]),
            dots: Rc::new(RefCell::new(Vec::new())),
            hover_opacity: Live::new(0.0),
            tip_text: LiveText::new("—"),
            tip_offset: Live::new([4.0, PAD_Y]),
        }
    }

    fn ensure_dot_slots(&self, count: usize) {
        let mut dots = self.dots.borrow_mut();
        while dots.len() < count {
            dots.push(Live::new([-100.0, -100.0]));
        }
    }

    fn step_locked(l: &Local) -> f32 {
        let pts = l.frame.pts.max(2);
        if l.width <= 1.0 {
            0.0
        } else {
            l.width / (pts - 1) as f32
        }
    }

    /// 计算非滚动或动画结束时的静止偏移：
    /// - 滚动模式下（`scroll && latest_seq > 0`），画布右端最新点在 `w + step`，静止在 `-step`；
    /// - 非滚动模式（首采样或减少动效），`paint` 把最新点画在 `w`，静止在 `0.0`。
    fn rest_offset_x(l: &Local) -> f32 {
        if l.frame.scroll && l.frame.latest_seq > 0 {
            -Self::step_locked(l)
        } else {
            0.0
        }
    }

    /// 换数据。
    /// - `animate` 为真且处于滚动模式时创建一次 `Tween::linear([0.0, 0.0], [-step, 0.0], dur)`；
    /// - `preserve_motion` 为真（如仅悬停高亮 CPU 核心）时保留正在运行的滚动 `Tween`；
    /// - 否则停在静止位置。
    pub fn set_frame(
        &self,
        frame: ChartFrame,
        animate: bool,
        preserve_motion: bool,
        t: f64,
        interval: f64,
    ) {
        let series_len = frame.series.len();
        self.ensure_dot_slots(series_len);
        let mut l = self.local.borrow_mut();
        l.frame = frame;
        l.shape_rev = l.shape_rev.wrapping_add(1);
        let step = Self::step_locked(&l);
        if animate && l.frame.scroll && l.frame.latest_seq > 0 && step > 0.01 {
            let dur = (interval.clamp(0.25, 10.0) * 0.98).max(0.05);
            l.anim_start = t;
            l.anim_dur = dur;
            l.slide_track = SlideTrack::Animate(Tween::linear(
                [0.0, 0.0],
                [-step, 0.0],
                Duration::from_secs_f64(dur),
            ));
        } else if preserve_motion
            && matches!(l.slide_track, SlideTrack::Animate(_))
            && l.anim_dur > 0.0
        {
            // 保留当前 Tween 进度，仅替换静态 Shape 数据。
        } else {
            let x = Self::rest_offset_x(&l);
            l.anim_dur = 0.0;
            l.slide_static.snap([x, 0.0]);
            l.slide_track = SlideTrack::Static(l.slide_static.clone());
        }
    }

    /// 布局宽高变化时由 stage 的 `on_layout` 写入。
    pub fn note_layout(&self, w: f32, h: f32) {
        let mut l = self.local.borrow_mut();
        l.height = h;
        if (l.width - w).abs() > 0.5 {
            l.width = w;
            l.width_dirty = true;
            l.shape_rev = l.shape_rev.wrapping_add(1);
            if matches!(l.slide_track, SlideTrack::Static(_)) {
                let x = Self::rest_offset_x(&l);
                l.slide_static.snap([x, 0.0]);
            }
        }
    }

    pub fn take_width_dirty(&self) -> bool {
        let mut l = self.local.borrow_mut();
        std::mem::replace(&mut l.width_dirty, false)
    }

    fn clear_hover(&self, tx: &mut Tx) {
        {
            let mut l = self.local.borrow_mut();
            if l.hover_x.is_none() {
                return;
            }
            l.hover_x = None;
        }
        self.hover_opacity.set(0.0);
        tx.live_only();
    }

    fn hover(&self, x: f32, tx: &mut Tx) {
        let now = tx.clock();
        let (width, tip, dots) = {
            let l = self.local.borrow();
            let width = l.width;
            if width <= 1.0 {
                return;
            }
            let f = &l.frame;
            let pts = f.pts.max(2);
            let step = width / (pts - 1) as f32;
            let scroll = f.scroll && f.latest_seq > 0;
            let latest = f.latest_seq as i64;
            let right_seq = if scroll { latest - 1 } else { latest };
            let progress = if scroll {
                if l.anim_dur > 0.0 {
                    ((now - l.anim_start) / l.anim_dur).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                }
            } else {
                0.0
            };
            let slide_x = if scroll { -step * progress } else { 0.0 };
            let x = x.clamp(0.0, width);
            // 屏幕 x → 画布 x → 采样序号。
            let seq = right_seq + ((x - slide_x - width) / step).round() as i64;
            let in_range = !f.tips.is_empty() && seq >= f.first_seq as i64 && seq <= latest;
            let (tip, dots) = if in_range {
                let idx = (seq - f.first_seq as i64).clamp(0, f.tips.len().saturating_sub(1) as i64)
                    as usize;
                let tip = f
                    .tips
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| "无采样数据".to_owned());
                let mut dots = Vec::with_capacity(f.series.len());
                for series in &f.series {
                    let y = series
                        .points
                        .get(idx)
                        .map(|&(_, ratio)| y_for_ratio(ratio, l.height))
                        .unwrap_or(l.height * 0.5);
                    let screen_x = width + (seq - right_seq) as f32 * step + slide_x;
                    dots.push([screen_x - 3.0, y - 3.0]);
                }
                (tip, dots)
            } else {
                (
                    "无采样数据".to_owned(),
                    vec![[-100.0, -100.0]; f.series.len()],
                )
            };
            (width, tip, dots)
        };
        let x = x.clamp(0.0, width);
        let tip_w = TIP_WIDTH.min(width);
        let desired = if x > width * 0.55 {
            x - tip_w - 8.0
        } else {
            x + 8.0
        };
        let left = desired.clamp(4.0, (width - tip_w - 4.0).max(4.0));
        {
            let mut l = self.local.borrow_mut();
            l.hover_x = Some(x);
        }
        self.ensure_dot_slots(dots.len());
        {
            let live_dots = self.dots.borrow();
            for (i, live) in live_dots.iter().enumerate() {
                live.set(dots.get(i).copied().unwrap_or([-100.0, -100.0]));
            }
        }
        self.tip_text.set(tip);
        self.tip_offset.set([left, PAD_Y]);
        self.cross.set([x, 0.0]);
        self.hover_opacity.set(1.0);
        tx.live_only();
    }

    /// 绘图区（画布 + 悬停层）。`height` 为绘图区高度。
    pub fn stage(
        &self,
        key: &str,
        k: &Kit,
        p: &ThemePalette,
        height: f32,
        reduced_transparency: bool,
    ) -> El {
        let local_build = self.local.clone();
        let local_layout = self.local.clone();
        let layout_chart = self.clone();
        let hover_chart = self.clone();
        let leave_chart = self.clone();

        let grid = Color { a: 0.12, ..p.text };
        let cross = Color { a: 0.45, ..p.text };

        // 画布宽 = 视口宽 + 一格，向上取整到整数 pt：
        // 避免 `w / (pts - 1)` 产生小数宽触发 Rune PR #13076 `is_exact_int_rect` 回退，
        // 同时把 `view_w` 与 `step` 传给 `paint` 以保持与 `Tween::linear(-step)` 及悬停换算对齐。
        let (canvas_w, view_w, step, series_colors, slide_track, shape_rev) = {
            let l = self.local.borrow();
            let w = l.width.max(1.0);
            let pts = l.frame.pts.max(2);
            let step = w / (pts - 1) as f32;
            let canvas_w = (w + step).ceil();
            let cols: Vec<Color> = l.frame.series.iter().map(|s| s.stroke).collect();
            (canvas_w, w, step, cols, l.slide_track.clone(), l.shape_rev)
        };
        self.ensure_dot_slots(series_colors.len());

        // 曲线形状只在采样/尺寸/主题变化时构建一次，并由 `rune::memo` 跨提交复用整棵 `El::cache()` 子树；
        // 滚动期间外层 `mover` 通过 Rune 原生 `Tween::linear` 平移这张离屏纹理，零 `Shape` 重复构建。
        let key_owned = key.to_owned();
        let grid_bits = [
            grid.r.to_bits(),
            grid.g.to_bits(),
            grid.b.to_bits(),
            grid.a.to_bits(),
        ];
        let card_bg = p.card;
        let card_bits = [
            card_bg.r.to_bits(),
            card_bg.g.to_bits(),
            card_bg.b.to_bits(),
            card_bg.a.to_bits(),
        ];
        let cached = rune::memo(
            format!("{key}-cached"),
            (
                shape_rev,
                canvas_w.to_bits(),
                view_w.to_bits(),
                height.to_bits(),
                grid_bits,
                card_bits,
            ),
            move || {
                let shape = {
                    let mut local = local_build.borrow_mut();
                    local.height = height;
                    paint(&local, Shape::new(), canvas_w, view_w, step, height, grid)
                };
                let canvas = canvas(shape)
                    .key(format!("{key_owned}-canvas"))
                    .w(canvas_w)
                    .h(height);
                // 水平硬裁剪子画布到整数 `[0, canvas_w]`，避免网格线与 `LineCap::Round` 描边
                // 溢出到 `El::cache()` 外扩的 1 px 透明边缘，确保命中 `PINNED_SLOT_LAYER_OPAQUE`。
                el().w(canvas_w)
                    .h(height)
                    .fill(card_bg)
                    .cache_key(1)
                    .child(el().w(canvas_w).h(height).clip_x().child(canvas))
            },
        );
        let mover_base = el()
            .key(format!("{key}-mover"))
            .absolute(0.0, 0.0)
            .w(canvas_w)
            .h(height);
        let mover = match &slide_track {
            SlideTrack::Animate(tween) => mover_base.live_offset(tween),
            SlideTrack::Static(live) => mover_base.live_offset(live),
        }
        .child(cached);

        let mut colors_hasher = std::collections::hash_map::DefaultHasher::new();
        for c in &series_colors {
            [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()].hash(&mut colors_hasher);
        }
        let series_colors_hash = colors_hasher.finish();
        let key_overlay = key.to_owned();
        let hover_opacity = self.hover_opacity.clone();
        let cross_live = self.cross.clone();
        let dots_rc = self.dots.clone();
        let tip_offset = self.tip_offset.clone();
        let tip_text = self.tip_text.clone();
        let border_c = p.border;
        let shadow_c = p.shadow_color;
        let tip_radius = k.radius.sm;
        let tip_fg = k.c.text_base;
        let p_copy = *p;
        let overlay = rune::memo(
            format!("{key}-overlay-memo"),
            (
                series_colors_hash,
                view_w.to_bits(),
                height.to_bits(),
                reduced_transparency,
                k.dark,
            ),
            move || {
                let mut hover = el()
                    .key(format!("{key_overlay}-hover"))
                    .absolute(0.0, 0.0)
                    .w(view_w)
                    .h(height)
                    .live_opacity(&hover_opacity)
                    .a11y_hidden()
                    .child(
                        el().key(format!("{key_overlay}-cross"))
                            .absolute(0.0, 0.0)
                            .w(1.0)
                            .h((height - PAD_Y * 2.0).max(1.0))
                            .mt(PAD_Y)
                            .fill(cross)
                            .live_offset(&cross_live),
                    );
                {
                    let live_dots = dots_rc.borrow();
                    for (i, color) in series_colors.iter().enumerate() {
                        hover = hover.child(
                            el().key(format!("{key_overlay}-dot-{i}"))
                                .absolute(0.0, 0.0)
                                .size(6.0, 6.0)
                                .radius(3.0)
                                .fill(*color)
                                .live_offset(&live_dots[i]),
                        );
                    }
                }
                let tip = p_copy
                    .apply_frosted_overlay(
                        el().key(format!("{key_overlay}-tip"))
                            .absolute(0.0, 0.0)
                            .w(TIP_WIDTH)
                            .px(8.0)
                            .py(4.0)
                            .radius(tip_radius),
                        reduced_transparency,
                    )
                    .border(1.0, border_c)
                    .shadow(4.0, 12.0, shadow_c)
                    .a11y_hidden()
                    .live_offset(&tip_offset)
                    .live_opacity(&hover_opacity)
                    .child(
                        text("—")
                            .font(TextStyle::new(11.5, 400.0).features("'tnum' 1"))
                            .color(tip_fg)
                            .single_line()
                            .size(TIP_WIDTH - 16.0, 16.0)
                            .live_text(&tip_text),
                    );
                el().absolute(0.0, 0.0)
                    .w(view_w)
                    .h(height)
                    .child(hover)
                    .child(tip)
            },
        );

        el().key(format!("{key}-stage"))
            .grow(1.0)
            .min_w(0.0)
            .h(height)
            .clip_x()
            .child(mover)
            .child(overlay)
            .on_layout_any(move |[_, _, w, h], tx: &mut Tx| {
                layout_chart.note_layout(w, h);
                if local_layout.borrow().width_dirty {
                    tx.request_poll();
                } else {
                    tx.live_only();
                }
            })
            .on_pointer_move_local(move |_s: &mut State, p, tx| {
                hover_chart.hover(p.x, tx);
            })
            .on_hover_change(move |_s: &mut State, inside, tx| {
                if !inside {
                    leave_chart.clear_hover(tx);
                }
            })
    }
}

/// 右侧 Y 轴刻度列（按刻度内容与尺寸做 `rune::memo` 复用）。
pub fn tick_axis(key: &str, k: &Kit, ticks: &[(f32, String)], height: f32, width: f32) -> El {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (ratio, label) in ticks {
        ratio.to_bits().hash(&mut hasher);
        label.hash(&mut hasher);
    }
    let ticks_hash = hasher.finish();
    let muted = k.c.text_muted;
    rune::memo(
        format!("{key}-ticks"),
        (ticks_hash, height.to_bits(), width.to_bits(), k.dark),
        move || {
            let tick_font = TextStyle::new(10.5, 400.0).features("'tnum' 1");
            let mut axis = el().w(width).shrink().h(height);
            for (ratio, label) in ticks {
                let y = (y_for_ratio(*ratio, height) - 8.0).clamp(0.0, (height - 16.0).max(0.0));
                axis = axis.child(
                    el().absolute(0.0, y)
                        .w_full()
                        .h(16.0)
                        .pl(6.0)
                        .center_y()
                        .child(
                            text(label.clone())
                                .font(tick_font)
                                .color(muted)
                                .single_line(),
                        ),
                );
            }
            axis
        },
    )
}

/// 底部相对时间刻度行（现在 ← 总时长，按点数与采样间隔做 `rune::memo` 复用）。
pub fn time_footer(key: &str, k: &Kit, pts: usize, interval: f64, right_gutter: f32) -> El {
    let muted = k.c.text_muted;
    rune::memo(
        format!("{key}-xfooter"),
        (pts, interval.to_bits(), right_gutter.to_bits(), k.dark),
        move || {
            let total_secs = pts.saturating_sub(1) as f64 * interval;
            let footer_font = TextStyle::new(10.5, 400.0).features("'tnum' 1");
            let mut row = el()
                .w_full()
                .pr(right_gutter)
                .h(16.0)
                .center_y()
                .justify_between();
            for i in 0..6 {
                let remaining = (total_secs * (1.0 - i as f64 / 5.0)).round() as u32;
                row = row.child(
                    text(format_relative_seconds(remaining))
                        .font(footer_font)
                        .color(muted)
                        .single_line(),
                );
            }
            row
        },
    )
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

pub fn y_for_ratio(ratio: f32, height: f32) -> f32 {
    let usable = (height - PAD_Y * 2.0).max(1.0);
    let r = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    PAD_Y + (1.0 - r) * usable
}

/// `canvas_w` 为向上取整后的整数画布宽（≥ `view_w + step`）；
/// 内部绘图以 `view_w` 与 `step` 为基准，确保与 `Tween::linear(-step)` 及悬停换算对齐。
fn paint(
    local: &Local,
    mut shape: Shape,
    canvas_w: f32,
    view_w: f32,
    step: f32,
    height: f32,
    grid: Color,
) -> Shape {
    let frame = &local.frame;
    if canvas_w <= 2.0 || height <= 2.0 || frame.series.is_empty() {
        return shape;
    }
    let pts = frame.pts.max(2);
    let latest = frame.latest_seq as i64;
    let scroll = frame.scroll && latest > 0;
    let right_seq = if scroll { latest - 1 } else { latest };
    let bottom = height - PAD_Y;
    // 画布坐标：`right_seq` 落在视口右缘 `view_w`；新点到 `view_w + step`（≤ `canvas_w`），
    // 静止时画布左移一格（slide=-step）使它滑入视口。滚动的初始时刻（progress=0）画布未移位，
    // 正好显示上一格为最新、新点在视口右缘之外一格。
    let x_of = |seq: i64| view_w + (seq - right_seq) as f32 * step;

    // 水平网格（对齐右侧 Y 轴刻度）。
    for ratio in &frame.y_ratios {
        let y = y_for_ratio(*ratio, height);
        shape = shape.line([0.0, y], [canvas_w, y], 1.0, LineCap::Butt, grid);
    }

    // 垂直滚动网格：每 (pts-1)/5 格一条，随画布匀速左移。
    let grid_step = (((pts - 1) as f32 / 5.0).round().max(2.0)) as i64;
    let left = right_seq - (pts as i64 - 1) - grid_step;
    let mut g = left.div_euclid(grid_step) * grid_step;
    while g <= right_seq + grid_step {
        let x = x_of(g);
        if x >= -1.0 && x <= canvas_w + 1.0 {
            shape = shape.line([x, PAD_Y], [x, bottom], 1.0, LineCap::Butt, grid);
        }
        g += grid_step;
    }

    for series in &frame.series {
        if series.points.len() < 2 {
            continue;
        }
        let coords: Vec<[f32; 2]> = series
            .points
            .iter()
            .map(|&(seq, ratio)| [x_of(seq as i64), y_for_ratio(ratio, height)])
            .collect();

        if let Some(fill) = series.fill {
            let area = area_path(&coords, frame.smooth, PAD_Y, bottom);
            let clear = Color { a: 0.0, ..fill };
            let gradient =
                ShapeGradient::linear([0.0, PAD_Y], [0.0, height], [(0.0, fill), (1.0, clear)]);
            shape = shape.fill_path_gradient(&area, gradient);
        }

        let line = if frame.smooth {
            curve_path(&coords, PAD_Y, bottom)
        } else {
            polyline_path(&coords)
        };
        shape = shape.stroke_path(&line, series.stroke_width, LineCap::Round, series.stroke);
    }
    shape
}

fn polyline_path(points: &[[f32; 2]]) -> Path {
    let mut path = Path::new().move_to(points[0]);
    for p in &points[1..] {
        path = path.line_to(*p);
    }
    path
}

/// 自然三次样条：Catmull-Rom 控制点（张力 1/6），转成 `Path::cubic_to`。
fn curve_path(points: &[[f32; 2]], min_y: f32, max_y: f32) -> Path {
    let n = points.len();
    let mut path = Path::new().move_to(points[0]);
    if n < 3 {
        for p in &points[1..] {
            path = path.line_to(*p);
        }
        return path;
    }
    for i in 0..n - 1 {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(n - 1)];
        let c1_y = (p1[1] + (p2[1] - p0[1]) / 6.0).clamp(min_y, max_y);
        let c2_y = (p2[1] - (p3[1] - p1[1]) / 6.0).clamp(min_y, max_y);
        let c1 = [p1[0] + (p2[0] - p1[0]) / 3.0, c1_y];
        let c2 = [p2[0] - (p2[0] - p1[0]) / 3.0, c2_y];
        path = path.cubic_to(c1, c2, p2);
    }
    path
}

fn area_path(points: &[[f32; 2]], smooth: bool, min_y: f32, max_y: f32) -> Path {
    let mut path = if smooth {
        curve_path(points, min_y, max_y)
    } else {
        polyline_path(points)
    };
    let first = points[0];
    let last = points[points.len() - 1];
    path = path
        .line_to([last[0], max_y])
        .line_to([first[0], max_y])
        .close();
    path
}

#[cfg(test)]
mod tests {
    use rune::{App, AppSpec, Env, Runtime, col};

    use super::*;

    fn make_series_frame(seq: u64, pts: usize, scroll: bool, count: usize) -> ChartFrame {
        let mut tips = Vec::new();
        let start = seq.saturating_sub(pts as u64);
        for s in start..=seq {
            tips.push(format!("seq={s}"));
        }
        let mut series = Vec::with_capacity(count);
        for idx in 0..count {
            let mut points = Vec::new();
            for s in start..=seq {
                let ratio = (((s + idx as u64) % 10) as f32 + 1.0) / 11.0;
                points.push((s, ratio));
            }
            series.push(ChartSeries {
                stroke: Color::srgba_u8(50, 200, 130, 255),
                stroke_width: 2.0,
                fill: (idx == 0).then(|| Color::srgba_u8(50, 200, 130, 50)),
                points,
            });
        }
        ChartFrame {
            latest_seq: seq,
            first_seq: start,
            pts,
            smooth: true,
            scroll,
            y_ratios: vec![0.0, 0.5, 1.0],
            series,
            tips,
        }
    }

    #[test]
    fn tween_scroll_translates_full_canvas_inside_stationary_stage_and_supports_32_cores() {
        struct ChartOnly {
            chart: RollingChart,
            seq: u64,
        }

        let make_spec = || {
            let mut spec = AppSpec::new(
                "chart-cache-test",
                (400.0, 160.0),
                || {
                    let chart = RollingChart::new(380.0);
                    chart.set_frame(make_series_frame(10, 10, true, 32), true, false, 0.0, 1.0);
                    ChartOnly { chart, seq: 10 }
                },
                |s, cx| {
                    let p = ThemePalette::for_mode(cx.system_dark());
                    let k = p.build_kit(cx.system_dark(), cx.system_reduced_transparency());
                    col().size(400.0, 160.0).padding(10.0).child(s.chart.stage(
                        "test",
                        &k,
                        p,
                        140.0,
                        cx.system_reduced_transparency(),
                    ))
                },
            );
            spec.poll = Some(|s, t, tx| {
                if t >= 1.0 && s.seq == 10 {
                    s.seq = 11;
                    s.chart
                        .set_frame(make_series_frame(11, 10, true, 32), true, false, t, 1.0);
                    tx.wake_after(Duration::from_secs(1));
                    return true;
                }
                false
            });
            spec
        };

        let mut rt: Runtime<ChartOnly> =
            App::new(make_spec()).headless_runtime((400.0, 160.0), Env::new(true, 1.0));

        // 第 0 帧：32 条曲线（无 24 核上限）+ 完整 Shape 发射。
        rt.frame(0.0);
        let commits_after_init = rt.stats.commits;
        let cold_instances = rt.instances().len();
        assert!(
            cold_instances > 20,
            "first frame must emit full curve instances, got {cold_instances}"
        );
        let els0 = rt.elements();
        let dot_31 = els0
            .iter()
            .find(|e| e.key.as_deref() == Some("test-dot-31"));
        assert!(dot_31.is_some(), "must support >24 CPU cores without cap");

        // Tween::linear 推进期间不触发 view commit，且 mover 连续左移。
        let mut xs = Vec::new();
        for _ in 0..10 {
            assert!(rt.frame(1.0 / 60.0), "tween scroll should keep animating");
            assert_eq!(
                rt.stats.commits, commits_after_init,
                "tween scroll must not trigger view rebuild"
            );
            let els = rt.elements();
            let mover = els
                .iter()
                .find(|e| e.key.as_deref() == Some("test-mover"))
                .expect("test-mover");
            let stage = els
                .iter()
                .find(|e| e.key.as_deref() == Some("test-stage"))
                .expect("test-stage");
            assert!((stage.rect[0] - 10.0).abs() < 0.01);
            assert!((stage.rect[2] - 380.0).abs() < 0.01);
            let expected_canvas_w = (380.0 + 380.0_f32 / 9.0).ceil();
            assert!(
                (mover.rect[2] - expected_canvas_w).abs() < 0.01 && mover.rect[2].fract() == 0.0,
                "expected exact integer canvas width {expected_canvas_w}, got {}",
                mover.rect[2]
            );
            xs.push(mover.rect[0]);
        }
        assert!(
            xs.first().unwrap() > xs.last().unwrap(),
            "tween must translate test-mover continuously leftward: {xs:?}"
        );

        let snap_path = std::env::temp_dir().join("sysmon_chart_edge_test.png");
        let _ = std::fs::remove_file(&snap_path);
        App::new(make_spec())
            .args([
                "--frames".into(),
                "31".into(),
                "--fps".into(),
                "60".into(),
                "--snap".into(),
                snap_path.to_string_lossy().into_owned(),
            ])
            .try_run()
            .expect("headless snapshot run succeeds");
        assert!(snap_path.exists(), "snapshot file must be produced");
        let _ = std::fs::remove_file(&snap_path);
    }
}
