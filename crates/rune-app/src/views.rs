//! 资源、进程、文件系统三大主页面视图与可复用展示辅助组件。

use std::borrow::Cow;
use std::f32::consts::{FRAC_PI_2, TAU};

use rune::{
    Anim, Color, Curve, Easing, El, Icon, LiveText, Path, PointerPress, Shape, TextStyle, Tx, col,
    el, icon, row, text,
};
use rune_kit::{
    Button, ButtonVariant, Cell, IconButton, IconButtonVariant, Kit, SegmentedControl, Table,
    TableColumn, TableRowNesting, TableStyle, TextInput,
};

use crate::charts::{self, RollingChart};
use crate::icons;
use crate::state::{
    COMPACT_TICKS_THRESHOLD, DialogKind, ResourcesBudget, State, build_cpu_frame, percent_ticks,
    rate_ticks, resources_layout_budget, row_id_of, visible_filesystems, visible_procs,
};
use crate::sys::{
    FsColumnsConfig, FsSortKey, ProcessColumnsConfig, ProcessFilter, ProcessSortKey, ProcessState,
    TableSortKey, TelemetryFormat,
};
use crate::theme::ThemePalette;

pub fn solid_rule(color: Color) -> El {
    el().w_full().h(1.0).fill(color)
}

/// 构造对齐 NSH 胶囊视觉（凹槽 + 抬升滑块 + 选中图标主色/文字深色）的分段标签栏。
pub fn nav_segmented_control(
    key: &'static str,
    labels: &[&str],
    icons: &[&'static Icon],
    selected: usize,
    k: &Kit,
    p: &ThemePalette,
    on_pick: impl Fn(&mut State, usize, &mut Tx) + Clone + 'static,
) -> El {
    let seg_kit = p.segmented_kit(k);
    let primary = p.primary;
    let mut ctrl = SegmentedControl::new(labels, Some(selected))
        .key(key)
        .as_tabs()
        .fit()
        .on_pick(on_pick);
    for (i, &ic) in icons.iter().enumerate() {
        if i == selected {
            ctrl = ctrl.icon_el(i, icon(ic, 14.0).color(primary));
        } else {
            ctrl = ctrl.icon_with(i, move |ink| icon(ic, 14.0).color(ink));
        }
    }
    ctrl.build(&seg_kit)
}

/// 卡片外壳：采用 `theme.json` 统一圆角，不用 `clip_rounded` 避免裁剪遮罩继承触发子图表隔离层。
pub fn card_frame(k: &Kit) -> El {
    col()
        .w_full()
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
}

/// 展开态卡片外壳：边框高亮为 `primary @ 0.35`，对齐 NSH 折叠卡片样式。
fn card_frame_open(k: &Kit, p: &ThemePalette, open: bool) -> El {
    let border_c = if open {
        Color {
            a: 0.35,
            ..p.primary
        }
    } else {
        k.c.border_base
    };
    col()
        .w_full()
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, border_c)
}

/// 构造内存/交换空间环形仪表盘 `Shape`（厚实双扇环 + 对称缺口，对齐 NSH `mini_donut`）。
pub fn donut_shape(pct: f64, size: f32, active: Color, track: Color) -> Shape {
    const INNER_FRAC: f32 = 0.54;
    const OUTER_FRAC: f32 = 0.96;
    const PAD_ANGLE: f32 = 0.03;

    let half = size * 0.5;
    let cx = half;
    let cy = half;
    let r_in = half * INNER_FRAC;
    let r_out = half * OUTER_FRAC;

    let annulus_sector = |start: f32, end: f32| -> Path {
        let sweep = (end - start).max(0.0);
        let segs = ((sweep / TAU) * 64.0).ceil().clamp(6.0, 64.0) as usize;
        let mut path = Path::new();
        for step in 0..=segs {
            let a = start + sweep * (step as f32 / segs as f32);
            let (s, c) = a.sin_cos();
            let pt = [cx + r_out * c, cy + r_out * s];
            if step == 0 {
                path = path.move_to(pt);
            } else {
                path = path.line_to(pt);
            }
        }
        for step in (0..=segs).rev() {
            let a = start + sweep * (step as f32 / segs as f32);
            let (s, c) = a.sin_cos();
            path = path.line_to([cx + r_in * c, cy + r_in * s]);
        }
        path.close()
    };

    let clamped = if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let mut shape = Shape::with_capacity(2);
    if clamped >= 99.9 {
        // 满圈时绘制闭合圆环（不含微缝）避免首尾缺口重叠。
        let ring = annulus_sector(-FRAC_PI_2, -FRAC_PI_2 + TAU - 1e-4);
        return shape.fill_path(&ring, active);
    }

    let used_frac = (clamped.max(0.5) / 100.0) as f32;
    let used_sweep = used_frac * TAU;
    let half_pad = (PAD_ANGLE * 0.5).min(used_sweep * 0.25);
    let a0 = -FRAC_PI_2 + half_pad;
    let a1 = (-FRAC_PI_2 + used_sweep - half_pad).max(a0 + 0.01);
    let a2 = -FRAC_PI_2 + used_sweep + half_pad;
    let a3 = -FRAC_PI_2 + TAU - half_pad;

    let active_arc = annulus_sector(a0, a1);
    shape = shape.fill_path(&active_arc, active);
    if a3 > a2 + 0.005 {
        let track_arc = annulus_sector(a2, a3);
        shape = shape.fill_path(&track_arc, track);
    }
    shape
}

