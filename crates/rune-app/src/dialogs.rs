//! 弹窗体系（首选项三标签页、确认框、进程属性 4 分组、内存映射、打开的文件、亲和性、
//! 优先级、搜索打开的文件、键盘快捷键、关于系统监视器）与主菜单/右键菜单。

use rune::{
    Anim, Color, Curve, Easing, El, Icon, ScrollSpec, TextStyle, Transition, Tx, col, el, icon,
    row, text,
};
use rune_kit::headless::Dialog as HeadlessDialog;
use rune_kit::{
    Button, ButtonVariant, Checkbox, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
    NumberField, NumberFieldState, Placement, Slider, Switch, TextInput,
};

use crate::icons;
use crate::state::{DialogKind, Prefs, PrefsTab, State, Tab, ThemeMode, ToastTone, visible_procs};
use crate::sys::linux::SystemClock;
use crate::sys::{PriorityLevel, ProcessFilter, ProcessIdentity, ProcessSignal, TelemetryFormat};
use crate::theme::{BlurTokens, ThemePalette};
use crate::views::{nav_segmented_control, solid_rule};

#[derive(Clone, Copy, PartialEq, Eq)]
enum KvValueStyle {
    Plain,
    Tabular,
    Mono,
}

fn kv_row(k: &Kit, label: &str, value: String, style: KvValueStyle) -> El {
    let val_el = match style {
        KvValueStyle::Plain => text(value)
            .font(TextStyle::new(12.5, 500.0))
            .color(k.c.text_base)
            .single_line(),
        KvValueStyle::Tabular => text(value)
            .font(TextStyle::new(12.5, 500.0).features("'tnum' 1"))
            .color(k.c.text_base)
            .single_line(),
        KvValueStyle::Mono => text(value)
            .font(TextStyle::new(12.5, 500.0).mono())
            .color(k.c.text_base)
            .single_line(),
    };
    row()
        .w_full()
        .min_h(26.0)
        .center_y()
        .justify_between()
        .gap(16.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 400.0))
                .color(k.c.text_muted),
        )
        .child(val_el)
}

fn kv_block(k: &Kit, label: &str, value: String, style: KvValueStyle) -> El {
    let val_el = match style {
        KvValueStyle::Mono => text(value)
            .font(TextStyle::new(12.0, 400.0).mono())
            .color(k.c.text_muted)
            .wrap(),
        KvValueStyle::Tabular => text(value)
            .font(TextStyle::new(12.0, 400.0).features("'tnum' 1"))
            .color(k.c.text_base)
            .wrap(),
        KvValueStyle::Plain => text(value)
            .font(TextStyle::new(12.0, 400.0))
            .color(k.c.text_base)
            .wrap(),
    };
    col()
        .w_full()
        .gap(4.0)
        .py(4.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, 500.0))
                .color(k.c.text_muted),
        )
        .child(val_el)
}

fn pref_row(k: &Kit, title: &str, subtitle: Option<&str>, control: El) -> El {
    let mut left = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(title.to_owned())
            .font(TextStyle::new(13.0, 500.0))
            .color(k.c.text_base),
    );
    if let Some(sub) = subtitle {
        left = left.child(
            text(sub.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(k.c.text_muted),
        );
    }
    row()
        .w_full()
        .min_h(44.0)
        .px(14.0)
        .py(10.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .child(left)
        .child(control)
}

fn pref_group(k: &Kit, title: &str, rows: Vec<El>) -> El {
    // 首选项分组卡片采用 `card`（白底），与 NSH `Controls::card_surface()` 一致；
    // 弹窗背景/标题栏使用 `surface` 形成层级对比，开关轨道与滑块边界更清晰。
    let mut card = col()
        .w_full()
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base);
    let count = rows.len();
    for (idx, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if idx + 1 < count {
            card = card.child(solid_rule(k.c.border_base));
        }
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(k.c.text_muted)
                .px(4.0),
        )
        .child(card)
}

fn padded_group(k: &Kit, title: &str, rows: Vec<El>) -> El {
    // 非 `pref_row` 内容（如 `prop_section` 键值对、`cols_grid` 勾选列表）自带内边距，
    // 与 `pref_row` 的 `px(14.0) py(10.0)` 对齐，避免文字与复选框贴死 1pt 卡片边框。
    let mut card = col()
        .w_full()
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .px(14.0)
        .py(8.0);
    let count = rows.len();
    for (idx, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if idx + 1 < count {
            card = card.child(solid_rule(k.c.border_base));
        }
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(k.c.text_muted)
                .px(4.0),
        )
        .child(card)
}

fn prop_section(k: &Kit, title: &str, rows: Vec<El>) -> El {
    padded_group(k, title, rows)
}

