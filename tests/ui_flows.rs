//! 基于 `nsh_testing::Headless` 的交互与渲染流程测试。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use nsh_core::Size;
use nsh_core::platform::{Idiom, Os};
use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, Screen, WindowedRoot};
use system_monitor::Manifest;
use system_monitor::state::{AppController, MainTab, ThemeMode};
use system_monitor::sys::{
    FilesystemEntry, MemoryStats, ProcessEntry, ProcessState, ResourcePoint, ResourceSnapshot,
    SystemClock,
};
use system_monitor::ui::AppShell;
use system_monitor::ui::metrics::LINE_HEIGHT_DEADBAND_PT;
use system_monitor::ui::resources::ResourcesView;

fn seed_controller() -> AppController {
    let ctrl = AppController::new_ephemeral();

    let mut history = VecDeque::new();
    for i in 0..30 {
        history.push_back(ResourcePoint {
            seq: i,
            cpu_total: 15.0 + (i % 10) as f64,
            cpu_cores: vec![20.0 + (i % 8) as f64, 12.0 + (i % 6) as f64],
            mem_percent: 57.0,
            swap_percent: 12.2,
            net_rx_bytes_per_sec: 1_500_000.0,
            net_tx_bytes_per_sec: 2_900_000.0,
            disk_read_bytes_per_sec: 120_000.0,
            disk_write_bytes_per_sec: 340_000.0,
        });
    }

    ctrl.resources.set(ResourceSnapshot {
        latest_seq: 29,
        core_count: 2,
        cpu_total_percent: 18.5,
        cpu_cores_percent: vec![24.0, 13.0],
        memory: MemoryStats {
            total_bytes: 67_000_000_000,
            used_bytes: 38_200_000_000,
            available_bytes: 28_800_000_000,
            cached_bytes: 34_300_000_000,
            swap_total_bytes: 51_500_000_000,
            swap_used_bytes: 6_300_000_000,
            cgroup_limit_bytes: None,
            cgroup_used_bytes: None,
        },
        net_rx_rate: 1_500_000.0,
        net_tx_rate: 2_900_000.0,
        net_rx_total: 6_700_000_000,
        net_tx_total: 757_000_000,
        disk_read_rate: 120_000.0,
        disk_write_rate: 340_000.0,
        disk_read_total: 9_200_000_000,
        disk_write_total: 4_100_000_000,
        history,
    });

    let uid = SystemClock::current_uid();
    ctrl.processes.set(vec![
        ProcessEntry {
            pid: 1537,
            ppid: 1,
            uid,
            user: "sherlock".to_owned(),
            name: "gnome-shell".to_owned(),
            cmdline: "/usr/bin/gnome-shell".to_owned(),
            state: ProcessState::Running,
            starttime_ticks: 100,
            cpu_percent: 12.4,
            virtual_bytes: 1_600_000_000,
            resident_bytes: 256_000_000,
            shared_bytes: 64_000_000,
            memory_bytes: 192_000_000,
            disk_read_total: Some(1_300_000_000),
            disk_write_total: Some(90_500_000),
            disk_read_rate: Some(0.0),
            disk_write_rate: Some(413_300.0),
            nice: 0,
            threads: 12,
            cpu_time_ticks: 6800,
            started_at_unix: 1_760_000_000,
        },
        ProcessEntry {
            pid: 162395,
            ppid: 1537,
            uid,
            user: "sherlock".to_owned(),
            name: "electron".to_owned(),
            cmdline: "/opt/app/electron".to_owned(),
            state: ProcessState::Sleeping,
            starttime_ticks: 200,
            cpu_percent: 2.1,
            virtual_bytes: 1_600_000_000,
            resident_bytes: 575_400_000,
            shared_bytes: 137_900_000,
            memory_bytes: 437_500_000,
            disk_read_total: None,
            disk_write_total: None,
            disk_read_rate: None,
            disk_write_rate: None,
            nice: 0,
            threads: 8,
            cpu_time_ticks: 1200,
            started_at_unix: 1_760_000_500,
        },
    ]);

    ctrl.filesystems.set(vec![
        FilesystemEntry {
            device: "/dev/mapper/luks".to_owned(),
            mount_point: PathBuf::from("/"),
            fs_type: "btrfs".to_owned(),
            total_bytes: 510_400_000_000,
            free_bytes: 425_900_000_000,
            available_bytes: 423_300_000_000,
            used_bytes: 84_500_000_000,
            is_pseudo: false,
        },
        FilesystemEntry {
            device: "/dev/nvme0n1p2".to_owned(),
            mount_point: PathBuf::from("/boot"),
            fs_type: "ext4".to_owned(),
            total_bytes: 1_000_000_000,
            free_bytes: 793_600_000,
            available_bytes: 743_900_000,
            used_bytes: 206_400_000,
            is_pseudo: false,
        },
    ]);

    ctrl
}

#[component]
fn SeededApp() -> impl IntoElement {
    let ctrl = seed_controller();
    AppShell::render(ctrl)
}

#[component]
fn SeededDarkApp() -> impl IntoElement {
    let ctrl = seed_controller();
    ctrl.set_theme(ThemeMode::Dark);
    AppShell::render(ctrl)
}

#[component]
fn ProductionRootTestApp() -> impl IntoElement {
    let ctrl = AppController::new_ephemeral();
    AppShell::render_root(ctrl)
}

#[cfg(target_os = "linux")]
#[component]
fn LinuxHostChromeTestApp() -> impl IntoElement {
    use nsh_core::desktop::WindowMode;
    use nsh_core::element::desktop;

    let ctrl = seed_controller();
    on_key("f9", move |_| {
        desktop::current_window().set_mode(WindowMode::Maximized);
    });

    AppShell::render(ctrl)
}

fn start_headless() -> Headless {
    start_with::<SeededApp>()
}

fn start_with<C: Component<Props = ()>>() -> Headless {
    let root = Manifest::DATA.root::<WindowedRoot<C>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");
    app
}

#[test]
fn switches_between_resources_processes_and_filesystems_tabs() {
    let mut app = start_headless();

    app.wait_for("CPU1").expect("resources CPU legend visible");
    app.wait_for("正在接收").expect("network footer visible");

    // 折叠态磁盘区展开后显示读写图例。
    app.press("label:磁盘").expect("expand disk collapsible");
    app.wait_for("读取 117.2 KiB/s（累计 8.6 GiB）")
        .expect("disk read summary visible after expand");

    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process row visible");
    app.wait_for("结束进程")
        .expect("end process button visible");

    app.press("文件系统(F)").expect("switch to filesystems tab");
    app.wait_for("/dev/mapper/luks").expect("fs row visible");
    app.wait_for("btrfs").expect("fs type visible");
}

#[test]
fn opens_shortcuts_about_and_search_open_files_dialogs_with_reduced_motion() {
    let root = Manifest::DATA.root::<WindowedRoot<SeededApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = true;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");

    app.press("label:主菜单").expect("open main menu");
    app.press("键盘快捷键(K)").expect("open shortcuts");
    app.wait_for("立即刷新").expect("shortcuts list visible");
    app.press("label:关闭对话框").expect("close shortcuts");

    app.press("label:主菜单").expect("open main menu");
    app.press("关于系统监视器(A)").expect("open about");
    app.wait_for("查看当前进程并监视系统状态")
        .expect("about subtitle visible");
    app.press("label:关闭对话框").expect("close about");

    app.press("label:主菜单").expect("open main menu");
    app.press("搜索打开的文件(O)")
        .expect("open search open files");
    app.wait_for("查找").expect("find button visible");
    app.press("label:关闭对话框")
        .expect("close search open files");
}

#[test]
fn searches_processes_and_opens_confirm_dialog() {
    let mut app = start_headless();
    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("electron").expect("electron visible");

    app.press("label:搜索进程").expect("open search strip");
    app.type_text("按进程名、PID、用户或命令行搜索…", "gnome")
        .expect("type search query");
    app.wait_for("gnome-shell").expect("matching row stays");
    assert!(!app.shows("electron"));

    app.press("gnome-shell").expect("select process row");
    app.press("结束进程").expect("press end process");
    app.wait_for("确认进程操作")
        .expect("confirm alert dialog opens");
    app.press("取消").expect("dismiss confirm dialog");
}

#[test]
fn opens_main_menu_and_preferences_dialog_across_all_tabs() {
    let mut app = start_headless();

    app.press("label:主菜单").expect("open main menu");
    app.wait_for("首选项(P)").expect("menu item visible");
    app.press("首选项(P)").expect("open preferences");

    app.wait_for("用平滑曲线图样式绘制图表(M)")
        .expect("resources prefs visible");

    app.press("进程").expect("switch prefs to processes");
    app.wait_for("结束或强制停止进程前警告(F)")
        .expect("processes prefs visible");

    app.press("文件系统").expect("switch prefs to filesystems");
    app.wait_for("显示所有文件系统(A)")
        .expect("filesystems prefs visible");

    app.press("label:关闭对话框").expect("close dialog");
}