/// 用统一 `TableSortKey` 构造可排序列。
fn sort_key_column<K: TableSortKey>(key: K, title: &str) -> TableColumn {
    let _ = K::from_key(key.as_key());
    let _ = key.default_ascending();
    TableColumn::new(key.as_key(), title).sortable()
}

// ---- 资源页 ----

struct ChartCardSpec<'a> {
    key: &'a str,
    title: &'a str,
    open: bool,
    on_toggle: fn(&mut State, &mut Tx),
    summary_live: LiveText,
    chart: &'a RollingChart,
    height: f32,
    right_gutter: f32,
    ticks: Vec<(f32, String)>,
    pts: usize,
    interval: f64,
    footer: Option<El>,
    reduced_motion: bool,
    reduced_transparency: bool,
}

fn chart_card(k: &Kit, p: &ThemePalette, spec: ChartCardSpec<'_>) -> El {
    let ChartCardSpec {
        key,
        title,
        open,
        on_toggle,
        summary_live,
        chart,
        height,
        right_gutter,
        ticks,
        pts,
        interval,
        footer,
        reduced_motion,
        reduced_transparency,
    } = spec;

    let title_owned = title.to_owned();
    let chevron_key = format!("{key}-chevron");
    let inner_r = (k.radius.md - 1.0).max(0.0);
    let layer_02 = k.c.layer_02;
    let layer_01 = k.c.layer_01;
    let border_weak = k.c.border_weak;
    let hover_c = k.c.hover;
    let muted_c = k.c.text_muted;
    let text_c = k.c.text_base;
    let primary_c = p.primary;
    let header = rune::memo(
        format!("{key}-header"),
        (open, k.dark, reduced_motion),
        move || {
            let header_base = row()
                .w_full()
                .px(14.0)
                .py(6.0)
                .center_y()
                .justify_between()
                .gap(12.0);
            let h = if open {
                header_base
                    .corners([inner_r, inner_r, 0.0, 0.0])
                    .fill(layer_02)
                    .border_sides([0.0, 0.0, 1.0, 0.0], border_weak)
            } else {
                header_base.radius(inner_r).fill(layer_01)
            };
            let chevron_el = icon(&icons::CHEVRON_RIGHT, 15.0)
                .key(chevron_key)
                .color(if open { primary_c } else { muted_c })
                .rotate(if open { FRAC_PI_2 } else { 0.0 })
                .rotate_motion(if reduced_motion {
                    Anim::INSTANT
                } else {
                    Anim::new(Curve::Tween {
                        duration: 0.18,
                        easing: Easing::EASE_OUT,
                    })
                });
            let summary_el = text(summary_live.get().as_ref())
                .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                .color(muted_c)
                .single_line()
                .live_text_reflow(&summary_live);
            h.hover_fill(hover_c)
                .on_press(on_toggle)
                .child(
                    row().gap(8.0).center_y().child(chevron_el).child(
                        text(title_owned)
                            .font(TextStyle::new(13.5, 600.0))
                            .color(text_c),
                    ),
                )
                .child(summary_el)
        },
    );

    let mut card = card_frame_open(k, p, open)
        .key(format!("{key}-card"))
        .child(header);
    if !open {
        return card;
    }

    let stage = chart.stage(key, k, p, height, reduced_transparency);
    let axis = charts::tick_axis(key, k, &ticks, height, right_gutter);
    let xfooter = charts::time_footer(key, k, pts, interval, right_gutter);
    let plot = col()
        .key(format!("{key}-root"))
        .w_full()
        .child(
            el().w_full()
                .items_stretch()
                .h(height)
                .child(stage)
                .child(axis),
        )
        .child(xfooter);

    let mut body = col().w_full().px(12.0).py(8.0).gap(6.0).child(plot);
    if let Some(footer_el) = footer {
        body = body.child(footer_el);
    }
    card = card.child(body);
    card
}

fn legend_item_live(k: &Kit, color: Color, label: &str, value: &LiveText) -> El {
    row()
        .gap(8.0)
        .center_y()
        .child(el().size(10.0, 10.0).radius(k.radius.xs).fill(color))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(k.c.text_base),
        )
        .child(
            text(value.get().as_ref())
                .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                .color(k.c.text_base)
                .single_line()
                .live_text_reflow(value),
        )
}

