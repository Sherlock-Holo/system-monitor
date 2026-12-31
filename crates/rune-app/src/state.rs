//! 应用状态、后台异步采样器、进程树构造与视图辅助方法。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use rune::task;
use rune::{AppHandle, LiveText, TextEdit, Tx};
use rune_kit::{MenuState, NumberFieldState, SortDir, TableState};

use crate::charts::{ChartFrame, ChartSeries, RollingChart};
use crate::sys::linux::SystemClock;
use crate::sys::{
    CpuAffinity, FilesystemEntry, FsColumnsConfig, FsSortKey, MemoryMapEntry, OpenFileMatch,
    ProcessColumnsConfig, ProcessDetails, ProcessEntry, ProcessFilter, ProcessIdentity,
    ProcessOpenFile, ProcessRowItem, ProcessSampler, ProcessSignal, ProcessSortKey, ResourcePoint,
    ResourceSampler, ResourceSnapshot, TelemetryFormat,
};
use crate::theme::ThemePalette;

/// 资源页默认视口估宽（用于启动首帧图表宽度初始化）。
pub const DEFAULT_VIEWPORT_W: f32 = 1720.0;
pub const DEFAULT_VIEWPORT_H: f32 = 919.0;
pub const COMPACT_TICKS_THRESHOLD: f32 = 96.0;
pub const MIN_CHART_HEIGHT: f32 = 64.0;
const OUTER_PADDING_Y: f32 = 20.0;
const CARD_GAP_TOTAL_Y: f32 = 24.0;
const CARD_HEADER_H: f32 = 29.0;
const CARD_BORDER_Y: f32 = 2.0;
const BODY_PADDING_Y: f32 = 16.0;
const X_AXIS_FOOTER_H: f32 = 16.0;
const PLOT_FOOTER_GAP_Y: f32 = 6.0;
const LEGEND_CELL_STRIDE_W: f32 = 136.0;
const LEGEND_COL_GAP_X: f32 = 6.0;
const LEGEND_ROW_H: f32 = 18.0;
// 与 `views.rs` 中 `row().flex_wrap().gap(6.0)` 实际行间距严格一致。
const LEGEND_ROW_GAP_Y: f32 = 6.0;
const LEGEND_CHROME_W: f32 = 52.0;
const MEM_FOOTER_H: f32 = 50.0;
const NET_FOOTER_H: f32 = 38.0;
const DISK_FOOTER_H: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System = 0,
    Light = 1,
    Dark = 2,
}