#[test]
fn dark_mode_renders_and_toggles_process_dependencies_and_properties() {
    let mut app = start_with::<SeededDarkApp>();
    app.wait_for("CPU1").expect("dark mode CPU legend visible");

    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process visible");

    app.press("label:主菜单").expect("open main menu");
    app.wait_for("显示依赖关系(D)")
        .expect("dependency toggle visible");
    app.press("显示依赖关系(D)")
        .expect("enable dependency tree");

    app.press("gnome-shell").expect("select gnome-shell");
    app.press("label:进程属性")
        .expect("open process properties");
    app.wait_for("进程属性").expect("properties dialog opens");
    app.wait_for("/usr/bin/gnome-shell")
        .expect("cmdline visible");
    app.press("text:关闭").expect("close properties");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_root_renders_in_host_window_with_csd() {
    use std::sync::{Arc, Mutex};

    use nsh_core::geometry::point;
    use nsh_core::{MountItem, NodeId};

    let mut host_config = EngineConfig::new(Manifest::DATA.root::<ProductionRootTestApp>());
    host_config.viewport = Size::new(px(1720.0), px(999.0));
    host_config.environment.idiom = Idiom::Desktop;
    host_config.environment.os = Os::Linux;
    host_config.environment.reduce_motion = true;

    let mut host_app = Headless::start(host_config).expect("headless Linux engine starts");
    host_app.first_render().expect("first render");
    assert!(
        host_app.window_ids().expect("window registry").is_empty(),
        "Linux GPUI must render directly in the host window"
    );

    let root = Manifest::DATA.root::<WindowedRoot<LinuxHostChromeTestApp>>();
    let mut shell_cfg = EngineConfig::new(root);
    shell_cfg.viewport = Size::new(px(1720.0), px(999.0));
    shell_cfg.environment.idiom = Idiom::Desktop;
    shell_cfg.environment.os = Os::Linux;
    shell_cfg.environment.reduce_motion = true;

    let mut shell_app = Headless::start(shell_cfg).expect("headless starts");
    let captured_styles = Arc::new(Mutex::new(Vec::new()));
    let styles_obs = captured_styles.clone();
    let chrome_id_slot = Arc::new(Mutex::new(None));
    let chrome_obs = chrome_id_slot.clone();
    let backdrop_id_slot = Arc::new(Mutex::new(None));
    let backdrop_obs = backdrop_id_slot.clone();

    shell_app.observe(move |_, batch| {
        for item in &batch.items {
            match item {
                MountItem::ViewProps { id, props } => match props.test_id.as_deref() {
                    Some("linux-window-chrome") => {
                        *chrome_obs.lock().unwrap() = Some(*id);
                    }

                    Some("modal-backdrop") => {
                        *backdrop_obs.lock().unwrap() = Some(*id);
                    }

                    _ => {}
                },

                MountItem::ViewStyle { id, style } => {
                    styles_obs.lock().unwrap().push((*id, (**style).clone()));
                }

                _ => {}
            }
        }
    });

    shell_app.first_render().expect("first render");
    shell_app
        .wait_for(Manifest::window_title())
        .expect("Linux CSD title bar visible");

    let window_chrome = shell_app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("linux-window-chrome"))
        .expect("Linux CSD root window frame mounted");
    assert_eq!(window_chrome.bounds.size, Size::new(px(1720.0), px(999.0)));

    let chrome_id = chrome_id_slot
        .lock()
        .unwrap()
        .expect("linux-window-chrome id captured");

    let latest_style_of = |target: NodeId, start_idx: usize| {
        captured_styles
            .lock()
            .unwrap()
            .iter()
            .skip(start_idx)
            .rev()
            .find(|(id, _)| *id == target)
            .map(|(_, s)| s.clone())
    };

    let normal_style =
        latest_style_of(chrome_id, 0).expect("normal window root ViewStyle captured");
    assert!(normal_style.overflow_hidden);
    assert_eq!(normal_style.border_radius, px(8.0));
    assert_eq!(normal_style.borders.widths.top, px(1.0));

    // 打开任意模态弹窗（如「关于」），验证 Linux 常规窗口态下遮罩内缩 1pt 并跟随窗口内圆角裁切（7pt）。
    shell_app.press("label:主菜单").expect("open main menu");
    shell_app
        .press("关于系统监视器(A)")
        .expect("open about dialog");
    shell_app
        .wait_for("查看当前进程并监视系统状态")
        .expect("about dialog visible");

    let backdrop_id = backdrop_id_slot
        .lock()
        .unwrap()
        .expect("modal-backdrop id captured");
    let backdrop_node = shell_app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.id == backdrop_id)
        .expect("modal-backdrop layout node");
    assert_eq!(backdrop_node.bounds.origin, point(px(1.0), px(1.0)));
    assert_eq!(backdrop_node.bounds.size, Size::new(px(1718.0), px(997.0)));

    let normal_backdrop =
        latest_style_of(backdrop_id, 0).expect("normal modal backdrop ViewStyle captured");
    assert!(normal_backdrop.overflow_hidden);
    assert_eq!(normal_backdrop.border_radius, px(7.0));

    // 最大化窗口时根容器与弹窗遮罩同步退回直角（0pt）与无边框/零内缩。
    let prev_len = captured_styles.lock().unwrap().len();
    shell_app
        .press_key("f9")
        .expect("maximize host window via shortcut");
    shell_app
        .wait_for(Manifest::window_title())
        .expect("title bar stays visible");

    let max_style =
        latest_style_of(chrome_id, prev_len).expect("maximized window root ViewStyle captured");
    assert_eq!(max_style.border_radius, px(0.0));
    assert_eq!(max_style.borders.widths.top, px(0.0));

    let max_backdrop = latest_style_of(backdrop_id, prev_len)
        .expect("maximized modal backdrop ViewStyle captured");
    assert_eq!(max_backdrop.border_radius, px(0.0));
}

#[component]
fn ControllerInvariantApp() -> impl IntoElement {
    let ctrl = seed_controller();
    let count = signal(ctrl.visible_process_rows().len());
    let tab = signal(ctrl.active_tab.get_untracked());

    view()
        .child(text(move || format!("tab:{:?}:{}", tab.get(), count.get())))
        .child(
            nsh_base::button()
                .on_press(move || {
                    ctrl.set_tab(MainTab::Processes);
                    tab.set(ctrl.active_tab.get_untracked());
                    count.set(ctrl.visible_process_rows().len());
                })
                .child(text("Switch")),
        )
}

#[test]
fn controller_tab_switch_and_filter_invariant() {
    let mut app = start_with::<ControllerInvariantApp>();
    app.wait_for("text:tab:Resources:2").unwrap();
    app.press("Switch").unwrap();
    app.wait_for("text:tab:Processes:2").unwrap();
}

#[component]
fn DynamicResourcesApp() -> impl IntoElement {
    let ctrl = AppController::new_ephemeral();
    let ctrl_btn = ctrl.clone();
    let ctrl_opts = ctrl.clone();

    view()
        .flex_1()
        .flex_col()
        .child(AppShell::render(ctrl))
        .child(
            view()
                .flex_row()
                .gap_2()
                .p_1()
                .child(
                    nsh_base::button()
                        .on_press(move || {
                            let mut history = VecDeque::new();
                            history.push_back(ResourcePoint {
                                seq: 0,
                                cpu_total: 25.0,
                                cpu_cores: vec![10.0, 20.0, 30.0, 40.0],
                                mem_percent: 10.0,
                                swap_percent: 2.0,
                                net_rx_bytes_per_sec: 1024.0,
                                net_tx_bytes_per_sec: 2048.0,
                                disk_read_bytes_per_sec: 0.0,
                                disk_write_bytes_per_sec: 0.0,
                            });
                            ctrl_btn.resources.set(ResourceSnapshot {
                                latest_seq: 0,
                                core_count: 4,
                                cpu_total_percent: 25.0,
                                cpu_cores_percent: vec![10.0, 20.0, 30.0, 40.0],
                                history,
                                ..ResourceSnapshot::default()
                            });
                        })
                        .child(text("Inject4Cores")),
                )
                .child(
                    nsh_base::button()
                        .on_press(move || {
                            ctrl_opts.prefs.update(|p| {
                                p.cpu_stacked_area = true;
                                p.memory_logarithmic = true;
                                p.chart_points = 120;
                            });
                        })
                        .child(text("EnableLogAnd120Pts")),
                ),
        )
}

#[test]
fn cpu_chart_updates_from_default_single_core_to_multi_core_and_toggles_stacked_and_log_scale() {
    let mut app = start_with::<DynamicResourcesApp>();
    app.wait_for("CPU1").expect("initial 1-core placeholder");
    assert!(!app.shows("CPU4"));

    app.press("Inject4Cores").expect("inject 4-core snapshot");
    app.wait_for("CPU4")
        .expect("4-core legend and series rebuild");

    app.press("EnableLogAnd120Pts")
        .expect("switch to stacked + log scale + 120 pts");
    app.wait_for("5 %")
        .expect("logarithmic Y axis shows 5 % tick");
    app.wait_for("1分59秒")
        .expect("dynamic X axis shows 1分59秒 span");
}