fn process_properties_body(s: &State, id: ProcessIdentity, k: &Kit) -> El {
    let Some(e) = s.proc_by_identity(id) else {
        return col().padding(16.0).child(
            text("该进程已退出。")
                .font(TextStyle::new(13.0, 400.0))
                .color(k.c.text_muted),
        );
    };
    let iec = s.prefs.processes_iec;
    let loading = s.dialog_loading && s.details.is_none();
    let d = s.details.as_ref();
    let writable = if loading {
        "正在读取…".to_owned()
    } else {
        d.map(|d| TelemetryFormat::bytes(d.writable_bytes, iec))
            .unwrap_or_else(|| "—".to_owned())
    };
    let sec_ctx = if loading {
        "正在读取…".to_owned()
    } else {
        d.map(|d| d.security_context.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("—")
            .to_owned()
    };
    let wchan = if loading {
        "正在读取…".to_owned()
    } else {
        d.map(|d| d.wait_channel.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("—")
            .to_owned()
    };
    let cgroup = if loading {
        "正在读取…".to_owned()
    } else {
        d.map(|d| d.cgroup.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("—")
            .to_owned()
    };

    col()
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .child(prop_section(
            k,
            "详细信息",
            vec![
                kv_row(k, "进程名称", e.name.clone(), KvValueStyle::Plain),
                kv_row(k, "用户", e.user.clone(), KvValueStyle::Plain),
                kv_row(
                    k,
                    "内存",
                    TelemetryFormat::bytes(e.memory_bytes, iec),
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "虚拟内存",
                    TelemetryFormat::bytes(e.virtual_bytes, iec),
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "常驻内存",
                    TelemetryFormat::bytes(e.resident_bytes, iec),
                    KvValueStyle::Tabular,
                ),
                kv_row(k, "可写内存", writable, KvValueStyle::Tabular),
                kv_row(
                    k,
                    "共享内存",
                    TelemetryFormat::bytes(e.shared_bytes, iec),
                    KvValueStyle::Tabular,
                ),
            ],
        ))
        .child(prop_section(
            k,
            "状态",
            vec![
                kv_row(k, "状态", e.state.label().to_owned(), KvValueStyle::Plain),
                kv_row(
                    k,
                    "% CPU",
                    if e.cpu_percent < 0.05 {
                        "0.0%".to_owned()
                    } else {
                        format!("{:.1}%", e.cpu_percent)
                    },
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "CPU 时间",
                    TelemetryFormat::cpu_time(e.cpu_time_ticks, SystemClock::clk_tck()),
                    KvValueStyle::Tabular,
                ),
                kv_row(k, "优先级", e.priority_description(), KvValueStyle::Plain),
                kv_row(k, "ID", e.pid.to_string(), KvValueStyle::Tabular),
                kv_row(
                    k,
                    "启动时间",
                    TelemetryFormat::started_at(e.started_at_unix),
                    KvValueStyle::Tabular,
                ),
                kv_row(k, "安全上下文", sec_ctx, KvValueStyle::Plain),
            ],
        ))
        .child(prop_section(
            k,
            "使用情况",
            vec![
                kv_row(
                    k,
                    "磁盘读取总计",
                    e.disk_read_total
                        .map(|v| TelemetryFormat::bytes(v, iec))
                        .unwrap_or_else(|| "N/A".to_owned()),
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "磁盘写入总计",
                    e.disk_write_total
                        .map(|v| TelemetryFormat::bytes(v, iec))
                        .unwrap_or_else(|| "N/A".to_owned()),
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "磁盘读取",
                    e.disk_read_rate
                        .filter(|&r| r >= 1.0)
                        .map(|r| TelemetryFormat::rate(r, iec, false))
                        .unwrap_or_else(|| "—".to_owned()),
                    KvValueStyle::Tabular,
                ),
                kv_row(
                    k,
                    "磁盘写入",
                    e.disk_write_rate
                        .filter(|&r| r >= 1.0)
                        .map(|r| TelemetryFormat::rate(r, iec, false))
                        .unwrap_or_else(|| "—".to_owned()),
                    KvValueStyle::Tabular,
                ),
            ],
        ))
        .child(prop_section(
            k,
            "进程信息",
            vec![
                kv_block(
                    k,
                    "命令行",
                    if e.cmdline.is_empty() {
                        e.name.clone()
                    } else {
                        e.cmdline.clone()
                    },
                    KvValueStyle::Mono,
                ),
                kv_block(k, "等候频道", wchan, KvValueStyle::Mono),
                kv_block(k, "控制组", cgroup, KvValueStyle::Mono),
            ],
        ))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .h(430.0)
}

fn dialog_panel(
    k: &Kit,
    p: &ThemePalette,
    title: &str,
    center_tabs: Option<El>,
    width: f32,
    body: El,
    footer: Option<El>,
) -> El {
    let mut header_left = row()
        .key("dialog-header-left")
        .grow(1.0)
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(
            text(title.to_owned())
                .key("dialog-title")
                .font(TextStyle::new(15.0, 600.0))
                .color(k.c.text_base),
        );
    if let Some(tabs) = center_tabs {
        header_left = header_left.child(tabs);
    }

    let header = row()
        .key("dialog-header")
        .w_full()
        .min_h(48.0)
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .fill(k.c.layer_02)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_base)
        .child(header_left)
        .child(
            IconButton::new(&icons::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .label("关闭")
                .help("关闭 (Esc)")
                .on_press(|s: &mut State| {
                    s.close_dialog();
                })
                .build(k),
        );

    let mut panel = col()
        .key("dialog-panel")
        .w(width)
        .radius(k.radius.md)
        .fill(k.c.page)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 28.0, p.shadow_color)
        .clip_rounded(k.radius.md)
        .child(header)
        .child(body.key("dialog-body"));
    if let Some(foot) = footer {
        panel = panel.child(
            row()
                .key("dialog-footer")
                .w_full()
                .px(16.0)
                .py(10.0)
                .gap(8.0)
                .center_y()
                .justify_end()
                .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_base)
                .child(foot),
        );
    }
    panel
}

struct StepperSpec {
    label: &'static str,
    range: (f64, f64),
    step: f64,
    decimals: u8,
}

fn stepper_button(
    k: &Kit,
    key: String,
    btn_label: String,
    ic: &'static Icon,
    disabled: bool,
    delta: f64,
    handler: impl Fn(&mut State, f64, &mut Tx) + 'static,
) -> El {
    let mut b = el()
        .key(key)
        .role("button")
        .label(btn_label)
        .size(28.0, 28.0)
        .radius(k.radius.md)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .center()
        .child(icon(ic, 13.0).color(k.c.text_base).a11y_hidden());
    if disabled {
        b = b.disabled(true).opacity(0.45);
    } else {
        b = b
            .hover_fill(k.c.hover)
            .press_scale(0.95)
            .focusable(true)
            .focus_ring(2.0, 1.0, k.c.border_focus)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                handler(s, delta, tx);
            });
    }
    b
}

/// 对齐 NSH `Controls::step_number_input` 的 `[−] [数值输入框] [+]` 分离式步进控件。
fn split_stepper(
    k: &Kit,
    state: &NumberFieldState,
    spec: StepperSpec,
    on_step: impl Fn(&mut State, f64, &mut Tx) + Clone + 'static,
    on_set: impl Fn(&mut State, f64, &mut Tx) + Clone + 'static,
) -> El {
    let StepperSpec {
        label,
        range: (min, max),
        step,
        decimals,
    } = spec;
    let cur = state.value();
    let at_min = cur.is_some_and(|v| v <= min + 1e-6);
    let at_max = cur.is_some_and(|v| v >= max - 1e-6);

    let dec_btn = stepper_button(
        k,
        format!("{label}-dec"),
        format!("减少{label}"),
        &icons::MINUS,
        at_min,
        -step,
        on_step.clone(),
    );
    let inc_btn = stepper_button(
        k,
        format!("{label}-inc"),
        format!("增加{label}"),
        &icons::PLUS,
        at_max,
        step,
        on_step,
    );

    let input = NumberField::new(state)
        .label(label)
        .range(min..=max)
        .step(step)
        .decimals(decimals)
        .stepper(false)
        .width(Some(64.0))
        .on_change_tx(move |s: &mut State, v, tx: &mut Tx| {
            if let Some(val) = v {
                on_set(s, val.clamp(min, max), tx);
            }
        })
        .build(k);

    row()
        .gap(4.0)
        .center_y()
        .child(dec_btn)
        .child(input)
        .child(inc_btn)
}

