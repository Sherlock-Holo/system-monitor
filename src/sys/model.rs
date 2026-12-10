//! 系统资源快照与进程/文件系统领域模型定义。

use std::collections::VecDeque;
use std::mem;
use std::path::PathBuf;

/// 进程运行状态（映射自 `/proc/<pid>/stat` 状态字符）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProcessState {
    Running,
    Sleeping,
    DiskSleep,
    Stopped,
    Zombie,
    Idle,
    Other(char),
}

impl ProcessState {
    pub fn from_char(ch: char) -> Self {
        match ch {
            'R' => Self::Running,

            'S' => Self::Sleeping,

            'D' => Self::DiskSleep,

            'T' | 't' => Self::Stopped,

            'Z' => Self::Zombie,

            'I' => Self::Idle,

            other => Self::Other(other),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "运行中",

            Self::Sleeping => "睡眠中",

            Self::DiskSleep => "不可中断",

            Self::Stopped => "已停止",

            Self::Zombie => "僵尸",

            Self::Idle => "空闲",

            Self::Other(_) => "其他",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::DiskSleep)
    }
}

/// 优先级档位（对齐 GNOME 系统监视器「改变优先级」的五个预设）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriorityLevel {
    VeryHigh,
    High,
    Normal,
    Low,
    VeryLow,
}

impl PriorityLevel {
    /// 从高到低的全部预设，用于菜单渲染。
    pub const ALL: [Self; 5] = [
        Self::VeryHigh,
        Self::High,
        Self::Normal,
        Self::Low,
        Self::VeryLow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VeryHigh => "非常高",

            Self::High => "高",

            Self::Normal => "普通",

            Self::Low => "低",

            Self::VeryLow => "非常低",
        }
    }

    /// 该档位写入内核的 nice 值。
    pub fn nice(self) -> i64 {
        match self {
            Self::VeryHigh => -20,

            Self::High => -10,

            Self::Normal => 0,

            Self::Low => 10,

            Self::VeryLow => 19,
        }
    }

    /// 由当前 nice 值归入最接近的档位（用于菜单选中态）。
    pub fn from_nice(nice: i64) -> Self {
        match nice {
            ..=-16 => Self::VeryHigh,

            -15..=-6 => Self::High,

            -5..=5 => Self::Normal,

            6..=14 => Self::Low,

            _ => Self::VeryLow,
        }
    }
}

/// 进程筛选范围（对应主菜单单选）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessFilter {
    Active,
    All,
    Mine,
}

impl ProcessFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "活动的进程",

            Self::All => "全部进程",

            Self::Mine => "我的进程",
        }
    }
}

/// 表格列排序键契约（统一键名序列化与首次点击默认排序方向）。
pub trait TableSortKey: Copy + Eq + 'static {
    fn as_key(self) -> &'static str;

    fn from_key(key: &str) -> Option<Self>;

    fn default_ascending(self) -> bool;
}

/// 进程列表列标识与排序字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessSortKey {
    Name,
    Cpu,
    Pid,
    User,
    State,
    Memory,
    VirtualMemory,
    ResidentMemory,
    SharedMemory,
    DiskReadTotal,
    DiskWriteTotal,
    DiskReadRate,
    DiskWriteRate,
    Priority,
}

impl ProcessSortKey {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Name => "name",

            Self::Cpu => "cpu",

            Self::Pid => "pid",

            Self::User => "user",

            Self::State => "state",

            Self::Memory => "mem",

            Self::VirtualMemory => "vmem",

            Self::ResidentMemory => "rmem",

            Self::SharedMemory => "smem",

            Self::DiskReadTotal => "disk_read_total",

            Self::DiskWriteTotal => "disk_write_total",

            Self::DiskReadRate => "disk_read",

            Self::DiskWriteRate => "disk_write",

            Self::Priority => "priority",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "name" => Some(Self::Name),

            "cpu" => Some(Self::Cpu),

            "pid" => Some(Self::Pid),

            "user" => Some(Self::User),

            "state" => Some(Self::State),

            "mem" => Some(Self::Memory),

            "vmem" => Some(Self::VirtualMemory),

            "rmem" => Some(Self::ResidentMemory),

            "smem" => Some(Self::SharedMemory),

            "disk_read_total" => Some(Self::DiskReadTotal),

            "disk_write_total" => Some(Self::DiskWriteTotal),

            "disk_read" => Some(Self::DiskReadRate),

            "disk_write" => Some(Self::DiskWriteRate),

            "priority" => Some(Self::Priority),

