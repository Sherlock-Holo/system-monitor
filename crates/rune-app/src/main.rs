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
use rune::{App, AppSpec, Cx, El, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, icon, row, text};
use rune_kit::{IconButton, IconButtonVariant, Kit, SegmentedControl};
use state::{
    DEFAULT_VIEWPORT_H, DEFAULT_VIEWPORT_W, DialogKind, PrefsTab, State, Tab, ToastTone, poll,
    resources_layout_budget, visible_procs,
};
use sys::ProcessSignal;
use theme::{ThemeFonts, ThemePalette};
use views::{filesystems_view, processes_view, resources_view};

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

    s.dark.set(dark);
    s.system_reduced_motion.set(reduced_motion);

    let p = ThemePalette::for_mode(dark);
    let k = p.build_kit(dark, reduced_transparency);
    let mut layer: Vec<El> = Vec::new();

    let k_tabs = k.clone();
    let cur_tab = s.tab;
    let tabs = rune::memo("main-tabs", (cur_tab, dark), move || {
        SegmentedControl::new(&["资源", "进程", "文件系统"], Some(cur_tab as usize))
            .fit()
            .icons(&[
                Some(&icons::ACTIVITY),
                Some(&icons::CPU),
                Some(&icons::HARD_DRIVE),
            ])
            .on_pick(|s: &mut State, i, tx: &mut Tx| {
                s.tab = Tab::from_usize(i);
                if s.tab == Tab::Processes {
                    s.last_proc = f64::NEG_INFINITY;
                } else if s.tab == Tab::FileSystems {
                    s.last_fs = f64::NEG_INFINITY;
                } else if s.tab == Tab::Resources {
                    s.charts_dirty = true;
                }
                tx.request_poll();
            })
            .build(&k_tabs)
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
                .padding(14.0)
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
                .child(resources_view(s, &k, dark, reduced_transparency, &budget));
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
            .padding(14.0)
            .child(processes_view(s, &k)),
        Tab::FileSystems => col()
            .key("content")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(14.0)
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

    let titlebar = row()
        .key("titlebar")
        .w_full()
        .h(46.0)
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

    let mut base = col()
        .key("window")
        .w_full()
        .h_full()
        .fill(p.page)
        .child(titlebar)
        .child(content);

    for layer_el in dialog_layer(s, &k, p) {
        base = base.child(layer_el);
    }
    if let Some(toast) = toast_bar(s, &k, p, reduced_transparency) {
        base = base.child(toast);
    }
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
            (DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H + 46.0),
            || State::new(None),
            view,
        )
    }
}

fn build_app_with_handle() -> App<State> {
    let app = App::new(build_spec());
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
            (mover.rect[0] - 26.0).abs() < 1.0,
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
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("main-menu-menu")),
            "main-menu surface must mount after click"
        );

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
}