fn preferences_body(s: &State, tab: PrefsTab, k: &Kit) -> El {
    let prefs = &s.prefs;
    match tab {
        PrefsTab::Resources => {
            let p = ThemePalette::for_mode(k.dark);
            let theme_seg = nav_segmented_control(
                "pref-theme",
                &["跟随系统", "浅色", "深色"],
                &[&icons::MONITOR, &icons::SUN, &icons::MOON],
                prefs.theme as usize,
                k,
                p,
                |s: &mut State, i, tx: &mut Tx| {
                    s.prefs.theme = ThemeMode::from_usize(i);
                    tx.request_poll();
                },
            );

            let res_nf = split_stepper(
                k,
                &s.res_interval_nf,
                StepperSpec {
                    label: "资源页更新间隔秒数",
                    range: (0.25, 10.0),
                    step: 0.25,
                    decimals: 2,
                },
                |s: &mut State, delta, tx: &mut Tx| {
                    let next = (s.prefs.res_interval + delta).clamp(0.25, 10.0);
                    let rounded = (next * 100.0).round() / 100.0;
                    s.prefs.res_interval = rounded;
                    s.res_interval_nf.set_value(Some(rounded));
                    tx.request_poll();
                },
                |s: &mut State, val, tx: &mut Tx| {
                    let rounded = (val * 100.0).round() / 100.0;
                    s.prefs.res_interval = rounded;
                    tx.request_poll();
                },
            );

            let pts_slider = row()
                .gap(10.0)
                .center_y()
                .child(
                    Slider::new("pref-points", prefs.chart_points as f32)
                        .label("图表数据点数")
                        .range(20.0..=180.0)
                        .step(10.0)
                        .hide_label()
                        .width(150.0)
                        .on_change(|s: &mut State, v, _done| {
                            let pts = (v.round() as usize).clamp(20, 180);
                            if s.prefs.chart_points != pts {
                                s.prefs.chart_points = pts;
                                if let Ok(mut guard) = s.res_sampler.lock() {
                                    guard.set_history_points(pts);
                                }
                            }
                        })
                        .build(k),
                )
                .child(
                    row().w(30.0).justify_end().child(
                        text(format!("{}", prefs.chart_points))
                            .font(TextStyle::new(12.5, 400.0).features("'tnum' 1"))
                            .color(k.c.text_base),
                    ),
                );

            col()
                .w_full()
                .padding(16.0)
                .gap(14.0)
                .child(pref_group(
                    k,
                    "常规",
                    vec![
                        pref_row(k, "界面外观", Some("支持浅色与深色模式"), theme_seg),
                        pref_row(k, "更新间隔秒数(U)", None, res_nf),
                        pref_row(k, "图表数据点数(C)", None, pts_slider),
                        pref_row(
                            k,
                            "用平滑曲线图样式绘制图表(M)",
                            None,
                            Switch::new(prefs.smooth_curves)
                                .label("平滑曲线")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.smooth_curves = !s.prefs.smooth_curves
                                })
                                .build(k),
                        ),
                    ],
                ))
                .child(pref_group(
                    k,
                    "CPU",
                    vec![pref_row(
                        k,
                        "以堆积面积图样式绘制 CPU 图表(D)",
                        None,
                        Switch::new(prefs.cpu_stacked_area)
                            .label("CPU 堆积面积图")
                            .hide_label()
                            .on_toggle(|s: &mut State| {
                                s.prefs.cpu_stacked_area = !s.prefs.cpu_stacked_area;
                            })
                            .build(k),
                    )],
                ))
                .child(pref_group(
                    k,
                    "内存和交换空间",
                    vec![
                        pref_row(
                            k,
                            "以 IEC 标准显示内存和交换空间",
                            Some("使用 1024 进制单位（GiB / MiB）"),
                            Switch::new(prefs.resources_iec)
                                .label("资源 IEC 单位")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.resources_iec = !s.prefs.resources_iec;
                                })
                                .build(k),
                        ),
                        pref_row(
                            k,
                            "以对数尺度显示内存",
                            None,
                            Switch::new(prefs.memory_logarithmic)
                                .label("内存对数尺度")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.memory_logarithmic = !s.prefs.memory_logarithmic;
                                })
                                .build(k),
                        ),
                    ],
                ))
                .child(pref_group(
                    k,
                    "网络",
                    vec![pref_row(
                        k,
                        "以比特为单位显示网络速度(S)",
                        None,
                        Switch::new(prefs.network_in_bits)
                            .label("网络比特单位")
                            .hide_label()
                            .on_toggle(|s: &mut State| {
                                s.prefs.network_in_bits = !s.prefs.network_in_bits;
                            })
                            .build(k),
                    )],
                ))
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .h(505.0)
        }

        PrefsTab::Processes => {
            let proc_nf = split_stepper(
                k,
                &s.proc_interval_nf,
                StepperSpec {
                    label: "进程页更新间隔秒数",
                    range: (0.5, 30.0),
                    step: 0.5,
                    decimals: 1,
                },
                |s: &mut State, delta, tx: &mut Tx| {
                    let next = (s.prefs.proc_interval + delta).clamp(0.5, 30.0);
                    let rounded = (next * 10.0).round() / 10.0;
                    s.prefs.proc_interval = rounded;
                    s.proc_interval_nf.set_value(Some(rounded));
                    tx.request_poll();
                },
                |s: &mut State, val, tx: &mut Tx| {
                    let rounded = (val * 10.0).round() / 10.0;
                    s.prefs.proc_interval = rounded;
                    tx.request_poll();
                },
            );

            let col_toggle = |_key: &str, label: &str, checked: bool, f: fn(&mut Prefs)| -> El {
                Checkbox::new(checked)
                    .label(label)
                    .on_toggle(move |s: &mut State| f(&mut s.prefs))
                    .build(k)
            };

            let cols_grid = col()
                .w_full()
                .gap(8.0)
                .child(col_toggle(
                    "pcol-name",
                    "进程名称",
                    prefs.process_columns.name,
                    |p| p.process_columns.name = !p.process_columns.name,
                ))
                .child(col_toggle(
                    "pcol-user",
                    "用户",
                    prefs.process_columns.user,
                    |p| p.process_columns.user = !p.process_columns.user,
                ))
                .child(col_toggle(
                    "pcol-vmem",
                    "虚拟内存",
                    prefs.process_columns.virtual_mem,
                    |p| p.process_columns.virtual_mem = !p.process_columns.virtual_mem,
                ))
                .child(col_toggle(
                    "pcol-rmem",
                    "常驻内存",
                    prefs.process_columns.resident_mem,
                    |p| p.process_columns.resident_mem = !p.process_columns.resident_mem,
                ))
                .child(col_toggle(
                    "pcol-smem",
                    "共享内存",
                    prefs.process_columns.shared_mem,
                    |p| p.process_columns.shared_mem = !p.process_columns.shared_mem,
                ))
                .child(col_toggle(
                    "pcol-cpu",
                    "% CPU",
                    prefs.process_columns.cpu,
                    |p| p.process_columns.cpu = !p.process_columns.cpu,
                ))
                .child(col_toggle(
                    "pcol-pid",
                    "ID",
                    prefs.process_columns.pid,
                    |p| p.process_columns.pid = !p.process_columns.pid,
                ))
                .child(col_toggle(
                    "pcol-state",
                    "状态",
                    prefs.process_columns.state,
                    |p| p.process_columns.state = !p.process_columns.state,
                ))
                .child(col_toggle(
                    "pcol-mem",
                    "内存",
                    prefs.process_columns.memory,
                    |p| p.process_columns.memory = !p.process_columns.memory,
                ))
                .child(col_toggle(
                    "pcol-drtot",
                    "磁盘读取总计",
                    prefs.process_columns.disk_read_total,
                    |p| p.process_columns.disk_read_total = !p.process_columns.disk_read_total,
                ))
                .child(col_toggle(
                    "pcol-dwtot",
                    "磁盘写入总计",
                    prefs.process_columns.disk_write_total,
                    |p| p.process_columns.disk_write_total = !p.process_columns.disk_write_total,
                ))
                .child(col_toggle(
                    "pcol-drrate",
                    "磁盘读取",
                    prefs.process_columns.disk_read_rate,
                    |p| p.process_columns.disk_read_rate = !p.process_columns.disk_read_rate,
                ))
                .child(col_toggle(
                    "pcol-dwrate",
                    "磁盘写入",
                    prefs.process_columns.disk_write_rate,
                    |p| p.process_columns.disk_write_rate = !p.process_columns.disk_write_rate,
                ))
                .child(col_toggle(
                    "pcol-prio",
                    "优先级",
                    prefs.process_columns.priority,
                    |p| p.process_columns.priority = !p.process_columns.priority,
                ));

            col()
                .w_full()
                .padding(16.0)
                .gap(14.0)
                .child(pref_group(
                    k,
                    "行为",
                    vec![
                        pref_row(k, "更新间隔秒数(U)", None, proc_nf),
                        pref_row(
                            k,
                            "启用平滑刷新(N)",
                            Some("对进程 CPU% 进行平滑，降低列表抖动"),
                            Switch::new(prefs.smooth_refresh)
                                .label("平滑刷新")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.smooth_refresh = !s.prefs.smooth_refresh;
                                })
                                .build(k),
                        ),
                        pref_row(
                            k,
                            "在结束或杀死进程前发出警告(W)",
                            None,
                            Switch::new(prefs.warn_before_kill)
                                .label("杀进程前警告")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.warn_before_kill = !s.prefs.warn_before_kill;
                                })
                                .build(k),
                        ),
                        pref_row(
                            k,
                            "以除以 CPU 核心数的方式来显示进程的 CPU 百分比",
                            None,
                            Switch::new(prefs.divide_cpu_by_cores)
                                .label("按核心数平均 CPU")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.divide_cpu_by_cores = !s.prefs.divide_cpu_by_cores;
                                })
                                .build(k),
                        ),
                        pref_row(
                            k,
                            "以 IEC 标准显示进程内存",
                            None,
                            Switch::new(prefs.processes_iec)
                                .label("进程内存 IEC 单位")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.processes_iec = !s.prefs.processes_iec;
                                })
                                .build(k),
                        ),
                    ],
                ))
                .child(padded_group(k, "信息字段", vec![cols_grid]))
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .h(430.0)
        }

        PrefsTab::FileSystems => {
            let fs_nf = split_stepper(
                k,
                &s.fs_interval_nf,
                StepperSpec {
                    label: "文件系统页更新间隔秒数",
                    range: (1.0, 60.0),
                    step: 1.0,
                    decimals: 0,
                },
                |s: &mut State, delta, tx: &mut Tx| {
                    let next = (s.prefs.fs_interval + delta).clamp(1.0, 60.0);
                    let rounded = next.round();
                    s.prefs.fs_interval = rounded;
                    s.fs_interval_nf.set_value(Some(rounded));
                    tx.request_poll();
                },
                |s: &mut State, val, tx: &mut Tx| {
                    let rounded = val.round();
                    s.prefs.fs_interval = rounded;
                    tx.request_poll();
                },
            );

            let col_toggle = |_key: &str, label: &str, checked: bool, f: fn(&mut Prefs)| -> El {
                Checkbox::new(checked)
                    .label(label)
                    .on_toggle(move |s: &mut State| f(&mut s.prefs))
                    .build(k)
            };

            let cols_grid = col()
                .w_full()
                .gap(8.0)
                .child(col_toggle(
                    "fcol-dev",
                    "设备",
                    prefs.fs_columns.device,
                    |p| p.fs_columns.device = !p.fs_columns.device,
                ))
                .child(col_toggle(
                    "fcol-dir",
                    "目录",
                    prefs.fs_columns.directory,
                    |p| p.fs_columns.directory = !p.fs_columns.directory,
                ))
                .child(col_toggle(
                    "fcol-type",
                    "类型",
                    prefs.fs_columns.fs_type,
                    |p| p.fs_columns.fs_type = !p.fs_columns.fs_type,
                ))
                .child(col_toggle(
                    "fcol-total",
                    "总计",
                    prefs.fs_columns.total,
                    |p| p.fs_columns.total = !p.fs_columns.total,
                ))
                .child(col_toggle(
                    "fcol-free",
                    "空闲",
                    prefs.fs_columns.free,
                    |p| p.fs_columns.free = !p.fs_columns.free,
                ))
                .child(col_toggle(
                    "fcol-avail",
                    "可用",
                    prefs.fs_columns.available,
                    |p| p.fs_columns.available = !p.fs_columns.available,
                ))
                .child(col_toggle(
                    "fcol-used",
                    "已用",
                    prefs.fs_columns.used,
                    |p| p.fs_columns.used = !p.fs_columns.used,
                ));

            col()
                .w_full()
                .padding(16.0)
                .gap(14.0)
                .child(pref_group(
                    k,
                    "文件系统选项",
                    vec![
                        pref_row(k, "更新间隔秒数(U)", None, fs_nf),
                        pref_row(
                            k,
                            "显示所有文件系统(A)",
                            Some("包含 proc、sysfs、tmpfs 等虚拟挂载"),
                            Switch::new(prefs.show_all_filesystems)
                                .label("显示所有文件系统")
                                .hide_label()
                                .on_toggle(|s: &mut State| {
                                    s.prefs.show_all_filesystems = !s.prefs.show_all_filesystems;
                                    s.last_fs = f64::NEG_INFINITY;
                                })
                                .build(k),
                        ),
                    ],
                ))
                .child(padded_group(k, "信息字段", vec![cols_grid]))
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .h(430.0)
        }
    }
}