#[component]
fn SmoothScrollPlotApp() -> impl IntoElement {
    let ctrl = seed_controller();
    let ctrl_push = ctrl.clone();

    view()
        .flex_1()
        .flex_col()
        .child(AppShell::render(ctrl))
        .child(
            nsh_base::button()
                .on_press(move || {
                    ctrl_push.resources.update(|snap| {
                        let next_seq = snap.latest_seq + 1;
                        snap.latest_seq = next_seq;
                        snap.cpu_total_percent = 42.0;
                        snap.cpu_cores_percent = vec![48.0, 36.0];
                        snap.history.push_back(ResourcePoint {
                            seq: next_seq,
                            cpu_total: 42.0,
                            cpu_cores: vec![48.0, 36.0],
                            mem_percent: 58.0,
                            swap_percent: 12.2,
                            net_rx_bytes_per_sec: 1_800_000.0,
                            net_tx_bytes_per_sec: 3_100_000.0,
                            disk_read_bytes_per_sec: 120_000.0,
                            disk_write_bytes_per_sec: 340_000.0,
                        });
                    });
                })
                .child(text("PushNextSample")),
        )
}

#[test]
fn pushing_new_sample_starts_native_linear_scroll_animation() {
    use std::sync::{Arc, Mutex};

    use nsh_core::animation::{AnimationOp, Driver};
    use nsh_core::geometry::point;
    use nsh_core::keymap::Modifiers;
    use nsh_core::{EventKind, EventPayload, MountItem, MouseEvent};

    let root = Manifest::DATA.root::<WindowedRoot<SmoothScrollPlotApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = false;

    let mut app = Headless::start(config).expect("headless starts");
    let started = Arc::new(Mutex::new(Vec::new()));
    let into = started.clone();

    app.observe(move |step, batch| {
        for item in &batch.items {
            if let MountItem::Animation(AnimationOp::Start { driver, .. }) = item {
                into.lock().unwrap().push((step.to_owned(), *driver));
            }
        }
    });

    app.first_render().expect("first render");
    app.wait_for("CPU1").expect("initial chart visible");

    app.press("PushNextSample").expect("push next sample");
    app.wait_for("48.0%").expect("new CPU sample rendered");

    let stage_id = app
        .screen()
        .id("label:CPU 各核心历史占用率曲线")
        .expect("CPU rolling chart stage");
    let stage_bounds = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.id == stage_id)
        .expect("stage layout bounds")
        .bounds;

    // 1. 悬停左侧冷启动空白区（仅 31 个点，共 60 点窗口，左侧无样本）
    let left_local = point(px(24.0), px(60.0));
    app.engine().control().dispatch_event(
        stage_id,
        EventKind::MouseMove,
        EventPayload::Mouse(MouseEvent::new(
            left_local,
            stage_bounds.origin + left_local,
            Modifiers::default(),
            None,
        )),
    );
    app.wait_for("无采样数据")
        .expect("empty cold-start zone shows no-data tooltip");

    let bounds_of = |app: &Headless, tid: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.test_id.as_deref() == Some(tid))
            .map(|n| n.bounds)
            .expect(tid)
    };

    let cross_left = bounds_of(&app, "rolling-cross");
    let tip_left = bounds_of(&app, "rolling-tooltip");
    assert!(
        tip_left.origin.x >= cross_left.origin.x,
        "left-side tooltip should anchor to the right of cross line"
    );

    // 2. 移动鼠标到右侧最新采样区，验证竖线随指针实时移动、Tooltip 文案更新并向左翻转
    let right_local = point(stage_bounds.size.width - px(4.0), px(60.0));
    app.engine().control().dispatch_event(
        stage_id,
        EventKind::MouseMove,
        EventPayload::Mouse(MouseEvent::new(
            right_local,
            stage_bounds.origin + right_local,
            Modifiers::default(),
            None,
        )),
    );
    app.wait_for("总 CPU: 42.0%")
        .expect("right-side tooltip updates to latest CPU sample");

    let cross_right = bounds_of(&app, "rolling-cross");
    let tip_right = bounds_of(&app, "rolling-tooltip");
    assert!(
        cross_right.origin.x > cross_left.origin.x + px(400.0),
        "cross line must follow pointer movement instead of freezing at initial hover"
    );
    assert!(
        tip_right.origin.x + tip_right.size.width <= cross_right.origin.x,
        "right-side tooltip should flip to the left of cross line"
    );

    let has_linear_scroll = started.lock().unwrap().iter().any(|(step, driver)| {
        step == "press(PushNextSample)"
            && matches!(
                driver,
                Driver::Timing {
                    easing: Easing::Linear,
                    duration_ms,
                    ..
                } if *duration_ms >= 900.0
            )
    });
    assert!(
        has_linear_scroll,
        "pushing a new sample must trigger native linear Tween scroll animation on X axis"
    );
}

#[component]
fn Seeded24CoreApp() -> impl IntoElement {
    let ctrl = seed_controller();

    ctrl.resources.update(|snap| {
        snap.core_count = 24;
        snap.cpu_cores_percent = (0..24).map(|i| 4.0 + (i % 9) as f64 * 3.1).collect();

        for pt in &mut snap.history {
            pt.cpu_cores = (0..24)
                .map(|i| 5.0 + ((i + pt.seq as usize) % 10) as f64 * 2.5)
                .collect();
        }
    });

    AppShell::render(ctrl)
}

/// 预置高度守卫用的核数场景：每个核数一个组件实例，不靠全局静态量传参。
macro_rules! seeded_cores_app {
    ($name:ident, $cores:expr) => {
        #[component]
        fn $name() -> impl IntoElement {
            let ctrl = seed_controller();

            ctrl.resources.update(|snap| {
                snap.core_count = $cores;
                snap.cpu_cores_percent = (0..$cores).map(|i| 4.0 + (i % 9) as f64 * 3.1).collect();

                for pt in &mut snap.history {
                    pt.cpu_cores = (0..$cores).map(|_| 10.0).collect();
                }
            });

            AppShell::render(ctrl)
        }
    };
}

seeded_cores_app!(Seeded8CoreApp, 8);
seeded_cores_app!(Seeded13CoreApp, 13);
seeded_cores_app!(Seeded36CoreApp, 36);

#[component]
fn LiveApp() -> impl IntoElement {
    let ctrl = AppController::new_live();
    let cores = ctrl.resources.with_untracked(|r| r.core_count);

    view()
        .flex_1()
        .flex_col()
        .child(AppShell::render(ctrl))
        .child(text(format!("live-cores:{cores}")))
}

/// 探针：把 `desktop::window_state()` 报的内容宽渲染出来（用于确认预置宽度的输入
/// 在重挂载时确实可读）。
#[component]
fn WindowWidthProbeApp() -> impl IntoElement {
    use nsh_core::element::desktop;

    let ctrl = seed_controller();
    // 读在闭包里，跟随窗口模型变化重新求值（在组件体里只读一次会冻结首帧的值）。
    let width = move || desktop::window_state().map(|state| state.content_bounds.size.width.0);

    view()
        .flex_1()
        .flex_col()
        .child(AppShell::render(ctrl))
        .child(text(move || format!("probe-width:{:?}", width())))
}

/// 组件自己读到的在线核数（渲染成 `live-cores:N` 的那一行）。
fn core_count_line(screen: &Screen) -> Option<usize> {
    screen
        .texts()
        .into_iter()
        .find_map(|t| t.trim().strip_prefix("live-cores:"))
        .and_then(|n| n.parse().ok())
}

