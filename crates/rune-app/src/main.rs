//! Rune 版系统监视器入口（对齐 NSH 原版 UI/UX、主题单一事实源与低开销异步采样模型）。
//!
//! 模块划分：
//! - `theme`：从仓内 `theme.json` 解析颜色、圆角与毛玻璃令牌，统一响应浅/深色与减少透明度；
//! - `sys`：直接复用主仓 `src/sys/` 的 `/proc`、`/sys`、`statvfs` 采集逻辑；
//! - `charts`：`RollingChart`（Catmull-Rom 三次贝塞尔、`El::cache()` 离屏缓存、`Tween::linear`）；
//! - `state`：应用状态、后台线程池采样器（`rune::task::spawn` + `AppHandle`）、高度预算与 `poll()`；
//! - `views`：资源页、进程页、文件系统页；
//! - `dialogs`：完整 10 类弹窗体系、主菜单与进程右键菜单。

mod charts;
mod dialogs;
mod icons;
mod state;
mod sys;
mod theme;
mod views;

use dialogs::{dialog_layer, main_menu_trigger, process_menu};
use rune::{
    Anim, App, AppSpec, Color, Curve, Cx, Easing, El, Icon, Key, KeyEvent, ScrollSpec, Shadow,
    TextStyle, Titlebar, Tx, col, el, icon, row, text,
};
use rune_kit::{IconButton, IconButtonVariant, Kit};
use state::{
    DEFAULT_VIEWPORT_H, DEFAULT_VIEWPORT_W, DialogKind, PrefsTab, State, Tab, ToastTone, poll,
    resources_layout_budget, visible_procs,
};
use sys::ProcessSignal;
use theme::{ThemeFonts, ThemePalette, win_btn_close, win_btn_maximize, win_btn_minimize};
use views::{filesystems_view, nav_segmented_control, processes_view, resources_view};

/// 标题栏高度（pt，对齐 `nsh-csd` 与 `src/ui/shell.rs`）。
const WINDOW_TITLEBAR_H: f32 = 34.0;
/// 导航工具栏高度（pt，对齐 `src/ui/shell.rs`）。
const NAV_TOOLBAR_H: f32 = 46.0;
/// 交通灯圆形窗口按钮直径与图标尺寸（pt，对齐 `crates/nsh-csd/src/title_bar.rs`）。
const TRAFFIC_BTN_SIZE: f32 = 16.0;
const TRAFFIC_ICON_SIZE: f32 = 9.0;
const TRAFFIC_BTN_GAP: f32 = 14.0;

struct TrafficLightSpec {
    key: &'static str,
    icon: &'static Icon,
    label: &'static str,
    color: Color,
    on_press: fn(&mut State, &mut Tx),
}