            _ => None,
        }
    }

    pub fn default_ascending(self) -> bool {
        matches!(
            self,
            Self::Name | Self::Pid | Self::User | Self::State | Self::Priority
        )
    }
}

impl TableSortKey for ProcessSortKey {
    fn as_key(self) -> &'static str {
        Self::as_key(self)
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::from_key(key)
    }

    fn default_ascending(self) -> bool {
        Self::default_ascending(self)
    }
}

/// 进程表信息字段开关（对应首选项）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessColumnsConfig {
    pub name: bool,
    pub pid: bool,
    pub user: bool,
    pub state: bool,

    pub virtual_mem: bool,
    pub resident_mem: bool,
    pub shared_mem: bool,
    pub cpu: bool,
    pub memory: bool,

    pub disk_read_total: bool,
    pub disk_write_total: bool,
    pub disk_read_rate: bool,
    pub disk_write_rate: bool,
    pub priority: bool,
}

impl Default for ProcessColumnsConfig {
    fn default() -> Self {
        Self {
            name: true,
            pid: true,
            user: false,
            state: false,
            virtual_mem: true,
            resident_mem: true,
            shared_mem: true,
            cpu: true,
            memory: true,
            disk_read_total: false,
            disk_write_total: false,
            disk_read_rate: true,
            disk_write_rate: true,
            priority: false,
        }
    }
}

/// 文件系统列表列标识与排序字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FsSortKey {
    Device,
    Directory,
    Type,
    Total,
    Free,
    Available,
    Used,
    Percent,
}

impl FsSortKey {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Device => "device",

            Self::Directory => "directory",

            Self::Type => "fs_type",

            Self::Total => "total",

            Self::Free => "free",

            Self::Available => "available",

            Self::Used => "used",

            Self::Percent => "percent",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "device" => Some(Self::Device),

            "directory" => Some(Self::Directory),

            "fs_type" => Some(Self::Type),

            "total" => Some(Self::Total),

            "free" => Some(Self::Free),

            "available" => Some(Self::Available),

            "used" => Some(Self::Used),

            "percent" => Some(Self::Percent),

            _ => None,
        }
    }

    pub fn default_ascending(self) -> bool {
        matches!(self, Self::Device | Self::Directory | Self::Type)
    }
}

impl TableSortKey for FsSortKey {
    fn as_key(self) -> &'static str {
        Self::as_key(self)
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::from_key(key)
    }

    fn default_ascending(self) -> bool {
        Self::default_ascending(self)
    }
}

/// 文件系统表信息字段开关（对应首选项）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsColumnsConfig {
    pub device: bool,
    pub directory: bool,
    pub fs_type: bool,

    pub total: bool,
    pub free: bool,
    pub available: bool,
    pub used: bool,
}

impl Default for FsColumnsConfig {
    fn default() -> Self {
        Self {
            device: true,
            directory: true,
            fs_type: true,
            total: true,
            free: false,
            available: true,
            used: true,
        }
    }
}

/// 单个进程快照。
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessEntry {
    pub pid: i32,
    pub ppid: i32,
    pub uid: u32,
    pub user: String,
    pub name: String,
    pub cmdline: String,
    pub state: ProcessState,
    pub starttime_ticks: u64,

    pub cpu_percent: f64,
    pub virtual_bytes: u64,
    pub resident_bytes: u64,
    pub shared_bytes: u64,
    pub memory_bytes: u64,

    pub disk_read_total: Option<u64>,
    pub disk_write_total: Option<u64>,
    pub disk_read_rate: Option<f64>,
    pub disk_write_rate: Option<f64>,

    pub nice: i64,
    pub threads: u64,

    /// 累计 CPU 时间（内核 jiffies，用户态 + 内核态）。
    pub cpu_time_ticks: u64,
    /// 进程启动时刻（Unix 秒；由内核 `btime` 与 `starttime` 推算）。
    pub started_at_unix: i64,
}

impl ProcessEntry {
    /// 优先级可读标签（不含菜单助记字母）。
    pub fn priority_label(&self) -> &'static str {
        PriorityLevel::from_nice(self.nice).label()
    }

    /// 优先级完整描述（标签与原始 nice 值），对齐 GNOME 的「普通 (0)」。
    pub fn priority_description(&self) -> String {
        format!("{} ({})", self.priority_label(), self.nice)
    }

    pub fn identity(&self) -> ProcessIdentity {
        ProcessIdentity {
            pid: self.pid,
            starttime_ticks: self.starttime_ticks,
        }
    }
}