fn memory_maps_body(s: &State, id: ProcessIdentity, k: &Kit) -> El {
    let iec = s.prefs.processes_iec;
    let loading = s.dialog_loading && s.maps.is_empty();
    let header_line = if loading {
        format!("PID {} · 正在读取…", id.pid)
    } else {
        format!("PID {} · {} 条映射", id.pid, s.maps.len())
    };
    let mut rows = col().w_full().gap(2.0);
    if loading {
        rows = rows.child(
            text("正在读取进程内存映射…")
                .font(TextStyle::new(12.5, 400.0))
                .color(k.c.text_muted),
        );
    } else if s.maps.is_empty() {
        rows = rows.child(
            text("没有可显示的内存映射（进程可能已退出或权限不足）")
                .font(TextStyle::new(12.5, 400.0))
                .color(k.c.text_muted),
        );
    } else {
        for m in s.maps.iter().take(200) {
            rows = rows.child(
                row()
                    .w_full()
                    .h(22.0)
                    .gap(10.0)
                    .center_y()
                    .child(
                        text(format!("{}–{}", m.start_hex(), m.end_hex()))
                            .w(210.0)
                            .font(TextStyle::new(11.5, 400.0).mono())
                            .color(k.c.text_muted)
                            .single_line(),
                    )
                    .child(
                        text(m.perms.clone())
                            .w(44.0)
                            .font(TextStyle::new(11.5, 600.0).mono())
                            .color(k.c.text_accent)
                            .single_line(),
                    )
                    .child(
                        text(TelemetryFormat::bytes(m.size_bytes(), iec))
                            .w(74.0)
                            .font(TextStyle::new(11.5, 400.0).features("'tnum' 1"))
                            .color(k.c.text_muted)
                            .single_line(),
                    )
                    .child(
                        text(if m.path.is_empty() {
                            "[匿名]".to_owned()
                        } else {
                            m.path.clone()
                        })
                        .grow(1.0)
                        .font(TextStyle::new(11.5, 400.0).mono())
                        .color(k.c.text_base)
                        .single_line()
                        .elide_middle(),
                    ),
            );
        }
    }
    col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(
            text(header_line)
                .font(TextStyle::new(12.0, 500.0).features("'tnum' 1"))
                .color(k.c.text_muted),
        )
        .child(
            rows.scroll(ScrollSpec {
                stick_bottom: false,
            })
            .h(340.0),
        )
}