#[test]
fn resources_charts_distribute_height_dynamically_across_24_cores_and_real_desktop_motion() {
    let root = Manifest::DATA.root::<WindowedRoot<Seeded24CoreApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    // 真实桌面默认开启动效，验证 Collapsible::reveal(true) 不会导致图表高度坍缩。
    config.environment.reduce_motion = false;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");
    app.wait_for("CPU24").expect("24-core CPU legend visible");
    app.wait_for("正在接收").expect("network footer visible");

    let stage_bounds = |app: &Headless, label: &str| {
        let id = app.screen().id(label).expect(label);

        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.id == id)
            .expect("stage layout node")
            .bounds
    };

    let tid_bounds = |app: &Headless, tid: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.test_id.as_deref() == Some(tid))
            .expect(tid)
            .bounds
    };

    let assert_footer_inside_card = |app: &Headless, card_tid: &str, footer_tid: &str| {
        let card = tid_bounds(app, card_tid);
        let footer = tid_bounds(app, footer_tid);
        let card_bottom = card.origin.y + card.size.height;
        let footer_bottom = footer.origin.y + footer.size.height;

        // 零容差：本轮修的就是「0.5pt 容差替真实偏差兜底」，这里同样不留余量。
        // 卡片内边距来自整行行高，footer 贴底是布局算出来的整数，不该有小数溢出。
        assert!(
            footer.origin.y >= card.origin.y && footer_bottom <= card_bottom,
            "{footer_tid} ({footer:?}) must fit completely inside {card_tid} ({card:?}): \
             footer bottom {footer_bottom:?} vs card bottom {card_bottom:?}"
        );
    };

    // 四张图表的绘图区高度都取自同一个 `chart_height` 预算，必须逐点相等：
    // 留 1pt 容差就等于放过 0.9 的小数行高带来的 ±1pt 自激抖动（见 `src/ui/metrics.rs`）。
    //
    // 精确相等依赖 headless 的整数像素比（`EngineConfig` 未设 `pixel_ratio`，默认 1.0）：
    // 那时同一个 `chart_height` 算出的四张图布局数学一致，`edges()` 量化后逐位相同。
    // 若将来给测试配 HiDPI（1.25/1.5），不同 y 原点会把等高的两张图量化成差 1 设备像素，
    // 这条断言会误报——届时按 `1/pixel_ratio` 放宽，不要直接改回 1.0 的绝对容差。
    let assert_same_height = |scene: &str, named: &[(&str, Points)]| {
        let (first_name, first) = named[0];

        for (name, height) in &named[1..] {
            assert_eq!(
                first.0, height.0,
                "{scene}: {name} ({height:?}) must be exactly as tall as {first_name} ({first:?})"
            );
        }
    };

    // 1) 默认 1720×999 + 24 核：三张图表绘图区等高且远高于最小值，底栏完全不被裁切，整页无需滚动。
    let cpu_large = stage_bounds(&app, "label:CPU 各核心历史占用率曲线");
    let mem_large = stage_bounds(&app, "label:内存和交换空间占用历史曲线");
    let net_large = stage_bounds(&app, "label:网络收发速率历史曲线");

    assert!(
        cpu_large.size.height > px(120.0),
        "charts must expand dynamically with reduce_motion=false, got {:?}",
        cpu_large.size.height
    );
    assert_same_height(
        "1720x999 with 24 cores",
        &[
            ("cpu", cpu_large.size.height),
            ("mem", mem_large.size.height),
            ("net", net_large.size.height),
        ],
    );
    assert_footer_inside_card(&app, "cpu-card", "cpu-legend");
    assert_footer_inside_card(&app, "mem-card", "memory-gauges");
    assert_footer_inside_card(&app, "net-card", "network-footer");

    let disk_card_large = tid_bounds(&app, "disk-card");
    assert!(
        disk_card_large.origin.y + disk_card_large.size.height <= px(999.0),
        "all sections should fit inside 1720x999 viewport without scrolling: {disk_card_large:?}"
    );

    // 2) 展开第 4 个分组（磁盘），全部 4 张图表均分高度且仍无需滚动。
    app.press("label:磁盘").expect("expand disk card");
    app.wait_for("读取 117.2 KiB/s（累计 8.6 GiB）")
        .expect("disk footer visible");

    let cpu_4 = stage_bounds(&app, "label:CPU 各核心历史占用率曲线");
    let mem_4 = stage_bounds(&app, "label:内存和交换空间占用历史曲线");
    let net_4 = stage_bounds(&app, "label:网络收发速率历史曲线");
    let disk_4 = stage_bounds(&app, "label:磁盘读写速率历史曲线");

    assert_same_height(
        "4 open sections at 1720x999",
        &[
            ("cpu", cpu_4.size.height),
            ("mem", mem_4.size.height),
            ("net", net_4.size.height),
            ("disk", disk_4.size.height),
        ],
    );
    assert_footer_inside_card(&app, "disk-card", "disk-footer");
    let disk_card_4 = tid_bounds(&app, "disk-card");
    assert!(
        disk_card_4.origin.y + disk_card_4.size.height <= px(999.0),
        "all 4 open sections should fit inside 1720x999 without scrolling: {disk_card_4:?}"
    );

    // 收起磁盘再缩小到 1120×740，24 核下 3 张图表依然均分压缩且不需滚动。
    app.press("label:磁盘").expect("collapse disk card");
    app.wait_for_gone("读取 117.2 KiB/s（累计 8.6 GiB）", Duration::from_secs(1))
        .expect("disk body collapses");

    app.set_viewport(Size::new(px(1120.0), px(740.0)))
        .expect("resize viewport to 1120x740");
    app.wait_for("CPU24")
        .expect("24-core legend remains visible");

    let cpu_mid = stage_bounds(&app, "label:CPU 各核心历史占用率曲线");
    let mem_mid = stage_bounds(&app, "label:内存和交换空间占用历史曲线");
    let net_mid = stage_bounds(&app, "label:网络收发速率历史曲线");

    assert!(
        cpu_mid.size.height < cpu_large.size.height - px(45.0),
        "charts should shrink at 1120x740: large={:?}, mid={:?}",
        cpu_large.size.height,
        cpu_mid.size.height
    );
    assert_same_height(
        "1120x740 with 24 cores",
        &[
            ("cpu", cpu_mid.size.height),
            ("mem", mem_mid.size.height),
            ("net", net_mid.size.height),
        ],
    );
    assert_footer_inside_card(&app, "cpu-card", "cpu-legend");
    assert_footer_inside_card(&app, "mem-card", "memory-gauges");
    assert_footer_inside_card(&app, "net-card", "network-footer");
    let disk_card_mid = tid_bounds(&app, "disk-card");
    assert!(
        disk_card_mid.origin.y + disk_card_mid.size.height <= px(740.0),
        "24-core 3 sections must fit inside 1120x740 without scrolling: {disk_card_mid:?}"
    );

    // 3) 极限缩小到 840×560：24 核图例折行后底栏仍完整落在卡片内（绝不被 overflow_hidden 裁切），且图表保持可读最小高度。
    app.set_viewport(Size::new(px(840.0), px(560.0)))
        .expect("resize viewport to 840x560");
    app.wait_for("CPU24").expect("24-core legend still mounted");

    let cpu_min = stage_bounds(&app, "label:CPU 各核心历史占用率曲线");
    let mem_min = stage_bounds(&app, "label:内存和交换空间占用历史曲线");
    let net_min = stage_bounds(&app, "label:网络收发速率历史曲线");

    assert!(
        cpu_min.size.height >= px(64.0)
            && mem_min.size.height >= px(64.0)
            && net_min.size.height >= px(64.0),
        "charts must stay >= 64pt readable minimum at 840x560: cpu={:?}, mem={:?}, net={:?}",
        cpu_min.size.height,
        mem_min.size.height,
        net_min.size.height
    );
    assert_same_height(
        "840x560 with 24 cores",
        &[
            ("cpu", cpu_min.size.height),
            ("mem", mem_min.size.height),
            ("net", net_min.size.height),
        ],
    );
    assert_footer_inside_card(&app, "cpu-card", "cpu-legend");
    assert_footer_inside_card(&app, "mem-card", "memory-gauges");
    assert_footer_inside_card(&app, "net-card", "network-footer");

    // 在 840×560 小窗下收起 CPU 后，剩余 2 组图表立即放大并完全贴合 560pt 视口无需滚动。
    app.press("label:CPU").expect("collapse cpu card");
    app.wait_for_gone("CPU24", Duration::from_secs(1))
        .expect("cpu body collapses");

    let mem_two = stage_bounds(&app, "label:内存和交换空间占用历史曲线");
    let net_two = stage_bounds(&app, "label:网络收发速率历史曲线");
    assert!(
        mem_two.size.height > mem_min.size.height,
        "collapsing CPU at 840x560 must expand the remaining charts: min={:?}, mem={:?}",
        mem_min.size.height,
        mem_two.size.height
    );
    assert_same_height(
        "840x560 after collapsing CPU",
        &[("mem", mem_two.size.height), ("net", net_two.size.height)],
    );
    let disk_card_two = tid_bounds(&app, "disk-card");
    assert!(
        disk_card_two.origin.y + disk_card_two.size.height <= px(560.0),
        "2 open sections must fit inside 840x560 without scrolling: {disk_card_two:?}"
    );
}