pub fn resources_view(
    s: &State,
    k: &Kit,
    dark: bool,
    reduced_motion: bool,
    reduced_transparency: bool,
    budget: &ResourcesBudget,
) -> El {
    let p = ThemePalette::for_mode(dark);
    let res = &s.res;
    let prefs = &s.prefs;
    let cores = res.core_count.max(1).max(res.cpu_cores_percent.len());
    let pts = prefs.chart_points.max(2);
    let chart_h = budget.chart_h;
    let compact = chart_h < COMPACT_TICKS_THRESHOLD;

    // CPU
    let cpu_ticks = percent_ticks(false, compact);
    let core_lives: Vec<LiveText> = (0..cores).map(|c| s.res_live.core_text(c)).collect();
    let highlighted_core = s.highlighted_core;
    let xs_radius = k.radius.xs;
    let sm_radius = k.radius.sm;
    let text_base = k.c.text_base;
    let text_body = k.c.text_weak;
    let text_muted = k.c.text_muted;
    let swatch_border = Color { a: 0.5, ..p.border };
    let hover_bg = k.c.hover;
    let legend = rune::memo(
        "cpu-legend-memo",
        (cores, highlighted_core, dark),
        move || {
            let mut row_wrap = row().w_full().flex_wrap().gap(6.0);
            for (core, core_live) in core_lives.iter().enumerate() {
                let active = highlighted_core == Some(core);
                let mut item = row()
                    .key(format!("cpu-leg-{core}"))
                    .w(130.0)
                    .px(4.0)
                    .py(2.0)
                    .radius(sm_radius)
                    .gap(6.0)
                    .center_y()
                    .on_hover_change(move |s: &mut State, inside, tx: &mut Tx| {
                        let next = if inside {
                            Some(core)
                        } else if s.highlighted_core == Some(core) {
                            None
                        } else {
                            return;
                        };
                        if s.highlighted_core != next {
                            s.highlighted_core = next;
                            let dark = s.dark.get();
                            let rm = s.system_reduced_motion.get();
                            let b = resources_layout_budget(s);
                            let f = build_cpu_frame(
                                &s.res,
                                &s.prefs,
                                dark,
                                b.chart_h < COMPACT_TICKS_THRESHOLD,
                                s.highlighted_core,
                                rm,
                            );
                            s.cpu_chart
                                .set_frame(f, false, true, tx.clock(), s.prefs.res_interval);
                        }
                    })
                    .child(
                        el().size(22.0, 14.0)
                            .radius(xs_radius)
                            .fill(p.cpu_core(core))
                            .border(1.0, swatch_border),
                    )
                    .child(
                        text(format!("CPU{}", core + 1))
                            .w(40.0)
                            .font(TextStyle::new(12.0, 400.0))
                            .color(text_body)
                            .single_line(),
                    )
                    .child(
                        row().w(48.0).justify_end().child(
                            text("100.0%")
                                .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                                .color(text_base)
                                .single_line()
                                .live_text(core_live),
                        ),
                    );
                if active {
                    item = item.fill(hover_bg);
                }
                row_wrap = row_wrap.child(item);
            }
            row_wrap
        },
    );

    let cpu_card = chart_card(
        k,
        p,
        ChartCardSpec {
            key: "cpu",
            title: "CPU",
            open: s.cpu_open,
            on_toggle: |s: &mut State, tx: &mut Tx| {
                s.cpu_open = !s.cpu_open;
                s.charts_dirty = true;
                tx.request_poll();
            },
            summary_live: s.res_live.cpu_summary.clone(),
            chart: &s.cpu_chart,
            height: chart_h,
            right_gutter: 48.0,
            ticks: cpu_ticks,
            pts,
            interval: prefs.res_interval,
            footer: Some(legend),
            reduced_motion,
            reduced_transparency,
        },
    );

    // 内存和交换空间
    let mem = &res.memory;
    let mem_ticks = percent_ticks(prefs.memory_logarithmic, compact);
    let mem_tenths = (mem.used_percent() * 10.0).round() as i64;
    let swap_tenths = (mem.swap_percent() * 10.0).round() as i64;
    let has_cgroup = mem
        .cgroup_limit_bytes
        .zip(mem.cgroup_used_bytes)
        .is_some_and(|(limit, _)| limit < mem.total_bytes);

    let mem_detail_live = s.res_live.mem_detail.clone();
    let mem_extra_live = s.res_live.mem_extra.clone();
    let k_mem = k.clone();
    let mem_used_pct = mem.used_percent();
    let mem_donut = rune::memo(
        "mem-donut-memo",
        (mem_tenths, has_cgroup, dark),
        move || {
            let info = col()
                .gap(2.0)
                .child(
                    text("内存")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(k_mem.c.text_base),
                )
                .child(
                    text(mem_detail_live.get().as_ref())
                        .font(TextStyle::new(12.5, 400.0).features("'tnum' 1"))
                        .color(k_mem.c.text_base)
                        .single_line()
                        .live_text_reflow(&mem_detail_live),
                )
                .child(
                    text(mem_extra_live.get().as_ref())
                        .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                        .color(k_mem.c.text_muted)
                        .single_line()
                        .live_text_reflow(&mem_extra_live),
                );
            let frac = (mem_used_pct / 100.0).clamp(0.0, 1.0);
            let ring = el()
                .key("mem-donut-ring")
                .role("progressbar")
                .label("内存使用率环形图")
                .range_value((frac * 1e4).round() / 1e4, 0.0, 1.0)
                .size(46.0, 46.0)
                .shape(donut_shape(mem_used_pct, 46.0, p.chart_mem, p.bar_track));
            row().gap(12.0).center_y().child(ring).child(info)
        },
    );

    let swap_detail_live = s.res_live.swap_detail.clone();
    let k_swap = k.clone();
    let swap_used_pct = mem.swap_percent();
    let swap_donut = rune::memo("swap-donut-memo", (swap_tenths, dark), move || {
        let info = col()
            .gap(2.0)
            .child(
                text("交换空间")
                    .font(TextStyle::new(13.0, 600.0))
                    .color(k_swap.c.text_base),
            )
            .child(
                text(swap_detail_live.get().as_ref())
                    .font(TextStyle::new(12.5, 400.0).features("'tnum' 1"))
                    .color(k_swap.c.text_base)
                    .single_line()
                    .live_text_reflow(&swap_detail_live),
            );
        let frac = (swap_used_pct / 100.0).clamp(0.0, 1.0);
        let ring = el()
            .key("swap-donut-ring")
            .role("progressbar")
            .label("交换空间使用率环形图")
            .range_value((frac * 1e4).round() / 1e4, 0.0, 1.0)
            .size(46.0, 46.0)
            .shape(donut_shape(swap_used_pct, 46.0, p.chart_swap, p.bar_track));
        row().gap(12.0).center_y().child(ring).child(info)
    });

    let mem_footer = row()
        .w_full()
        .px(8.0)
        .gap(32.0)
        .child(el().grow(1.0).child(mem_donut))
        .child(el().grow(1.0).child(swap_donut));

    let mem_card = chart_card(
        k,
        p,
        ChartCardSpec {
            key: "mem",
            title: "内存和交换空间",
            open: s.mem_open,
            on_toggle: |s: &mut State, tx: &mut Tx| {
                s.mem_open = !s.mem_open;
                s.charts_dirty = true;
                tx.request_poll();
            },
            summary_live: s.res_live.mem_summary.clone(),
            chart: &s.mem_chart,
            height: chart_h,
            right_gutter: 48.0,
            ticks: mem_ticks,
            pts,
            interval: prefs.res_interval,
            footer: Some(mem_footer),
            reduced_motion,
            reduced_transparency,
        },
    );

    // 网络
    let net_peak = res
        .history
        .iter()
        .rev()
        .take(pts + 1)
        .flat_map(|pt| [pt.net_rx_bytes_per_sec, pt.net_tx_bytes_per_sec])
        .fold(1024.0_f64, f64::max);
    let net_max = (net_peak * 1.15).max(1024.0);
    let net_ticks = rate_ticks(
        net_max,
        if compact { 2 } else { 4 },
        prefs.resources_iec,
        prefs.network_in_bits,
    );

    let net_rx_rate_live = s.res_live.net_rx_rate.clone();
    let net_rx_total_live = s.res_live.net_rx_total.clone();
    let net_tx_rate_live = s.res_live.net_tx_rate.clone();
    let net_tx_total_live = s.res_live.net_tx_total.clone();
    let net_footer = rune::memo("net-footer-memo", dark, move || {
        let net_badge = |ic: &'static rune::Icon,
                         color: Color,
                         title: &'static str,
                         total_label: &'static str,
                         rate_live: LiveText,
                         total_live: LiveText| {
            row()
                .grow(1.0)
                .gap(12.0)
                .center_y()
                .child(
                    el().size(34.0, 34.0)
                        .radius(17.0)
                        .fill(Color { a: 0.14, ..color })
                        .center()
                        .child(icon(ic, 18.0).color(color)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            row()
                                .gap(12.0)
                                .center_y()
                                .child(
                                    text(title)
                                        .font(TextStyle::new(12.5, 400.0))
                                        .color(text_muted),
                                )
                                .child(
                                    text(rate_live.get().as_ref())
                                        .font(TextStyle::new(12.5, 400.0).features("'tnum' 1"))
                                        .color(text_base)
                                        .single_line()
                                        .live_text_reflow(&rate_live),
                                ),
                        )
                        .child(
                            row()
                                .gap(12.0)
                                .center_y()
                                .child(
                                    text(total_label)
                                        .font(TextStyle::new(12.0, 400.0))
                                        .color(text_muted),
                                )
                                .child(
                                    text(total_live.get().as_ref())
                                        .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                                        .color(text_base)
                                        .single_line()
                                        .live_text_reflow(&total_live),
                                ),
                        ),
                )
        };
        row()
            .w_full()
            .px(8.0)
            .gap(32.0)
            .child(net_badge(
                &icons::ARROW_DOWN,
                p.chart_net_rx,
                "正在接收",
                "总计已接收",
                net_rx_rate_live,
                net_rx_total_live,
            ))
            .child(net_badge(
                &icons::ARROW_UP,
                p.chart_net_tx,
                "正在发送",
                "总计已发送",
                net_tx_rate_live,
                net_tx_total_live,
            ))
    });

    let net_card = chart_card(
        k,
        p,
        ChartCardSpec {
            key: "net",
            title: "网络",
            open: s.net_open,
            on_toggle: |s: &mut State, tx: &mut Tx| {
                s.net_open = !s.net_open;
                s.charts_dirty = true;
                tx.request_poll();
            },
            summary_live: s.res_live.net_summary.clone(),
            chart: &s.net_chart,
            height: chart_h,
            right_gutter: 92.0,
            ticks: net_ticks,
            pts,
            interval: prefs.res_interval,
            footer: Some(net_footer),
            reduced_motion,
            reduced_transparency,
        },
    );

    // 磁盘
    let disk_peak = res
        .history
        .iter()
        .rev()
        .take(pts + 1)
        .flat_map(|pt| [pt.disk_read_bytes_per_sec, pt.disk_write_bytes_per_sec])
        .fold(1024.0_f64, f64::max);
    let disk_max = (disk_peak * 1.15).max(1024.0);
    let disk_ticks = rate_ticks(
        disk_max,
        if compact { 2 } else { 4 },
        prefs.resources_iec,
        false,
    );
    let disk_read_live = s.res_live.disk_read_rate.clone();
    let disk_write_live = s.res_live.disk_write_rate.clone();
    let k_disk = k.clone();
    let disk_footer = rune::memo("disk-footer-memo", dark, move || {
        row()
            .w_full()
            .px(8.0)
            .gap(32.0)
            .child(legend_item_live(
                &k_disk,
                p.chart_disk_read,
                "读取",
                &disk_read_live,
            ))
            .child(legend_item_live(
                &k_disk,
                p.chart_disk_write,
                "写入",
                &disk_write_live,
            ))
    });

    let disk_card = chart_card(
        k,
        p,
        ChartCardSpec {
            key: "disk",
            title: "磁盘",
            open: s.disk_open,
            on_toggle: |s: &mut State, tx: &mut Tx| {
                s.disk_open = !s.disk_open;
                s.charts_dirty = true;
                tx.request_poll();
            },
            summary_live: s.res_live.disk_summary.clone(),
            chart: &s.disk_chart,
            height: chart_h,
            right_gutter: 92.0,
            ticks: disk_ticks,
            pts,
            interval: prefs.res_interval,
            footer: Some(disk_footer),
            reduced_motion,
            reduced_transparency,
        },
    );

    col()
        .key("resources")
        .w_full()
        .gap(8.0)
        .child(cpu_card)
        .child(mem_card)
        .child(net_card)
        .child(disk_card)
}