/// 进程属性弹窗按需读取的详细信息。
///
/// 与 [`ProcessEntry`] 分开是因为它们的读取成本远高于周期采样项：
/// `/proc/<pid>/smaps` 的成本随 VMA 数量线性增长（4000 段约 6.4ms），
/// 只应在用户打开属性对话框时读取一次，不能进每轮全量采样。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessDetails {
    /// 可写段的 RSS 汇总（`smaps` 中权限含 `w` 的段），对齐 GNOME 的「可写内存」。
    pub writable_bytes: u64,
    /// `/proc/<pid>/attr/current` 的安全上下文（SELinux / AppArmor，不可读时为空）。
    pub security_context: String,
    /// `/proc/<pid>/wchan` 的等候频道（权限不足时为空）。
    pub wait_channel: String,
    /// `/proc/<pid>/cgroup` 中 v2 控制组路径，或 v1 的控制器组合（不可读时为空）。
    pub cgroup: String,
}

/// 树状展开后的展示行。
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessRowItem {
    pub entry: ProcessEntry,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
}

/// 进程控制信号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    Term,
    Kill,
    Stop,
    Cont,
}

impl ProcessSignal {
    pub fn to_libc(self) -> libc::c_int {
        match self {
            Self::Term => libc::SIGTERM,

            Self::Kill => libc::SIGKILL,

            Self::Stop => libc::SIGSTOP,

            Self::Cont => libc::SIGCONT,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Term => "结束进程",

            Self::Kill => "强制杀死",

            Self::Stop => "停止进程",

            Self::Cont => "继续进程",
        }
    }

    pub fn is_destructive(self) -> bool {
        matches!(self, Self::Term | Self::Kill | Self::Stop)
    }
}

/// 进程稳定身份锚点（结合 PID 与内核 `starttime`，防止 PID 复用误杀）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessIdentity {
    pub pid: i32,
    pub starttime_ticks: u64,
}

/// 内存与交换空间汇总。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MemoryStats {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub cached_bytes: u64,

    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,

    pub cgroup_limit_bytes: Option<u64>,
    pub cgroup_used_bytes: Option<u64>,
}

