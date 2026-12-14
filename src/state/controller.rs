//! 全局响应式应用控制器：管理选项卡、偏好设置、采样调度、进程树/排序/筛选、文件系统与弹窗状态。

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::geometry::{Point, Points};
use nsh_core::platform::Appearance;
use nsh_core::prelude::*;

use crate::sys::{
    CpuAffinity, FilesystemEntry, FsColumnsConfig, FsSortKey, MemoryMapEntry, OpenFileMatch,
    PriorityLevel, ProcessColumnsConfig, ProcessDetails, ProcessEntry, ProcessFilter,
    ProcessIdentity, ProcessOpenFile, ProcessRowItem, ProcessSampler, ProcessSignal,
    ProcessSortKey, ResourceSampler, ResourceSnapshot, SystemClock,
};

struct SamplingSchedule {
    res_elapsed: f64,
    proc_elapsed: f64,
    fs_elapsed: f64,
}

impl SamplingSchedule {
    fn new() -> Self {
        Self {
            res_elapsed: 0.0,
            proc_elapsed: 0.0,
            fs_elapsed: 0.0,
        }
    }

    fn next_step(&self, res_int: f64, proc_int: f64, fs_int: f64, active_tab: MainTab) -> f64 {
        let res_rem = (res_int - self.res_elapsed).max(0.01);

        let proc_target = if active_tab == MainTab::Processes {
            proc_int
        } else {
            proc_int * 2.0
        };
        let proc_rem = (proc_target - self.proc_elapsed).max(0.01);

        let fs_rem = if active_tab == MainTab::FileSystems {
            (fs_int - self.fs_elapsed).max(0.01)
        } else {
            f64::INFINITY
        };

        res_rem.min(proc_rem).min(fs_rem).clamp(0.01, 0.25)
    }

    fn advance(&mut self, step: f64) {
        self.res_elapsed += step;
        self.proc_elapsed += step;
        self.fs_elapsed += step;
    }

    fn take_due(
        &mut self,
        res_int: f64,
        proc_int: f64,
        fs_int: f64,
        active_tab: MainTab,
    ) -> (bool, bool, bool) {
        const EPS: f64 = 1e-6;

        let res_due = self.res_elapsed + EPS >= res_int;

        if res_due {
            self.res_elapsed = 0.0;
        }

        let proc_target = if active_tab == MainTab::Processes {
            proc_int
        } else {
            proc_int * 2.0
        };
        let proc_due = self.proc_elapsed + EPS >= proc_target;

        if proc_due {
            self.proc_elapsed = 0.0;
        }

        let fs_due = self.fs_elapsed + EPS >= fs_int;

        if fs_due {
            self.fs_elapsed = 0.0;
        }

        (
            res_due,
            proc_due,
            fs_due && active_tab == MainTab::FileSystems,
        )
    }
}

struct InFlightGuard(Arc<AtomicBool>);

impl InFlightGuard {
    fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, AtomicOrdering::AcqRel, AtomicOrdering::Acquire)
            .ok()?;

        Some(Self(flag.clone()))
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.store(false, AtomicOrdering::Release);
    }
}

/// 顶部三大核心视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MainTab {
    Resources,
    Processes,
    FileSystems,
}

impl MainTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Resources => "资源(R)",

            Self::Processes => "进程(P)",

            Self::FileSystems => "文件系统(F)",
        }
    }

    pub fn to_preferences_tab(self) -> PreferencesTab {
        match self {
            Self::Resources => PreferencesTab::Resources,

            Self::Processes => PreferencesTab::Processes,

            Self::FileSystems => PreferencesTab::FileSystems,
        }
    }
}

/// 首选项弹窗内部选项卡。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreferencesTab {
    Resources,
    Processes,
    FileSystems,
}

impl PreferencesTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Resources => "资源",

            Self::Processes => "进程",

            Self::FileSystems => "文件系统",
        }
    }
}

/// 主题外观偏好。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn to_appearance(self) -> Appearance {
        match self {
            Self::System => Appearance::System,

            Self::Light => Appearance::Light,

            Self::Dark => Appearance::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",

            Self::Light => "浅色",

            Self::Dark => "深色",
        }
    }
}