fn open_files_body(s: &State, id: ProcessIdentity, k: &Kit) -> El {
    let loading = s.dialog_loading && s.files.is_empty();
    let header_line = if loading {
        format!("PID {} · 正在读取…", id.pid)
    } else {
        format!("PID {} · {} 个已打开的文件", id.pid, s.files.len())
    };
    let mut rows = col().w_full().gap(2.0);
    if loading {
        rows = rows.child(
            text("正在读取进程文件描述符…")
                .font(TextStyle::new(12.5, 400.0))
                .color(k.c.text_muted),
        );
    } else if s.files.is_empty() {
        rows = rows.child(
            text("没有可显示的文件（进程可能已退出或权限不足）")
                .font(TextStyle::new(12.5, 400.0))
                .color(k.c.text_muted),
        );
    } else {
        for f in s.files.iter().take(200) {
            rows = rows.child(
                row()
                    .w_full()
                    .h(22.0)
                    .gap(10.0)
                    .center_y()
                    .child(
                        text(format!("[{}]", f.fd))
                            .w(48.0)
                            .font(TextStyle::new(11.5, 600.0).mono())
                            .color(k.c.text_accent)
                            .single_line(),
                    )
                    .child(
                        text(f.target.clone())
                            .grow(1.0)
                            .font(TextStyle::new(11.5, 400.0).mono())
                            .color(k.c.text_base)
                            .single_line()
                            .elide_middle(),
                    ),
            );
        }
    }
    col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(
            text(header_line)
                .font(TextStyle::new(12.0, 500.0).features("'tnum' 1"))
                .color(k.c.text_muted),
        )
        .child(
            rows.scroll(ScrollSpec {
                stick_bottom: false,
            })
            .h(340.0),
        )
}

fn search_open_files_body(s: &State, k: &Kit) -> El {
    let mut results_list = col().w_full().gap(4.0);
    if s.open_files_searching {
        results_list = results_list.child(
            el().w_full().py(28.0).center().child(
                text("正在扫描进程打开的文件…")
                    .font(TextStyle::new(12.5, 400.0))
                    .color(k.c.text_muted),
            ),
        );
    } else if s.open_files_results.is_empty() {
        results_list = results_list.child(
            el().w_full().py(28.0).center().child(
                text("输入关键字并点击查找（仅扫描当前有读取权限的进程句柄）")
                    .font(TextStyle::new(12.5, 400.0))
                    .color(k.c.text_muted),
            ),
        );
    } else {
        for item in &s.open_files_results {
            results_list = results_list.child(
                row()
                    .w_full()
                    .px(8.0)
                    .py(4.0)
                    .gap(8.0)
                    .center_y()
                    .radius(k.radius.xs)
                    .fill(k.c.layer_01)
                    .child(
                        text(format!("{} ({})", item.process_name, item.pid))
                            .w(160.0)
                            .font(TextStyle::new(12.0, 500.0).features("'tnum' 1"))
                            .color(k.c.text_base)
                            .single_line(),
                    )
                    .child(
                        text(item.target.clone())
                            .grow(1.0)
                            .font(TextStyle::new(11.5, 400.0).mono())
                            .color(k.c.text_muted)
                            .single_line()
                            .elide_middle(),
                    ),
            );
        }
    }

    col()
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    TextInput::new(&s.open_files_query)
                        .placeholder("输入文件名或路径关键字…")
                        .leading_icon(&icons::SEARCH)
                        .on_edit(|s: &mut State| &mut s.open_files_query)
                        .build(k)
                        .grow(1.0),
                )
                .child(
                    Button::new("查找")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut State| {
                            s.run_open_files_search();
                        })
                        .build(k),
                ),
        )
        .child(
            results_list
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .w_full()
                .h(300.0)
                .padding(8.0)
                .radius(k.radius.md)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_base),
        )
}

fn shortcuts_body(k: &Kit) -> El {
    let items = [
        ("立即刷新", "Ctrl+R"),
        ("切换进程搜索栏", "Ctrl+F"),
        ("切换显示依赖关系", "Ctrl+D"),
        ("结束选中进程", "Del"),
        ("查看选中进程属性", "Alt+Enter"),
        ("查看选中进程内存映射", "Ctrl+M"),
        ("查看选中进程打开的文件", "Ctrl+O"),
        ("设置选中进程亲和性", "Alt+S"),
        ("强制停止选中进程", "Ctrl+K"),
        ("打开首选项", "Ctrl+,"),
        ("显示键盘快捷键", "Ctrl+?"),
        ("关闭当前弹窗或搜索栏", "Esc"),
    ];
    let mut rows = col().w_full().gap(4.0).padding(16.0);
    for (label, key) in items {
        rows = rows.child(kv_row(k, label, key.to_owned(), KvValueStyle::Mono));
    }
    rows
}

fn about_body(k: &Kit, p: &ThemePalette) -> El {
    col()
        .w_full()
        .padding(24.0)
        .center()
        .gap(10.0)
        .child(
            el().size(52.0, 52.0)
                .radius(k.radius.lg)
                .fill(Color {
                    a: 0.14,
                    ..p.primary
                })
                .center()
                .child(icon(&icons::ACTIVITY, 28.0).color(p.primary)),
        )
        .child(
            text("系统监视器")
                .font(TextStyle::new(16.0, 700.0))
                .color(k.c.text_base),
        )
        .child(
            text("查看当前进程并监视系统状态")
                .font(TextStyle::new(13.0, 400.0))
                .color(k.c.text_muted),
        )
        .child(
            text("v0.1.0 · Rune + rune-kit")
                .font(TextStyle::new(12.0, 500.0).features("'tnum' 1"))
                .color(k.c.text_muted),
        )
}

