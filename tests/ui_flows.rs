//! 基于 `nsh_testing::Headless` 的交互与渲染流程测试。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use nsh_core::Size;
use nsh_core::element::Root;
use nsh_core::platform::{Idiom, Os};
use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, WindowedRoot};
use system_monitor::Manifest;
use system_monitor::state::{AppController, MainTab, ThemeMode};
use system_monitor::sys::{
    FilesystemEntry, MemoryStats, ProcessEntry, ProcessState, ResourcePoint, ResourceSnapshot,
    SystemClock,
};
use system_monitor::ui::AppShell;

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

fn start_headless() -> Headless {
    start_with::<SeededApp>()
}

fn start_with<C: Component<Props = ()>>() -> Headless {
    let root: Root = Manifest::DATA.root::<WindowedRoot<C>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1120.0), px(740.0));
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
    let root: Root = Manifest::DATA.root::<WindowedRoot<SeededApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1120.0), px(740.0));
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
    app.press("搜索打开的文件(S)")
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
    let mut host_config = EngineConfig::new(Manifest::DATA.root::<ProductionRootTestApp>());
    host_config.viewport = Size::new(px(1120.0), px(740.0));
    host_config.environment.idiom = Idiom::Desktop;
    host_config.environment.os = Os::Linux;
    host_config.environment.reduce_motion = true;

    let mut host_app = Headless::start(host_config).expect("headless Linux engine starts");
    host_app.first_render().expect("first render");
    assert!(
        host_app.window_ids().expect("window registry").is_empty(),
        "Linux GPUI must render directly in the host window"
    );

    let mut shell_app = start_headless();
    shell_app
        .wait_for(Manifest::window_title())
        .expect("Linux CSD title bar visible");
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

    let root: Root = Manifest::DATA.root::<WindowedRoot<SmoothScrollPlotApp>>();
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1120.0), px(740.0));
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