/// 全局模态弹窗枚举。
#[derive(Debug, Clone, PartialEq)]
pub enum ActiveDialog {
    Preferences(PreferencesTab),
    ConfirmSignal {
        identity: ProcessIdentity,
        name: String,
        signal: ProcessSignal,
    },
    ProcessProperties(ProcessIdentity),
    MemoryMaps(ProcessIdentity),
    OpenFiles(ProcessIdentity),
    SetAffinity(ProcessIdentity),
    SetPriority(ProcessIdentity),
    SearchOpenFiles,
    Shortcuts,
    About,
}

/// Toast 通知语义级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Warning,
    Error,
}

/// Toast 通知载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub text: String,
    pub tone: ToastTone,
}

/// 全部偏好设置。
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorPreferences {
    pub theme: ThemeMode,

    pub resources_interval_secs: f64,
    pub chart_points: usize,
    pub smooth_curves: bool,
    pub cpu_stacked_area: bool,
    pub resources_iec: bool,
    pub memory_logarithmic: bool,
    pub network_in_bits: bool,

    pub processes_interval_secs: f64,
    pub smooth_refresh: bool,
    pub warn_before_kill: bool,
    pub divide_cpu_by_cores: bool,
    pub processes_iec: bool,
    pub process_columns: ProcessColumnsConfig,

    pub fs_interval_secs: f64,
    pub show_all_filesystems: bool,
    pub fs_columns: FsColumnsConfig,
}

impl Default for MonitorPreferences {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            resources_interval_secs: 1.0,
            chart_points: 60,
            smooth_curves: true,
            cpu_stacked_area: false,
            resources_iec: true,
            memory_logarithmic: false,
            network_in_bits: false,
            processes_interval_secs: 3.0,
            smooth_refresh: true,
            warn_before_kill: true,
            divide_cpu_by_cores: true,
            processes_iec: false,
            process_columns: ProcessColumnsConfig::default(),
            fs_interval_secs: 5.0,
            show_all_filesystems: false,
            fs_columns: FsColumnsConfig::default(),
        }
    }
}

/// 排序方向与键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec<K> {
    pub key: K,
    pub ascending: bool,
}

/// 共享应用状态控制器（所有字段为 `Copy` 信号或线程安全句柄）。
#[derive(Clone)]
pub struct AppController {
    pub active_tab: Signal<MainTab>,
    pub prefs: Signal<MonitorPreferences>,
    pub active_dialog: Signal<Option<ActiveDialog>>,
    pub toast: Signal<Option<ToastMessage>>,

    pub resources: Signal<ResourceSnapshot>,
    pub cpu_open: Signal<bool>,
    pub mem_open: Signal<bool>,
    pub net_open: Signal<bool>,
    pub disk_open: Signal<bool>,
    pub highlighted_core: Signal<Option<usize>>,

    pub processes: Signal<Vec<ProcessEntry>>,
    pub process_filter: Signal<ProcessFilter>,
    pub show_dependencies: Signal<bool>,
    pub process_search_open: Signal<bool>,
    pub process_search_query: Signal<String>,
    pub process_sort: Signal<Option<SortSpec<ProcessSortKey>>>,
    pub selected_process: Signal<Option<ProcessIdentity>>,
    pub collapsed_pids: Signal<HashSet<i32>>,

    pub filesystems: Signal<Vec<FilesystemEntry>>,
    pub fs_sort: Signal<Option<SortSpec<FsSortKey>>>,
    pub selected_fs_mount: Signal<Option<String>>,

    pub open_files_query: Signal<String>,
    pub open_files_results: Signal<Vec<OpenFileMatch>>,

    /// 当前「内存映射」弹窗展示的段表。
    pub memory_maps: Signal<Vec<MemoryMapEntry>>,
    /// 当前「打开的文件」弹窗展示的文件描述符。
    pub process_open_files: Signal<Vec<ProcessOpenFile>>,
    /// 当前「设置亲和性」弹窗的 CPU 集合。
    pub cpu_affinity: Signal<CpuAffinity>,
    /// 当前「自定义优先级」弹窗的 nice 值。
    pub custom_nice: Signal<f64>,
    /// 进程属性弹窗按需读取的重字段（`smaps_rollup` / `attr/current` / `wchan` / `cgroup`）。
    pub process_details: Signal<ProcessDetails>,
    /// 进程右键菜单锁定的目标（右键当下取定，防止刷新重排后误操作其他行）。
    pub process_menu_target: Signal<Option<ProcessIdentity>>,
    /// 进程右键菜单的打开位置（根视图坐标）。
    pub process_menu_at: Signal<Point<Points>>,
    /// 进程右键菜单是否打开。
    pub process_menu_open: Signal<bool>,
    /// 按进程打开的弹窗（内存映射 / 打开的文件 / 亲和性 / 属性）的代次，
    /// 用于丢弃过期异步结果，避免旧进程数据写进新弹窗。
    pub dialog_gen: Signal<u64>,
    /// 当前按进程打开的弹窗是否仍在读取（用于展示加载态而不是空态）。
    pub dialog_loading: Signal<bool>,