impl MemoryStats {
    pub fn used_percent(self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.total_bytes as f64 * 100.0).clamp(0.0, 100.0)
        }
    }

    pub fn swap_percent(self) -> f64 {
        if self.swap_total_bytes == 0 {
            0.0
        } else {
            (self.swap_used_bytes as f64 / self.swap_total_bytes as f64 * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// 单个时间点资源快照（存入环形历史缓冲区）。
#[derive(Debug, Clone, PartialEq)]
pub struct ResourcePoint {
    pub seq: u64,
    pub cpu_total: f64,
    pub cpu_cores: Vec<f64>,

    pub mem_percent: f64,
    pub swap_percent: f64,

    pub net_rx_bytes_per_sec: f64,
    pub net_tx_bytes_per_sec: f64,

    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
}

/// 完整资源快照。
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceSnapshot {
    pub latest_seq: u64,
    pub core_count: usize,
    pub cpu_total_percent: f64,
    pub cpu_cores_percent: Vec<f64>,

    pub memory: MemoryStats,

    pub net_rx_rate: f64,
    pub net_tx_rate: f64,
    pub net_rx_total: u64,
    pub net_tx_total: u64,

    pub disk_read_rate: f64,
    pub disk_write_rate: f64,
    pub disk_read_total: u64,
    pub disk_write_total: u64,

    pub history: VecDeque<ResourcePoint>,
}

impl Default for ResourceSnapshot {
    fn default() -> Self {
        Self {
            latest_seq: 0,
            core_count: 1,
            cpu_total_percent: 0.0,
            cpu_cores_percent: vec![0.0],
            memory: MemoryStats::default(),
            net_rx_rate: 0.0,
            net_tx_rate: 0.0,
            net_rx_total: 0,
            net_tx_total: 0,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            disk_read_total: 0,
            disk_write_total: 0,
            history: VecDeque::new(),
        }
    }
}

/// 单个挂载点容量快照。
#[derive(Debug, Clone, PartialEq)]
pub struct FilesystemEntry {
    pub device: String,
    pub mount_point: PathBuf,
    pub fs_type: String,

    pub total_bytes: u64,
    pub free_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub is_pseudo: bool,
}

impl FilesystemEntry {
    pub fn used_percent(&self) -> f64 {
        let non_reserved = self.used_bytes.saturating_add(self.available_bytes);

        if non_reserved == 0 {
            if self.total_bytes == 0 {
                0.0
            } else {
                (self.used_bytes as f64 / self.total_bytes as f64 * 100.0).clamp(0.0, 100.0)
            }
        } else {
            (self.used_bytes as f64 / non_reserved as f64 * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// 打开的文件搜索结果条目（对应菜单「搜索打开的文件」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFileMatch {
    pub pid: i32,
    pub process_name: String,
    pub fd: String,
    pub target: String,
}

/// 单个进程持有的文件描述符（对应右键菜单「打开的文件」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOpenFile {
    pub fd: String,
    pub target: String,
}

/// 单个进程的内存映射段（对应右键菜单「内存映射」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryMapEntry {
    pub start: u64,
    pub end: u64,
    pub perms: String,
    pub offset: u64,
    pub device: String,
    pub inode: u64,
    pub path: String,
}

impl MemoryMapEntry {
    /// 段起始虚拟地址，`0x` 前缀十六进制。
    pub fn start_hex(&self) -> String {
        format!("{:#x}", self.start)
    }

    /// 段结束虚拟地址（不含），`0x` 前缀十六进制。
    pub fn end_hex(&self) -> String {
        format!("{:#x}", self.end)
    }

    /// 段长度（字节）。
    pub fn size_bytes(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

/// 进程 CPU 亲和性（可用核心数与已选核心位图）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CpuAffinity {
    pub available: Vec<usize>,
    pub selected: Vec<usize>,
    /// 读取失败的原因（权限不足、进程已退出、核心集合不可知）。
    ///
    /// 失败必须是显式状态：绝不能用「全部核心已选」代替，否则弹窗会显示
    /// 一个臆造的集合，用户点「应用」就会覆盖目标进程真实的绑定。
    pub error: Option<String>,
}

impl CpuAffinity {
    /// 是否成功读取到亲和性。
    pub fn is_known(&self) -> bool {
        self.error.is_none() && !self.available.is_empty()
    }

    /// 是否选中全部核心（读取失败时为 `false`）。
    pub fn selects_all(&self) -> bool {
        self.is_known() && self.selected == self.available
    }

    /// 在两者之间切换某个核心（不允许清空所有核心；未知态不响应）。
    pub fn toggle(&mut self, core: usize) {
        if !self.is_known() {
            return;
        }

        if let Some(pos) = self.selected.iter().position(|&c| c == core) {
            if self.selected.len() > 1 {
                self.selected.remove(pos);
            }
        } else if self.available.contains(&core) {
            self.selected.push(core);
            self.selected.sort_unstable();
        }
    }
}

/// 系统遥测数值格式化器。
pub struct TelemetryFormat;

impl TelemetryFormat {
    /// 把内核 jiffies 渲染成 GNOME 风格的 `分:秒.百分秒`（如 `21:27.61`）。
    pub fn cpu_time(ticks: u64, clk_tck: u64) -> String {
        let total_centis = ticks.saturating_mul(100).checked_div(clk_tck).unwrap_or(0);

        let minutes = total_centis / 6000;
        let seconds = (total_centis % 6000) / 100;
        let centis = total_centis % 100;

        format!("{minutes}:{seconds:02}.{centis:02}")
    }

    /// 把进程启动的 Unix 秒渲染成 `10:18 星期一`（本机时区）。
    pub fn started_at(unix: i64) -> String {
        if unix <= 0 {
            return "—".to_owned();
        }

        // SAFETY: `localtime_r` 只写调用方提供的 `tm`，`unix` 为合法 `time_t`。
        let mut tm = unsafe { mem::zeroed::<libc::tm>() };
        let ok = unsafe { !libc::localtime_r(&(unix as libc::time_t), &mut tm).is_null() };
        if !ok {
            return "—".to_owned();
        }

        format!(
            "{:02}:{:02} {}",
            tm.tm_hour,
            tm.tm_min,
            Self::weekday_label(tm.tm_wday)
        )
    }

    fn weekday_label(wday: libc::c_int) -> &'static str {
        match wday {
            0 => "星期日",

            1 => "星期一",

            2 => "星期二",

            3 => "星期三",

            4 => "星期四",

            5 => "星期五",

            _ => "星期六",
        }
    }

    /// 格式化字节容量（支持 IEC 1024 与 SI 1000 两种标准）。
    pub fn bytes(bytes: u64, iec: bool) -> String {
        let base = if iec { 1024.0 } else { 1000.0 };

        let units = if iec {
            ["B", "KiB", "MiB", "GiB", "TiB", "PiB"]
        } else {
            ["字节", "kB", "MB", "GB", "TB", "PB"]
        };

        let mut value = bytes as f64;
        let mut idx = 0;

        while value >= base && idx + 1 < units.len() {
            value /= base;
            idx += 1;
        }

        if idx == 0 {
            format!("{bytes} {}", units[0])
        } else {
            format!("{value:.1} {}", units[idx])
        }
    }

    /// 格式化网络/磁盘速率（支持比特/秒与字节/秒、IEC/SI 单位）。
    pub fn rate(bytes_per_sec: f64, iec: bool, in_bits: bool) -> String {
        let safe = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
            bytes_per_sec
        } else {
            0.0
        };

        let (raw, units) = if in_bits {
            let bit_units = if iec {
                ["bit/s", "Kibit/s", "Mibit/s", "Gibit/s", "Tibit/s"]
            } else {
                ["bit/s", "kbit/s", "Mbit/s", "Gbit/s", "Tbit/s"]
            };

            (safe * 8.0, bit_units)
        } else {
            let byte_units = if iec {
                ["字节/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s"]
            } else {
                ["字节/s", "kB/s", "MB/s", "GB/s", "TB/s"]
            };

            (safe, byte_units)
        };

        let base = if iec { 1024.0 } else { 1000.0 };
        let mut val = raw;
        let mut idx = 0;

        while val >= base && idx + 1 < units.len() {
            val /= base;
            idx += 1;
        }

        if idx == 0 {
            format!("{val:.0} {}", units[0])
        } else {
            format!("{val:.1} {}", units[idx])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_levels_map_to_nice_values_and_back() {
        // 预设档位与内核 nice 值的双向映射（菜单选中态依赖 from_nice）。
        for level in PriorityLevel::ALL {
            assert_eq!(PriorityLevel::from_nice(level.nice()), level);
        }

        assert_eq!(PriorityLevel::from_nice(-20), PriorityLevel::VeryHigh);
        assert_eq!(PriorityLevel::from_nice(0), PriorityLevel::Normal);
        assert_eq!(PriorityLevel::from_nice(19), PriorityLevel::VeryLow);
        assert_eq!(PriorityLevel::Normal.label(), "普通");
    }

    #[test]
    fn cpu_time_and_start_time_format_like_gnome_system_monitor() {
        // 100Hz 下 128_761 jiffies = 1287.61 秒 = 21:27.61，与 GNOME 一致。
        assert_eq!(TelemetryFormat::cpu_time(128_761, 100), "21:27.61");
        assert_eq!(TelemetryFormat::cpu_time(0, 100), "0:00.00");
        // 无效时间戳回退为占位符，避免 1970 年假数据。
        assert_eq!(TelemetryFormat::started_at(0), "—");
        assert_eq!(TelemetryFormat::started_at(-1), "—");
    }

    #[test]
    fn affinity_toggle_never_empties_the_selection() {
        let mut affinity = CpuAffinity {
            available: vec![0, 1, 2],
            selected: vec![0],
            error: None,
        };

        affinity.toggle(1);
        assert_eq!(affinity.selected, vec![0, 1]);

        affinity.toggle(0);
        assert_eq!(affinity.selected, vec![1]);

        // 最后一个核心不能被取消，避免写入空掩码。
        affinity.toggle(1);
        assert_eq!(affinity.selected, vec![1]);
        assert!(!affinity.selects_all());

        affinity.toggle(0);
        affinity.toggle(2);
        assert!(affinity.selects_all());

        affinity.toggle(1);
        assert!(!affinity.selects_all());
        assert_eq!(affinity.selected, vec![0, 2]);
    }

    #[test]
    fn failed_affinity_read_is_never_reported_as_all_cores() {
        // 读取失败必须是显式的未知态：「全部核心已选」会让弹窗的「应用」
        // 把目标进程真实的绑定覆盖成臆造的集合。
        let mut failed = CpuAffinity {
            available: vec![0, 1, 2],
            selected: Vec::new(),
            error: Some("权限不足".to_owned()),
        };

        assert!(!failed.is_known());
        assert!(!failed.selects_all());

        // 未知态下勾选核心也不生效：否则「未知」会被用户的点击变成「已选」，
        // 连带解锁本应禁用的提交按钮。
        failed.toggle(1);
        assert!(failed.selected.is_empty());
        assert!(!failed.is_known());
    }

    #[test]
    fn rate_formatting_matches_iec_and_si_bases_for_bytes_and_bits() {
        assert_eq!(TelemetryFormat::rate(1024.0, true, false), "1.0 KiB/s");
        assert_eq!(TelemetryFormat::rate(1000.0, false, false), "1.0 kB/s");
        assert_eq!(TelemetryFormat::rate(128.0, true, true), "1.0 Kibit/s");
        assert_eq!(TelemetryFormat::rate(125.0, false, true), "1.0 kbit/s");
    }
}