#[test]
fn resources_presets_match_measured_heights_across_core_counts() {
    // `ResourcesLayout::new()` 预置的头部/页脚高度只用于首帧估算。
    // 不变量：预置值必须落在实测值 ±`metrics::LINE_HEIGHT_DEADBAND_PT` 之内，
    // 否则首帧布局回调会把它当真实变化补写 → `chart_height()` 的 `fixed_h` 变 →
    // 四张图高度全变 → 首帧内多一轮四图布局 + 光栅化（实测画布挂载数不增加，
    // NSH 在首帧呈现前吸收）。该偏差发生在起始帧，`collapsing_and_expanding_*`
    // 的计数从按下之后才开始，守不住它，所以单独断言。
    //
    // 前提：headless 首帧按 manifest 的默认窗口宽（1720pt）排版，`config.viewport`
    // 不参与首帧，所以这里只遍历核数、不改窗口宽；核数用各组件实例的同步初值，
    // 不依赖 `new_live` 的异步采样。
    fn assert_presets<C: Component<Props = ()>>(cores: usize) {
        let (w, h) = (1720.0_f32, 999.0_f32);
        let root = Manifest::DATA.root::<WindowedRoot<C>>();
        let mut config = EngineConfig::new(root);
        config.viewport = Size::new(px(w), px(h));
        config.environment.idiom = Idiom::Desktop;
        config.environment.os = Os::Linux;

        let mut app = Headless::start(config).expect("headless starts");
        app.first_render().expect("first render");
        app.wait_for("CPU1").expect("CPU legend visible");

        // 按 `label:` 找唯一视图（卡片标题栏）。
        let measured_label = |app: &Headless, selector: &str| {
            let id = app.screen().id(selector).expect(selector);

            app.screen()
                .layout_nodes()
                .into_iter()
                .find(|n| n.id == id)
                .expect(selector)
                .bounds
                .size
                .height
                .0
        };

        // 按 `test_id` 找第一个匹配（x 轴页脚每张图一个，高度相同）。
        let measured_test_id = |app: &Headless, tid: &str| {
            app.screen()
                .layout_nodes()
                .into_iter()
                .find(|n| n.test_id.as_deref() == Some(tid))
                .unwrap_or_else(|| panic!("{tid} is laid out"))
                .bounds
                .size
                .height
                .0
        };

        let scene = format!("{cores} cores @ {w}x{h}");
        let assert_gap = |name: &str, actual: f32, preset: f32| {
            assert!(
                (actual - preset).abs() <= LINE_HEIGHT_DEADBAND_PT,
                "{scene}: {name} measures {actual}pt but the preset is {preset}pt: \
             a gap wider than {LINE_HEIGHT_DEADBAND_PT}pt makes the first layout pass rewrite \
             the signal, adding a full layout + raster pass for all four charts inside frame 1"
            );
        };

        for selector in [
            "label:CPU",
            "label:内存和交换空间",
            "label:网络",
            "label:磁盘",
        ] {
            assert_gap(
                selector,
                measured_label(&app, selector),
                ResourcesView::PRESET_HEADER_H,
            );
        }

        // CPU 图例是唯一随核数变行的页脚：预置值必须与当前场景的派生值一致。
        assert_gap(
            "cpu-legend",
            measured_test_id(&app, "cpu-legend"),
            ResourcesView::cpu_legend_footer_height(cores, w),
        );
        assert_gap(
            "memory-gauges",
            measured_test_id(&app, "memory-gauges"),
            ResourcesView::PRESET_MEM_FOOTER_H,
        );
        assert_gap(
            "network-footer",
            measured_test_id(&app, "network-footer"),
            ResourcesView::PRESET_NET_FOOTER_H,
        );
        assert_gap(
            "x-axis-footer",
            measured_test_id(&app, "x-axis-footer"),
            ResourcesView::PRESET_X_FOOTER_H,
        );

        // 磁盘卡默认收起，展开后才有页脚。
        app.press("label:磁盘").expect("expand disk card");
        app.wait_for("读取 117.2 KiB/s（累计 8.6 GiB）")
            .expect("disk footer visible");

        assert_gap(
            "disk-footer",
            measured_test_id(&app, "disk-footer"),
            ResourcesView::PRESET_DISK_FOOTER_H,
        );
    }

    // 2 / 8 / 13 / 24 / 36 核：覆盖单行、跨 12 个/行边界、两行、三行。
    assert_presets::<SeededApp>(2);
    assert_presets::<Seeded8CoreApp>(8);
    assert_presets::<Seeded13CoreApp>(13);
    assert_presets::<Seeded24CoreApp>(24);
    assert_presets::<Seeded36CoreApp>(36);
}

#[test]
fn live_controller_seeds_online_cores_before_first_frame() {
    // 生产路径（`AppController::new_live()`）的首帧：核数必须同步就绪，
    // 不依赖异步资源采样落库；否则预置高度按 1 核算出 18pt，首帧实测按真实核数
    // 排出来的图例高度会偏离超过死区，首帧多跑一轮四图布局 + 光栅化。
    let root = Manifest::DATA.root::<WindowedRoot<LiveApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");
    // 断言比较的是**组件自己读到的那个核数**（它已渲染成 `live-cores:N`），
    // 不在测试侧重算一遍 `/proc/stat`：两次独立读取之间发生 CPU hotplug
    //（容器 cpuset 变化）就会让两者不等，测试变成偶发。
    app.wait_until("the core count line", Duration::from_secs(5), |screen| {
        core_count_line(screen).is_some()
    })
    .expect("the app renders its own online core count");
    let online = core_count_line(app.screen()).expect("the app's own online core count");
    app.wait_for("CPU1").expect("CPU legend visible");

    let legend_h = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("cpu-legend"))
        .expect("cpu-legend is laid out")
        .bounds
        .size
        .height
        .0;
    let preset = ResourcesView::cpu_legend_footer_height(online, 1720.0);

    assert!(
        (legend_h - preset).abs() <= LINE_HEIGHT_DEADBAND_PT,
        "{online} online cores: cpu-legend measures {legend_h}pt but the first-frame preset is \
         {preset}pt (gap wider than {LINE_HEIGHT_DEADBAND_PT}pt)"
    );
}

#[test]
fn window_state_reports_the_current_content_width() {
    // 预置宽度的第一优先来源是 `desktop::window_state().content_bounds`：
    // 资源页每次 tab 切换都会重挂载，那时必须能读到**当前**窗口宽（而不是 manifest 默认宽）。
    // 这条测试证明这个输入在挂载时可读且在 resize 后跟随。
    let root = Manifest::DATA.root::<WindowedRoot<WindowWidthProbeApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");
    app.wait_until("the window width", Duration::from_secs(5), |screen| {
        screen
            .texts()
            .iter()
            .any(|t| t.trim().starts_with("probe-width:"))
    })
    .expect("the window model reports a content width");

    let width_of = |app: &Headless| -> String {
        app.screen()
            .texts()
            .into_iter()
            .find(|t| t.trim().starts_with("probe-width:"))
            .expect("the width line")
            .trim()
            .to_owned()
    };

    app.set_viewport(Size::new(px(840.0), px(999.0)))
        .expect("resize viewport to 840x999");
    app.wait_until("the resized window width", Duration::from_secs(5), |_| true)
        .expect("a frame");

    let text = width_of(&app);

    assert!(
        text.contains("840"),
        "after resizing to 840pt the window model must report it: {text}"
    );
}

#[test]
fn remounted_resources_view_lays_out_at_the_current_window_width() {
    // 资源页会被重挂载：`AppShell::main_body` 用 `each` 按 tab 做 key，切走再切回
    // 就是新建一份 `ResourcesLayout`，预置宽度重新算一遍。这条测试把「窗口已拖窄后
    // 重挂载」这个场景跑出来，断言最终布局用的是当前窗口宽（840）而不是 manifest 宽（1720）。
    //
    // 注意它**不能**证明预置宽度取对了：headless 会把重挂载那一帧里的多轮布局合并，
    // 只报最后一轮的 `Frame`——我实测过把 `preset_viewport_width` 改成恒回退 manifest 宽，
    // 这条测试的观测值完全不变。预置宽度的**取值顺序**由
    // `resources::tests::preset_width_prefers_the_window_over_the_manifest` 守着；
    // 「预置错了会多一轮布局」属于首帧内部代价，headless 观测不到（`chart_height()` 在
    // 首轮 `viewport_h <= 1.0` 时直接返回 `DEFAULT_CHART_HEIGHT`，也不暴露预置值）。
    let root = Manifest::DATA.root::<WindowedRoot<Seeded24CoreApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;

    let mut app = Headless::start(config).expect("headless starts");
    app.first_render().expect("first render");
    app.wait_for("CPU24").expect("24-core legend visible");

    // 只把宽度拖窄到 840（高度保持 999）：图例折成 5 行，资源页仍挂载着，
    // 走的是 `on_layout`（这部分本来就对）。高度留着 999 是为了让图表高度
    // 不被 `MIN_CHART_HEIGHT` 夹死——夹死后预置值对不对都量不出来。
    app.set_viewport(Size::new(px(840.0), px(999.0)))
        .expect("resize viewport to 840x999");
    app.wait_for("CPU24").expect("24-core legend still mounted");

    let legend_h = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.test_id.as_deref() == Some("cpu-legend"))
            .expect("cpu-legend is laid out")
            .bounds
            .size
            .height
            .0
    };
    let narrow_h = legend_h(&app);

    // 切走再切回：资源页被 dispose 后重建。
    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process row visible");
    app.press("资源(R)").expect("switch back to resources tab");
    app.wait_for("CPU24").expect("24-core legend visible again");

    let remounted_h = legend_h(&app);
    let preset = ResourcesView::cpu_legend_footer_height(24, 840.0);

    assert!(
        (remounted_h - narrow_h).abs() <= LINE_HEIGHT_DEADBAND_PT,
        "a remounted resources view at 840pt must lay out as narrow as before: \
         cpu-legend measures {remounted_h}pt after remount, {narrow_h}pt before"
    );
    assert!(
        (remounted_h - preset).abs() <= LINE_HEIGHT_DEADBAND_PT,
        "remounted at 840pt: cpu-legend measures {remounted_h}pt but the preset for 840pt is \
         {preset}pt"
    );
}