    resource_sampler: Arc<Mutex<ResourceSampler>>,
    process_sampler: Arc<Mutex<ProcessSampler>>,
    res_in_flight: Arc<AtomicBool>,
    proc_in_flight: Arc<AtomicBool>,
    fs_in_flight: Arc<AtomicBool>,
    open_files_gen: Arc<AtomicU64>,
    current_uid: u32,
    live: bool,
}

impl AppController {
    /// 创建带实时后台采样器的控制器（用于桌面运行）。
    ///
    /// 初始快照的 `core_count` 同步取 `/proc/stat` 的在线核数：首帧渲染时资源采样
    /// 还是默认值 1，而 CPU 图例行数（预置高度）在首帧就要用真实核数。
    pub fn new_live() -> Self {
        let mut controller = Self::new_ephemeral();
        controller.live = true;
        let cores = SystemClock::online_core_count();

        controller.resources.update(|snap| {
            snap.core_count = cores;
            snap.cpu_cores_percent = vec![0.0; cores];
        });

        controller.refresh_all_now();
        controller.start_sampling_loops();

        controller
    }

    /// 创建无后台线程的纯内存控制器（用于测试注入与无头预览）。
    pub fn new_ephemeral() -> Self {
        let prefs = MonitorPreferences::default();

        set_color_scheme(prefs.theme.to_appearance());

        Self {
            active_tab: signal(MainTab::Resources),
            prefs: signal(prefs),
            active_dialog: signal(None),
            toast: signal(None),
            resources: signal(ResourceSnapshot::default()),
            cpu_open: signal(true),
            mem_open: signal(true),
            net_open: signal(true),
            disk_open: signal(false),
            highlighted_core: signal(None),
            processes: signal(Vec::new()),
            process_filter: signal(ProcessFilter::Mine),
            show_dependencies: signal(false),
            process_search_open: signal(false),
            process_search_query: signal(String::new()),
            process_sort: signal(Some(SortSpec {
                key: ProcessSortKey::Cpu,
                ascending: false,
            })),
            selected_process: signal(None),
            collapsed_pids: signal(HashSet::new()),
            filesystems: signal(Vec::new()),
            fs_sort: signal(Some(SortSpec {
                key: FsSortKey::Directory,
                ascending: true,
            })),
            selected_fs_mount: signal(None),
            open_files_query: signal(String::new()),
            open_files_results: signal(Vec::new()),
            memory_maps: signal(Vec::new()),
            process_open_files: signal(Vec::new()),
            cpu_affinity: signal(CpuAffinity::default()),
            custom_nice: signal(0.0),
            process_details: signal(ProcessDetails::default()),
            process_menu_target: signal(None),
            process_menu_at: signal(Point {
                x: Points(0.0),
                y: Points(0.0),
            }),
            process_menu_open: signal(false),
            dialog_gen: signal(0),
            dialog_loading: signal(false),
            resource_sampler: Arc::new(Mutex::new(ResourceSampler::new(60))),
            process_sampler: Arc::new(Mutex::new(ProcessSampler::new())),
            res_in_flight: Arc::new(AtomicBool::new(false)),
            proc_in_flight: Arc::new(AtomicBool::new(false)),
            fs_in_flight: Arc::new(AtomicBool::new(false)),
            open_files_gen: Arc::new(AtomicU64::new(0)),
            current_uid: SystemClock::current_uid(),
            live: false,
        }
    }