impl ThemeMode {
    pub fn from_usize(i: usize) -> Self {
        match i {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrefsTab {
    Resources = 0,
    Processes = 1,
    FileSystems = 2,
}

impl PrefsTab {
    pub fn from_usize(i: usize) -> Self {
        match i {
            1 => Self::Processes,
            2 => Self::FileSystems,
            _ => Self::Resources,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Prefs {
    pub theme: ThemeMode,
    pub res_interval: f64,
    pub proc_interval: f64,
    pub fs_interval: f64,
    pub chart_points: usize,
    pub smooth_curves: bool,
    pub cpu_stacked_area: bool,
    pub resources_iec: bool,
    pub memory_logarithmic: bool,
    pub network_in_bits: bool,
    pub smooth_refresh: bool,
    pub warn_before_kill: bool,
    pub divide_cpu_by_cores: bool,
    pub processes_iec: bool,
    pub show_all_filesystems: bool,
    pub process_columns: ProcessColumnsConfig,
    pub fs_columns: FsColumnsConfig,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeMode::System,
            res_interval: 1.0,
            proc_interval: 3.0,
            fs_interval: 5.0,
            chart_points: 60,
            smooth_curves: true,
            cpu_stacked_area: false,
            resources_iec: true,
            memory_logarithmic: false,
            network_in_bits: false,
            smooth_refresh: true,
            warn_before_kill: true,
            divide_cpu_by_cores: true,
            processes_iec: true,
            show_all_filesystems: false,
            process_columns: ProcessColumnsConfig::default(),
            fs_columns: FsColumnsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Resources = 0,
    Processes = 1,
    FileSystems = 2,
}

impl Tab {
    pub fn from_usize(i: usize) -> Tab {
        match i {
            1 => Tab::Processes,
            2 => Tab::FileSystems,
            _ => Tab::Resources,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum DialogKind {
    Preferences(PrefsTab),
    ConfirmSignal {
        identity: ProcessIdentity,
        name: String,
        signal: ProcessSignal,
    },
    Process(ProcessIdentity),
    MemoryMaps(ProcessIdentity),
    OpenFiles(ProcessIdentity),
    Affinity(ProcessIdentity),
    Priority(ProcessIdentity),
    SearchOpenFiles,
    Shortcuts,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Error,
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

/// 资源页高频数值文本的 `LiveText` 句柄组：配合 `rune::memo` 复用静态控件子树，
/// 秒级采样时仅原地刷新文本，不触发整张图例/卡片脚部/头部重建。
pub struct ResourceLive {
    pub cpu_summary: LiveText,
    pub cpu_cores: RefCell<Vec<LiveText>>,
    pub mem_summary: LiveText,
    pub mem_detail: LiveText,
    pub mem_extra: LiveText,
    pub swap_detail: LiveText,
    pub net_summary: LiveText,
    pub net_rx_rate: LiveText,
    pub net_rx_total: LiveText,
    pub net_tx_rate: LiveText,
    pub net_tx_total: LiveText,
    pub disk_summary: LiveText,
    pub disk_read_rate: LiveText,
    pub disk_write_rate: LiveText,
}

impl ResourceLive {
    pub fn new(cores: usize) -> Self {
        let mut cpu_cores = Vec::with_capacity(cores.max(1));
        for _ in 0..cores.max(1) {
            cpu_cores.push(LiveText::new("0.0%"));
        }
        Self {
            cpu_summary: LiveText::new("总计 0.0% · 1 核心"),
            cpu_cores: RefCell::new(cpu_cores),
            mem_summary: LiveText::new("内存 0.0% · 交换 0.0%"),
            mem_detail: LiveText::new("0 B (0.0%)，共 0 B"),
            mem_extra: LiveText::new("缓存 0 B"),
            swap_detail: LiveText::new("0 B (0.0%)，共 0 B"),
            net_summary: LiveText::new("↓ 0 B/s ↑ 0 B/s"),
            net_rx_rate: LiveText::new("0 B/s"),
            net_rx_total: LiveText::new("0 B"),
            net_tx_rate: LiveText::new("0 B/s"),
            net_tx_total: LiveText::new("0 B"),
            disk_summary: LiveText::new("读 0 B/s 写 0 B/s"),
            disk_read_rate: LiveText::new("0 B/s（累计 0 B）"),
            disk_write_rate: LiveText::new("0 B/s（累计 0 B）"),
        }
    }

    pub fn core_text(&self, idx: usize) -> LiveText {
        let mut cores = self.cpu_cores.borrow_mut();
        while cores.len() <= idx {
            cores.push(LiveText::new("0.0%"));
        }
        cores[idx].clone()
    }

    pub fn sync(&self, res: &ResourceSnapshot, prefs: &Prefs) {
        let cores = res.core_count.max(1).max(res.cpu_cores_percent.len());
        self.cpu_summary.set_instant(format!(
            "总计 {:.1}% · {} 核心",
            res.cpu_total_percent, cores
        ));
        {
            let mut list = self.cpu_cores.borrow_mut();
            while list.len() < cores {
                list.push(LiveText::new("0.0%"));
            }
            for (i, slot) in list.iter().enumerate().take(cores) {
                let pct = res.cpu_cores_percent.get(i).copied().unwrap_or(0.0);
                slot.set_instant(format!("{pct:.1}%"));
            }
        }

        let mem = &res.memory;
        self.mem_summary.set_instant(format!(
            "内存 {:.1}% · 交换 {:.1}%（{} / {}）",
            mem.used_percent(),
            mem.swap_percent(),
            TelemetryFormat::bytes(mem.used_bytes, prefs.resources_iec),
            TelemetryFormat::bytes(mem.total_bytes, prefs.resources_iec),
        ));
        self.mem_detail.set_instant(format!(
            "{} ({:.1}%)，共 {}",
            TelemetryFormat::bytes(mem.used_bytes, prefs.resources_iec),
            mem.used_percent(),
            TelemetryFormat::bytes(mem.total_bytes, prefs.resources_iec),
        ));
        let mem_extra = match (mem.cgroup_limit_bytes, mem.cgroup_used_bytes) {
            (Some(limit), Some(curr)) if limit < mem.total_bytes => format!(
                "缓存 {} · 容器限额 {} / 当前 {}",
                TelemetryFormat::bytes(mem.cached_bytes, prefs.resources_iec),
                TelemetryFormat::bytes(limit, prefs.resources_iec),
                TelemetryFormat::bytes(curr, prefs.resources_iec),
            ),
            _ => format!(
                "缓存 {}",
                TelemetryFormat::bytes(mem.cached_bytes, prefs.resources_iec)
            ),
        };
        self.mem_extra.set_instant(mem_extra);
        self.swap_detail.set_instant(format!(
            "{} ({:.1}%)，共 {}",
            TelemetryFormat::bytes(mem.swap_used_bytes, prefs.resources_iec),
            mem.swap_percent(),
            TelemetryFormat::bytes(mem.swap_total_bytes, prefs.resources_iec),
        ));

        self.net_summary.set_instant(format!(
            "↓ {} ↑ {}",
            TelemetryFormat::rate(res.net_rx_rate, prefs.resources_iec, prefs.network_in_bits),
            TelemetryFormat::rate(res.net_tx_rate, prefs.resources_iec, prefs.network_in_bits),
        ));
        self.net_rx_rate.set_instant(TelemetryFormat::rate(
            res.net_rx_rate,
            prefs.resources_iec,
            prefs.network_in_bits,
        ));
        self.net_rx_total.set_instant(TelemetryFormat::bytes(
            res.net_rx_total,
            prefs.resources_iec,
        ));
        self.net_tx_rate.set_instant(TelemetryFormat::rate(
            res.net_tx_rate,
            prefs.resources_iec,
            prefs.network_in_bits,
        ));
        self.net_tx_total.set_instant(TelemetryFormat::bytes(
            res.net_tx_total,
            prefs.resources_iec,
        ));

        self.disk_summary.set_instant(format!(
            "读 {} 写 {}",
            TelemetryFormat::rate(res.disk_read_rate, prefs.resources_iec, false),
            TelemetryFormat::rate(res.disk_write_rate, prefs.resources_iec, false),
        ));
        self.disk_read_rate.set_instant(format!(
            "{}（累计 {}）",
            TelemetryFormat::rate(res.disk_read_rate, prefs.resources_iec, false),
            TelemetryFormat::bytes(res.disk_read_total, prefs.resources_iec),
        ));
        self.disk_write_rate.set_instant(format!(
            "{}（累计 {}）",
            TelemetryFormat::rate(res.disk_write_rate, prefs.resources_iec, false),
            TelemetryFormat::bytes(res.disk_write_total, prefs.resources_iec),
        ));
    }
}

pub struct State {
    pub tab: Tab,
    pub prefs: Prefs,

    pub res_sampler: Arc<Mutex<ResourceSampler>>,
    pub proc_sampler: Arc<Mutex<ProcessSampler>>,
    res_in_flight: Arc<AtomicBool>,
    proc_in_flight: Arc<AtomicBool>,
    fs_in_flight: Arc<AtomicBool>,
    open_files_gen: Arc<AtomicU64>,
    dialog_gen: u64,
    pub dialog_loading: bool,
    pub open_files_searching: bool,

    pub res: ResourceSnapshot,
    pub all_procs: Vec<ProcessEntry>,
    pub procs: Vec<ProcessRowItem>,
    pub proc_filter: ProcessFilter,
    pub show_dependencies: bool,
    pub collapsed_pids: HashSet<i32>,
    pub proc_search_open: bool,
    pub fs: Vec<FilesystemEntry>,

    pub table: TableState,
    pub fs_table: TableState,
    pub search: TextEdit,
    pub last_search: String,
    pub sort: Option<(ProcessSortKey, SortDir)>,
    pub fs_sort: Option<(FsSortKey, SortDir)>,

    pub last_res: f64,
    pub last_proc: f64,
    pub last_fs: f64,
    pub last_chart_seq: Option<u64>,
    pub app_clock: f64,

    pub cpu_open: bool,
    pub mem_open: bool,
    pub net_open: bool,
    pub disk_open: bool,
    pub highlighted_core: Option<usize>,
    pub res_viewport: (f32, f32),
    pub res_viewport_dirty: bool,
    pub charts_dirty: bool,

    pub cpu_chart: RollingChart,
    pub mem_chart: RollingChart,
    pub net_chart: RollingChart,
    pub disk_chart: RollingChart,
    pub res_live: ResourceLive,
    pub chart_prefs: Option<Prefs>,

    pub dialog: Option<DialogKind>,
    pub selected_id: Option<String>,
    pub affinity_draft: Option<CpuAffinity>,
    pub dark: std::cell::Cell<bool>,
    pub system_reduced_motion: std::cell::Cell<bool>,
    pub last_reduced_motion: bool,

    pub details: Option<ProcessDetails>,
    pub maps: Vec<MemoryMapEntry>,
    pub files: Vec<ProcessOpenFile>,
    pub affinity: Option<CpuAffinity>,
    pub custom_nice: f32,

    pub res_interval_nf: NumberFieldState,
    pub proc_interval_nf: NumberFieldState,
    pub fs_interval_nf: NumberFieldState,
    pub nice_nf: NumberFieldState,

    pub open_files_query: TextEdit,
    pub open_files_results: Vec<OpenFileMatch>,
    pub main_menu: MenuState,
    pub proc_menu: MenuState,
    pub proc_menu_target: Option<ProcessIdentity>,
    pub proc_menu_at: (f32, f32),
    pub toast: Option<(String, ToastTone, f64)>,

    pub handle: Option<AppHandle<State>>,
}

impl State {
    pub fn new(handle: Option<AppHandle<State>>) -> Self {
        let cores = SystemClock::online_core_count();
        let res = ResourceSnapshot {
            core_count: cores,
            cpu_cores_percent: vec![0.0; cores],
            ..ResourceSnapshot::default()
        };

        let mut table = TableState::new();
        let cpu_dir = if ProcessSortKey::Cpu.default_ascending() {
            SortDir::Ascending
        } else {
            SortDir::Descending
        };
        table.set_sort(ProcessSortKey::Cpu.as_key(), cpu_dir);

        let mut fs_table = TableState::new();
        let fs_dir = if FsSortKey::Directory.default_ascending() {
            SortDir::Ascending
        } else {
            SortDir::Descending
        };
        fs_table.set_sort(FsSortKey::Directory.as_key(), fs_dir);

        let prefs = Prefs::default();
        let res_interval_nf = NumberFieldState::new(Some(prefs.res_interval));
        let proc_interval_nf = NumberFieldState::new(Some(prefs.proc_interval));
        let fs_interval_nf = NumberFieldState::new(Some(prefs.fs_interval));
        let nice_nf = NumberFieldState::new(Some(0.0));

        let res_live = ResourceLive::new(cores);
        res_live.sync(&res, &prefs);

        State {
            tab: Tab::Resources,
            prefs,
            res_sampler: Arc::new(Mutex::new(ResourceSampler::new(60))),
            proc_sampler: Arc::new(Mutex::new(ProcessSampler::new())),
            res_in_flight: Arc::new(AtomicBool::new(false)),
            proc_in_flight: Arc::new(AtomicBool::new(false)),
            fs_in_flight: Arc::new(AtomicBool::new(false)),
            open_files_gen: Arc::new(AtomicU64::new(0)),
            dialog_gen: 0,
            dialog_loading: false,
            open_files_searching: false,
            res,
            all_procs: Vec::new(),
            procs: Vec::new(),
            proc_filter: ProcessFilter::Mine,
            show_dependencies: false,
            collapsed_pids: HashSet::new(),
            proc_search_open: false,
            fs: Vec::new(),
            table,
            fs_table,
            search: TextEdit::new(""),
            last_search: String::new(),
            sort: Some((ProcessSortKey::Cpu, cpu_dir)),
            fs_sort: Some((FsSortKey::Directory, fs_dir)),
            last_res: f64::NEG_INFINITY,
            last_proc: f64::NEG_INFINITY,
            last_fs: f64::NEG_INFINITY,
            last_chart_seq: None,
            app_clock: 0.0,
            cpu_open: true,
            mem_open: true,
            net_open: true,
            disk_open: false,
            highlighted_core: None,
            res_viewport: (DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H),
            res_viewport_dirty: false,
            charts_dirty: false,
            cpu_chart: RollingChart::new(1620.0),
            mem_chart: RollingChart::new(1620.0),
            net_chart: RollingChart::new(1576.0),
            disk_chart: RollingChart::new(1576.0),
            res_live,
            chart_prefs: None,
            dialog: None,
            selected_id: None,
            affinity_draft: None,
            dark: std::cell::Cell::new(true),
            system_reduced_motion: std::cell::Cell::new(false),
            last_reduced_motion: false,
            details: None,
            maps: Vec::new(),
            files: Vec::new(),
            affinity: None,
            custom_nice: 0.0,
            res_interval_nf,
            proc_interval_nf,
            fs_interval_nf,
            nice_nf,
            open_files_query: TextEdit::new(""),
            open_files_results: Vec::new(),
            main_menu: MenuState::new(),
            proc_menu: MenuState::new(),
            proc_menu_target: None,
            proc_menu_at: (0.0, 0.0),
            toast: None,
            handle,
        }
    }

    pub fn show_toast(&mut self, text: impl Into<String>, tone: ToastTone) {
        self.toast = Some((text.into(), tone, 0.0));
    }

    pub fn proc_by_identity(&self, id: ProcessIdentity) -> Option<&ProcessEntry> {
        self.all_procs
            .iter()
            .find(|p| p.identity() == id)
            .or_else(|| {
                self.procs
                    .iter()
                    .map(|r| &r.entry)
                    .find(|p| p.identity() == id)
            })
    }

    pub fn selected_identity(&self) -> Option<ProcessIdentity> {
        let id = self.selected_id.as_deref()?;
        self.procs
            .iter()
            .find(|r| row_id_of(&r.entry) == id)
            .map(|r| r.entry.identity())
    }

    pub fn trigger_resources_sample(&mut self, sync_fallback: bool) {
        let points = self.prefs.chart_points;
        let Some(handle) = self.handle.clone() else {
            if sync_fallback {
                let snap = {
                    let mut guard = self.res_sampler.lock().unwrap_or_else(|e| e.into_inner());
                    guard.set_history_points(points);
                    guard.sample_resources()
                };
                if let Some(snap) = snap {
                    self.apply_resources_snapshot(snap, self.app_clock);
                }
            }
            return;
        };

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.res_in_flight) else {
            return;
        };
        let sampler = self.res_sampler.clone();
        if task::spawn("sysmon-sample-res", move || {
            let _guard = guard_flag;
            let result = {
                let mut guard = sampler.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_history_points(points);
                guard.sample_resources()
            };
            if let Some(snap) = result {
                handle.update(move |s, tx| {
                    s.apply_resources_snapshot(snap, tx.clock());
                });
            }
        })
        .is_err()
        {
            // 线程池耗尽时在主线程兜底采样，避免永久空数据。
            let snap = {
                let mut guard = self.res_sampler.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_history_points(points);
                guard.sample_resources()
            };
            if let Some(snap) = snap {
                self.apply_resources_snapshot(snap, self.app_clock);
            }
        }
    }

    pub fn apply_resources_snapshot(&mut self, snap: ResourceSnapshot, t: f64) {
        let reduced = self.system_reduced_motion.get();
        let animate = self.tab == Tab::Resources
            && self
                .last_chart_seq
                .is_some_and(|prev| snap.latest_seq > prev)
            && !reduced;
        self.last_chart_seq = Some(snap.latest_seq);
        self.res = snap;
        self.res_live.sync(&self.res, &self.prefs);
        if self.tab == Tab::Resources {
            let dark = self.dark.get();
            rebuild_chart_frames(self, dark, animate, false, t);
            self.charts_dirty = false;
        } else {
            self.charts_dirty = true;
        }
    }

    pub fn trigger_processes_sample(&mut self, sync_fallback: bool) {
        let divide = self.prefs.divide_cpu_by_cores;
        let smooth = self.prefs.smooth_refresh;
        let core_count = self.res.core_count.max(1);

        let Some(handle) = self.handle.clone() else {
            if sync_fallback {
                let list = {
                    let mut guard = self.proc_sampler.lock().unwrap_or_else(|e| e.into_inner());
                    guard.sample_processes(divide, core_count)
                };
                self.apply_processes_snapshot(list, smooth);
            }
            return;
        };

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.proc_in_flight) else {
            return;
        };
        let sampler = self.proc_sampler.clone();
        if task::spawn("sysmon-sample-procs", move || {
            let _guard = guard_flag;
            let list = {
                let mut guard = sampler.lock().unwrap_or_else(|e| e.into_inner());
                guard.sample_processes(divide, core_count)
            };
            handle.update(move |s, _| {
                s.apply_processes_snapshot(list, s.prefs.smooth_refresh);
            });
        })
        .is_err()
        {
            let list = {
                let mut guard = self.proc_sampler.lock().unwrap_or_else(|e| e.into_inner());
                guard.sample_processes(divide, core_count)
            };
            self.apply_processes_snapshot(list, smooth);
        }
    }

    pub fn apply_processes_snapshot(&mut self, mut list: Vec<ProcessEntry>, smooth: bool) {
        if smooth && !self.all_procs.is_empty() {
            let prev_map = self
                .all_procs
                .iter()
                .map(|p| (p.identity(), p.cpu_percent))
                .collect::<HashMap<_, _>>();
            for entry in &mut list {
                if let Some(prev) = prev_map.get(&entry.identity()) {
                    entry.cpu_percent = entry.cpu_percent * 0.7 + prev * 0.3;
                }
            }
        }
        self.all_procs = list;
        self.procs = visible_procs(self);
    }

    pub fn trigger_filesystems_sample(&mut self, sync_fallback: bool) {
        let show_all = self.prefs.show_all_filesystems;
        let Some(handle) = self.handle.clone() else {
            if sync_fallback {
                self.fs = FilesystemEntry::collect(show_all);
            }
            return;
        };

        let Some(guard_flag) = InFlightGuard::try_acquire(&self.fs_in_flight) else {
            return;
        };
        if task::spawn("sysmon-sample-fs", move || {
            let _guard = guard_flag;
            let list = FilesystemEntry::collect(show_all);
            handle.update(move |s, _| {
                s.fs = list;
            });
        })
        .is_err()
        {
            self.fs = FilesystemEntry::collect(show_all);
        }
    }

    /// 统一弹窗打开入口：推进 `dialog_gen` 并清理上一弹窗的加载态与在途回调锚点。
    pub fn open_dialog(&mut self, kind: DialogKind) {
        self.dialog_gen = self.dialog_gen.wrapping_add(1);
        self.dialog_loading = false;
        self.open_files_searching = false;
        self.open_files_gen.fetch_add(1, AtomicOrdering::AcqRel);
        self.dialog = Some(kind.clone());
        self.details = None;
        self.maps.clear();
        self.files.clear();
        self.affinity = None;
        self.affinity_draft = None;
        let dialog_gen = self.dialog_gen;

        match kind {
            DialogKind::Process(id) => {
                let nice = self
                    .proc_by_identity(id)
                    .map(|e| e.nice as f32)
                    .unwrap_or(0.0);
                self.custom_nice = nice;
                self.nice_nf = NumberFieldState::new(Some(nice as f64));
                self.dialog_loading = true;

                if let Some(handle) = self.handle.clone() {
                    let _ = task::spawn("sysmon-proc-details", move || {
                        let details = id.details();
                        handle.update_if(move |s, _| {
                            if s.dialog_gen != dialog_gen {
                                return false;
                            }
                            s.details = Some(details);
                            s.dialog_loading = false;
                            true
                        });
                    });
                } else {
                    self.details = Some(id.details());
                    self.dialog_loading = false;
                }
            }

            DialogKind::MemoryMaps(id) => {
                self.dialog_loading = true;
                if let Some(handle) = self.handle.clone() {
                    let _ = task::spawn("sysmon-proc-maps", move || {
                        let maps = id.memory_maps();
                        handle.update_if(move |s, _| {
                            if s.dialog_gen != dialog_gen {
                                return false;
                            }
                            s.maps = maps;
                            s.dialog_loading = false;
                            true
                        });
                    });
                } else {
                    self.maps = id.memory_maps();
                    self.dialog_loading = false;
                }
            }

            DialogKind::OpenFiles(id) => {
                self.dialog_loading = true;
                if let Some(handle) = self.handle.clone() {
                    let _ = task::spawn("sysmon-proc-files", move || {
                        let files = id.open_files();
                        handle.update_if(move |s, _| {
                            if s.dialog_gen != dialog_gen {
                                return false;
                            }
                            s.files = files;
                            s.dialog_loading = false;
                            true
                        });
                    });
                } else {
                    self.files = id.open_files();
                    self.dialog_loading = false;
                }
            }

            DialogKind::Affinity(id) => {
                self.dialog_loading = true;
                if let Some(handle) = self.handle.clone() {
                    let _ = task::spawn("sysmon-proc-affinity", move || {
                        let aff = id.cpu_affinity();
                        handle.update_if(move |s, _| {
                            if s.dialog_gen != dialog_gen {
                                return false;
                            }
                            s.affinity_draft = Some(aff.clone());
                            s.affinity = Some(aff);
                            s.dialog_loading = false;
                            true
                        });
                    });
                } else {
                    let aff = id.cpu_affinity();
                    self.affinity_draft = Some(aff.clone());
                    self.affinity = Some(aff);
                    self.dialog_loading = false;
                }
            }

            DialogKind::Priority(id) => {
                let nice = self
                    .proc_by_identity(id)
                    .map(|e| e.nice as f32)
                    .unwrap_or(0.0);
                self.custom_nice = nice;
                self.nice_nf = NumberFieldState::new(Some(nice as f64));
            }

            DialogKind::Preferences(_)
            | DialogKind::ConfirmSignal { .. }
            | DialogKind::SearchOpenFiles
            | DialogKind::Shortcuts
            | DialogKind::About => {}
        }
    }

    /// 统一弹窗关闭入口：清理弹窗、加载态并使所有在途后台弹窗任务失效。
    pub fn close_dialog(&mut self) {
        self.dialog_gen = self.dialog_gen.wrapping_add(1);
        self.open_files_gen.fetch_add(1, AtomicOrdering::AcqRel);
        self.dialog_loading = false;
        self.open_files_searching = false;
        self.dialog = None;
    }

    pub fn open_process_dialog(&mut self, kind: DialogKind) {
        self.open_dialog(kind);
    }

    pub fn run_open_files_search(&mut self) {
        let query = self.open_files_query.text.clone();
        let req_id = self
            .open_files_gen
            .fetch_add(1, AtomicOrdering::AcqRel)
            .wrapping_add(1);
        let seq = self.open_files_gen.clone();

        if let Some(handle) = self.handle.clone() {
            self.open_files_searching = true;
            let bg_query = query.clone();
            if task::spawn("sysmon-search-fds", move || {
                let found = OpenFileMatch::search(&bg_query, 120);
                if seq.load(AtomicOrdering::Acquire) == req_id {
                    handle.update_if(move |s, _| {
                        if seq.load(AtomicOrdering::Acquire) != req_id {
                            return false;
                        }
                        s.open_files_results = found;
                        s.open_files_searching = false;
                        true
                    });
                }
            })
            .is_err()
            {
                self.open_files_results = OpenFileMatch::search(&query, 120);
                self.open_files_searching = false;
            }
        } else {
            self.open_files_results = OpenFileMatch::search(&query, 120);
            self.open_files_searching = false;
        }
    }

    pub fn request_signal(&mut self, id: ProcessIdentity, sig: ProcessSignal) {
        if self.prefs.warn_before_kill && sig.is_destructive() {
            let name = self
                .proc_by_identity(id)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("PID {}", id.pid));
            self.open_dialog(DialogKind::ConfirmSignal {
                identity: id,
                name,
                signal: sig,
            });
        } else {
            self.execute_signal(id, sig);
        }
    }

    pub fn execute_signal(&mut self, id: ProcessIdentity, sig: ProcessSignal) {
        match id.send_signal(sig) {
            Ok(()) => self.show_toast(
                format!("已向进程 {} 发送{}信号", id.pid, sig.label()),
                ToastTone::Info,
            ),
            Err(err) => self.show_toast(err, ToastTone::Error),
        }
        self.last_proc = f64::NEG_INFINITY;
        self.trigger_processes_sample(true);
    }

    pub fn request_refresh_all(&mut self) {
        self.last_res = self.app_clock;
        self.last_proc = self.app_clock;
        self.last_fs = self.app_clock;
        self.trigger_resources_sample(true);
        self.trigger_processes_sample(true);
        self.trigger_filesystems_sample(true);
    }
}

pub fn row_id_of(e: &ProcessEntry) -> String {
    format!("{}:{}", e.pid, e.starttime_ticks)
}

// ---- 进程树构建与排序 ----

pub struct ProcessTreeBuilder;

impl ProcessTreeBuilder {
    pub fn sort(list: &mut [ProcessEntry], spec: Option<(ProcessSortKey, SortDir)>) {
        let Some((key, dir)) = spec else {
            return;
        };
        list.sort_by(|a, b| {
            let ord = match key {
                ProcessSortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                ProcessSortKey::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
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
                    .total_cmp(&b.disk_read_rate.unwrap_or(-1.0)),
                ProcessSortKey::DiskWriteRate => a
                    .disk_write_rate
                    .unwrap_or(-1.0)
                    .total_cmp(&b.disk_write_rate.unwrap_or(-1.0)),
                ProcessSortKey::Priority => a.nice.cmp(&b.nice),
            };
            let ord = match dir {
                SortDir::Ascending => ord,
                SortDir::Descending => ord.reverse(),
            };
            ord.then_with(|| a.pid.cmp(&b.pid))
        });
    }

    pub fn build(entries: Vec<ProcessEntry>, collapsed: &HashSet<i32>) -> Vec<ProcessRowItem> {
        let pid_set: HashSet<i32> = entries.iter().map(|e| e.pid).collect();
        let mut children_map: HashMap<i32, Vec<usize>> = HashMap::new();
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
        let entry = entries[idx].clone();
        if !visited.insert(entry.pid) {
            return;
        }
        let kids = children_map.get(&entry.pid);
        let has_children = kids.is_some_and(|v| !v.is_empty());
        let expanded = has_children && !collapsed.contains(&entry.pid);
        out.push(ProcessRowItem {
            entry,
            depth,
            has_children,
            expanded,
        });
        if let Some(kids) = kids {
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

pub fn visible_procs(s: &State) -> Vec<ProcessRowItem> {
    let q = s.search.text.trim().to_lowercase();
    let uid = SystemClock::current_uid();
    let mut list: Vec<ProcessEntry> = s
        .all_procs
        .iter()
        .filter(|p| match s.proc_filter {
            ProcessFilter::Active => p.state.is_active() || p.cpu_percent >= 0.05,
            ProcessFilter::All => true,
            ProcessFilter::Mine => p.uid == uid,
        })
        .filter(|p| {
            q.is_empty()
                || p.name.to_lowercase().contains(&q)
                || p.cmdline.to_lowercase().contains(&q)
                || p.user.to_lowercase().contains(&q)
                || p.pid.to_string().contains(&q)
        })
        .cloned()
        .collect();
    ProcessTreeBuilder::sort(&mut list, s.sort);
    if !s.show_dependencies || !q.is_empty() {
        return list
            .into_iter()
            .map(|entry| ProcessRowItem {
                entry,
                depth: 0,
                has_children: false,
                expanded: false,
            })
            .collect();
    }
    ProcessTreeBuilder::build(list, &s.collapsed_pids)
}

pub fn visible_filesystems(s: &State) -> Vec<FilesystemEntry> {
    let mut list = s.fs.clone();
    if let Some((key, dir)) = s.fs_sort {
        list.sort_by(|a, b| {
            let ord = match key {
                FsSortKey::Device => a.device.to_lowercase().cmp(&b.device.to_lowercase()),
                FsSortKey::Directory => a.mount_point.cmp(&b.mount_point),
                FsSortKey::Type => a.fs_type.to_lowercase().cmp(&b.fs_type.to_lowercase()),
                FsSortKey::Total => a.total_bytes.cmp(&b.total_bytes),
                FsSortKey::Free => a.free_bytes.cmp(&b.free_bytes),
                FsSortKey::Available => a.available_bytes.cmp(&b.available_bytes),
                FsSortKey::Used => a.used_bytes.cmp(&b.used_bytes),
                FsSortKey::Percent => a.used_percent().total_cmp(&b.used_percent()),
            };
            match dir {
                SortDir::Ascending => ord,
                SortDir::Descending => ord.reverse(),
            }
        });
    }
    list
}

// ---- 资源页高度预算与帧构建 ----

pub struct ResourcesBudget {
    pub chart_h: f32,
    pub needs_scroll: bool,
}

pub fn resources_layout_budget(s: &State) -> ResourcesBudget {
    let avail_w = if s.res_viewport.0 > 1.0 {
        s.res_viewport.0
    } else {
        DEFAULT_VIEWPORT_W
    };
    let avail_h = if s.res_viewport.1 > 1.0 {
        s.res_viewport.1
    } else {
        DEFAULT_VIEWPORT_H
    };
    let cores = s.res.core_count.max(1);
    let legend_avail = (avail_w - LEGEND_CHROME_W).max(130.0);
    let per_row = ((legend_avail + LEGEND_COL_GAP_X) / LEGEND_CELL_STRIDE_W)
        .floor()
        .max(1.0) as usize;
    let legend_rows = cores.div_ceil(per_row);
    let cpu_footer_h =
        legend_rows as f32 * LEGEND_ROW_H + legend_rows.saturating_sub(1) as f32 * LEGEND_ROW_GAP_Y;

    let open = [s.cpu_open, s.mem_open, s.net_open, s.disk_open];
    let footers = [cpu_footer_h, MEM_FOOTER_H, NET_FOOTER_H, DISK_FOOTER_H];
    let mut expanded = 0usize;
    let mut fixed_h = OUTER_PADDING_Y + CARD_GAP_TOTAL_Y;
    for i in 0..4 {
        fixed_h += CARD_HEADER_H + CARD_BORDER_Y;
        if open[i] {
            expanded += 1;
            fixed_h += BODY_PADDING_Y + X_AXIS_FOOTER_H + PLOT_FOOTER_GAP_Y + footers[i];
        }
    }
    if expanded == 0 {
        return ResourcesBudget {
            chart_h: 140.0,
            needs_scroll: false,
        };
    }
    let remaining = (avail_h - fixed_h - 2.0).max(0.0);
    let chart_h = (remaining / expanded as f32).floor().max(MIN_CHART_HEIGHT);
    let total_h = fixed_h + chart_h * expanded as f32;
    ResourcesBudget {
        chart_h,
        needs_scroll: total_h > avail_h + 0.5,
    }
}

fn map_log_percent(pct: f64) -> f64 {
    let clamped = pct.clamp(0.0, 100.0);
    ((1.0 + clamped).ln() / 101.0_f64.ln()) * 100.0
}

pub fn percent_ticks(log_scale: bool, compact: bool) -> Vec<(f32, String)> {
    let ticks: &[f64] = if log_scale {
        if compact {
            &[0.0, 5.0, 25.0, 100.0]
        } else {
            &[0.0, 1.0, 5.0, 10.0, 25.0, 50.0, 100.0]
        }
    } else if compact {
        &[0.0, 50.0, 100.0]
    } else {
        &[0.0, 20.0, 40.0, 60.0, 80.0, 100.0]
    };
    ticks
        .iter()
        .map(|&pct| {
            let ratio = if log_scale {
                map_log_percent(pct) / 100.0
            } else {
                pct / 100.0
            };
            (ratio as f32, format!("{pct:.0} %"))
        })
        .collect()
}

pub fn rate_ticks(y_max: f64, steps: usize, iec: bool, in_bits: bool) -> Vec<(f32, String)> {
    (0..=steps)
        .map(|i| {
            let ratio = i as f64 / steps as f64;
            (
                ratio as f32,
                TelemetryFormat::rate(y_max * ratio, iec, in_bits),
            )
        })
        .collect()
}

fn slice_history(res: &ResourceSnapshot, pts: usize, scroll: bool) -> Vec<&ResourcePoint> {
    let hist: Vec<&ResourcePoint> = res.history.iter().collect();
    let want = if scroll { pts + 1 } else { pts };
    if hist.len() <= want {
        hist
    } else {
        hist[hist.len() - want..].to_vec()
    }
}

pub fn build_cpu_frame(
    res: &ResourceSnapshot,
    prefs: &Prefs,
    dark: bool,
    compact: bool,
    hl: Option<usize>,
    reduced_motion: bool,
) -> ChartFrame {
    let p = ThemePalette::for_mode(dark);
    let pts = prefs.chart_points.max(2);
    let scroll = res.latest_seq > 0 && !reduced_motion;
    let points = slice_history(res, pts, scroll);
    let cores = res.core_count.max(1).max(res.cpu_cores_percent.len());
    let y_ticks = percent_ticks(false, compact);
    let y_ratios = y_ticks.iter().map(|(r, _)| *r).collect();
    let mut acc = vec![0.0_f64; points.len()];
    let mut series = Vec::with_capacity(cores);
    for core in 0..cores {
        let base = p.cpu_core(core);
        let stroke = match hl {
            Some(target) if target != core => rune::Color { a: 0.2, ..base },
            _ => base,
        };
        let stroke_width = if hl == Some(core) { 2.5 } else { 1.5 };
        let mut sp = Vec::with_capacity(points.len());
        for (i, pt) in points.iter().enumerate() {
            let raw = pt.cpu_cores.get(core).copied().unwrap_or(0.0);
            let pct = if prefs.cpu_stacked_area {
                let next = (acc[i] + raw / cores as f64).min(100.0);
                acc[i] = next;
                next
            } else {
                raw.clamp(0.0, 100.0)
            };
            sp.push((pt.seq, (pct / 100.0) as f32));
        }
        series.push(ChartSeries {
            stroke,
            stroke_width,
            fill: prefs
                .cpu_stacked_area
                .then_some(rune::Color { a: 0.32, ..stroke }),
            points: sp,
        });
    }
    series.reverse();
    if !prefs.cpu_stacked_area
        && let Some(target) = hl
        && target < cores
    {
        let rev_idx = cores - 1 - target;
        let item = series.remove(rev_idx);
        series.push(item);
    }
    let tips = points
        .iter()
        .map(|pt| format!("总 CPU: {:.1}%", pt.cpu_total))
        .collect();
    ChartFrame {
        latest_seq: res.latest_seq,
        first_seq: points.first().map(|pt| pt.seq).unwrap_or(0),
        pts,
        smooth: prefs.smooth_curves,
        scroll,
        y_ratios,
        series,
        tips,
    }
}

pub fn build_mem_frame(
    res: &ResourceSnapshot,
    prefs: &Prefs,
    dark: bool,
    compact: bool,
    reduced_motion: bool,
) -> ChartFrame {
    let p = ThemePalette::for_mode(dark);
    let pts = prefs.chart_points.max(2);
    let scroll = res.latest_seq > 0 && !reduced_motion;
    let points = slice_history(res, pts, scroll);
    let log_scale = prefs.memory_logarithmic;
    let y_ticks = percent_ticks(log_scale, compact);
    let y_ratios = y_ticks.iter().map(|(r, _)| *r).collect();
    let map_ratio = |pct: f64| -> f32 {
        let clamped = pct.clamp(0.0, 100.0);
        let v = if log_scale {
            map_log_percent(clamped)
        } else {
            clamped
        };
        (v / 100.0) as f32
    };
    let mem_pts: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| (pt.seq, map_ratio(pt.mem_percent)))
        .collect();
    let swap_pts: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| (pt.seq, map_ratio(pt.swap_percent)))
        .collect();
    let tips = points
        .iter()
        .map(|pt| format!("内存 {:.1}% · 交换 {:.1}%", pt.mem_percent, pt.swap_percent))
        .collect();
    ChartFrame {
        latest_seq: res.latest_seq,
        first_seq: points.first().map(|pt| pt.seq).unwrap_or(0),
        pts,
        smooth: prefs.smooth_curves,
        scroll,
        y_ratios,
        series: vec![
            ChartSeries {
                stroke: p.chart_mem,
                stroke_width: 2.0,
                fill: Some(rune::Color {
                    a: 0.12,
                    ..p.chart_mem
                }),
                points: mem_pts,
            },
            ChartSeries {
                stroke: p.chart_swap,
                stroke_width: 2.0,
                fill: None,
                points: swap_pts,
            },
        ],
        tips,
    }
}

pub fn build_net_frame(
    res: &ResourceSnapshot,
    prefs: &Prefs,
    dark: bool,
    compact: bool,
    reduced_motion: bool,
) -> ChartFrame {
    let p = ThemePalette::for_mode(dark);
    let pts = prefs.chart_points.max(2);
    let scroll = res.latest_seq > 0 && !reduced_motion;
    let points = slice_history(res, pts, scroll);
    let peak = points
        .iter()
        .flat_map(|pt| [pt.net_rx_bytes_per_sec, pt.net_tx_bytes_per_sec])
        .fold(1024.0_f64, f64::max);
    let y_max = (peak * 1.15).max(1024.0);
    let steps = if compact { 2 } else { 4 };
    let y_ticks = rate_ticks(y_max, steps, prefs.resources_iec, prefs.network_in_bits);
    let y_ratios = y_ticks.iter().map(|(r, _)| *r).collect();
    let rx: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| {
            (
                pt.seq,
                (pt.net_rx_bytes_per_sec.max(0.0) / y_max).min(1.0) as f32,
            )
        })
        .collect();
    let tx: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| {
            (
                pt.seq,
                (pt.net_tx_bytes_per_sec.max(0.0) / y_max).min(1.0) as f32,
            )
        })
        .collect();
    let tips = points
        .iter()
        .map(|pt| {
            format!(
                "接收 {} · 发送 {}",
                TelemetryFormat::rate(
                    pt.net_rx_bytes_per_sec,
                    prefs.resources_iec,
                    prefs.network_in_bits
                ),
                TelemetryFormat::rate(
                    pt.net_tx_bytes_per_sec,
                    prefs.resources_iec,
                    prefs.network_in_bits
                ),
            )
        })
        .collect();
    ChartFrame {
        latest_seq: res.latest_seq,
        first_seq: points.first().map(|pt| pt.seq).unwrap_or(0),
        pts,
        smooth: prefs.smooth_curves,
        scroll,
        y_ratios,
        series: vec![
            ChartSeries {
                stroke: p.chart_net_rx,
                stroke_width: 2.0,
                fill: Some(rune::Color {
                    a: 0.12,
                    ..p.chart_net_rx
                }),
                points: rx,
            },
            ChartSeries {
                stroke: p.chart_net_tx,
                stroke_width: 2.0,
                fill: None,
                points: tx,
            },
        ],
        tips,
    }
}

pub fn build_disk_frame(
    res: &ResourceSnapshot,
    prefs: &Prefs,
    dark: bool,
    compact: bool,
    reduced_motion: bool,
) -> ChartFrame {
    let p = ThemePalette::for_mode(dark);
    let pts = prefs.chart_points.max(2);
    let scroll = res.latest_seq > 0 && !reduced_motion;
    let points = slice_history(res, pts, scroll);
    let peak = points
        .iter()
        .flat_map(|pt| [pt.disk_read_bytes_per_sec, pt.disk_write_bytes_per_sec])
        .fold(1024.0_f64, f64::max);
    let y_max = (peak * 1.15).max(1024.0);
    let steps = if compact { 2 } else { 4 };
    let y_ticks = rate_ticks(y_max, steps, prefs.resources_iec, false);
    let y_ratios = y_ticks.iter().map(|(r, _)| *r).collect();
    let rd: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| {
            (
                pt.seq,
                (pt.disk_read_bytes_per_sec.max(0.0) / y_max).min(1.0) as f32,
            )
        })
        .collect();
    let wr: Vec<(u64, f32)> = points
        .iter()
        .map(|pt| {
            (
                pt.seq,
                (pt.disk_write_bytes_per_sec.max(0.0) / y_max).min(1.0) as f32,
            )
        })
        .collect();
    let tips = points
        .iter()
        .map(|pt| {
            format!(
                "读取 {} · 写入 {}",
                TelemetryFormat::rate(pt.disk_read_bytes_per_sec, prefs.resources_iec, false),
                TelemetryFormat::rate(pt.disk_write_bytes_per_sec, prefs.resources_iec, false),
            )
        })
        .collect();
    ChartFrame {
        latest_seq: res.latest_seq,
        first_seq: points.first().map(|pt| pt.seq).unwrap_or(0),
        pts,
        smooth: prefs.smooth_curves,
        scroll,
        y_ratios,
        series: vec![
            ChartSeries {
                stroke: p.chart_disk_read,
                stroke_width: 2.0,
                fill: None,
                points: rd,
            },
            ChartSeries {
                stroke: p.chart_disk_write,
                stroke_width: 2.0,
                fill: None,
                points: wr,
            },
        ],
        tips,
    }
}

pub fn rebuild_chart_frames(
    s: &mut State,
    dark: bool,
    animate: bool,
    preserve_motion: bool,
    t: f64,
) {
    let budget = resources_layout_budget(s);
    let compact = budget.chart_h < COMPACT_TICKS_THRESHOLD;
    let interval = s.prefs.res_interval;
    let rm = s.system_reduced_motion.get();
    if s.cpu_open {
        let f = build_cpu_frame(&s.res, &s.prefs, dark, compact, s.highlighted_core, rm);
        s.cpu_chart
            .set_frame(f, animate, preserve_motion, t, interval);
    }
    if s.mem_open {
        let f = build_mem_frame(&s.res, &s.prefs, dark, compact, rm);
        s.mem_chart
            .set_frame(f, animate, preserve_motion, t, interval);
    }
    if s.net_open {
        let f = build_net_frame(&s.res, &s.prefs, dark, compact, rm);
        s.net_chart
            .set_frame(f, animate, preserve_motion, t, interval);
    }
    if s.disk_open {
        let f = build_disk_frame(&s.res, &s.prefs, dark, compact, rm);
        s.disk_chart
            .set_frame(f, animate, preserve_motion, t, interval);
    }
}

pub fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let dark = s.dark.get();
    let rm = s.system_reduced_motion.get();
    s.app_clock = t;

    // 偏好、主题或系统减少动效变化：重建图表帧。
    let prefs_changed = match &s.chart_prefs {
        Some(prev) => prev != &s.prefs || s.last_reduced_motion != rm,
        None => true,
    };
    if prefs_changed {
        s.chart_prefs = Some(s.prefs.clone());
        s.last_reduced_motion = rm;
        s.res_live.sync(&s.res, &s.prefs);
        if s.res.latest_seq > 0 {
            if s.tab == Tab::Resources {
                rebuild_chart_frames(s, dark, false, false, t);
            } else {
                s.charts_dirty = true;
            }
        }
        changed = true;
    }

    let mut next = f64::INFINITY;

    if t - s.last_res >= s.prefs.res_interval - 1e-6 {
        s.last_res = t;
        s.trigger_resources_sample(true);
    }
    next = next.min(s.last_res + s.prefs.res_interval);

    if s.tab == Tab::Resources {
        let width_dirty = s.cpu_chart.take_width_dirty()
            | s.mem_chart.take_width_dirty()
            | s.net_chart.take_width_dirty()
            | s.disk_chart.take_width_dirty()
            | std::mem::take(&mut s.res_viewport_dirty)
            | std::mem::take(&mut s.charts_dirty);
        if width_dirty && !s.res.history.is_empty() {
            rebuild_chart_frames(s, dark, false, false, t);
            changed = true;
        }
    }

    // 对齐 NSH SamplingSchedule：进程仅在进程页按 proc_interval（后台页 2x）采样；
    // 搜索词变化即时重过滤；文件系统仅在文件系统页或偏好改变时采样。
    let proc_interval = if s.tab == Tab::Processes {
        s.prefs.proc_interval
    } else {
        s.prefs.proc_interval * 2.0
    };
    let search = s.search.text.clone();
    if t - s.last_proc >= proc_interval - 1e-6 {
        s.last_proc = t;
        s.last_search = search;
        s.trigger_processes_sample(s.tab == Tab::Processes || s.all_procs.is_empty());
    } else if search != s.last_search && !s.all_procs.is_empty() {
        s.last_search = search;
        s.procs = visible_procs(s);
        changed = true;
    }
    next = next.min(s.last_proc + proc_interval);

    if s.tab == Tab::FileSystems
        && (t - s.last_fs >= s.prefs.fs_interval - 1e-6
            || s.fs.is_empty()
            || s.prefs.show_all_filesystems != s.fs.iter().any(|f| f.is_pseudo))
    {
        s.last_fs = t;
        s.trigger_filesystems_sample(true);
    }
    if s.tab == Tab::FileSystems {
        next = next.min(s.last_fs + s.prefs.fs_interval);
    }

    // 清理过期 toast：首次 poll 登记时间，4 秒后消失。
    if let Some((_, _, at)) = &mut s.toast {
        if *at == 0.0 {
            *at = t;
        } else if t - *at > 4.0 {
            s.toast = None;
            changed = true;
        } else {
            next = next.min(*at + 4.0);
        }
    }

    let wait = (next - t).max(0.05);
    tx.wake_after(std::time::Duration::from_secs_f64(wait));
    changed
}