// ---- 进程页 ----

fn state_badge(k: &Kit, state: ProcessState, label: &'static str) -> El {
    let (fg, bg) = match state {
        ProcessState::Running => (
            k.c.success.icon,
            Color {
                a: 0.14,
                ..k.c.success.icon
            },
        ),
        ProcessState::Stopped => (
            k.c.warning.icon,
            Color {
                a: 0.16,
                ..k.c.warning.icon
            },
        ),
        ProcessState::Zombie => (
            k.c.danger.icon,
            Color {
                a: 0.14,
                ..k.c.danger.icon
            },
        ),
        _ => (k.c.text_muted, k.c.layer_02),
    };
    el().px(8.0)
        .py(2.0)
        .radius(k.radius.md)
        .fill(bg)
        .border(1.0, k.c.border_base)
        .child(text(label).font(TextStyle::new(11.0, 500.0)).color(fg))
}

fn process_columns(cfg: &ProcessColumnsConfig) -> Vec<TableColumn> {
    let mut cols = Vec::new();
    if cfg.name {
        cols.push(
            sort_key_column(ProcessSortKey::Name, "名称")
                .flex(2.0)
                .min(200.0),
        );
    }
    if cfg.cpu {
        cols.push(
            TableColumn::new(ProcessSortKey::Cpu.as_key(), "% CPU")
                .width(90.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.pid {
        cols.push(
            TableColumn::new(ProcessSortKey::Pid.as_key(), "ID")
                .width(76.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.user {
        cols.push(
            TableColumn::new(ProcessSortKey::User.as_key(), "用户")
                .width(96.0)
                .sortable(),
        );
    }
    if cfg.state {
        cols.push(
            TableColumn::new(ProcessSortKey::State.as_key(), "状态")
                .width(92.0)
                .sortable(),
        );
    }
    if cfg.memory {
        cols.push(
            TableColumn::new(ProcessSortKey::Memory.as_key(), "内存")
                .width(96.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.virtual_mem {
        cols.push(
            TableColumn::new(ProcessSortKey::VirtualMemory.as_key(), "虚拟内存")
                .width(104.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.resident_mem {
        cols.push(
            TableColumn::new(ProcessSortKey::ResidentMemory.as_key(), "常驻内存")
                .width(104.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.shared_mem {
        cols.push(
            TableColumn::new(ProcessSortKey::SharedMemory.as_key(), "共享内存")
                .width(104.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.disk_read_total {
        cols.push(
            TableColumn::new(ProcessSortKey::DiskReadTotal.as_key(), "磁盘读取总计")
                .width(124.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.disk_write_total {
        cols.push(
            TableColumn::new(ProcessSortKey::DiskWriteTotal.as_key(), "磁盘写入总计")
                .width(124.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.disk_read_rate {
        cols.push(
            TableColumn::new(ProcessSortKey::DiskReadRate.as_key(), "磁盘读取")
                .width(104.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.disk_write_rate {
        cols.push(
            TableColumn::new(ProcessSortKey::DiskWriteRate.as_key(), "磁盘写入")
                .width(104.0)
                .align(rune::Align::End)
                .sortable(),
        );
    }
    if cfg.priority {
        cols.push(
            TableColumn::new(ProcessSortKey::Priority.as_key(), "优先级")
                .width(88.0)
                .sortable(),
        );
    }
    cols
}

pub fn processes_view(s: &State, k: &Kit) -> El {
    let filter_label = format!("{}：{} 个", s.proc_filter.label(), s.procs.len());
    let proc_filter = s.proc_filter;
    let show_deps = s.show_dependencies;
    let k_controls = k.clone();
    let filter_controls = rune::memo(
        "proc-filter-memo",
        (proc_filter, show_deps, k.dark),
        move || {
            row()
                .gap(8.0)
                .center_y()
                .child(
                    SegmentedControl::new(
                        &[
                            ProcessFilter::Active.label(),
                            ProcessFilter::All.label(),
                            ProcessFilter::Mine.label(),
                        ],
                        Some(match proc_filter {
                            ProcessFilter::Active => 0,
                            ProcessFilter::All => 1,
                            ProcessFilter::Mine => 2,
                        }),
                    )
                    .key("proc-filter")
                    .fit()
                    .on_pick(|s: &mut State, i, tx: &mut Tx| {
                        s.proc_filter = match i {
                            0 => ProcessFilter::Active,
                            1 => ProcessFilter::All,
                            _ => ProcessFilter::Mine,
                        };
                        s.procs = visible_procs(s);
                        tx.request_poll();
                    })
                    .build(&k_controls),
                )
                .child(
                    IconButton::new(&icons::GIT_FORK)
                        .variant(if show_deps {
                            IconButtonVariant::Outline
                        } else {
                            IconButtonVariant::GhostMuted
                        })
                        .pressed(show_deps)
                        .label("显示依赖关系")
                        .help("显示依赖关系")
                        .shortcut("Ctrl+D")
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            s.show_dependencies = !s.show_dependencies;
                            s.procs = visible_procs(s);
                            tx.request_poll();
                        })
                        .build(&k_controls),
                )
        },
    );

    let mut toolbar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(filter_controls)
        .child(el().grow(1.0));

    if s.proc_search_open {
        toolbar = toolbar
            .child(
                TextInput::new(&s.search)
                    .placeholder("搜索进程名、PID、用户或命令行…")
                    .leading_icon(&icons::SEARCH)
                    .width(Some(320.0))
                    .on_edit(|s: &mut State| &mut s.search)
                    .build(k),
            )
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .label("关闭搜索栏")
                    .help("关闭搜索栏")
                    .on_press(|s: &mut State| {
                        s.proc_search_open = false;
                    })
                    .build(k),
            );
    }

    toolbar = toolbar.child(
        IconButton::new(&icons::REFRESH)
            .variant(IconButtonVariant::GhostMuted)
            .label("立即刷新")
            .help("立即刷新")
            .shortcut("Ctrl+R")
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.request_refresh_all();
                tx.request_poll();
            })
            .build(k),
    );

    let iec = s.prefs.processes_iec;
    let show_tree = s.show_dependencies && s.search.text.trim().is_empty();
    let proc_table_style = TableStyle {
        font: TextStyle::new(12.0, 400.0),
        mono: TextStyle::new(12.0, 400.0).features("'tnum' 1"),
        header_font: TextStyle::new(12.0, 600.0),
        ..TableStyle::from_kit(k)
    };

    let mut table = Table::new(
        |s: &State| &s.table,
        |s: &mut State| &mut s.table,
        |s: &State| s.procs.len(),
        |s: &State, i| Cow::Owned(row_id_of(&s.procs[i].entry)),
    )
    .key("proc-table")
    .name("进程列表")
    .style(proc_table_style)
    .zebra(true)
    .scroll_bar(true);

    for col_def in process_columns(&s.prefs.process_columns) {
        table = table.column(col_def);
    }

    if show_tree {
        table = table
            .tree_column(ProcessSortKey::Name.as_key())
            .tree_indent(16.0)
            .row_nesting(|s: &State, i| {
                let item = &s.procs[i];
                if item.has_children {
                    TableRowNesting::branch(item.depth as u32, item.expanded)
                } else {
                    TableRowNesting::leaf(item.depth as u32)
                }
            })
            .on_toggle(|s: &mut State, row_id, _open, _tx| {
                if let Some((pid_str, _)) = row_id.split_once(':')
                    && let Ok(pid) = pid_str.parse::<i32>()
                {
                    if !s.collapsed_pids.remove(&pid) {
                        s.collapsed_pids.insert(pid);
                    }
                    s.procs = visible_procs(s);
                }
            });
    }

    let table = table
        .cell(move |s: &State, i, col| {
            let p = &s.procs[i].entry;
            match ProcessSortKey::from_key(col) {
                Some(ProcessSortKey::Name) => Cell::text(p.name.clone()),
                Some(ProcessSortKey::Cpu) => Cell::text(if p.cpu_percent < 0.05 {
                    "—".to_owned()
                } else {
                    format!("{:.1}%", p.cpu_percent)
                })
                .mono(),
                Some(ProcessSortKey::Pid) => Cell::text(p.pid.to_string()).mono(),
                Some(ProcessSortKey::User) => Cell::text(p.user.clone()).muted(),
                Some(ProcessSortKey::State) => {
                    let badge_k = Kit::neutral(s.dark.get());
                    Cell::el(state_badge(&badge_k, p.state, p.state.label()))
                }
                Some(ProcessSortKey::Memory) => {
                    Cell::text(TelemetryFormat::bytes(p.memory_bytes, iec)).mono()
                }
                Some(ProcessSortKey::VirtualMemory) => {
                    Cell::text(TelemetryFormat::bytes(p.virtual_bytes, iec)).mono()
                }
                Some(ProcessSortKey::ResidentMemory) => {
                    Cell::text(TelemetryFormat::bytes(p.resident_bytes, iec)).mono()
                }
                Some(ProcessSortKey::SharedMemory) => {
                    Cell::text(TelemetryFormat::bytes(p.shared_bytes, iec)).mono()
                }
                Some(ProcessSortKey::DiskReadTotal) => Cell::text(
                    p.disk_read_total
                        .map(|v| TelemetryFormat::bytes(v, iec))
                        .unwrap_or_else(|| "N/A".to_owned()),
                )
                .mono(),
                Some(ProcessSortKey::DiskWriteTotal) => Cell::text(
                    p.disk_write_total
                        .map(|v| TelemetryFormat::bytes(v, iec))
                        .unwrap_or_else(|| "N/A".to_owned()),
                )
                .mono(),
                Some(ProcessSortKey::DiskReadRate) => Cell::text(
                    p.disk_read_rate
                        .filter(|&r| r >= 1.0)
                        .map(|r| TelemetryFormat::rate(r, iec, false))
                        .unwrap_or_else(|| "—".to_owned()),
                )
                .mono(),
                Some(ProcessSortKey::DiskWriteRate) => Cell::text(
                    p.disk_write_rate
                        .filter(|&r| r >= 1.0)
                        .map(|r| TelemetryFormat::rate(r, iec, false))
                        .unwrap_or_else(|| "—".to_owned()),
                )
                .mono(),
                Some(ProcessSortKey::Priority) => Cell::text(p.priority_label()).muted(),
                None => Cell::text(""),
            }
        })
        .row(|s: &State, i, row_el| {
            let id = row_id_of(&s.procs[i].entry);
            let identity = s.procs[i].entry.identity();
            row_el.on_secondary_press(move |s: &mut State, press: PointerPress, _tx: &mut Tx| {
                if !s.table.is_selected(&id) {
                    s.table.select(id.clone());
                }
                s.selected_id = Some(id.clone());
                s.proc_menu_target = Some(identity);
                s.proc_menu_at = (press.x, press.y);
                s.proc_menu.open();
            })
        })
        .on_select(|s: &mut State, id, _tx| {
            s.selected_id = Some(id.to_owned());
        })
        .on_open(|s: &mut State, id, _tx| {
            s.selected_id = Some(id.to_owned());
            if let Some(identity) = s.selected_identity() {
                s.open_process_dialog(DialogKind::Process(identity));
            }
        })
        .on_sort(|s: &mut State, col, dir, _tx| {
            if let Some(key) = ProcessSortKey::from_key(col) {
                s.sort = Some((key, dir));
                s.procs = visible_procs(s);
            }
        })
        .build(s, k)
        .grow(1.0)
        .min_h(0.0);

    let has_sel = s.selected_identity().is_some();
    let bottom = row()
        .w_full()
        .pt(2.0)
        .center_y()
        .justify_between()
        .child(
            Button::new("结束进程")
                .variant(ButtonVariant::Danger)
                .leading(icon(&icons::OCTAGON_X, 14.0))
                .disabled(!has_sel)
                .on_press(|s: &mut State| {
                    if let Some(id) = s.selected_identity() {
                        s.request_signal(id, crate::sys::ProcessSignal::Term);
                    }
                })
                .build(k),
        )
        .child(
            text(filter_label)
                .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
                .color(k.c.text_muted),
        )
        .child(
            Button::new("属性")
                .variant(ButtonVariant::Neutral)
                .leading(icon(&icons::INFO, 14.0))
                .disabled(!has_sel)
                .on_press(|s: &mut State| {
                    if let Some(id) = s.selected_identity() {
                        s.open_process_dialog(DialogKind::Process(id));
                    }
                })
                .build(k),
        );

    col()
        .key("processes")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(card_frame(k).grow(1.0).min_h(0.0).child(table))
        .child(bottom)
}

// ---- 文件系统页 ----

fn fs_columns(cfg: &FsColumnsConfig) -> Vec<TableColumn> {
    let mut cols = Vec::new();
    if cfg.device {
        cols.push(sort_key_column(FsSortKey::Device, "设备").width(180.0));
    }
    if cfg.directory {
        cols.push(
            sort_key_column(FsSortKey::Directory, "目录")
                .flex(1.4)
                .min(160.0),
        );
    }
    if cfg.fs_type {
        cols.push(sort_key_column(FsSortKey::Type, "类型").width(84.0));
    }
    if cfg.total {
        cols.push(
            sort_key_column(FsSortKey::Total, "总计")
                .width(96.0)
                .align(rune::Align::End),
        );
    }
    if cfg.free {
        cols.push(
            sort_key_column(FsSortKey::Free, "空闲")
                .width(96.0)
                .align(rune::Align::End),
        );
    }
    if cfg.available {
        cols.push(
            sort_key_column(FsSortKey::Available, "可用")
                .width(96.0)
                .align(rune::Align::End),
        );
    }
    if cfg.used {
        cols.push(
            sort_key_column(FsSortKey::Used, "已用")
                .width(96.0)
                .align(rune::Align::End),
        );
    }
    cols.push(
        sort_key_column(FsSortKey::Percent, "使用率")
            .flex(1.2)
            .min(180.0),
    );
    cols
}

pub fn filesystems_view(s: &State, k: &Kit, dark: bool) -> El {
    let p = ThemePalette::for_mode(dark);
    let iec = s.prefs.resources_iec;
    // 在单次视图构建内计算并复用排序结果，避免每个 cell 重复克隆整张文件系统表。
    let fs_rows = std::rc::Rc::new(visible_filesystems(s));
    let fs_len = fs_rows.clone();
    let fs_id = fs_rows.clone();
    let fs_cell = fs_rows.clone();
    let fs_table_style = TableStyle {
        font: TextStyle::new(12.5, 400.0),
        mono: TextStyle::new(12.5, 400.0).features("'tnum' 1"),
        header_font: TextStyle::new(12.0, 600.0),
        ..TableStyle::from_kit(k)
    };

    let mut table = Table::new(
        |s: &State| &s.fs_table,
        |s: &mut State| &mut s.fs_table,
        move |_: &State| fs_len.len(),
        move |_: &State, i| Cow::Owned(fs_id[i].mount_point.display().to_string()),
    )
    .key("fs-table")
    .name("文件系统列表")
    .style(fs_table_style)
    .zebra(true)
    .scroll_bar(true);

    for col_def in fs_columns(&s.prefs.fs_columns) {
        table = table.column(col_def);
    }

    let sm_radius = k.radius.sm;
    let table = table
        .cell(move |_: &State, i, col| {
            let f = &fs_cell[i];
            match FsSortKey::from_key(col) {
                Some(FsSortKey::Device) => Cell::el(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::DISC, 14.0).color(p.muted))
                        .child(
                            text(f.device.clone())
                                .font(TextStyle::new(12.5, 400.0))
                                .color(p.text)
                                .single_line()
                                .elide_middle(),
                        ),
                ),
                Some(FsSortKey::Directory) => Cell::el(
                    row().w_full().center_y().child(
                        text(f.mount_point.display().to_string())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(p.text)
                            .single_line()
                            .elide_middle(),
                    ),
                ),
                Some(FsSortKey::Type) => Cell::text(f.fs_type.clone()).muted(),
                Some(FsSortKey::Total) => {
                    Cell::text(TelemetryFormat::bytes(f.total_bytes, iec)).mono()
                }
                Some(FsSortKey::Free) => {
                    Cell::text(TelemetryFormat::bytes(f.free_bytes, iec)).mono()
                }
                Some(FsSortKey::Available) => {
                    Cell::text(TelemetryFormat::bytes(f.available_bytes, iec)).mono()
                }
                Some(FsSortKey::Used) => {
                    Cell::text(TelemetryFormat::bytes(f.used_bytes, iec)).mono()
                }
                Some(FsSortKey::Percent) => {
                    let pct = f.used_percent();
                    let tone = p.capacity_tone(pct);
                    let pct_f = (pct / 100.0).clamp(0.0, 1.0) as f32;
                    let inner_r = (sm_radius - 1.0).max(0.0);
                    // 外层 `clip_rounded` 沿边框内侧（padding box）裁剪，内层再内缩 1pt，
                    // 确保 0%<pct<5% 与 100% 时填充均不压住外框 1pt 描边且圆角贴合。
                    let mut track = el()
                        .w_full()
                        .h(18.0)
                        .radius(sm_radius)
                        .fill(p.bar_track)
                        .border(1.0, p.border)
                        .clip_rounded(sm_radius);
                    if pct_f > 0.0 {
                        track = track.child(
                            el().pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                                .clip_rounded(inner_r)
                                .child(el().h_full().w_frac(pct_f).radius(inner_r).fill(tone)),
                        );
                    }
                    Cell::el(
                        track.child(
                            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                                .center()
                                .child(
                                    text(format!("{pct:.0}%"))
                                        .font(TextStyle::new(11.0, 600.0).features("'tnum' 1"))
                                        .color(if pct >= 56.0 { p.primary_fg } else { p.text }),
                                ),
                        ),
                    )
                }
                None => Cell::text(""),
            }
        })
        .on_sort(|s: &mut State, col, dir, _tx| {
            if let Some(key) = FsSortKey::from_key(col) {
                s.fs_sort = Some((key, dir));
            }
        })
        .build(s, k)
        .grow(1.0)
        .min_h(0.0);

    col()
        .key("filesystems")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(card_frame(k).grow(1.0).min_h(0.0).child(table))
}