fn traffic_light_button(
    spec: TrafficLightSpec,
    inactive_color: Color,
    focus_ring_color: Color,
    focused: bool,
    reduced_motion: bool,
) -> El {
    let TrafficLightSpec {
        key,
        icon: ic,
        label,
        color: base_color,
        on_press,
    } = spec;
    let hover_anim = if reduced_motion {
        Anim::INSTANT
    } else {
        Anim::new(Curve::Tween {
            duration: 0.15,
            easing: Easing::EASE_OUT,
        })
    };
    let fill = if focused { base_color } else { inactive_color };
    let glow = Color {
        a: 0.4,
        ..base_color
    };
    let radius = TRAFFIC_BTN_SIZE * 0.5;
    let mut btn = el()
        .key(key)
        .role("button")
        .label(label)
        .hover_group_pointer()
        .focusable(true)
        .focus_ring(2.0, 2.0, focus_ring_color)
        .focus_ring_radius(radius + 4.0)
        .size(TRAFFIC_BTN_SIZE, TRAFFIC_BTN_SIZE)
        .radius(radius)
        .center()
        .no_window_drag()
        .hover_motion(hover_anim, hover_anim)
        .hover_scale(1.3)
        .on_press(on_press);
    if focused {
        // 悬停才显影的彩色光晕层（对齐 `nsh-csd/src/title_bar.rs:384-391`），静止态透明；
        // 用同色实心底圆承载投影并被上层圆面遮住内部，确保外晕在不同后端行为一致。
        btn = btn.child(
            el().key(format!("{key}-glow"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(radius)
                .fill(fill)
                .box_shadow(Shadow {
                    y: 1.0,
                    blur: 4.0,
                    color: glow,
                    ..Shadow::default()
                })
                .group_opacity(0.0, 1.0)
                .inert()
                .a11y_hidden(),
        );
    }
    btn.child(
        el().key(format!("{key}-fill"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .radius(radius)
            .fill(fill)
            .inert()
            .a11y_hidden(),
    )
    .child(
        // 固定纯白符号对比色（对齐 `crates/nsh-csd/src/title_bar.rs`），不属于业务语义色板。
        icon(ic, TRAFFIC_ICON_SIZE)
            .key(format!("{key}-icon"))
            .color(Color::WHITE)
            .group_opacity(0.0, 1.0)
            .a11y_hidden(),
    )
}

/// 自定义红绿灯标题栏（整条可拖动、标题居中、右侧黄/绿/红圆形窗口控制按钮）。
fn window_titlebar(p: &ThemePalette, focused: bool, maximized: bool, reduced_motion: bool) -> El {
    let title_color = if focused {
        p.titlebar_fg
    } else {
        p.titlebar_inactive
    };
    let (max_icon, max_label) = if maximized {
        (&icons::WIN_RESTORE, "还原")
    } else {
        (&icons::WIN_MAXIMIZE, "最大化")
    };
    let controls = row()
        .key("window-controls")
        .gap(TRAFFIC_BTN_GAP)
        .pl(8.0)
        .pr(10.0)
        .center_y()
        .no_window_drag()
        .child(traffic_light_button(
            TrafficLightSpec {
                key: "win-btn-min",
                icon: &icons::WIN_MINIMIZE,
                label: "最小化",
                color: win_btn_minimize(),
                on_press: |_, tx| tx.minimize(),
            },
            p.titlebar_inactive,
            p.primary,
            focused,
            reduced_motion,
        ))
        .child(traffic_light_button(
            TrafficLightSpec {
                key: "win-btn-max",
                icon: max_icon,
                label: max_label,
                color: win_btn_maximize(),
                on_press: |_, tx| tx.toggle_maximized(),
            },
            p.titlebar_inactive,
            p.primary,
            focused,
            reduced_motion,
        ))
        .child(traffic_light_button(
            TrafficLightSpec {
                key: "win-btn-close",
                icon: &icons::WIN_CLOSE,
                label: "关闭",
                color: win_btn_close(),
                on_press: |_, tx| tx.close_window(),
            },
            p.titlebar_inactive,
            p.primary,
            focused,
            reduced_motion,
        ));

    row()
        .key("window-titlebar")
        .w_full()
        .h(WINDOW_TITLEBAR_H)
        .center_y()
        .justify_end()
        .fill(p.titlebar)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.titlebar_border)
        .window_drag()
        .child(controls)
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .inert()
                .a11y_hidden()
                .child(
                    text("系统监视器")
                        .key("window-title")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(title_color)
                        .single_line(),
                ),
        )
}

fn toast_bar(s: &State, k: &Kit, p: &ThemePalette, reduced_transparency: bool) -> Option<El> {
    let (msg, tone, _) = s.toast.as_ref()?;
    let (border_c, icon_c) = match tone {
        ToastTone::Error => (p.bar_high, p.bar_high),
        ToastTone::Info => (p.border_strong, p.primary),
    };
    Some(
        p.apply_frosted_overlay(
            row()
                .key("toast")
                .pin(None, Some(16.0), Some(16.0), None)
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .center_y()
                .radius(k.radius.md),
            reduced_transparency,
        )
        .border(1.0, border_c)
        .shadow(6.0, 18.0, p.shadow_color)
        .child(icon(&icons::ALERT_CIRCLE, 16.0).color(icon_c))
        .child(
            text(msg.clone())
                .font(TextStyle::new(12.5, 500.0))
                .color(k.c.text_base)
                .single_line(),
        )
        .child(
            IconButton::new(&icons::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .label("关闭通知")
                .on_press(|s: &mut State| {
                    s.toast = None;
                })
                .build(k),
        ),
    )
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = s.prefs.theme.is_dark(cx.system_dark());
    let reduced_motion = cx.system_reduced_motion();
    let reduced_transparency = cx.system_reduced_transparency();
    let focused = cx.window_focused();
    let maximized = cx.is_maximized();
    let full_screen = cx.is_full_screen();

    s.dark.set(dark);
    s.system_reduced_motion.set(reduced_motion);

    let p = ThemePalette::for_mode(dark);
    let k = p.build_kit(dark, reduced_transparency);
    let mut layer: Vec<El> = Vec::new();

    let k_tabs = k.clone();
    let cur_tab = s.tab;
    let tabs = rune::memo("main-tabs", (cur_tab, dark), move || {
        nav_segmented_control(
            "main-tabs",
            &["资源(R)", "进程(P)", "文件系统(F)"],
            &[&icons::ACTIVITY, &icons::CPU, &icons::HARD_DRIVE],
            cur_tab as usize,
            &k_tabs,
            p,
            |s: &mut State, i, tx: &mut Tx| {
                s.tab = Tab::from_usize(i);
                if s.tab == Tab::Processes {
                    s.last_proc = f64::NEG_INFINITY;
                } else if s.tab == Tab::FileSystems {
                    s.last_fs = f64::NEG_INFINITY;
                } else if s.tab == Tab::Resources {
                    s.charts_dirty = true;
                }
                tx.request_poll();
            },
        )
    });

    let menu_trigger = main_menu_trigger(s, &k, &mut layer);
    process_menu(s, &k, &mut layer);

    let content = match s.tab {
        Tab::Resources => {
            let budget = resources_layout_budget(s);
            let mut box_el = col()
                .key("content")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(12.0)
                .py(10.0)
                .on_layout_tx(|s: &mut State, r: [f32; 4], tx: &mut Tx| {
                    let changed = (s.res_viewport.0 - r[2]).abs() > 0.5
                        || (s.res_viewport.1 - r[3]).abs() > 0.5;
                    if changed {
                        s.res_viewport = (r[2], r[3]);
                        s.res_viewport_dirty = true;
                        tx.request_poll();
                    } else {
                        tx.live_only();
                    }
                })
                .child(resources_view(
                    s,
                    &k,
                    dark,
                    reduced_motion,
                    reduced_transparency,
                    &budget,
                ));
            if budget.needs_scroll {
                box_el = box_el.scroll(ScrollSpec {
                    stick_bottom: false,
                });
            }
            box_el
        }
        Tab::Processes => col()
            .key("content")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(12.0)
            .py(10.0)
            .child(processes_view(s, &k)),
        Tab::FileSystems => col()
            .key("content")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(12.0)
            .py(10.0)
            .child(filesystems_view(s, &k, dark)),
    };

    let mut left_slot = row().w(120.0).gap(8.0).center_y();
    if s.tab == Tab::Processes {
        left_slot = left_slot.child(
            IconButton::new(&icons::SEARCH)
                .variant(if s.proc_search_open {
                    IconButtonVariant::Outline
                } else {
                    IconButtonVariant::GhostMuted
                })
                .pressed(s.proc_search_open)
                .label("搜索进程")
                .help("搜索进程")
                .shortcut("Ctrl+F")
                .on_press(|s: &mut State| {
                    s.proc_search_open = !s.proc_search_open;
                })
                .build(&k),
        );
    }

    let toolbar = row()
        .key("titlebar")
        .w_full()
        .h(NAV_TOOLBAR_H)
        .center_y()
        .justify_between()
        .px(12.0)
        .fill(p.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(left_slot)
        .child(tabs)
        .child(
            row()
                .w(120.0)
                .gap(4.0)
                .center_y()
                .justify_end()
                .child(menu_trigger),
        );

    let mut base = col().key("window").w_full().h_full().fill(p.page);
    // 全屏模式隐藏自绘标题栏（对齐 Rune 原生 `system_headerbar` 行为），释放 34pt 高度。
    if !full_screen {
        base = base.child(window_titlebar(p, focused, maximized, reduced_motion));
    }
    base = base.child(toolbar).child(content);

    for layer_el in dialog_layer(s, &k, p) {
        base = base.child(layer_el);
    }
    if let Some(toast) = toast_bar(s, &k, p, reduced_transparency) {
        base = base.child(toast);
    }
    // 窗口浮动圆角包边复用 Rune 内置 `rune-frame-border`（已覆盖浮动/最大化/平铺/全屏退化），
    // 不再自绘 `window-border` 避免双层叠边与平铺态强画圆角。
    rune_kit::root(base, layer)
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let ctrl = ev.mods.cmd || ev.mods.ctrl;
    let alt = ev.mods.alt;
    match (&ev.key, ctrl, alt) {
        (Key::Text(t), true, false) if t == "," => {
            let pt = match s.tab {
                Tab::Resources => PrefsTab::Resources,
                Tab::Processes => PrefsTab::Processes,
                Tab::FileSystems => PrefsTab::FileSystems,
            };
            s.open_dialog(DialogKind::Preferences(pt));
            true
        }
        (Key::Text(t), true, false) if t == "?" || t == "/" => {
            s.open_dialog(DialogKind::Shortcuts);
            true
        }
        (Key::Text(t), true, false) if t.eq_ignore_ascii_case("f") => {
            if s.tab == Tab::Processes {
                s.proc_search_open = !s.proc_search_open;
            } else {
                s.tab = Tab::Processes;
                s.proc_search_open = true;
                s.last_proc = f64::NEG_INFINITY;
                tx.request_poll();
            }
            true
        }
        (Key::Text(t), true, false) if t.eq_ignore_ascii_case("r") => {
            s.request_refresh_all();
            tx.request_poll();
            true
        }
        (Key::Text(t), true, false) if t.eq_ignore_ascii_case("d") && s.tab == Tab::Processes => {
            s.show_dependencies = !s.show_dependencies;
            s.procs = visible_procs(s);
            true
        }
        (Key::Delete, false, false) if s.dialog.is_none() && s.tab == Tab::Processes => {
            if let Some(id) = s.selected_identity() {
                s.request_signal(id, ProcessSignal::Term);
                return true;
            }
            false
        }
        (Key::Enter, false, true) if s.dialog.is_none() && s.tab == Tab::Processes => {
            if let Some(id) = s.selected_identity() {
                s.open_process_dialog(DialogKind::Process(id));
                return true;
            }
            false
        }
        (Key::Text(t), true, false)
            if t.eq_ignore_ascii_case("m") && s.dialog.is_none() && s.tab == Tab::Processes =>
        {
            if let Some(id) = s.selected_identity() {
                s.open_process_dialog(DialogKind::MemoryMaps(id));
                return true;
            }
            false
        }
        (Key::Text(t), true, false)
            if t.eq_ignore_ascii_case("o") && s.dialog.is_none() && s.tab == Tab::Processes =>
        {
            if let Some(id) = s.selected_identity() {
                s.open_process_dialog(DialogKind::OpenFiles(id));
                return true;
            }
            false
        }
        (Key::Text(t), false, true)
            if t.eq_ignore_ascii_case("s") && s.dialog.is_none() && s.tab == Tab::Processes =>
        {
            if let Some(id) = s.selected_identity() {
                s.open_process_dialog(DialogKind::Affinity(id));
                return true;
            }
            false
        }
        (Key::Text(t), true, false)
            if t.eq_ignore_ascii_case("k") && s.dialog.is_none() && s.tab == Tab::Processes =>
        {
            if let Some(id) = s.selected_identity() {
                s.request_signal(id, ProcessSignal::Kill);
                return true;
            }
            false
        }
        (Key::Escape, _, _) if s.dialog.is_some() => {
            s.close_dialog();
            true
        }
        (Key::Escape, _, _) if s.proc_menu.is_open() => {
            s.proc_menu.close();
            true
        }
        (Key::Escape, _, _) if s.tab == Tab::Processes && s.proc_search_open => {
            s.proc_search_open = false;
            true
        }
        _ => false,
    }
}

fn build_spec() -> AppSpec<State> {
    let fonts = ThemeFonts::load();
    AppSpec {
        poll: Some(poll),
        on_key: Some(on_key),
        families: (fonts.sans, fonts.mono),
        scenes: &[
            ("resources", |s| s.tab = Tab::Resources),
            ("processes", |s| {
                s.tab = Tab::Processes;
                s.last_proc = f64::NEG_INFINITY;
            }),
            ("filesystems", |s| {
                s.tab = Tab::FileSystems;
                s.last_fs = f64::NEG_INFINITY;
            }),
            ("dialog", |s| {
                s.open_dialog(DialogKind::Preferences(PrefsTab::Resources));
            }),
        ],
        ..AppSpec::new(
            "系统监视器",
            (
                DEFAULT_VIEWPORT_W,
                DEFAULT_VIEWPORT_H + NAV_TOOLBAR_H + WINDOW_TITLEBAR_H,
            ),
            || State::new(None),
            view,
        )
    }
}

fn build_app_with_handle() -> App<State> {
    let app = App::new(build_spec()).titlebar(
        Titlebar::new(WINDOW_TITLEBAR_H)
            .controls(false)
            .own_frame(true),
    );
    let handle = app.handle();
    app.init(move || State::new(Some(handle)))
}

fn main() {
    build_app_with_handle().run();
}

#[cfg(test)]
mod tests {
    use rune::{Env, Mods, Runtime};

    use super::*;
    use crate::state::ThemeMode;
    use crate::sys::{ProcessEntry, ProcessFilter, ProcessState};

    fn make_proc(pid: i32, ppid: i32, name: &str, cpu: f64) -> ProcessEntry {
        ProcessEntry {
            pid,
            ppid,
            uid: 1000,
            user: "alice".to_owned(),
            name: name.to_owned(),
            cmdline: name.to_owned(),
            state: ProcessState::Running,
            starttime_ticks: pid as u64,
            cpu_percent: cpu,
            virtual_bytes: 1024,
            resident_bytes: 512,
            shared_bytes: 128,
            memory_bytes: 512,
            disk_read_total: None,
            disk_write_total: None,
            disk_read_rate: None,
            disk_write_rate: None,
            nice: 0,
            threads: 1,
            cpu_time_ticks: 100,
            started_at_unix: 1000,
        }
    }

    #[test]
    fn theme_palette_loads_tokens_and_frosted_overlays_from_theme_json() {
        let fonts = ThemeFonts::load();
        assert!(fonts.sans.contains("Noto Sans CJK SC"));
        assert!(fonts.sans.contains("Noto Sans"));
        assert!(fonts.mono.contains("Cascadia Code"));
        assert!(fonts.mono.contains("JetBrains Mono"));
        let spec = build_spec();
        assert_eq!(spec.families, (fonts.sans, fonts.mono));

        let dark = ThemePalette::for_mode(true);
        let light = ThemePalette::for_mode(false);
        assert!((dark.radius - 8.0).abs() < 0.01);
        assert!((light.radius - 8.0).abs() < 0.01);
        assert_ne!(dark.page, light.page);
        assert!(dark.backdrop.a > 0.5 && dark.backdrop.a < 0.7);

        let frosted_kit = dark.build_kit(true, false);
        assert!(frosted_kit.metrics.popup_backdrop.is_some());
        assert!((frosted_kit.radius.md - 8.0).abs() < 0.01);

        let reduced_kit = dark.build_kit(true, true);
        assert!(reduced_kit.metrics.popup_backdrop.is_none());
    }

    #[test]
    fn system_reduced_motion_disables_chart_scroll_tween() {
        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        rt.frame(0.0);
        // 第 1 秒采样后，由于系统减少动效开启，不进入连续平移动画状态。
        rt.frame(1.1);
        std::thread::sleep(std::time::Duration::from_millis(50));
        rt.frame(0.1);
        assert!(rt.state.system_reduced_motion.get());
        let mover = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("cpu-mover"))
            .expect("cpu-mover");
        assert!(
            (mover.rect[0] - 24.0).abs() < 1.0,
            "reduced motion must keep canvas unshifted at 0 offset: {:?}",
            mover.rect
        );
    }

    #[test]
    fn smooth_refresh_blends_cpu_percent_and_filter_sort_tree_work() {
        let mut s = State::new(None);
        s.apply_processes_snapshot(
            vec![
                make_proc(1, 0, "init", 10.0),
                make_proc(2, 1, "child", 40.0),
            ],
            true,
        );
        s.apply_processes_snapshot(
            vec![make_proc(1, 0, "init", 10.0), make_proc(2, 1, "child", 0.0)],
            true,
        );
        let child = s.all_procs.iter().find(|p| p.pid == 2).unwrap();
        // 平滑公式：0.0 * 0.7 + 40.0 * 0.3 = 12.0
        assert!((child.cpu_percent - 12.0).abs() < 1e-6);

        // 树状依赖与折叠
        s.proc_filter = ProcessFilter::All;
        s.show_dependencies = true;
        s.procs = visible_procs(&s);
        assert_eq!(s.procs.len(), 2);
        assert_eq!(s.procs[0].depth, 0);
        assert!(s.procs[0].has_children);
        assert_eq!(s.procs[1].depth, 1);

        s.collapsed_pids.insert(1);
        s.procs = visible_procs(&s);
        assert_eq!(s.procs.len(), 1);
    }

    #[test]
    fn shortcuts_switch_search_tabs_dialogs_and_escape() {
        let app = App::new(build_spec());
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);

        // Ctrl+, 打开首选项；Esc 关闭。
        rt.key(KeyEvent {
            key: Key::Text(",".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        assert!(matches!(
            rt.state.dialog,
            Some(DialogKind::Preferences(PrefsTab::Resources))
        ));

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(rt.state.dialog.is_none());

        // Ctrl+F 切到进程页并展开搜索；再次 Ctrl+F 收起搜索。
        rt.key(KeyEvent {
            key: Key::Text("f".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        assert_eq!(rt.state.tab, Tab::Processes);
        assert!(rt.state.proc_search_open);

        // Ctrl+D 切换进程依赖树。
        rt.key(KeyEvent {
            key: Key::Text("d".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        assert!(rt.state.show_dependencies);

        // Ctrl+? 打开快捷键面板。
        rt.key(KeyEvent {
            key: Key::Text("?".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        assert!(matches!(rt.state.dialog, Some(DialogKind::Shortcuts)));
    }

    #[test]
    fn poll_schedules_filesystems_only_on_filesystems_tab_and_background_updates_state() {
        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);

        // 在资源页停顿 1 秒，不自动采集文件系统列表。
        rt.frame(0.5);
        assert!(
            rt.state.fs.is_empty(),
            "filesystems should not poll while on Resources tab"
        );

        // 切到文件系统页后触发采样。
        rt.update(|s, tx| {
            s.tab = Tab::FileSystems;
            tx.request_poll();
        });
        rt.frame(0.1);
        // 异步线程池很快回写或同步采集。
        std::thread::sleep(std::time::Duration::from_millis(50));
        rt.frame(0.1);
        assert!(
            !rt.state.fs.is_empty(),
            "filesystems should populate on FileSystems tab"
        );
    }

    #[test]
    fn frosted_overlays_and_32_core_legend_and_dialog_loading_work() {
        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        std::thread::sleep(std::time::Duration::from_millis(50));
        rt.frame(0.0);

        // 注入 32 核资源快照，确认图例全量渲染 cpu-leg-31 不被 24 核截断，且 LiveText/memo 正常工作。
        rt.update(|s, _| {
            s.last_res = 100.0;
            let mut snap = s.res.clone();
            snap.core_count = 32;
            snap.cpu_total_percent = 42.5;
            snap.cpu_cores_percent = vec![12.5; 32];
            s.apply_resources_snapshot(snap, 0.0);
            s.show_toast("测试毛玻璃通知", ToastTone::Info);
        });
        assert_eq!(
            rt.state.res_live.cpu_summary.get().as_ref(),
            "总计 42.5% · 32 核心"
        );
        assert_eq!(rt.state.res_live.core_text(31).get().as_ref(), "12.5%");
        rt.frame(0.0);
        let els = rt.elements();
        for expected_key in [
            "main-tabs",
            "cpu-header",
            "cpu-cached",
            "cpu-ticks",
            "cpu-xfooter",
            "cpu-leg-31",
        ] {
            assert!(
                els.iter().any(|e| e.key.as_deref() == Some(expected_key)),
                "expected memo/live element key {expected_key}"
            );
        }
        let toast = els
            .iter()
            .find(|e| e.key.as_deref() == Some("toast"))
            .expect("toast");
        assert!(toast.backdrop_blur > 0.0, "toast must carry backdrop blur");

        let tip = els
            .iter()
            .find(|e| e.key.as_deref() == Some("cpu-tip"))
            .expect("cpu-tip");
        assert!(
            tip.backdrop_blur > 0.0,
            "chart tooltip must carry backdrop blur"
        );

        // 打开主菜单验证菜单表面携带毛玻璃；随后开启系统减少透明度验证退化。
        rt.update(|s, _| s.main_menu.open());
        rt.frame(0.0);
        let has_blurred_menu = rt
            .elements()
            .iter()
            .any(|e| e.backdrop_blur > 0.0 && e.role == "menu");
        assert!(
            has_blurred_menu,
            "menu surface must carry backdrop blur when transparency is allowed"
        );

        rt.set_system_reduced_transparency(true);
        rt.frame(0.0);
        let toast_rt = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("toast"))
            .expect("toast");
        assert_eq!(
            toast_rt.backdrop_blur, 0.0,
            "reduced transparency must disable overlay backdrop blur"
        );

        // 打开进程属性弹窗（含异步加载态初始化，不阻塞 UI 线程）。
        rt.update(|s, _| {
            s.apply_processes_snapshot(vec![make_proc(1, 0, "init", 10.0)], false);
            s.open_process_dialog(DialogKind::Process(s.all_procs[0].identity()));
        });
        rt.frame(0.0);
        assert!(matches!(rt.state.dialog, Some(DialogKind::Process(_))));

        // 立刻切换到非进程类弹窗（SearchOpenFiles），确认旧的 dialog_loading 不会误伤新弹窗。
        rt.update(|s, _| {
            s.close_dialog();
            s.open_dialog(DialogKind::SearchOpenFiles);
        });
        rt.frame(0.0);
        assert!(!rt.state.dialog_loading);
        assert!(!rt.state.open_files_searching);
        assert!(matches!(rt.state.dialog, Some(DialogKind::SearchOpenFiles)));
    }

    #[test]
    fn clicking_main_menu_trigger_opens_menu_and_item_opens_preferences() {
        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(!rt.state.main_menu.is_open());

        // 通过真实指针点击右上角「主菜单」省略号按钮，验证不会因双重 toggle 瞬间关掉。
        let trigger = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("main-menu-trigger"))
            .expect("main-menu-trigger");
        let cx = trigger.target[0] + trigger.target[2] * 0.5;
        let cy = trigger.target[1] + trigger.target[3] * 0.5;
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);
        assert!(
            rt.state.main_menu.is_open(),
            "clicking ellipsis button must open main menu"
        );
        let dark_pal = ThemePalette::for_mode(true);
        let light_pal = ThemePalette::for_mode(false);
        let assert_radio_label = |els: &[rune::ElementInfo], text: &str, color: Color| {
            let lbl = els
                .iter()
                .find(|e| {
                    e.key.as_deref() == Some("radio-label") && e.text.as_deref() == Some(text)
                })
                .unwrap_or_else(|| panic!("missing radio-label for {text}"));
            assert_eq!(lbl.text_color, Some(color), "unexpected color for {text}");
            let weight = lbl.text_style.as_ref().map(|s| s.weight);
            assert_eq!(weight, Some(500.0), "unexpected font weight for {text}");
        };

        // 验证深色模式下选中单选项「我的进程(M)」保留 menuitemradio 语义并着主色，未选中项保持正文色且同为 500 字重。
        let els = rt.elements();
        assert!(
            els.iter()
                .any(|e| e.key.as_deref() == Some("main-menu-menu")),
            "main-menu surface must mount after click"
        );
        let mine_item = els
            .iter()
            .find(|e| e.label.as_deref() == Some("我的进程(M)"))
            .expect("radio menu item 我的进程(M)");
        assert_eq!(mine_item.role, "menuitemradio");
        assert_radio_label(&els, "我的进程(M)", dark_pal.primary);
        assert_radio_label(&els, "活动的进程(T)", dark_pal.text);
        assert_radio_label(&els, "全部进程(C)", dark_pal.text);

        // 点击切换至「全部进程(C)」，重新打开主菜单后验证主色迁移。
        let all_item = els
            .iter()
            .find(|e| e.label.as_deref() == Some("全部进程(C)"))
            .expect("radio menu item 全部进程(C)");
        let ax = all_item.target[0] + all_item.target[2] * 0.5;
        let ay = all_item.target[1] + all_item.target[3] * 0.5;
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);
        assert_eq!(rt.state.proc_filter, ProcessFilter::All);

        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);
        let els_after = rt.elements();
        assert_radio_label(&els_after, "全部进程(C)", dark_pal.primary);
        assert_radio_label(&els_after, "我的进程(M)", dark_pal.text);

        // 切至浅色模式复核主色与字重。
        rt.update(|s, _| s.prefs.theme = ThemeMode::Light);
        rt.frame(0.0);
        let els_light = rt.elements();
        assert_radio_label(&els_light, "全部进程(C)", light_pal.primary);
        assert_radio_label(&els_light, "我的进程(M)", light_pal.text);

        for (mode, pal, dark) in [("light", light_pal, false), ("dark", dark_pal, true)] {
            let mk = pal.menu_kit(&pal.build_kit(dark, false));
            assert_eq!(mk.c.icon_base, pal.muted, "{mode}: menu icon_base");
            assert_eq!(mk.c.text_faint, pal.muted, "{mode}: menu text_faint");
            assert!(
                pal.primary.contrast(pal.popover) >= 3.0,
                "{mode}: primary radio label contrast on menu surface must be readable (got {:.2})",
                pal.primary.contrast(pal.popover)
            );
            assert!(
                pal.primary.contrast(pal.accent_bg) >= 3.0,
                "{mode}: primary radio label contrast on hovered menu row must be readable (got {:.2})",
                pal.primary.contrast(pal.accent_bg)
            );
        }

        // 验证右键菜单「改变优先级」子菜单单选项选中态也着主色与 500 字重。
        rt.update(|s, _| {
            s.main_menu.close();
            s.tab = Tab::Processes;
            s.apply_processes_snapshot(vec![make_proc(1, 0, "init", 1.0)], false);
            let id = s.all_procs[0].identity();
            s.proc_menu_target = Some(id);
            s.proc_menu_at = (240.0, 200.0);
            s.proc_menu.open();
        });
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        let prio_item = rt
            .elements()
            .into_iter()
            .find(|e| e.label.as_deref() == Some("改变优先级"))
            .expect("change priority submenu item");
        let sx = prio_item.target[0] + prio_item.target[2] * 0.5;
        let sy = prio_item.target[1] + prio_item.target[3] * 0.5;
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);
        let sub_els = rt.elements();
        assert_radio_label(&sub_els, "普通", light_pal.primary);
        assert_radio_label(&sub_els, "高", light_pal.text);
        rt.update(|s, _| {
            s.proc_menu.close();
            s.tab = Tab::Resources;
        });
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);

        // 再次点击主菜单内的「首选项(P)」应关闭菜单并弹出首选项。
        let prefs_item = rt
            .elements()
            .into_iter()
            .find(|e| e.label.as_deref().is_some_and(|l| l.contains("首选项")))
            .expect("preferences menu item");
        let px = prefs_item.target[0] + prefs_item.target[2] * 0.5;
        let py = prefs_item.target[1] + prefs_item.target[3] * 0.5;
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        rt.frame(0.0);
        assert!(!rt.state.main_menu.is_open());
        assert!(matches!(
            rt.state.dialog,
            Some(DialogKind::Preferences(PrefsTab::Resources))
        ));
    }

    #[test]
    fn main_menu_animates_on_open_and_respects_reduced_motion() {
        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(false, 1.0));
        // 切到无曲线滚动动画的文件系统页，确保动画帧仅由菜单本身触发。
        rt.update(|s, _| s.tab = Tab::FileSystems);
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        assert!(
            !rt.frame(1.0 / 60.0),
            "idle filesystem tab must not schedule animation frames before opening menu"
        );

        // 正常模式：通过指针真实触发打开（确保非 Commit::Unprompted）并验证入场与退场动画帧，
        // 同时断言动画首帧的菜单实际呈现矩形紧贴锚点、未围绕 `(window_w, 0)` 错位漂移。
        let trigger = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("main-menu-trigger"))
            .expect("main-menu-trigger");
        let cx = trigger.target[0] + trigger.target[2] * 0.5;
        let cy = trigger.target[1] + trigger.target[3] * 0.5;
        let trigger_bottom = trigger.target[1] + trigger.target[3];
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        let open_anim = rt.frame(1.0 / 60.0);
        assert!(
            rt.state.main_menu.is_open(),
            "main menu must open in normal mode"
        );
        assert!(
            open_anim,
            "opening main menu must schedule entrance animation frames"
        );
        let open_els = rt.elements();
        let menu_first_el = open_els
            .iter()
            .find(|e| e.key.as_deref() == Some("main-menu-menu"))
            .expect("main-menu-menu on first animation frame");
        let menu_first = menu_first_el.rect;
        let menu_first_opacity = menu_first_el.opacity;
        rt.settle_all();
        rt.frame(0.0);
        let settled_els = rt.elements();
        let menu_settled = settled_els
            .iter()
            .find(|e| e.key.as_deref() == Some("main-menu-menu"))
            .expect("main-menu-menu after settle")
            .rect;
        assert!(
            menu_first_opacity > 0.0 && menu_first_opacity < 1.0,
            "main menu entrance frame must fade in, got opacity={menu_first_opacity}"
        );
        assert!(
            (menu_first[0] - menu_settled[0]).abs() <= 0.5
                && (menu_first[1] - menu_settled[1]).abs() <= 0.5
                && (menu_first[2] - menu_settled[2]).abs() <= 0.5
                && (menu_first[3] - menu_settled[3]).abs() <= 0.5,
            "main menu entrance animation must keep anchored rect stable without off-menu pivot drift: first={menu_first:?}, settled={menu_settled:?}"
        );
        assert!(
            menu_first[1] >= trigger_bottom,
            "main menu must remain anchored below trigger: trigger_bottom={trigger_bottom}, first={menu_first:?}"
        );

        // 用 Escape 关闭触发真实的事件提交，验证退场动画。
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        let close_anim = rt.frame(1.0 / 60.0);
        assert!(!rt.state.main_menu.is_open());
        assert!(
            close_anim,
            "closing main menu must schedule exit animation frames"
        );
        rt.settle_all();
        rt.frame(0.0);

        // 进程右键菜单在窗口中部 (240, 360) 打开：用 `tx.animated()` 真实触发入场动画，
        // 并断言入场首帧淡入且矩形严格锚定 (240, 360)、未向 (window_w, 0) 拉偏。
        rt.update(|s, tx| {
            s.tab = Tab::Processes;
            s.apply_processes_snapshot(vec![make_proc(1, 0, "init", 1.0)], false);
            let id = s.all_procs[0].identity();
            s.proc_menu_target = Some(id);
            s.proc_menu_at = (240.0, 360.0);
            s.proc_menu.open();
            tx.animated();
        });
        let proc_open_anim = rt.frame(1.0 / 60.0);
        assert!(
            proc_open_anim,
            "opening proc-menu must schedule entrance animation frames"
        );
        let proc_first_el = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("proc-menu-menu"))
            .expect("proc-menu-menu on first frame");
        let proc_first = proc_first_el.rect;
        let proc_first_opacity = proc_first_el.opacity;
        rt.settle_all();
        rt.frame(0.0);
        let proc_settled = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("proc-menu-menu"))
            .expect("proc-menu-menu after settle")
            .rect;
        assert!(
            proc_first_opacity > 0.0 && proc_first_opacity < 1.0,
            "proc-menu entrance frame must fade in, got opacity={proc_first_opacity}"
        );
        assert!(
            (proc_first[0] - 240.0).abs() <= 1.0 && (proc_settled[0] - 240.0).abs() <= 1.0,
            "proc-menu x must stay anchored at 240pt: first={proc_first:?}, settled={proc_settled:?}"
        );
        assert!(
            (proc_first[1] - 360.0).abs() <= 1.0 && (proc_settled[1] - 360.0).abs() <= 1.0,
            "proc-menu y must stay anchored at 360pt: first={proc_first:?}, settled={proc_settled:?}"
        );
        assert!(
            (proc_first[2] - proc_settled[2]).abs() <= 0.5
                && (proc_first[3] - proc_settled[3]).abs() <= 0.5,
            "proc-menu size must stay stable during entrance: first={proc_first:?}, settled={proc_settled:?}"
        );
        rt.update(|s, _| s.proc_menu.close());
        rt.settle_all();
        rt.frame(0.0);

        // 减少动效模式：独立运行时下验证开/关均无过渡动画帧，且首帧即完全不透明。
        let mut rt_rm: Runtime<State> =
            build_app_with_handle().headless_runtime((1280.0, 800.0), Env::new(false, 1.0));
        rt_rm.set_system_reduced_motion(true);
        rt_rm.update(|s, _| s.tab = Tab::FileSystems);
        rt_rm.frame(0.0);
        rt_rm.settle_all();
        rt_rm.frame(0.0);
        assert!(rt_rm.state.system_reduced_motion.get());
        rt_rm.update(|s, _| s.main_menu.open());
        let rm_open_anim = rt_rm.frame(1.0 / 60.0);
        assert!(
            rt_rm.state.main_menu.is_open(),
            "menu must open under reduced_motion"
        );
        assert!(
            !rm_open_anim,
            "reduced motion must suppress main menu entrance animation frames"
        );
        let rm_menu = rt_rm
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("main-menu-menu"))
            .expect("main-menu-menu under reduced motion");
        assert!(
            (rm_menu.opacity - 1.0).abs() < 0.01,
            "reduced motion must show menu fully opaque on first frame, got {}",
            rm_menu.opacity
        );
        rt_rm.update(|s, _| s.main_menu.close());
        let rm_close_anim = rt_rm.frame(1.0 / 60.0);
        assert!(!rt_rm.state.main_menu.is_open());
        assert!(
            !rm_close_anim,
            "reduced motion must suppress main menu exit animation frames"
        );

        // 验证首选项弹窗宽度 560pt、无括号标签、分离步进器（含极值禁用）与 Priority 弹窗复用 split_stepper。
        rt.update(|s, _| {
            s.open_dialog(DialogKind::Preferences(PrefsTab::Resources));
            s.prefs.res_interval = 0.25;
            s.res_interval_nf.set_value(Some(0.25));
        });
        rt.frame(0.0);
        let els = rt.elements();
        let panel = els
            .iter()
            .find(|e| e.role == "dialog" && e.label.as_deref() == Some("首选项"))
            .expect("preferences dialog");
        assert!(
            (panel.rect[2] - 560.0).abs() < 0.5,
            "preferences dialog width must be 560pt, got {}",
            panel.rect[2]
        );
        assert!(els.iter().any(|e| e.label.as_deref() == Some("资源")));
        let dec = els
            .iter()
            .find(|e| e.key.as_deref() == Some("资源页更新间隔秒数-dec"))
            .expect("dec button");
        assert!(
            dec.disabled,
            "dec button must be disabled at min bound 0.25"
        );
        let inc = els
            .iter()
            .find(|e| e.key.as_deref() == Some("资源页更新间隔秒数-inc"))
            .expect("inc button");
        assert!(!inc.disabled, "inc button must remain enabled at min bound");

        // 验证自定义优先级弹窗复用 split_stepper。
        rt.update(|s, _| {
            s.apply_processes_snapshot(vec![make_proc(1, 0, "init", 1.0)], false);
            s.open_dialog(DialogKind::Priority(s.all_procs[0].identity()));
        });
        rt.frame(0.0);
        let els = rt.elements();
        assert!(
            els.iter().any(|e| e.key.as_deref() == Some("nice 值-dec")),
            "priority dialog must reuse split_stepper"
        );
        assert!(
            els.iter().any(|e| e.key.as_deref() == Some("nice 值-inc")),
            "priority dialog must reuse split_stepper"
        );
    }

    #[test]
    fn titlebar_window_border_segmented_kit_and_donut_boundaries_work() {
        let light = ThemePalette::for_mode(false);
        let dark = ThemePalette::for_mode(true);
        let base_k = light.build_kit(false, false);
        let dark_k = dark.build_kit(true, false);
        assert_eq!(base_k.c.hover, light.accent_bg);
        assert_eq!(base_k.c.border_muted, light.border);
        for (mode, kit, pal) in [("light", &base_k, light), ("dark", &dark_k, dark)] {
            assert_eq!(kit.c.bg_accent, pal.primary, "{mode}: bg_accent");
            assert_eq!(kit.c.bg_contrast, pal.primary, "{mode}: bg_contrast");
            assert_eq!(
                kit.c.bg_icon_button_contrast, pal.primary,
                "{mode}: bg_icon_button_contrast"
            );
            assert_eq!(kit.c.layer_03, pal.bar_track, "{mode}: layer_03");
            assert_eq!(kit.c.layer_04, pal.border_strong, "{mode}: layer_04");
            assert_ne!(
                kit.c.layer_04, pal.card,
                "{mode}: unchecked switch track must remain distinguishable from card background"
            );
            assert_eq!(kit.c.knob_on, pal.primary_fg, "{mode}: knob_on");
            assert_eq!(kit.c.submit_fg, pal.primary_fg, "{mode}: submit_fg");
            assert_eq!(kit.c.submit_icon, pal.primary_fg, "{mode}: submit_icon");
            assert_eq!(kit.c.text_contrast, pal.primary_fg, "{mode}: text_contrast");
            let composite = |overlay: Color, base: Color| {
                let mixed = rune_kit::over(overlay, base);
                assert!(
                    mixed.a >= 0.99,
                    "{mode}: composited background must be opaque"
                );
                mixed
            };
            for (state, bg) in [
                ("rest", kit.c.bg_icon_button_contrast),
                (
                    "highlight",
                    composite(
                        kit.on(kit.c.submit_highlight, kit.c.bg_icon_button_contrast),
                        kit.c.bg_icon_button_contrast,
                    ),
                ),
                (
                    "hover",
                    composite(
                        kit.on(kit.c.submit_hover, kit.c.bg_icon_button_contrast),
                        kit.c.bg_icon_button_contrast,
                    ),
                ),
                (
                    "pressed",
                    composite(
                        kit.on(kit.c.contrast_pressed, kit.c.bg_icon_button_contrast),
                        kit.c.bg_icon_button_contrast,
                    ),
                ),
            ] {
                assert!(
                    kit.c.submit_fg.contrast(bg) >= 3.0,
                    "{mode}: submit button ({state}) fg/bg contrast must stay readable (got {:.2})",
                    kit.c.submit_fg.contrast(bg)
                );
            }
            for (state, bg) in [
                ("rest", kit.c.bg_contrast),
                (
                    "hover",
                    composite(
                        kit.on(kit.c.contrast_hover, kit.c.bg_contrast),
                        kit.c.bg_contrast,
                    ),
                ),
                (
                    "pressed",
                    composite(
                        kit.on(kit.c.contrast_pressed, kit.c.bg_contrast),
                        kit.c.bg_contrast,
                    ),
                ),
            ] {
                assert!(
                    kit.c.text_contrast.contrast(bg) >= 3.0,
                    "{mode}: contrast button ({state}) fg/bg contrast must stay readable (got {:.2})",
                    kit.c.text_contrast.contrast(bg)
                );
            }
        }
        assert!((base_k.ty.ui.weight - 400.0).abs() < 0.01);
        assert_ne!(light.titlebar, dark.titlebar);

        let seg_k = light.segmented_kit(&base_k);
        assert!((seg_k.ty.ui.weight - 500.0).abs() < 0.01);
        let seg_m = seg_k.metrics.segmented.expect("segmented metrics");
        assert!((seg_m.inset - 4.0).abs() < 0.01);
        assert!((seg_m.height - 34.0).abs() < 0.01);

        // 自定义扇环边界（0%、常规、100%、非有限值）均能安全构造非空 Shape。
        let _s0 = views::donut_shape(0.0, 46.0, light.chart_mem, light.bar_track);
        let _s50 = views::donut_shape(50.0, 46.0, light.chart_mem, light.bar_track);
        let _s100 = views::donut_shape(100.0, 46.0, light.chart_mem, light.bar_track);
        let _snan = views::donut_shape(f64::NAN, 46.0, light.chart_mem, light.bar_track);

        let app = build_app_with_handle();
        let mut rt: Runtime<State> = app.headless_runtime((1280.0, 800.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let els = rt.elements();
        for key in [
            "window-titlebar",
            "win-btn-min",
            "win-btn-max",
            "win-btn-close",
            "main-tabs",
            "cpu-chevron",
            "mem-donut-ring",
            "swap-donut-ring",
        ] {
            assert!(
                els.iter().any(|e| e.key.as_deref() == Some(key)),
                "missing expected aligned element key {key}"
            );
        }
        // 不再自绘重复的 window-border（直接复用 Rune 内置 rune-frame-border）。
        assert!(
            !els.iter()
                .any(|e| e.key.as_deref() == Some("window-border")),
            "must not emit duplicate self-drawn window-border"
        );
        assert!(
            els.iter().any(|e| e.label.as_deref() == Some("资源(R)")),
            "top nav tab must carry mnemonic 资源(R)"
        );
        let ring = els
            .iter()
            .find(|e| e.key.as_deref() == Some("mem-donut-ring"))
            .expect("mem-donut-ring");
        assert_eq!(ring.role, "progressbar");

        // CPU 图例行间距预算必须与 `flex_wrap().gap(6.0)` 严格一致：
        // 仅展开 CPU 卡片、视口 1720×919 时，12 核 1 行，24 核 2 行，相差 18 + 6 = 24pt。
        rt.update(|s, _| {
            s.res_viewport = (1720.0, 919.0);
            s.cpu_open = true;
            s.mem_open = false;
            s.net_open = false;
            s.disk_open = false;
            s.res.core_count = 12;
        });
        let h_1_row = resources_layout_budget(&rt.state).chart_h;
        rt.update(|s, _| s.res.core_count = 24);
        let h_2_rows = resources_layout_budget(&rt.state).chart_h;
        assert!(
            ((h_1_row - h_2_rows) - 24.0).abs() < 0.01,
            "expected 1-row vs 2-row cpu legend budget delta 24.0pt, got {} - {} = {}",
            h_1_row,
            h_2_rows,
            h_1_row - h_2_rows
        );

        // 最大化时控制按钮切换为还原语义。
        rt.set_maximized(true);
        rt.frame(0.0);
        let max_btn = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("win-btn-max"))
            .expect("win-btn-max");
        assert_eq!(max_btn.label.as_deref(), Some("还原"));

        // 全屏时隐藏自绘标题栏（对齐 Rune 原生 system_headerbar）。
        rt.set_full_screen(true);
        rt.frame(0.0);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("window-titlebar")),
            "fullscreen window must hide custom window-titlebar"
        );
        rt.set_full_screen(false);
        rt.set_maximized(false);

        // 切到减少动效与深色模式，验证折叠箭头仍保持稳定 key 且渲染正常。
        rt.set_system_reduced_motion(true);
        rt.update(|s, _| s.prefs.theme = ThemeMode::Dark);
        rt.frame(0.0);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("cpu-chevron"))
        );
    }
}