    /// 启动按各页偏好间隔运行的采样任务。
    fn start_sampling_loops(&self) {
        let res_ctrl = self.clone();

        spawn(async move {
            let mut schedule = SamplingSchedule::new();

            loop {
                let (res_int, proc_int, fs_int, active_tab) = res_ctrl.prefs.with_untracked(|p| {
                    (
                        p.resources_interval_secs.clamp(0.25, 10.0),
                        p.processes_interval_secs.clamp(0.5, 30.0),
                        p.fs_interval_secs.clamp(1.0, 60.0),
                        res_ctrl.active_tab.get_untracked(),
                    )
                });

                let step = schedule.next_step(res_int, proc_int, fs_int, active_tab);

                timer(Duration::from_secs_f64(step)).await;
                schedule.advance(step);

                let (res_due, proc_due, fs_due) =
                    schedule.take_due(res_int, proc_int, fs_int, active_tab);

                if res_due {
                    res_ctrl.sample_resources_now();
                }

                if proc_due {
                    res_ctrl.sample_processes_now();
                }

                if fs_due {
                    res_ctrl.sample_filesystems_now();
                }
            }
        });
    }

    pub fn refresh_all_now(&self) {
        self.sample_resources_now();
        self.sample_processes_now();
        self.sample_filesystems_now();
    }

    pub fn sample_resources_now(&self) {
        if !self.live {
            return;
        }

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.res_in_flight) else {
            return;
        };

        let sampler = self.resource_sampler.clone();
        let points = self.prefs.with_untracked(|p| p.chart_points);
        let resources_sig = self.resources;