#[test]
fn collapsing_and_expanding_sections_never_spring_animate_canvas_frames() {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    use nsh_core::{MountItem, ViewKind};

    let root = Manifest::DATA.root::<WindowedRoot<Seeded24CoreApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = false;

    let mut app = Headless::start(config).expect("headless starts");
    let canvas_ids = Arc::new(Mutex::new(HashSet::new()));
    let animated_existing_canvas_frames = Arc::new(Mutex::new(Vec::new()));
    let collapse_chart_updates = Arc::new(Mutex::new(0usize));
    let expand_disk_chart_updates = Arc::new(Mutex::new(0usize));

    let ids_obs = canvas_ids.clone();
    let anim_obs = animated_existing_canvas_frames.clone();
    let collapse_obs = collapse_chart_updates.clone();
    let expand_disk_obs = expand_disk_chart_updates.clone();

    app.observe(move |step, batch| {
        let mut ids = ids_obs.lock().unwrap();
        let mut created_now = HashSet::new();
        let mut has_spring = false;

        for item in &batch.items {
            match item {
                MountItem::Create {
                    id,
                    kind: ViewKind::Canvas,
                } => {
                    ids.insert(*id);
                    created_now.insert(*id);
                }

                MountItem::LayoutAnimation(anim) => {
                    has_spring = anim.update.is_some();
                }

                MountItem::Frame { id, frame } => {
                    if has_spring
                        && ids.contains(id)
                        && !created_now.contains(id)
                        && step != "first_render"
                    {
                        anim_obs
                            .lock()
                            .unwrap()
                            .push((step.to_owned(), *id, *frame));
                    }
                }

                MountItem::Canvas { drawing, .. } if drawing.ops.len() >= 50 => match step {
                    "press(label:CPU)" => {
                        *collapse_obs.lock().unwrap() += 1;
                    }

                    "press(label:磁盘)" => {
                        *expand_disk_obs.lock().unwrap() += 1;
                    }

                    _ => {}
                },

                _ => {}
            }
        }
    });

    app.first_render().expect("first render");
    app.wait_for("CPU24").expect("24-core legend visible");

    // 1. 收起 CPU：折叠分组冻结自身图表，其余 2 张图表仅重建目标高度画布 1 次（共 2 次），且不触发弹簧帧插值。
    app.press("label:CPU").expect("collapse cpu");
    app.wait_for_gone("CPU24", Duration::from_secs(1))
        .expect("cpu collapsed");

    let collapse_updates = *collapse_chart_updates.lock().unwrap();
    assert_eq!(
        collapse_updates, 2,
        "collapsing CPU should redraw only Mem & Net once each, got {collapse_updates}"
    );

    // 2. 展开磁盘：首帧即按外层测量宽度绘制完整图表，仅 2 张原有图表调高 + 1 张磁盘新图（共 3 次）。
    app.press("label:磁盘").expect("expand disk");
    app.wait_for("读取 117.2 KiB/s（累计 8.6 GiB）")
        .expect("disk expanded");

    let expand_disk_updates = *expand_disk_chart_updates.lock().unwrap();
    assert_eq!(
        expand_disk_updates, 3,
        "expanding Disk should draw Mem, Net & Disk once each without double layout, got {expand_disk_updates}"
    );

    // 3. 再次展开 CPU（24 核）：重用计数记录本步画布绘制次数，同样不得对既有画布做弹簧帧插值。
    *collapse_chart_updates.lock().unwrap() = 0;
    app.press("label:CPU").expect("re-expand cpu");
    app.wait_for("CPU24").expect("cpu re-expanded");

    let reexpand_updates = *collapse_chart_updates.lock().unwrap();
    assert_eq!(
        reexpand_updates, 4,
        "re-expanding CPU with 4 open sections should draw each chart once without double layout, got {reexpand_updates}"
    );

    let bad_frames = animated_existing_canvas_frames.lock().unwrap();
    assert!(
        bad_frames.is_empty(),
        "existing canvas views must never be frame-animated by layout spring during collapse/expand: {bad_frames:?}"
    );
    drop(bad_frames);

    // 4. 收起 CPU → 调整窗口宽度至 1120×740 → 重新展开 CPU：
    //    验证过期本地宽度自动失效，重展开首帧即按新窗口宽度单次绘制且与兄弟图表宽度精确对齐。
    app.press("label:CPU").expect("collapse cpu before resize");
    app.wait_for_gone("CPU24", Duration::from_secs(1))
        .expect("cpu collapsed before resize");

    app.set_viewport(Size::new(px(1120.0), px(740.0)))
        .expect("resize viewport while cpu collapsed");
    app.wait_for("正在接收").expect("network remains visible");

    *collapse_chart_updates.lock().unwrap() = 0;
    app.press("label:CPU").expect("re-expand cpu after resize");
    app.wait_for("CPU24").expect("cpu re-expanded after resize");

    let resize_reexpand_updates = *collapse_chart_updates.lock().unwrap();
    assert_eq!(
        resize_reexpand_updates, 4,
        "re-expanding CPU after window resize must draw each of the 4 charts once with fresh width, got {resize_reexpand_updates}"
    );

    let stage_w = |label: &str| {
        let id = app.screen().id(label).expect(label);

        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.id == id)
            .expect(label)
            .bounds
            .size
            .width
    };
    assert_eq!(
        stage_w("label:CPU 各核心历史占用率曲线"),
        stage_w("label:内存和交换空间占用历史曲线"),
        "re-expanded CPU stage width must match sibling percent-gutter chart after resize"
    );
}

#[test]
fn collapsed_sections_skip_scroll_animation_and_canvas_updates_on_new_sample() {
    use std::sync::{Arc, Mutex};

    use nsh_core::MountItem;
    use nsh_core::animation::AnimationOp;

    let root = Manifest::DATA.root::<WindowedRoot<SmoothScrollPlotApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = false;

    let mut app = Headless::start(config).expect("headless starts");
    let sample_anim_starts = Arc::new(Mutex::new(0usize));
    let sample_canvas_updates = Arc::new(Mutex::new(0usize));
    let collapse_stops = Arc::new(Mutex::new(0usize));
    let collapse_zero_resets = Arc::new(Mutex::new(0usize));
    let anim_obs = sample_anim_starts.clone();
    let canvas_obs = sample_canvas_updates.clone();
    let stop_obs = collapse_stops.clone();
    let zero_obs = collapse_zero_resets.clone();

    app.observe(move |step, batch| match step {
        "press(label:CPU)" => {
            for item in &batch.items {
                match item {
                    MountItem::Animation(AnimationOp::Stop { .. }) => {
                        *stop_obs.lock().unwrap() += 1;
                    }

                    MountItem::Animation(AnimationOp::Set { value, .. }) if value.abs() < 0.001 => {
                        *zero_obs.lock().unwrap() += 1;
                    }

                    _ => {}
                }
            }
        }

        "press(PushNextSample)" => {
            for item in &batch.items {
                match item {
                    MountItem::Animation(AnimationOp::Start { .. }) => {
                        *anim_obs.lock().unwrap() += 1;
                    }

                    MountItem::Canvas { drawing, .. } if drawing.ops.len() >= 20 => {
                        *canvas_obs.lock().unwrap() += 1;
                    }

                    _ => {}
                }
            }
        }

        _ => {}
    });

    app.first_render().expect("first render");
    app.wait_for("CPU1").expect("initial chart visible");

    // 收起 CPU 后：原地停止平移动画而不重置回 0.0（防止右跳 1 格），且后续新样本只驱动 2 个展开图表。
    app.press("label:CPU").expect("collapse cpu");
    app.wait_for_gone("CPU1", Duration::from_secs(1))
        .expect("cpu collapsed");

    assert_eq!(
        *collapse_stops.lock().unwrap(),
        1,
        "collapsing CPU must stop its scroll animation in place"
    );
    assert_eq!(
        *collapse_zero_resets.lock().unwrap(),
        0,
        "collapsing CPU must not jump slide_x back to 0.0"
    );

    app.press("PushNextSample").expect("push next sample");
    app.wait_for("总计 42.0% · 2 核心")
        .expect("new sample applied to summary");

    assert_eq!(
        *sample_anim_starts.lock().unwrap(),
        2,
        "only the 2 open charts (Memory & Network) should start scroll animation"
    );
    assert_eq!(
        *sample_canvas_updates.lock().unwrap(),
        2,
        "collapsed CPU & Disk charts must not rebuild canvas on new samples"
    );
}

#[component]
fn ProcessTreeApp() -> impl IntoElement {
    let ctrl = seed_controller();
    ctrl.set_tab(MainTab::Processes);
    ctrl.show_dependencies.set(true);

    AppShell::render(ctrl)
}

#[component]
fn ProcessShortcutsAndReorderApp() -> impl IntoElement {
    let ctrl = seed_controller();
    ctrl.set_tab(MainTab::Processes);
    let ctrl_reorder = ctrl.clone();

    view()
        .flex_1()
        .flex_col()
        .child(AppShell::render(ctrl))
        .child(
            nsh_base::button()
                .on_press(move || {
                    // 模拟刷新后第一行换成了 electron（CPU 涨到 80%），gnome-shell 降到第二行
                    ctrl_reorder.processes.update(|list| {
                        for p in list.iter_mut() {
                            if p.pid == 162395 {
                                p.cpu_percent = 80.0;
                            } else if p.pid == 1537 {
                                p.cpu_percent = 1.0;
                            }
                        }
                    });
                })
                .child(text("ReorderProcesses")),
        )
}