pub fn dialog_layer(s: &State, k: &Kit, p: &ThemePalette) -> Vec<El> {
    let Some(kind) = s.dialog.clone() else {
        return Vec::new();
    };
    let dialog_key = match &kind {
        DialogKind::Preferences(_) => "app-dialog-preferences",
        DialogKind::ConfirmSignal { .. } => "app-dialog-confirm-signal",
        DialogKind::Process(_) => "app-dialog-process",
        DialogKind::MemoryMaps(_) => "app-dialog-memory-maps",
        DialogKind::OpenFiles(_) => "app-dialog-open-files",
        DialogKind::Affinity(_) => "app-dialog-affinity",
        DialogKind::Priority(_) => "app-dialog-priority",
        DialogKind::SearchOpenFiles => "app-dialog-search-open-files",
        DialogKind::Shortcuts => "app-dialog-shortcuts",
        DialogKind::About => "app-dialog-about",
    };
    let (title, center_tabs, width, body, footer): (String, Option<El>, f32, El, Option<El>) =
        match kind {
            DialogKind::Preferences(tab) => {
                let tabs = nav_segmented_control(
                    "prefs-tabs",
                    &["资源", "进程", "文件系统"],
                    &[&icons::ACTIVITY, &icons::CPU, &icons::HARD_DRIVE],
                    tab as usize,
                    k,
                    p,
                    |s: &mut State, i, _tx: &mut Tx| {
                        s.open_dialog(DialogKind::Preferences(PrefsTab::from_usize(i)));
                    },
                );
                (
                    "首选项".to_owned(),
                    Some(tabs),
                    560.0,
                    preferences_body(s, tab, k),
                    None,
                )
            }

            DialogKind::ConfirmSignal {
                identity,
                name,
                signal,
            } => {
                let msg = format!(
                    "确定要对进程「{name}」(PID {}) 执行「{}」吗？未保存的数据可能会丢失。",
                    identity.pid,
                    signal.label()
                );
                let confirm_label = signal.label();
                let footer = row()
                    .gap(8.0)
                    .child(
                        Button::new("取消")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| {
                                s.close_dialog();
                            })
                            .build(k),
                    )
                    .child(
                        Button::new(confirm_label)
                            .variant(ButtonVariant::Danger)
                            .on_press(move |s: &mut State| {
                                s.close_dialog();
                                s.execute_signal(identity, signal);
                            })
                            .build(k),
                    );
                (
                    format!("{}？", signal.label()),
                    None,
                    440.0,
                    col().w_full().padding(16.0).child(
                        text(msg)
                            .font(TextStyle::new(13.0, 400.0))
                            .color(k.c.text_base)
                            .wrap(),
                    ),
                    Some(footer),
                )
            }

            DialogKind::Process(id) => {
                let title = s
                    .proc_by_identity(id)
                    .map(|e| format!("{} (PID {})", e.name, id.pid))
                    .unwrap_or_else(|| format!("进程属性 (PID {})", id.pid));
                let footer = row()
                    .gap(8.0)
                    .child(
                        Button::new("结束进程…")
                            .variant(ButtonVariant::Danger)
                            .on_press(move |s: &mut State| {
                                s.request_signal(id, ProcessSignal::Term);
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("强制停止…")
                            .variant(ButtonVariant::Danger)
                            .on_press(move |s: &mut State| {
                                s.request_signal(id, ProcessSignal::Kill);
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("关闭")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| {
                                s.close_dialog();
                            })
                            .build(k),
                    );
                (
                    title,
                    None,
                    540.0,
                    process_properties_body(s, id, k),
                    Some(footer),
                )
            }

            DialogKind::MemoryMaps(id) => (
                "内存映射".to_owned(),
                None,
                700.0,
                memory_maps_body(s, id, k),
                Some(
                    Button::new("关闭")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut State| s.close_dialog())
                        .build(k),
                ),
            ),

            DialogKind::OpenFiles(id) => (
                "打开的文件".to_owned(),
                None,
                640.0,
                open_files_body(s, id, k),
                Some(
                    Button::new("关闭")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut State| s.close_dialog())
                        .build(k),
                ),
            ),

            DialogKind::Affinity(id) => {
                let loading = s.dialog_loading && s.affinity_draft.is_none();
                let aff_opt = s.affinity_draft.as_ref();
                let known = aff_opt.is_some_and(|a| a.is_known());
                let status_line = if loading {
                    format!("PID {} · 正在读取…", id.pid)
                } else if let Some(aff) = aff_opt {
                    if let Some(err) = &aff.error {
                        format!("PID {} · {err}", id.pid)
                    } else if aff.selects_all() {
                        format!("PID {} · 全部 {} 个核心", id.pid, aff.available.len())
                    } else {
                        format!(
                            "PID {} · 已选 {}/{} 个核心",
                            id.pid,
                            aff.selected.len(),
                            aff.available.len()
                        )
                    }
                } else {
                    format!("PID {} · 无法读取", id.pid)
                };
                let mut grid = col().w_full().gap(6.0);
                if loading {
                    grid = grid.child(
                        text("正在读取进程 CPU 亲和性…")
                            .font(TextStyle::new(12.5, 400.0))
                            .color(k.c.text_muted),
                    );
                } else if let Some(aff) = aff_opt {
                    if !known {
                        grid = grid.child(
                            text("无法读取该进程的 CPU 亲和性（进程可能已退出或权限不足）")
                                .font(TextStyle::new(12.5, 400.0))
                                .color(k.c.text_muted),
                        );
                    } else {
                        for &core in &aff.available {
                            let checked = aff.selected.contains(&core);
                            grid = grid.child(
                                Checkbox::new(checked)
                                    .label(format!("CPU {core}"))
                                    .on_toggle(move |s: &mut State| {
                                        if let Some(draft) = s.affinity_draft.as_mut() {
                                            draft.toggle(core);
                                        }
                                    })
                                    .build(k),
                            );
                        }
                    }
                }
                let body = col()
                    .w_full()
                    .padding(16.0)
                    .gap(8.0)
                    .child(
                        text("选择该进程允许运行的 CPU 核心（至少保留一个）。")
                            .font(TextStyle::new(12.5, 400.0))
                            .color(k.c.text_muted),
                    )
                    .child(
                        text(status_line)
                            .font(TextStyle::new(12.0, 500.0).features("'tnum' 1"))
                            .color(k.c.text_muted),
                    )
                    .child(
                        grid.scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .h(260.0),
                    );
                let footer = row()
                    .gap(8.0)
                    .child(
                        Button::new("取消")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| {
                                s.close_dialog();
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("应用")
                            .variant(ButtonVariant::Submit)
                            .disabled(!known)
                            .on_press(move |s: &mut State| {
                                let cores = s
                                    .affinity_draft
                                    .as_ref()
                                    .map(|a| a.selected.clone())
                                    .unwrap_or_default();
                                match id.set_cpu_affinity(&cores) {
                                    Ok(()) => {
                                        s.show_toast("已更新 CPU 亲和性", ToastTone::Info);
                                        s.close_dialog();
                                    }
                                    Err(err) => s.show_toast(err, ToastTone::Error),
                                }
                            })
                            .build(k),
                    );
                ("设置亲和性".to_owned(), None, 400.0, body, Some(footer))
            }

            DialogKind::Priority(id) => {
                let nf = split_stepper(
                    k,
                    &s.nice_nf,
                    StepperSpec {
                        label: "nice 值",
                        range: (-20.0, 19.0),
                        step: 1.0,
                        decimals: 0,
                    },
                    |s: &mut State, delta, _tx: &mut Tx| {
                        let next = (s.custom_nice as f64 + delta).round().clamp(-20.0, 19.0);
                        s.custom_nice = next as f32;
                        s.nice_nf.set_value(Some(next));
                    },
                    |s: &mut State, val, _tx: &mut Tx| {
                        s.custom_nice = val.round().clamp(-20.0, 19.0) as f32;
                    },
                );
                let body = col()
                    .w_full()
                    .padding(16.0)
                    .gap(12.0)
                    .child(
                        text("nice 值范围 -20（最高）到 19（最低）；提高优先级需要更高权限。")
                            .font(TextStyle::new(12.5, 400.0))
                            .color(k.c.text_muted)
                            .wrap(),
                    )
                    .child(pref_row(k, "优先级数值", None, nf));
                let footer = row()
                    .gap(8.0)
                    .child(
                        Button::new("取消")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| {
                                s.close_dialog();
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("应用")
                            .variant(ButtonVariant::Submit)
                            .on_press(move |s: &mut State| {
                                let nice = s.custom_nice.round().clamp(-20.0, 19.0) as i64;
                                match id.set_priority(nice) {
                                    Ok(()) => {
                                        s.show_toast(
                                            format!("已设置进程 {} 优先级为 {}", id.pid, nice),
                                            ToastTone::Info,
                                        );
                                        s.last_proc = f64::NEG_INFINITY;
                                        s.trigger_processes_sample(true);
                                        s.close_dialog();
                                    }
                                    Err(err) => s.show_toast(err, ToastTone::Error),
                                }
                            })
                            .build(k),
                    );
                ("自定义优先级".to_owned(), None, 400.0, body, Some(footer))
            }

            DialogKind::SearchOpenFiles => (
                "搜索打开的文件".to_owned(),
                None,
                580.0,
                search_open_files_body(s, k),
                None,
            ),

            DialogKind::Shortcuts => (
                "键盘快捷键".to_owned(),
                None,
                460.0,
                shortcuts_body(k),
                None,
            ),

            DialogKind::About => (
                "关于系统监视器".to_owned(),
                None,
                420.0,
                about_body(k, p),
                None,
            ),
        };

    let panel = dialog_panel(k, p, &title, center_tabs, width, body, footer);
    // 模态遮罩遵循 NSH 版语义：Escape 与按钮关闭，禁用 click_outside；遵循系统减少透明度。
    let scrim = el().fill(p.backdrop).backdrop_blur(BlurTokens::SCRIM_SIGMA);
    let mut layer = Vec::new();
    HeadlessDialog::new(dialog_key)
        .open(true)
        .modal(true)
        .click_outside(false)
        .label(title)
        .scrim(scrim)
        .layer_box(col().center())
        .content(panel)
        .on_close(|s: &mut State| {
            s.close_dialog();
        })
        .build(&mut layer);
    layer
}

// ---- 菜单 ----

/// 为弹出菜单本体 `{menu_key}-menu` 补齐入场/退场淡入淡出过渡动画。
///
/// - `rune-kit` 的 `popover::anchored` 默认给菜单挂了 `Transition::identity()`、`instant_changes()`
///   与 `MotionIntent::CUT`（瞬时弹出、仅退场淡出）；这里按确切 key `{menu_key}-menu` 定位目标表面，
///   避免子菜单展开时因依赖 `idx + 1 == len` 误挂动画。
/// - 外层 `{menu_key}-anim` 位于 `kit-root`（`Row`）内，而内层菜单为 `position: absolute` 锚定浮层，
///   不参与父容器尺寸撑开；且 `anchored_inh_at`（`anchor.rs:711-733`）会重写继承的 `dx`/`dy`，
///   `scale_anchor` 又按外层自身 `(window_w, 0)` rect 计算缩放中心。因此在不改动 `#[doc(hidden)]`
///   私有位的前提下，外层仅挂载位置无关的 `Transition::opacity()`（入场 `180ms EASE_OUT`、
///   退场 `120ms EASE_IN`），保证锚定几何零偏移。
/// - 系统开启 Reduce Motion 时显式覆盖为 `Transition::none()` + `Anim::INSTANT` + `instant_changes()`，
///   确保开/关均无额外过渡帧且首帧即完全不透明。
fn push_animated_menu_layer(
    menu_key: &str,
    menu_layer: Vec<El>,
    out_layer: &mut Vec<El>,
    reduced_motion: bool,
) {
    let target_key = format!("{menu_key}-menu");
    let (transition, enter_anim, exit_anim) = if reduced_motion {
        (Transition::none(), Anim::INSTANT, Anim::INSTANT)
    } else {
        (
            Transition::asymmetric(Transition::opacity(), Transition::opacity()),
            Anim::new(Curve::Tween {
                duration: 0.18,
                easing: Easing::EASE_OUT,
            }),
            Anim::new(Curve::Tween {
                duration: 0.12,
                easing: Easing::EASE_IN,
            }),
        )
    };
    for item in menu_layer {
        if item.key_ref() == Some(target_key.as_str()) {
            let inner = item
                .transition(Transition::none())
                .transition_motion(Anim::INSTANT, Anim::INSTANT);
            let mut anim_box = el()
                .key(format!("{menu_key}-anim"))
                .animated_changes()
                .transition(transition)
                .transition_motion(enter_anim, exit_anim)
                .child(inner);
            if reduced_motion {
                anim_box = anim_box.instant_changes();
            }
            out_layer.push(anim_box);
        } else {
            out_layer.push(item);
        }
    }
}

/// 构造单选菜单项：选中态与未选中态统一使用 `500.0` 字重与 `.truncate()`，
/// 选中态文字着 `primary` 主色，对齐 NSH `Controls::menu_radio_item`。
///
/// `rune-kit` 的 `MenuItem` 目前仅对 `danger` 覆写文字色，无 `checked_text_color` API；
/// 两种状态统一走 `MenuItem::new("").a11y_label(label).lead(text(...))`，保留
/// `menuitemradio` 角色、无障碍名称与键盘 typeahead，同时避免切换选中态时发生
/// `400.0 ↔ 500.0` 字重跳变与空 `label` 导致的 `8pt` 行宽差。
fn radio_menu_item(
    mk: &Kit,
    p: &ThemePalette,
    label: &str,
    checked: bool,
    on_select: impl Fn(&mut State) + 'static,
) -> MenuItem {
    let color = if checked { p.primary } else { mk.c.text_base };
    let styled = text(label.to_owned())
        .key("radio-label")
        .font(TextStyle {
            weight: 500.0,
            ..mk.ty.ui_compact
        })
        .color(color)
        .truncate();
    MenuItem::new("")
        .a11y_label(label)
        .lead(styled)
        .radio(checked)
        .on_select(on_select)
}

pub fn process_menu(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.proc_menu.is_open() {
        return;
    }
    let Some(id) = s.proc_menu_target else {
        return;
    };
    let p = ThemePalette::for_mode(k.dark);
    let mk = p.menu_kit(k);
    let (x, y) = s.proc_menu_at;
    let cur_nice = s.proc_by_identity(id).map(|e| e.nice).unwrap_or(0);
    let cur_level = PriorityLevel::from_nice(cur_nice);

    let mut prio_entries: Vec<rune_kit::MenuEntry> = Vec::new();
    for level in PriorityLevel::ALL {
        let nice = level.nice();
        prio_entries.push(rune_kit::MenuEntry::item(radio_menu_item(
            &mk,
            p,
            level.label(),
            cur_level == level,
            move |s: &mut State| {
                if let Some(id) = s.proc_menu_target {
                    match id.set_priority(nice) {
                        Ok(()) => {
                            s.show_toast(
                                format!("已设置优先级：{}", level.label()),
                                ToastTone::Info,
                            );
                            s.last_proc = f64::NEG_INFINITY;
                            s.trigger_processes_sample(true);
                        }
                        Err(err) => s.show_toast(err, ToastTone::Error),
                    }
                }
            },
        )));
    }
    prio_entries.push(rune_kit::MenuEntry::Separator);
    prio_entries.push(rune_kit::MenuEntry::item(
        MenuItem::new("自定义…").on_select(|s: &mut State| {
            if let Some(id) = s.proc_menu_target {
                s.open_process_dialog(DialogKind::Priority(id));
            }
        }),
    ));

    let mut menu_layer: Vec<El> = Vec::new();
    let menu = Menu::new("proc-menu")
        .label("进程操作")
        .open_state(&s.proc_menu, |s: &mut State| &mut s.proc_menu)
        .at(x, y)
        .item(
            MenuItem::new("属性")
                .icon(&icons::INFO)
                .shortcut("Alt+Enter")
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.open_process_dialog(DialogKind::Process(id));
                    }
                }),
        )
        .separator()
        .item(
            MenuItem::new("内存映射")
                .icon(&icons::MEMORY_STICK)
                .shortcut("Ctrl+M")
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.open_process_dialog(DialogKind::MemoryMaps(id));
                    }
                }),
        )
        .item(
            MenuItem::new("打开的文件")
                .icon(&icons::FILE_SEARCH)
                .shortcut("Ctrl+O")
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.open_process_dialog(DialogKind::OpenFiles(id));
                    }
                }),
        )
        .separator()
        .item(
            MenuItem::new("改变优先级")
                .icon(&icons::ARROW_UP)
                .submenu_entries(prio_entries),
        )
        .item(
            MenuItem::new("设置亲和性…")
                .icon(&icons::SLIDERS_HORIZONTAL)
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.open_process_dialog(DialogKind::Affinity(id));
                    }
                }),
        )
        .separator()
        .item(
            MenuItem::new("暂停")
                .icon(&icons::PAUSE)
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.request_signal(id, ProcessSignal::Stop);
                    }
                }),
        )
        .item(
            MenuItem::new("恢复")
                .icon(&icons::PLAY)
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.request_signal(id, ProcessSignal::Cont);
                    }
                }),
        )
        .separator()
        .item(
            MenuItem::new("结束进程…")
                .icon(&icons::OCTAGON_X)
                .shortcut("Del")
                .danger(true)
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.request_signal(id, ProcessSignal::Term);
                    }
                }),
        )
        .item(
            MenuItem::new("强制停止…")
                .icon(&icons::ALERT_CIRCLE)
                .shortcut("Ctrl+K")
                .danger(true)
                .on_select(|s: &mut State| {
                    if let Some(id) = s.proc_menu_target {
                        s.request_signal(id, ProcessSignal::Kill);
                    }
                }),
        );
    menu.build_overlay(&mk, &mut menu_layer);
    push_animated_menu_layer(
        "proc-menu",
        menu_layer,
        layer,
        s.system_reduced_motion.get(),
    );
}