        spawn(async move {
            let _guard = guard_flag;

            let result = blocking(move || {
                let mut guard = sampler.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_history_points(points);

                guard.sample_resources()
            })
            .await;

            if let Ok(Some(snapshot)) = result {
                resources_sig.set(snapshot);
            }
        });
    }

    pub fn sample_processes_now(&self) {
        if !self.live {
            return;
        }

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.proc_in_flight) else {
            return;
        };

        let sampler = self.process_sampler.clone();
        let (divide, smooth, core_count) = (
            self.prefs.with_untracked(|p| p.divide_cpu_by_cores),
            self.prefs.with_untracked(|p| p.smooth_refresh),
            self.resources.with_untracked(|r| r.core_count),
        );
        let processes_sig = self.processes;

        spawn(async move {
            let _guard = guard_flag;

            let result = blocking(move || {
                let mut guard = sampler.lock().unwrap_or_else(|e| e.into_inner());

                guard.sample_processes(divide, core_count)
            })
            .await;

            if let Ok(mut list) = result {
                if smooth {
                    let prev_map = processes_sig.with_untracked(|old| {
                        old.iter()
                            .map(|p| (p.identity(), p.cpu_percent))
                            .collect::<HashMap<_, _>>()
                    });

                    for entry in &mut list {
                        if let Some(prev) = prev_map.get(&entry.identity()) {
                            entry.cpu_percent = entry.cpu_percent * 0.7 + prev * 0.3;
                        }
                    }
                }

                processes_sig.set(list);
            }
        });
    }

    pub fn sample_filesystems_now(&self) {
        if !self.live {
            return;
        }

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.fs_in_flight) else {
            return;
        };

        let show_all = self.prefs.with_untracked(|p| p.show_all_filesystems);
        let fs_sig = self.filesystems;

        spawn(async move {
            let _guard = guard_flag;

            let result = blocking(move || FilesystemEntry::collect(show_all)).await;

            if let Ok(list) = result {
                fs_sig.set(list);
            }
        });
    }

    pub fn set_tab(&self, tab: MainTab) {
        self.active_tab.set(tab);

        match tab {
            MainTab::Resources => self.sample_resources_now(),

            MainTab::Processes => self.sample_processes_now(),

            MainTab::FileSystems => self.sample_filesystems_now(),
        }
    }

    pub fn set_theme(&self, mode: ThemeMode) {
        self.prefs.update(|p| p.theme = mode);

        set_color_scheme(mode.to_appearance());
    }

    pub fn push_toast(&self, text: impl Into<String>, tone: ToastTone) {
        self.toast.set(Some(ToastMessage {
            text: text.into(),
            tone,
        }));
    }

    pub fn clear_toast(&self) {
        self.toast.set(None);
    }

    pub fn toggle_process_search(&self) {
        let next = !self.process_search_open.get_untracked();

        self.process_search_open.set(next);

        if !next {
            self.process_search_query.set(String::new());
        }
    }

    pub fn toggle_process_tree_expand(&self, pid: i32) {
        self.collapsed_pids.update(|set| {
            if !set.insert(pid) {
                set.remove(&pid);
            }
        });
    }

    pub fn request_process_signal(&self, identity: ProcessIdentity, signal: ProcessSignal) {
        let warn = self.prefs.with_untracked(|p| p.warn_before_kill);

        if signal.is_destructive() && warn {
            let name = self
                .processes
                .with_untracked(|list| {
                    list.iter()
                        .find(|p| p.identity() == identity)
                        .map(|p| p.name.clone())
                })
                .unwrap_or_else(|| format!("PID {}", identity.pid));

            self.active_dialog.set(Some(ActiveDialog::ConfirmSignal {
                identity,
                name,
                signal,
            }));

            return;
        }

        self.execute_process_signal(identity, signal);
    }

    pub fn execute_process_signal(&self, identity: ProcessIdentity, signal: ProcessSignal) {
        match identity.send_signal(signal) {
            Ok(()) => {
                self.push_toast(
                    format!("已向进程 {} 发送{}信号", identity.pid, signal.label()),
                    ToastTone::Info,
                );
                self.sample_processes_now();
            }

            Err(err) => self.push_toast(err, ToastTone::Error),
        }
    }

    /// 应用「改变优先级」子菜单选择：写入 nice 值后刷新进程列表。
    pub fn set_process_priority(&self, identity: ProcessIdentity, level: PriorityLevel) {
        match identity.set_priority(level.nice()) {
            Ok(()) => {
                self.push_toast(
                    format!("已把进程 {} 的优先级设为{}", identity.pid, level.label()),
                    ToastTone::Info,
                );
                self.sample_processes_now();
            }

            Err(err) => self.push_toast(err, ToastTone::Error),
        }
    }

    /// 打开「内存映射」并异步加载段表（读取 `/proc/<pid>/maps`）。
    ///
    /// 每次打开都推进 `dialog_gen`，读完只在代次未变时回写，避免旧进程的
    /// 结果覆盖用户后来打开的另一个进程的弹窗。
    pub fn open_memory_maps(&self, identity: ProcessIdentity) {
        self.memory_maps.set(Vec::new());
        self.active_dialog
            .set(Some(ActiveDialog::MemoryMaps(identity)));

        let maps = self.memory_maps;

        self.load_async(move || identity.memory_maps(), move |list| maps.set(list));
    }

    /// 打开「打开的文件」并异步加载文件描述符列表。
    pub fn open_process_files(&self, identity: ProcessIdentity) {
        self.process_open_files.set(Vec::new());
        self.active_dialog
            .set(Some(ActiveDialog::OpenFiles(identity)));

        let files = self.process_open_files;

        self.load_async(move || identity.open_files(), move |list| files.set(list));
    }

    /// 打开「设置亲和性」并异步读取当前 CPU 亲和性（核心集合取自内核，不依赖采样结果）。
    pub fn open_set_affinity(&self, identity: ProcessIdentity) {
        self.cpu_affinity.set(CpuAffinity::default());
        self.active_dialog
            .set(Some(ActiveDialog::SetAffinity(identity)));

        let affinity = self.cpu_affinity;

        self.load_async(
            move || identity.cpu_affinity(),
            move |found| affinity.set(found),
        );
    }

    /// 打开进程属性弹窗：设置弹窗并异步读取重字段（`smaps_rollup` / `attr/current` /
    /// `wchan` / `cgroup`）。
    ///
    /// 读取由这个打开动作触发（不在视图构建期写信号），每次打开都重新读取，
    /// 因此不存在「沿用上次 `wchan` / `cgroup`」的过期数据问题。
    pub fn open_process_properties(&self, identity: ProcessIdentity) {
        self.active_dialog
            .set(Some(ActiveDialog::ProcessProperties(identity)));

        self.process_details.set(ProcessDetails::default());

        let details = self.process_details;

        self.load_async(move || identity.details(), move |found| details.set(found));
    }

    /// 在后台读取弹窗数据并回写：推进代次、置加载态，读到后仅在代次未变时写信号。
    ///
    /// 代次校验让「A 打开 → 关闭 → B 打开」时 A 的慢结果不会覆盖 B 的数据。
    fn load_async<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
        commit: impl FnOnce(T) + 'static,
    ) {
        let stamp = self.next_dialog_gen();
        let loading = self.dialog_loading;

        loading.set(true);

        let gen_sig = self.dialog_gen;

        spawn(async move {
            let result = blocking(read).await;

            if gen_sig.get_untracked() != stamp {
                return;
            }

            loading.set(false);

            if let Ok(value) = result {
                commit(value);
            }
        });
    }

    fn next_dialog_gen(&self) -> u64 {
        let next = self.dialog_gen.get_untracked().wrapping_add(1);

        self.dialog_gen.set(next);

        next
    }

    /// 在「设置亲和性」中切换某个核心（至少保留一个核心）。
    pub fn toggle_affinity_core(&self, core: usize) {
        self.cpu_affinity.update(|a| a.toggle(core));
    }

    /// 打开「自定义优先级」并带入当前 nice 值。
    pub fn open_set_priority(&self, identity: ProcessIdentity) {
        let current = self
            .processes
            .with_untracked(|list| {
                list.iter()
                    .find(|p| p.identity() == identity)
                    .map(|p| p.nice as f64)
            })
            .unwrap_or(0.0);

        self.custom_nice.set(current);
        self.active_dialog
            .set(Some(ActiveDialog::SetPriority(identity)));
    }

    /// 应用「自定义优先级」中的 nice 值并关闭弹窗。
    pub fn apply_custom_priority(&self, identity: ProcessIdentity) {
        let nice = self.custom_nice.get_untracked().round() as i64;

        match identity.set_priority(nice) {
            Ok(()) => {
                self.active_dialog.set(None);
                self.push_toast(
                    format!("已把进程 {} 的 nice 值设为 {nice}", identity.pid),
                    ToastTone::Info,
                );
                self.sample_processes_now();
            }

            Err(err) => self.push_toast(err, ToastTone::Error),
        }
    }

    /// 应用「设置亲和性」的选择并关闭弹窗。
    pub fn apply_cpu_affinity(&self, identity: ProcessIdentity) {
        // 读取失败的未知态绝不能写入：那会把目标进程真实的绑定覆盖成臆造的集合。
        if !self.cpu_affinity.with_untracked(CpuAffinity::is_known) {
            self.push_toast(
                "无法读取该进程的 CPU 亲和性，已取消本次设置".to_owned(),
                ToastTone::Error,
            );

            return;
        }

        let cores = self.cpu_affinity.with_untracked(|a| a.selected.clone());

        match identity.set_cpu_affinity(&cores) {
            Ok(()) => {
                self.active_dialog.set(None);
                self.push_toast(
                    format!(
                        "已把进程 {} 绑定到 {} 个 CPU 核心",
                        identity.pid,
                        cores.len()
                    ),
                    ToastTone::Info,
                );
                self.sample_processes_now();
            }

            Err(err) => self.push_toast(err, ToastTone::Error),
        }
    }

    pub fn run_open_files_search(&self) {
        let query = self.open_files_query.get_untracked();
        let out = self.open_files_results;
        let seq = self.open_files_gen.clone();
        let req_id = seq.fetch_add(1, AtomicOrdering::AcqRel).wrapping_add(1);

        spawn(async move {
            if let Ok(found) = blocking(move || OpenFileMatch::search(&query, 120)).await
                && seq.load(AtomicOrdering::Acquire) == req_id
            {
                out.set(found);
            }
        });
    }

    /// 按当前筛选、搜索词、依赖树与排序规整展示行。
    pub fn visible_process_rows(&self) -> Vec<ProcessRowItem> {
        let filter = self.process_filter.get();
        let query = self.process_search_query.get().trim().to_lowercase();
        let tree_mode = self.show_dependencies.get();
        let sort_spec = self.process_sort.get();
        let collapsed = self.collapsed_pids.get();
        let uid = self.current_uid;

        let mut filtered = self.processes.with(|all| {
            all.iter()
                .filter(|p| match filter {
                    ProcessFilter::Active => p.state.is_active() || p.cpu_percent >= 0.05,

                    ProcessFilter::All => true,

                    ProcessFilter::Mine => p.uid == uid,
                })
                .filter(|p| {
                    if query.is_empty() {
                        return true;
                    }

                    p.name.to_lowercase().contains(&query)
                        || p.pid.to_string().contains(&query)
                        || p.user.to_lowercase().contains(&query)
                        || p.cmdline.to_lowercase().contains(&query)
                })
                .cloned()
                .collect::<Vec<_>>()
        });

        ProcessTreeBuilder::sort(&mut filtered, sort_spec);

        if !tree_mode || !query.is_empty() {
            return filtered
                .into_iter()
                .map(|entry| ProcessRowItem {
                    entry,
                    depth: 0,
                    has_children: false,
                    expanded: false,
                })
                .collect();
        }

        ProcessTreeBuilder::build(filtered, &collapsed)
    }

    /// 按当前排序规则规整文件系统展示行。
    pub fn visible_filesystems(&self) -> Vec<FilesystemEntry> {
        let sort_spec = self.fs_sort.get();
        let mut list = self.filesystems.get();

        if let Some(spec) = sort_spec {
            list.sort_by(|a, b| {
                let ord = match spec.key {
                    FsSortKey::Device => a.device.to_lowercase().cmp(&b.device.to_lowercase()),

                    FsSortKey::Directory => a.mount_point.cmp(&b.mount_point),

                    FsSortKey::Type => a.fs_type.to_lowercase().cmp(&b.fs_type.to_lowercase()),

                    FsSortKey::Total => a.total_bytes.cmp(&b.total_bytes),

                    FsSortKey::Free => a.free_bytes.cmp(&b.free_bytes),

                    FsSortKey::Available => a.available_bytes.cmp(&b.available_bytes),

                    FsSortKey::Used => a.used_bytes.cmp(&b.used_bytes),

                    FsSortKey::Percent => a
                        .used_percent()
                        .partial_cmp(&b.used_percent())
                        .unwrap_or(Ordering::Equal),
                };

                if spec.ascending { ord } else { ord.reverse() }
            });
        }

        list
    }
}