#[test]
fn process_shortcuts_and_reorder_preserve_process_identity() {
    let mut app = start_with::<ProcessShortcutsAndReorderApp>();
    app.wait_for("gnome-shell").expect("gnome-shell visible");

    // 选中 gnome-shell 后用 Alt+Enter 快捷键打开属性，再用 Esc 关闭
    app.press("gnome-shell").expect("select gnome-shell");
    app.press_key("alt+enter")
        .expect("open properties by Alt+Enter");
    app.wait_for("/usr/bin/gnome-shell")
        .expect("properties opened");
    app.press_key("escape").expect("close properties by Escape");
    app.wait_for_gone("text:父进程 PPID", Duration::from_secs(2))
        .expect("properties dialog fades out completely");

    // 模拟 3 秒采样重排（gnome-shell 掉到第 2 行，electron 升到第 1 行）
    app.press("ReorderProcesses").expect("reorder processes");
    app.wait_for("80.0%").expect("electron now highest CPU");

    // 选区仍锁定 gnome-shell，按 Delete 键应弹出针对 gnome-shell 的确认框，而不是第 1 行的 electron
    app.press_key("delete").expect("press Delete key");
    app.wait_for("确认进程操作").expect("confirm alert opened");
    app.wait_for("确定要对「gnome-shell」(PID 1537) 执行结束进程吗？")
        .expect("must target locked gnome-shell identity, not reordered row 0");
    app.press("取消").expect("cancel");
}

#[test]
fn process_tree_toggle_repaints_the_parent_chevron() {
    // 名称列的自定义单元格必须在树结构变化时重绘：折叠只改 `expanded` 与行集合，
    // 名称文本不变，`DataTable` 的 `row_hash` 因此不变；若单元格用 `with_untracked`
    // 读取行数据，箭头会停在旧状态（本仓修过这个缺陷）。
    let mut app = start_with::<ProcessTreeApp>();
    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("gnome-shell visible");
    app.wait_for("electron")
        .expect("child process visible when expanded");

    app.press("label:折叠子进程")
        .expect("collapse the gnome-shell subtree");
    app.wait_for_gone("electron", Duration::from_secs(2))
        .expect("child row leaves the list when collapsed");

    // 箭头必须跟着翻回「展开子进程」，否则说明父行没有重绘。
    app.press("label:展开子进程")
        .expect("chevron flipped back to expand and is pressable");
    app.wait_for("electron")
        .expect("child row returns when expanded again");
}

#[test]
fn tab_moves_focus_out_of_the_process_table_when_cells_do_not_select() {
    // 0.9 改了 `DataTable` 的键位：`tab`/`shift+tab` 只在还有单元格可去时才绑定
    // （`tab_edges`），`cellRangeSelectable` 才绑 `shift+arrows`。本仓未开
    // `cell_selectable`，因此 Tab 必须把焦点交给下一个控件、不再被表格吞掉。
    // 判据：表格持有焦点时 Escape 清空选择（工具栏「结束进程」由可用变禁用）；
    // Tab 之后表格不再吃 Escape，选择保持不变。
    let mut app = start_with::<ProcessTreeApp>();
    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process visible");

    let row_actions_enabled = |app: &Headless| {
        app.screen()
            .enabled("结束进程")
            .expect("the end-process button is on screen")
    };

    app.press("gnome-shell").expect("select the row");
    assert!(
        row_actions_enabled(&app),
        "a selected row enables the process actions"
    );

    // 表格自己吃掉 Escape：清掉选择。
    app.press_key("escape").expect("escape in the table");
    assert!(
        !row_actions_enabled(&app),
        "Escape in the focused table clears the selection"
    );

    app.press("gnome-shell").expect("select the row again");
    app.press_key("tab").expect("tab");
    app.press_key("escape")
        .expect("escape after the focus moved on");
    assert!(
        row_actions_enabled(&app),
        "after Tab the table no longer takes Escape, so the selection stays"
    );
}

#[test]
fn telemetry_numbers_use_sans_font_with_tabular_nums() {
    use std::sync::{Arc, Mutex};

    use nsh_core::{FontVariant, MountItem};
    use nsh_manifest::ThemeFont;

    let sans = Manifest::DATA
        .theme_font(ThemeFont::Sans)
        .expect("theme sets font-sans");
    let mono = Manifest::DATA
        .theme_font(ThemeFont::Mono)
        .expect("theme sets font-mono");

    let root = Manifest::DATA.root::<WindowedRoot<SeededApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = true;

    let mut app = Headless::start(config).expect("headless starts");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_obs = captured.clone();

    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::Text { text, .. } = item
                && let Some(span) = text.spans.first()
            {
                cap_obs.lock().unwrap().push((
                    text.text.clone(),
                    span.style.font_family.map(|f| f.name().to_string()),
                    span.style.font_variant,
                ));
            }
        }
    });

    app.first_render().expect("first render");
    app.wait_for("正在接收").expect("network footer visible");

    // 1) 资源页小字（图例百分比、内存汇总、网络速率、Y 轴刻度）均使用 theme.json font-sans + tabular-nums。
    let items = captured.lock().unwrap();
    for needle in [
        "24.0%",
        "35.6 GiB (57.0%)，共 62.4 GiB",
        "1.4 MiB/s",
        "100 %",
    ] {
        let (_, family, variant) = items
            .iter()
            .rev()
            .find(|(txt, _, _)| txt.as_str() == needle)
            .unwrap_or_else(|| panic!("missing telemetry text {needle:?}"));

        assert_eq!(
            family.as_deref(),
            Some(sans.as_str()),
            "{needle:?} must use theme sans font rather than mono"
        );
        assert!(
            variant.has(FontVariant::TABULAR_NUMS),
            "{needle:?} must enable tabular-nums to prevent numeric jitter"
        );
    }
    drop(items);

    // 2) 快捷键弹窗内普通说明文本继承弹窗根的 font-sans，按键标识仍保留 font-mono。
    app.press("label:主菜单").expect("open main menu");
    app.press("键盘快捷键(K)").expect("open shortcuts dialog");
    app.wait_for("Ctrl+R").expect("shortcut key visible");

    let shortcut_items = captured.lock().unwrap();
    let (_, label_family, _) = shortcut_items
        .iter()
        .rev()
        .find(|(txt, _, _)| txt.as_str() == "立即刷新")
        .expect("shortcut label text captured");
    assert_eq!(
        label_family.as_deref(),
        Some(sans.as_str()),
        "normal text inside modal dialogs must inherit theme font-sans"
    );

    let (_, key_family, _) = shortcut_items
        .iter()
        .rev()
        .find(|(txt, _, _)| txt.as_str() == "Ctrl+R")
        .expect("shortcut text Ctrl+R captured");
    assert_eq!(key_family.as_deref(), Some(mono.as_str()));
}

#[test]
fn process_context_menu_offers_gnome_actions_with_priority_submenu_and_properties_sections() {
    let mut app = start_headless();

    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process row visible");

    // 1) 右键进程行：`DataTable` 的右键回调定位锚点，弹出应用自绘的 `Menu`
    //    （`DataTable` 自己监听右键，外层 `ContextMenu` 收不到事件）。
    app.right_click("gnome-shell").expect("open process menu");

    for item in [
        "属性",
        "内存映射",
        "打开的文件",
        "改变优先级",
        "设置亲和性…",
        "暂停",
        "恢复",
        "结束进程…",
        "强制停止…",
    ] {
        app.wait_for(item)
            .unwrap_or_else(|_| panic!("menu item {item:?} missing"));
    }

    // 2) 关闭菜单只回收「菜单目标态」：右键行仍保持选中，底部操作栏仍可用。
    app.press_key("escape").expect("dismiss process menu");
    app.wait_for_gone("内存映射", Duration::from_secs(2))
        .expect("menu must close on Escape");
    app.press("进程属性")
        .expect("bottom bar stays enabled for the right-clicked row");
    app.wait_for("进程信息")
        .expect("properties must open after menu close");
    app.press("text:关闭").expect("close properties dialog");

    // 3) 再次右键，验证「改变优先级」是级联子菜单：悬停展开后出现五档预设 + 自定义…
    //    （不就地展开）。
    app.right_click("gnome-shell")
        .expect("open process menu again");
    app.hover("改变优先级")
        .expect("hover priority submenu trigger");
    for level in ["非常高", "高", "普通", "低", "非常低", "自定义…"] {
        app.wait_for(level)
            .unwrap_or_else(|_| panic!("priority level {level:?} missing"));
    }

    // 4) 直接选择「属性」（真实选择路径：菜单项触发动作并关闭菜单）。
    //    测试不真正改写宿主机进程优先级，因此不做优先级点击。
    app.press("属性").expect("choose properties from menu");

    for section in ["详细信息", "状态", "使用情况", "进程信息"] {
        app.wait_for(section)
            .unwrap_or_else(|_| panic!("property section {section:?} missing"));
    }

    for row in [
        "进程 ID",
        "开始于",
        "优先级",
        "CPU 时间",
        "可写内存",
        "安全上下文",
        "等候频道",
        "控制组",
    ] {
        app.wait_for(row)
            .unwrap_or_else(|_| panic!("property row {row:?} missing"));
    }

    app.wait_for("普通 (0)")
        .expect("priority shown as label with nice value");

    // 5) 属性对话框底部提供结束与强制停止入口（对齐 GNOME 的底部操作栏）。
    app.wait_for("结束进程…")
        .expect("terminate action in properties footer");
    app.wait_for("强制停止…")
        .expect("force stop action in properties footer");

    app.press("text:关闭").expect("close properties dialog");
}