pub fn main_menu_trigger(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    // 注意：`Menu::open_state` 会自动在 trigger 上链式绑定 `MenuState::toggle()`，
    // 这里不得再给 trigger 额外挂 `.on_press(|s| s.main_menu.toggle())`，否则单次点击会连续
    // toggle 两次（Closed → Open → Closed）表现为点击无反应。
    let reduced_motion = s.system_reduced_motion.get();
    let p = ThemePalette::for_mode(k.dark);
    let mk = p.menu_kit(k);
    let trigger = IconButton::new(&icons::MORE_VERTICAL)
        .variant(IconButtonVariant::GhostMuted)
        .side(32.0)
        .label("主菜单")
        .help("主菜单")
        .expanded(s.main_menu.is_open())
        .build(k);
    let mut menu_layer: Vec<El> = Vec::new();
    let out = Menu::new("main-menu")
        .label("主菜单")
        .placement(Placement::BottomEnd)
        .gutter(6.0)
        .min_width(210.0)
        .trigger(trigger)
        .open_state(&s.main_menu, |s: &mut State| &mut s.main_menu)
        .item(
            MenuItem::new("刷新(R)")
                .icon(&icons::REFRESH)
                .shortcut("Ctrl+R")
                .on_select(|s: &mut State| {
                    s.request_refresh_all();
                }),
        )
        .separator()
        .item(radio_menu_item(
            &mk,
            p,
            "活动的进程(T)",
            s.proc_filter == ProcessFilter::Active,
            |s: &mut State| {
                s.proc_filter = ProcessFilter::Active;
                s.procs = visible_procs(s);
            },
        ))
        .item(radio_menu_item(
            &mk,
            p,
            "全部进程(C)",
            s.proc_filter == ProcessFilter::All,
            |s: &mut State| {
                s.proc_filter = ProcessFilter::All;
                s.procs = visible_procs(s);
            },
        ))
        .item(radio_menu_item(
            &mk,
            p,
            "我的进程(M)",
            s.proc_filter == ProcessFilter::Mine,
            |s: &mut State| {
                s.proc_filter = ProcessFilter::Mine;
                s.procs = visible_procs(s);
            },
        ))
        .separator()
        .item(
            MenuItem::new("显示依赖关系(D)")
                .shortcut("Ctrl+D")
                .checked(s.show_dependencies)
                .on_select(|s: &mut State| {
                    s.show_dependencies = !s.show_dependencies;
                    s.procs = visible_procs(s);
                }),
        )
        .separator()
        .item(
            MenuItem::new("搜索打开的文件(O)")
                .icon(&icons::FILE_SEARCH)
                .on_select(|s: &mut State| {
                    s.open_dialog(DialogKind::SearchOpenFiles);
                }),
        )
        .item(
            MenuItem::new("首选项(P)")
                .icon(&icons::SLIDERS_HORIZONTAL)
                .shortcut("Ctrl+,")
                .on_select(|s: &mut State| {
                    let pt = match s.tab {
                        Tab::Resources => PrefsTab::Resources,
                        Tab::Processes => PrefsTab::Processes,
                        Tab::FileSystems => PrefsTab::FileSystems,
                    };
                    s.open_dialog(DialogKind::Preferences(pt));
                }),
        )
        .item(
            MenuItem::new("键盘快捷键(K)")
                .icon(&icons::KEYBOARD)
                .shortcut("Ctrl+?")
                .on_select(|s: &mut State| {
                    s.open_dialog(DialogKind::Shortcuts);
                }),
        )
        .item(
            MenuItem::new("关于系统监视器(A)")
                .icon(&icons::INFO)
                .on_select(|s: &mut State| {
                    s.open_dialog(DialogKind::About);
                }),
        )
        .build(&mk, &mut menu_layer);

    push_animated_menu_layer("main-menu", menu_layer, layer, reduced_motion);
    out
}