struct ProcessTreeBuilder;

impl ProcessTreeBuilder {
    fn sort(list: &mut [ProcessEntry], spec: Option<SortSpec<ProcessSortKey>>) {
        let Some(spec) = spec else {
            return;
        };

        list.sort_by(|a, b| {
            let ord = match spec.key {
                ProcessSortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),

                ProcessSortKey::Cpu => a
                    .cpu_percent
                    .partial_cmp(&b.cpu_percent)
                    .unwrap_or(Ordering::Equal),

                ProcessSortKey::Pid => a.pid.cmp(&b.pid),

                ProcessSortKey::User => a.user.to_lowercase().cmp(&b.user.to_lowercase()),

                ProcessSortKey::State => a.state.label().cmp(b.state.label()),

                ProcessSortKey::Memory => a.memory_bytes.cmp(&b.memory_bytes),

                ProcessSortKey::VirtualMemory => a.virtual_bytes.cmp(&b.virtual_bytes),

                ProcessSortKey::ResidentMemory => a.resident_bytes.cmp(&b.resident_bytes),

                ProcessSortKey::SharedMemory => a.shared_bytes.cmp(&b.shared_bytes),

                ProcessSortKey::DiskReadTotal => a.disk_read_total.cmp(&b.disk_read_total),

                ProcessSortKey::DiskWriteTotal => a.disk_write_total.cmp(&b.disk_write_total),

                ProcessSortKey::DiskReadRate => a
                    .disk_read_rate
                    .unwrap_or(-1.0)
                    .partial_cmp(&b.disk_read_rate.unwrap_or(-1.0))
                    .unwrap_or(Ordering::Equal),

                ProcessSortKey::DiskWriteRate => a
                    .disk_write_rate
                    .unwrap_or(-1.0)
                    .partial_cmp(&b.disk_write_rate.unwrap_or(-1.0))
                    .unwrap_or(Ordering::Equal),

                ProcessSortKey::Priority => a.nice.cmp(&b.nice),
            };

            let ord = if spec.ascending { ord } else { ord.reverse() };

            ord.then_with(|| a.pid.cmp(&b.pid))
        });
    }

    fn build(entries: Vec<ProcessEntry>, collapsed: &HashSet<i32>) -> Vec<ProcessRowItem> {
        let pid_set = entries.iter().map(|e| e.pid).collect::<HashSet<_>>();
        let mut children_map = HashMap::<_, Vec<_>>::new();
        let mut roots = Vec::new();

        for (idx, entry) in entries.iter().enumerate() {
            if entry.ppid != entry.pid && pid_set.contains(&entry.ppid) {
                children_map.entry(entry.ppid).or_default().push(idx);
            } else {
                roots.push(idx);
            }
        }

        let mut out = Vec::with_capacity(entries.len());
        let mut visited = HashSet::with_capacity(entries.len());

        for root_idx in roots {
            Self::dfs(
                root_idx,
                0,
                &entries,
                &children_map,
                collapsed,
                &mut visited,
                &mut out,
            );
        }

        // 兜底：若存在因极端 PID 复用成环而未从根触达的孤立节点，确保不静默丢失。
        for idx in 0..entries.len() {
            if !visited.contains(&entries[idx].pid) {
                Self::dfs(
                    idx,
                    0,
                    &entries,
                    &children_map,
                    collapsed,
                    &mut visited,
                    &mut out,
                );
            }
        }

        out
    }

    fn mark_subtree_visited(
        idx: usize,
        entries: &[ProcessEntry],
        children_map: &HashMap<i32, Vec<usize>>,
        visited: &mut HashSet<i32>,
    ) {
        let pid = entries[idx].pid;

        if !visited.insert(pid) {
            return;
        }

        if let Some(kids) = children_map.get(&pid) {
            for &child_idx in kids {
                Self::mark_subtree_visited(child_idx, entries, children_map, visited);
            }
        }
    }

    fn dfs(
        idx: usize,
        depth: usize,
        entries: &[ProcessEntry],
        children_map: &HashMap<i32, Vec<usize>>,
        collapsed: &HashSet<i32>,
        visited: &mut HashSet<i32>,
        out: &mut Vec<ProcessRowItem>,
    ) {
        let entry = &entries[idx];

        if !visited.insert(entry.pid) {
            return;
        }

        let child_indices = children_map.get(&entry.pid);
        let has_children = child_indices.is_some_and(|v| !v.is_empty());
        let expanded = !collapsed.contains(&entry.pid);

        out.push(ProcessRowItem {
            entry: entry.clone(),
            depth,
            has_children,
            expanded,
        });

        if let Some(kids) = child_indices {
            if expanded {
                for &child_idx in kids {
                    Self::dfs(
                        child_idx,
                        depth + 1,
                        entries,
                        children_map,
                        collapsed,
                        visited,
                        out,
                    );
                }
            } else {
                for &child_idx in kids {
                    Self::mark_subtree_visited(child_idx, entries, children_map, visited);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::ProcessState;

    fn sample_proc(pid: i32, ppid: i32, cpu: f64, name: &str) -> ProcessEntry {
        ProcessEntry {
            pid,
            ppid,
            uid: 1000,
            user: "sherlock".to_owned(),
            name: name.to_owned(),
            cmdline: name.to_owned(),
            state: ProcessState::Sleeping,
            starttime_ticks: pid as u64 * 10,
            cpu_percent: cpu,
            virtual_bytes: 1024,
            resident_bytes: 512,
            shared_bytes: 128,
            memory_bytes: 384,
            disk_read_total: None,
            disk_write_total: None,
            disk_read_rate: None,
            disk_write_rate: None,
            nice: 0,
            threads: 1,
            cpu_time_ticks: 0,
            started_at_unix: 0,
        }
    }

    #[test]
    fn process_tree_respects_collapsed_ancestors() {
        let procs = vec![
            sample_proc(10, 1, 5.0, "systemd"),
            sample_proc(20, 10, 12.0, "shell"),
            sample_proc(30, 20, 3.0, "worker"),
        ];
        let mut collapsed = HashSet::new();

        let expanded_tree = ProcessTreeBuilder::build(procs.clone(), &collapsed);

        assert_eq!(expanded_tree.len(), 3);
        assert_eq!(expanded_tree[0].depth, 0);
        assert_eq!(expanded_tree[1].depth, 1);
        assert_eq!(expanded_tree[2].depth, 2);

        collapsed.insert(20);
        let collapsed_tree = ProcessTreeBuilder::build(procs, &collapsed);

        assert_eq!(collapsed_tree.len(), 2);
        assert!(collapsed_tree[1].has_children);
        assert!(!collapsed_tree[1].expanded);
    }

    #[test]
    fn sampling_schedule_hits_quarter_second_intervals_precisely() {
        for target in [0.25_f64, 0.75, 1.25] {
            let mut sched = SamplingSchedule::new();
            let mut total = 0.0_f64;

            loop {
                let step = sched.next_step(target, 3.0, 5.0, MainTab::Resources);
                total += step;
                sched.advance(step);

                let (res_due, _, _) = sched.take_due(target, 3.0, 5.0, MainTab::Resources);

                if res_due {
                    break;
                }
            }

            assert!(
                (total - target).abs() < 1e-6,
                "expected {target}s, got {total}s"
            );
        }
    }
}