#[test]
fn process_auxiliary_dialogs_show_maps_files_and_affinity_selection() {
    let mut app = start_headless();

    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process row visible");
    app.press("gnome-shell").expect("select process row");

    // 内存映射：无权限/已退出的进程给出可读空状态，而不是空白弹窗。
    app.right_click("gnome-shell").expect("open process menu");
    app.press("内存映射").expect("choose memory maps");
    app.wait_for("PID 1537 · 0 条映射")
        .expect("maps dialog shows pid and count");
    app.wait_for("没有可显示的内存映射（进程可能已退出或权限不足）")
        .expect("maps empty state");
    app.press("text:关闭").expect("close maps dialog");

    // 打开的文件：显示计数说明与空状态。
    app.right_click("gnome-shell").expect("open process menu");
    app.press("打开的文件").expect("choose open files");
    app.wait_for("PID 1537 · 0 个已打开的文件")
        .expect("files dialog shows count");
    app.press("text:关闭").expect("close files dialog");

    // 设置亲和性：注入的 PID 在宿主机上不存在，读取失败必须显式报错，
    // 并且「应用」置灰——失败态绝不能被当作「全部核心已选」写入内核。
    app.right_click("gnome-shell").expect("open process menu");
    app.press("设置亲和性…").expect("choose affinity");
    app.wait_for("选择该进程允许运行的 CPU 核心（至少保留一个）。")
        .expect("affinity hint visible");
    app.wait_for("PID 1537 · 进程 1537 已不存在")
        .expect("affinity read failure is reported, not faked as all cores");
    app.wait_for("无法读取该进程的 CPU 亲和性（进程可能已退出或权限不足）")
        .expect("affinity empty state");
    assert!(
        app.shows("CPU 0"),
        "core list still renders from the kernel's CPU set"
    );

    // 「应用」必须置灰：否则用户一按就会用臆造的集合覆盖目标进程的绑定。
    let apply_err = app
        .press("应用")
        .expect_err("apply must be disabled while the affinity is unknown");
    assert!(
        apply_err.contains("disabled"),
        "apply should be disabled, got {apply_err:?}"
    );

    // 失败态下点任何一个核心都不能把「应用」解锁：复选框本身就该是禁用的。
    let core_err = app
        .press("CPU 3")
        .expect_err("core rows must be disabled while the affinity is unknown");
    assert!(
        core_err.contains("disabled"),
        "core rows should be disabled, got {core_err:?}"
    );

    let still_disabled = app
        .press("应用")
        .expect_err("apply must stay disabled after pressing a core");
    assert!(
        still_disabled.contains("disabled"),
        "apply should stay disabled, got {still_disabled:?}"
    );

    app.press("取消").expect("cancel affinity dialog");
}

#[test]
fn clicking_process_and_filesystem_column_headers_toggles_sort_with_single_chevron() {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use nsh_core::MountItem;
    use nsh_core::tailwind::state;

    let root = Manifest::DATA.root::<WindowedRoot<SeededApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1720.0), px(999.0));
    config.environment.idiom = Idiom::Desktop;
    config.environment.os = Os::Linux;
    config.environment.reduce_motion = true;

    let mut app = Headless::start(config).expect("headless starts");
    let tracked_states = Arc::new(Mutex::new(HashMap::new()));
    let header_ids = Arc::new(Mutex::new(HashMap::new()));
    let tracked_obs = tracked_states.clone();
    let ids_obs = header_ids.clone();

    app.observe(move |_, batch| {
        for item in &batch.items {
            match item {
                MountItem::ViewProps { id, props } => {
                    if let Some(tid) = props.test_id.as_deref()
                        && tid.starts_with("sort-header-")
                    {
                        ids_obs.lock().unwrap().insert(tid.to_owned(), *id);
                    }
                }

                MountItem::TrackStates { id, states } => {
                    tracked_obs.lock().unwrap().insert(*id, *states);
                }

                _ => {}
            }
        }
    });

    app.first_render().expect("first render");
    app.press("进程(P)").expect("switch to processes tab");
    app.wait_for("gnome-shell").expect("process row visible");

    // 校验表头自定义容器铺满整格全高（34pt 表头减去 1pt 底边线）且注册了 hover + active 状态追踪。
    let cpu_header_node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("sort-header-cpu"))
        .expect("sort-header-cpu layout node");
    assert!(
        cpu_header_node.bounds.size.height >= px(33.0)
            && cpu_header_node.bounds.size.width >= px(78.0),
        "custom header cell must stretch across full header cell bounds, got {:?}",
        cpu_header_node.bounds.size
    );

    let cpu_header_id = header_ids.lock().unwrap()["sort-header-cpu"];
    let cpu_tracked = tracked_states
        .lock()
        .unwrap()
        .get(&cpu_header_id)
        .copied()
        .unwrap_or(0);
    assert!(
        cpu_tracked & (state::HOVERED | state::PRESSED) == (state::HOVERED | state::PRESSED),
        "header cell must track hover and active states, got {cpu_tracked:#x}"
    );

    let header_chevron_counts = |app: &Headless| -> (usize, usize) {
        let mut up = 0;
        let mut down = 0;

        for node in app.screen().layout_nodes() {
            match node.test_id.as_deref() {
                Some("sort-chevron-up") => up += 1,

                Some("sort-chevron-down") => down += 1,

                _ => {}
            }
        }

        (up, down)
    };

    let row_y = |app: &Headless, needle: &str| {
        let id = app.screen().id(needle).expect(needle);

        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.id == id)
            .expect(needle)
            .bounds
            .origin
            .y
    };

    // 1) 初始按 % CPU 降序：表头仅存在 1 个向下单向箭头，且 gnome-shell (12.4%) 排在 electron (2.1%) 之上。
    assert_eq!(
        header_chevron_counts(&app),
        (0, 1),
        "default CPU descending sort must render exactly one downward chevron"
    );
    assert!(row_y(&app, "gnome-shell") < row_y(&app, "electron"));

    // 2) 直接点击 `% CPU` 标签切换为升序：箭头变为朝上，electron 排到 gnome-shell 之上。
    app.press("% CPU").expect("click % CPU header label");
    app.wait_for("gnome-shell").expect("rows refreshed");
    assert_eq!(
        header_chevron_counts(&app),
        (1, 0),
        "clicking % CPU header must flip sort to ascending with single upward chevron"
    );
    assert!(row_y(&app, "electron") < row_y(&app, "gnome-shell"));

    // 3) 点击 `名称` 标签按名称升序：仅名称列显示 1 个朝上单向箭头，electron 排在 gnome-shell 之上。
    app.press("名称").expect("click Name header label");
    app.wait_for("gnome-shell").expect("rows refreshed");
    assert_eq!(header_chevron_counts(&app), (1, 0));
    assert!(row_y(&app, "electron") < row_y(&app, "gnome-shell"));

    // 再次点击 `名称` 切换为降序：箭头翻转为朝下，gnome-shell 回到 electron 之上。
    app.press("名称").expect("click Name header label again");
    app.wait_for("gnome-shell").expect("rows refreshed");
    assert_eq!(header_chevron_counts(&app), (0, 1));
    assert!(row_y(&app, "gnome-shell") < row_y(&app, "electron"));

    // 4) 点击位于默认隐藏列（用户、状态）之后的可见列 `内存`：验证列索引映射不受隐藏列偏移影响。
    app.press("内存")
        .expect("click Memory header after hidden columns");
    app.wait_for("gnome-shell").expect("rows refreshed");
    assert_eq!(header_chevron_counts(&app), (0, 1));
    assert!(row_y(&app, "electron") < row_y(&app, "gnome-shell"));

    app.press("内存")
        .expect("click Memory header again to flip ascending");
    app.wait_for("gnome-shell").expect("rows refreshed");
    assert_eq!(header_chevron_counts(&app), (1, 0));
    assert!(row_y(&app, "gnome-shell") < row_y(&app, "electron"));

    // 5) 切换到文件系统页，验证同样支持点击列标签切换排序与单向指示箭头。
    app.press("文件系统(F)").expect("switch to filesystems tab");
    app.wait_for("/dev/mapper/luks").expect("fs row visible");
    assert_eq!(
        header_chevron_counts(&app),
        (1, 0),
        "default filesystem Directory ascending sort shows single upward chevron"
    );
    assert!(row_y(&app, "/") < row_y(&app, "/boot"));

    app.press("目录")
        .expect("click Directory header label to flip descending");
    app.wait_for("/dev/mapper/luks").expect("fs rows refreshed");
    assert_eq!(header_chevron_counts(&app), (0, 1));
    assert!(row_y(&app, "/boot") < row_y(&app, "/"));

    // 6) 点击位于默认隐藏列（空闲）之后的可见列 `可用`：验证文件系统页同样映射准确。
    app.press("可用")
        .expect("click Available header after hidden Free column");
    app.wait_for("/dev/mapper/luks").expect("fs rows refreshed");
    assert_eq!(header_chevron_counts(&app), (0, 1));
    assert!(row_y(&app, "/") < row_y(&app, "/boot"));

    app.press("可用")
        .expect("click Available header again to flip ascending");
    app.wait_for("/dev/mapper/luks").expect("fs rows refreshed");
    assert_eq!(header_chevron_counts(&app), (1, 0));
    assert!(row_y(&app, "/boot") < row_y(&app, "/"));
}
