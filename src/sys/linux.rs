//! `/proc`、`/sys` 与 `statvfs` 解析与有状态差值采样实现。

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CString;
use std::fs;
use std::io::{Error, ErrorKind};
use std::mem;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::model::{
    CpuAffinity, FilesystemEntry, MemoryMapEntry, MemoryStats, OpenFileMatch, ProcessDetails,
    ProcessEntry, ProcessIdentity, ProcessOpenFile, ProcessSignal, ProcessState, ResourcePoint,
    ResourceSnapshot,
};

const MAX_HISTORY_CAPACITY: usize = 300;
const DISK_SECTOR_BYTES: u64 = 512;
const SLOW_STATVFS_TIMEOUT: Duration = Duration::from_millis(300);

/// 宿主机时钟与 UID/页大小访问器。
pub struct SystemClock;

impl SystemClock {
    /// 读取内核时钟滴答（`sysconf(_SC_CLK_TCK)`），回退为 `100`。
    pub fn clk_tck() -> u64 {
        static TCK: OnceLock<u64> = OnceLock::new();

        *TCK.get_or_init(|| {
            // SAFETY: `sysconf(_SC_CLK_TCK)` 无指针参数且线程安全。
            let val = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };

            if val > 0 { val as u64 } else { 100 }
        })
    }

    /// 读取系统内存页大小（字节）。
    pub fn page_size() -> u64 {
        static PAGE: OnceLock<u64> = OnceLock::new();

        *PAGE.get_or_init(|| {
            // SAFETY: `sysconf(_SC_PAGESIZE)` 无指针参数且线程安全。
            let val = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };

            if val > 0 { val as u64 } else { 4096 }
        })
    }

    /// 返回当前进程有效 UID。
    pub fn current_uid() -> u32 {
        // SAFETY: `geteuid()` 无副作用且不会失败。
        unsafe { libc::geteuid() }
    }

    /// 读取当前在线 CPU 核心数（`/proc/stat` 的 `cpuN` 行数），不可读时回退为 1。
    ///
    /// 同步读取，供首帧预置高度与采样前快照使用：资源采样本身是异步 `spawn` 的，
    /// 首帧渲染时拿不到它的结果，而 CPU 图例行数在首帧就要用。
    pub fn online_core_count() -> usize {
        fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|raw| CpuJiffies::parse_proc_stat(&raw))
            .map(|(_, cores)| cores.len())
            .unwrap_or(1)
            .max(1)
    }
}

/// 单核心或总计 CPU jiffies 快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuJiffies {
    pub active: u64,
    pub total: u64,
}

impl CpuJiffies {
    /// 与上一轮快照求差值百分比 `[0.0, 100.0]`。
    pub fn delta_percent(self, prev: Self) -> f64 {
        let d_total = self.total.saturating_sub(prev.total);

        if d_total == 0 {
            return 0.0;
        }

        let d_active = self.active.saturating_sub(prev.active).min(d_total);

        (d_active as f64 / d_total as f64 * 100.0).clamp(0.0, 100.0)
    }

    /// 解析 `/proc/stat`：返回 `(cpu_total, per_core_vec)`。
    pub fn parse_proc_stat(raw: &str) -> Option<(Self, Vec<Self>)> {
        let mut total = None;
        let mut cores = Vec::new();

        for line in raw.lines() {
            let mut parts = line.split_whitespace();

            let Some(label) = parts.next() else {
                continue;
            };

            if !label.starts_with("cpu") {
                continue;
            }

            let vals = parts
                .filter_map(|s| s.parse::<u64>().ok())
                .collect::<Vec<_>>();

            if vals.len() < 4 {
                continue;
            }

            let user = vals[0];
            let nice = vals[1];
            let system = vals[2];
            let idle = vals[3];
            let iowait = vals.get(4).copied().unwrap_or(0);
            let irq = vals.get(5).copied().unwrap_or(0);
            let softirq = vals.get(6).copied().unwrap_or(0);
            let steal = vals.get(7).copied().unwrap_or(0);

            let idle_all = idle.saturating_add(iowait);
            let non_idle = user
                .saturating_add(nice)
                .saturating_add(system)
                .saturating_add(irq)
                .saturating_add(softirq)
                .saturating_add(steal);

            let entry = Self {
                active: non_idle,
                total: idle_all.saturating_add(non_idle),
            };

            if label == "cpu" {
                total = Some(entry);
            } else if label[3..].chars().all(|c| c.is_ascii_digit()) {
                cores.push(entry);
            }
        }

        total.map(|t| (t, cores))
    }
}

impl MemoryStats {
    /// 解析 `/proc/meminfo`（可选附带 cgroup v2 `memory.max` 与 `memory.current`）。
    pub fn from_meminfo(raw: &str, cgroup_max: Option<u64>, cgroup_current: Option<u64>) -> Self {
        let mut map = HashMap::new();

        for line in raw.lines() {
            let Some((key, rest)) = line.split_once(':') else {
                continue;
            };

            let Some(kb_str) = rest.split_whitespace().next() else {
                continue;
            };

            if let Ok(kb) = kb_str.parse::<u64>() {
                map.insert(key.trim(), kb.saturating_mul(1024));
            }
        }

        let total_bytes = map.get("MemTotal").copied().unwrap_or(0);
        let mem_free = map.get("MemFree").copied().unwrap_or(0);
        let buffers = map.get("Buffers").copied().unwrap_or(0);
        let cached = map.get("Cached").copied().unwrap_or(0);
        let sreclaimable = map.get("SReclaimable").copied().unwrap_or(0);
        let shmem = map.get("Shmem").copied().unwrap_or(0);

        // 优先使用内核提供的 MemAvailable 计算真实已用内存，退化时按 Buffers+Cached 扣减。
        let available_bytes = map.get("MemAvailable").copied().unwrap_or_else(|| {
            mem_free
                .saturating_add(buffers)
                .saturating_add(cached)
                .saturating_add(sreclaimable)
                .min(total_bytes)
        });

        let used_bytes = total_bytes.saturating_sub(available_bytes);

        let cached_bytes = buffers
            .saturating_add(cached)
            .saturating_add(sreclaimable)
            .saturating_sub(shmem.min(cached));

        let swap_total_bytes = map.get("SwapTotal").copied().unwrap_or(0);
        let swap_free_bytes = map.get("SwapFree").copied().unwrap_or(0);
        let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);

        Self {
            total_bytes,
            used_bytes,
            available_bytes,
            cached_bytes,
            swap_total_bytes,
            swap_used_bytes,
            cgroup_limit_bytes: cgroup_max,
            cgroup_used_bytes: cgroup_current,
        }
    }

    /// 从 `/proc/self/cgroup` 解析 cgroup v2 相对路径（`0::<rel>`）。
    pub fn parse_self_cgroup_v2_path(raw: &str) -> Option<String> {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("0::") {
                let trimmed = rest.trim().trim_start_matches('/');

                return Some(trimmed.to_owned());
            }
        }

        None
    }

    fn read_cgroup_limits() -> (Option<u64>, Option<u64>) {
        let base = fs::read_to_string("/proc/self/cgroup")
            .ok()
            .and_then(|s| Self::parse_self_cgroup_v2_path(&s))
            .filter(|rel| !rel.is_empty())
            .map(|rel| PathBuf::from("/sys/fs/cgroup").join(rel))
            .filter(|dir| dir.join("memory.current").exists())
            .unwrap_or_else(|| PathBuf::from("/sys/fs/cgroup"));

        let max = fs::read_to_string(base.join("memory.max"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());

        let current = fs::read_to_string(base.join("memory.current"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());

        (max, current)
    }
}

struct ProcIoCounters;

impl ProcIoCounters {
    /// 解析 `/proc/net/dev`，排除回环接口 `lo` 后返回 `(rx_bytes, tx_bytes)` 累计字节。
    fn parse_net_dev(raw: &str) -> (u64, u64) {
        let mut rx_sum = 0_u64;
        let mut tx_sum = 0_u64;

        for line in raw.lines().skip(2) {
            let Some((iface, stats)) = line.split_once(':') else {
                continue;
            };

            if iface.trim() == "lo" {
                continue;
            }

            let cols = stats
                .split_whitespace()
                .filter_map(|s| s.parse::<u64>().ok())
                .collect::<Vec<_>>();

            if cols.len() >= 9 {
                rx_sum = rx_sum.saturating_add(cols[0]);
                tx_sum = tx_sum.saturating_add(cols[8]);
            }
        }

        (rx_sum, tx_sum)
    }

    fn is_whole_block_device(name: &str) -> bool {
        if name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("zram")
            || name.starts_with("dm-")
            || name.starts_with("md")
            || name.starts_with("sr")
            || name.starts_with("nbd")
        {
            return false;
        }

        if name.starts_with("nvme") {
            return !name
                .rsplit('n')
                .next()
                .is_some_and(|tail| tail.contains('p'));
        }

        if name.starts_with("mmcblk") {
            return !name.contains('p');
        }

        if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("hd") {
            return !name.chars().last().is_some_and(|c| c.is_ascii_digit());
        }

        true
    }

    /// 解析 `/proc/diskstats`，汇总物理块设备的 `(read_bytes, write_bytes)`。
    fn parse_diskstats(raw: &str) -> (u64, u64) {
        let mut read_sectors = 0_u64;
        let mut write_sectors = 0_u64;

        for line in raw.lines() {
            let cols = line.split_whitespace().collect::<Vec<_>>();

            if cols.len() < 10 {
                continue;
            }

            let name = cols[2];

            if !Self::is_whole_block_device(name) {
                continue;
            }

            if let (Ok(rd), Ok(wr)) = (cols[5].parse::<u64>(), cols[9].parse::<u64>()) {
                read_sectors = read_sectors.saturating_add(rd);
                write_sectors = write_sectors.saturating_add(wr);
            }
        }

        (
            read_sectors.saturating_mul(DISK_SECTOR_BYTES),
            write_sectors.saturating_mul(DISK_SECTOR_BYTES),
        )
    }
}

/// 解析 `/proc/<pid>/stat` 结构化字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedProcStat {
    pub pid: i32,
    pub comm: String,
    pub state: ProcessState,
    pub ppid: i32,

    pub cpu_ticks: u64,
    pub nice: i64,
    pub threads: u64,
    pub starttime_ticks: u64,

    pub vsize_bytes: u64,
    pub rss_pages: u64,
}

impl ParsedProcStat {
    /// 内核启动时刻（Unix 秒），来自 `/proc/stat` 的 `btime` 行，读取一次后缓存。
    fn boot_time_unix() -> i64 {
        static BTIME: OnceLock<i64> = OnceLock::new();

        *BTIME.get_or_init(|| {
            fs::read_to_string("/proc/stat")
                .ok()
                .and_then(|raw| {
                    raw.lines().find_map(|line| {
                        line.strip_prefix("btime ")
                            .and_then(|v| v.trim().parse::<i64>().ok())
                    })
                })
                .unwrap_or(0)
        })
    }

    /// 由 `btime` 与本进程 `starttime` 推算进程启动的 Unix 秒。
    fn started_at_unix(&self) -> i64 {
        let tck = SystemClock::clk_tck().max(1) as i64;

        Self::boot_time_unix() + (self.starttime_ticks as i64) / tck
    }

    /// 从最后一个 `)` 之后切分 `/proc/<pid>/stat`，防止进程名含空格或括号导致字段错位。
    pub fn parse(raw: &str) -> Option<Self> {
        let open_paren = raw.find('(')?;
        let close_paren = raw.rfind(')')?;

        if close_paren <= open_paren {
            return None;
        }

        let pid = raw[..open_paren].trim().parse::<i32>().ok()?;
        let comm = raw[open_paren + 1..close_paren].to_owned();
        let rest = raw[close_paren + 1..]
            .split_whitespace()
            .collect::<Vec<_>>();

        // close_paren 后的第 0 个字段是原始第 3 个字段 state。
        if rest.len() < 22 {
            return None;
        }

        let state_char = rest[0].chars().next()?;
        let ppid = rest[1].parse::<i32>().ok()?;
        let utime = rest[11].parse::<u64>().ok()?;
        let stime = rest[12].parse::<u64>().ok()?;
        let nice = rest[16].parse::<i64>().unwrap_or(0);
        let threads = rest[17].parse::<u64>().unwrap_or(1);
        let starttime_ticks = rest[19].parse::<u64>().ok()?;
        let vsize_bytes = rest[20].parse::<u64>().unwrap_or(0);
        let rss_pages = rest[21].parse::<u64>().unwrap_or(0);

        Some(Self {
            pid,
            comm,
            state: ProcessState::from_char(state_char),
            ppid,
            cpu_ticks: utime.saturating_add(stime),
            nice,
            threads,
            starttime_ticks,
            vsize_bytes,
            rss_pages,
        })
    }

    fn parse_statm(raw: &str, page_bytes: u64) -> Option<(u64, u64)> {
        let mut parts = raw.split_whitespace();
        let _size = parts.next()?.parse::<u64>().ok()?;
        let resident_pages = parts.next()?.parse::<u64>().ok()?;
        let shared_pages = parts.next()?.parse::<u64>().ok()?;

        Some((
            resident_pages.saturating_mul(page_bytes),
            shared_pages.saturating_mul(page_bytes),
        ))
    }

    fn parse_uid(raw: &str) -> Option<u32> {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                // real, effective, saved, fs -> 取 effective uid
                let mut cols = rest.split_whitespace();
                let real = cols.next()?.parse::<u32>().ok()?;

                return cols
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .or(Some(real));
            }
        }

        None
    }

    fn parse_io(raw: &str) -> Option<(u64, u64)> {
        let mut read_bytes = None;
        let mut write_bytes = None;

        for line in raw.lines() {
            if let Some(val) = line.strip_prefix("read_bytes:") {
                read_bytes = val.trim().parse::<u64>().ok();
            } else if let Some(val) = line.strip_prefix("write_bytes:") {
                write_bytes = val.trim().parse::<u64>().ok();
            }
        }

        read_bytes.zip(write_bytes)
    }

    /// `/proc/<pid>/smaps_rollup` 的 `Private_Dirty`（GNOME 的「可写内存」口径）。
    ///
    /// 上游 `gnome-system-monitor` 的 `get_process_memory_writable()` 在 Linux 上累加的
    /// 就是每个映射的 `private_dirty`（`74cabb1` 起的 `GLIBTOP_MAP_ENTRY_PRIVATE_DIRTY`），
    /// 而不是「可写段的 RSS 汇总」。`smaps_rollup` 已把该值汇总成一行，
    /// 比读整份 `smaps`（4000 VMA 约 6.4ms）便宜一个数量级。
    fn parse_private_dirty(raw: &str) -> u64 {
        raw.lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;

                if name.trim() != "Private_Dirty" {
                    return None;
                }

                value
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
            })
            .map(|kb| kb.saturating_mul(1024))
            .unwrap_or(0)
    }

    /// `/proc/<pid>/cgroup` 的可读控制组描述：优先 v2 统一层级路径。
    fn parse_cgroup(raw: &str) -> String {
        let mut v2 = None;
        let mut v1 = Vec::new();

        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let mut cols = line.splitn(3, ':');

            let Some(hierarchy_id) = cols.next() else {
                continue;
            };
            let Some(controllers) = cols.next() else {
                continue;
            };
            let Some(path) = cols.next() else {
                continue;
            };

            if hierarchy_id.trim() == "0" && controllers.trim().is_empty() {
                v2 = Some(path.trim().to_owned());
            } else if !controllers.trim().is_empty() {
                v1.push(controllers.trim().to_owned());
            }
        }

        match v2 {
            Some(path) => path,

            None if !v1.is_empty() => v1.join(","),

            None => String::new(),
        }
    }

    fn parse_passwd(raw: &str) -> HashMap<u32, String> {
        let mut users = HashMap::new();

        for line in raw.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }

            let mut cols = line.split(':');

            let Some(name) = cols.next() else {
                continue;
            };

            let _pw = cols.next();

            let Some(uid_str) = cols.next() else {
                continue;
            };

            if let Ok(uid) = uid_str.parse::<u32>() {
                users.entry(uid).or_insert_with(|| name.to_owned());
            }
        }

        users
    }
}

/// 解析 `/proc/mounts` 行记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMount {
    pub device: String,
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub is_pseudo: bool,
}

impl ParsedMount {
    /// 反转义 `/proc/mounts` 中的八进制转义（`\040`、UTF-8 多字节等）。
    pub fn unescape_field(input: &str) -> String {
        let mut out = Vec::with_capacity(input.len());
        let bytes = input.as_bytes();
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'\\'
                && i + 3 < bytes.len()
                && bytes[i + 1..=i + 3]
                    .iter()
                    .all(|b| (b'0'..=b'7').contains(b))
                && let Ok(code) = u8::from_str_radix(&input[i + 1..=i + 3], 8)
            {
                out.push(code);
                i += 4;
                continue;
            }

            out.push(bytes[i]);
            i += 1;
        }

        String::from_utf8_lossy(&out).into_owned()
    }

    /// 判断文件系统类型是否为常见内核伪文件系统。
    pub fn is_pseudo_fs(fs_type: &str, device: &str) -> bool {
        const PSEUDO_TYPES: &[&str] = &[
            "proc",
            "sysfs",
            "devtmpfs",
            "devpts",
            "tmpfs",
            "cgroup",
            "cgroup2",
            "pstore",
            "efivarfs",
            "bpf",
            "tracefs",
            "debugfs",
            "securityfs",
            "configfs",
            "fusectl",
            "mqueue",
            "hugetlbfs",
            "autofs",
            "binfmt_misc",
            "rpc_pipefs",
            "nsfs",
            "ramfs",
            "overlay",
            "squashfs",
        ];

        PSEUDO_TYPES.contains(&fs_type) || device == "none"
    }

    pub fn parse_all(raw: &str) -> Vec<Self> {
        let mut seen_mounts = HashSet::new();
        let mut list = Vec::new();

        for line in raw.lines() {
            let cols = line.split_whitespace().collect::<Vec<_>>();

            if cols.len() < 3 {
                continue;
            }

            let device = Self::unescape_field(cols[0]);
            let mount_str = Self::unescape_field(cols[1]);
            let fs_type = cols[2].to_owned();

            if !seen_mounts.insert(mount_str.clone()) {
                continue;
            }

            let is_pseudo = Self::is_pseudo_fs(&fs_type, &device);

            list.push(Self {
                device,
                mount_point: PathBuf::from(mount_str),
                fs_type,
                is_pseudo,
            });
        }

        list
    }

    fn is_potentially_slow_fs(fs_type: &str) -> bool {
        matches!(
            fs_type,
            "nfs"
                | "nfs4"
                | "cifs"
                | "smb3"
                | "smbfs"
                | "sshfs"
                | "9p"
                | "davfs"
                | "afs"
                | "ceph"
                | "glusterfs"
                | "autofs"
        ) || fs_type.starts_with("fuse")
    }
}

impl FilesystemEntry {
    fn in_flight_slow_mounts() -> &'static Mutex<HashSet<PathBuf>> {
        static IN_FLIGHT: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

        IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
    }

    fn statvfs_direct(path: &Path) -> Option<(u64, u64, u64, u64)> {
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;

        // SAFETY: `libc::statvfs` 是 POD 结构体，零初始化安全。
        let mut stat = unsafe { mem::zeroed::<libc::statvfs>() };

        // SAFETY: `c_path` 以 NUL 结尾，`stat` 指向有效可写内存。
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };

        if rc != 0 {
            return None;
        }

        let block_size = if stat.f_frsize > 0 {
            stat.f_frsize as u64
        } else {
            stat.f_bsize as u64
        };

        let total = (stat.f_blocks as u64).saturating_mul(block_size);
        let free = (stat.f_bfree as u64).saturating_mul(block_size);
        let avail = (stat.f_bavail as u64).saturating_mul(block_size);
        let used = total.saturating_sub(free);

        Some((total, free, avail, used))
    }

    fn statvfs_path(path: &Path, fs_type: &str) -> Option<(u64, u64, u64, u64)> {
        if !ParsedMount::is_potentially_slow_fs(fs_type) {
            return Self::statvfs_direct(path);
        }

        let in_flight = Self::in_flight_slow_mounts();
        let owned = path.to_path_buf();

        // 若该挂载点上一次探测仍卡在内核中，直接跳过而不重复建线程，避免线程泄漏。
        {
            let mut guard = in_flight.lock().unwrap_or_else(|e| e.into_inner());

            if !guard.insert(owned.clone()) {
                return None;
            }
        }

        let (tx, rx) = mpsc::channel();
        let cleanup_path = owned.clone();

        thread::spawn(move || {
            let res = Self::statvfs_direct(&cleanup_path);

            let mut guard = in_flight.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(&cleanup_path);
            drop(guard);

            let _ = tx.send(res);
        });

        rx.recv_timeout(SLOW_STATVFS_TIMEOUT).ok().flatten()
    }

    /// 采集文件系统挂载点及容量统计。
    pub fn collect(include_all: bool) -> Vec<Self> {
        let Ok(raw) = fs::read_to_string("/proc/mounts") else {
            return Vec::new();
        };

        let mounts = ParsedMount::parse_all(&raw);
        let mut entries = Vec::with_capacity(mounts.len());

        for mount in mounts {
            if !include_all && mount.is_pseudo {
                continue;
            }

            let Some((total_bytes, free_bytes, available_bytes, used_bytes)) =
                Self::statvfs_path(&mount.mount_point, &mount.fs_type)
            else {
                continue;
            };

            if !include_all && total_bytes == 0 {
                continue;
            }

            entries.push(Self {
                device: mount.device,
                mount_point: mount.mount_point,
                fs_type: mount.fs_type,
                total_bytes,
                free_bytes,
                available_bytes,
                used_bytes,
                is_pseudo: mount.is_pseudo,
            });
        }

        entries
    }
}

impl ProcessIdentity {
    /// 校验目标 PID 仍为同一进程（`(pid, starttime)` 一致），防止 PID 复用误操作。
    fn verify_alive(self) -> Result<(), String> {
        let stat_path = format!("/proc/{}/stat", self.pid);

        let raw = fs::read_to_string(&stat_path).map_err(|err| match err.kind() {
            ErrorKind::NotFound => format!("进程 {} 已退出", self.pid),

            ErrorKind::PermissionDenied => format!("权限不足，无法校验进程 {}", self.pid),

            _ => format!("读取进程 {} 状态失败：{err}", self.pid),
        })?;

        let parsed = ParsedProcStat::parse(&raw)
            .ok_or_else(|| format!("无法解析进程 {} 状态信息", self.pid))?;

        if parsed.starttime_ticks != self.starttime_ticks {
            return Err(format!(
                "进程 {} 已退出并被新进程复用，已取消本次操作",
                self.pid
            ));
        }

        Ok(())
    }

    /// 校验目标 PID 的内核 `starttime` 后再发送信号，防止 PID 复用误杀。
    pub fn send_signal(self, signal: ProcessSignal) -> Result<(), String> {
        self.verify_alive()?;

        // SAFETY: 已完成 `(pid, starttime)` 一致性校验，传入合法 POSIX 信号编号。
        let rc = unsafe { libc::kill(self.pid, signal.to_libc()) };

        if rc == 0 {
            return Ok(());
        }

        let err = Error::last_os_error();

        match err.raw_os_error() {
            Some(libc::EPERM) => Err(format!(
                "权限不足：无法向进程 {} 发送{}信号（可能需要更高权限）",
                self.pid,
                signal.label()
            )),

            Some(libc::ESRCH) => Err(format!("进程 {} 已不存在", self.pid)),

            _ => Err(format!("向进程 {} 发送信号失败：{err}", self.pid)),
        }
    }

    /// 校验后把进程 nice 值调整为 `nice`（降优先级无需特权，提优先级需要 `CAP_SYS_NICE` 或 root）。
    pub fn set_priority(self, nice: i64) -> Result<(), String> {
        self.verify_alive()?;

        let target = nice.clamp(-20, 19) as libc::c_int;

        // SAFETY: `setpriority` 只接受整数参数，失败通过返回值与 `errno` 报告。
        let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, self.pid as libc::id_t, target) };

        if rc == 0 {
            return Ok(());
        }

        let err = Error::last_os_error();

        match err.raw_os_error() {
            Some(libc::EPERM) | Some(libc::EACCES) => Err(format!(
                "权限不足：无法把进程 {} 的优先级调整为 {}（提高优先级需要更高权限）",
                self.pid, target
            )),

            Some(libc::ESRCH) => Err(format!("进程 {} 已不存在", self.pid)),

            _ => Err(format!("调整进程 {} 优先级失败：{err}", self.pid)),
        }
    }

    /// 读取进程当前的 CPU 亲和性。
    ///
    /// 核心集合直接取自内核（`/sys/devices/system/cpu/possible`，回退到在线核心），
    /// 不用 `resources.core_count`：那是 `/proc/stat` 的在线核心数，在核心 offline、
    /// cgroup 受限或资源尚未采样时会比内核接受的位图更短，`sched_setaffinity` 会
    /// 静默截断高位而不是报错，从而把进程绑到用户看不到的核心集合上。
    ///
    /// 读取失败（跨用户 `EPERM`、进程已退出、核心集合不可知）写进 `CpuAffinity::error`
    /// 并把 `selected` 留空：失败绝不能被伪装成「全部核心已选」，否则用户点「应用」
    /// 会把目标进程真实的核心绑定覆盖成臆造的集合。
    pub fn cpu_affinity(self) -> CpuAffinity {
        let available = CpuMask::possible_cores();

        if available.is_empty() {
            return CpuAffinity {
                error: Some("无法确定系统的 CPU 核心集合".to_owned()),
                ..CpuAffinity::default()
            };
        }

        let bits = available.last().copied().unwrap_or(0) + 1;
        let mut mask = CpuMask::zeroed(bits);

        // SAFETY: 掩码按内核可能的最高核心号分配并零初始化，长度参数与之一致。
        let rc = unsafe {
            libc::sched_getaffinity(
                self.pid as libc::pid_t,
                mask.len(),
                mask.as_mut_ptr() as *mut libc::cpu_set_t,
            )
        };

        if rc != 0 {
            let err = Error::last_os_error();

            let message = match err.raw_os_error() {
                Some(libc::EPERM) | Some(libc::EACCES) => format!(
                    "权限不足：无法读取进程 {} 的 CPU 亲和性（其他用户的进程需要更高权限）",
                    self.pid
                ),

                Some(libc::ESRCH) => format!("进程 {} 已不存在", self.pid),

                _ => format!("读取进程 {} 的 CPU 亲和性失败：{err}", self.pid),
            };

            return CpuAffinity {
                available,
                selected: Vec::new(),
                error: Some(message),
            };
        }

        let selected = available
            .iter()
            .copied()
            .filter(|&core| mask.is_set(core))
            .collect::<Vec<_>>();

        CpuAffinity {
            selected: if selected.is_empty() {
                available.clone()
            } else {
                selected
            },
            available,
            error: None,
        }
    }

    /// 校验后把进程 CPU 亲和性设置为 `cores`（空集合会被拒绝）。
    pub fn set_cpu_affinity(self, cores: &[usize]) -> Result<(), String> {
        if cores.is_empty() {
            return Err("至少需要保留一个 CPU 核心".to_owned());
        }

        self.verify_alive()?;

        let bits = cores.iter().copied().max().unwrap_or(0) + 1;
        let mut mask = CpuMask::zeroed(bits);
        for &core in cores {
            mask.set(core);
        }

        // SAFETY: 掩码覆盖所选核心的最高位并完整初始化，长度参数与之一致。
        let rc = unsafe {
            libc::sched_setaffinity(
                self.pid as libc::pid_t,
                mask.len(),
                mask.as_ptr() as *const libc::cpu_set_t,
            )
        };

        if rc == 0 {
            return Ok(());
        }

        let err = Error::last_os_error();

        match err.raw_os_error() {
            Some(libc::EPERM) | Some(libc::EACCES) => {
                Err(format!("权限不足：无法设置进程 {} 的 CPU 亲和性", self.pid))
            }

            Some(libc::ESRCH) => Err(format!("进程 {} 已不存在", self.pid)),

            Some(libc::EINVAL) => Err(format!("进程 {} 不接受所选的 CPU 核心集合", self.pid)),

            _ => Err(format!("设置进程 {} CPU 亲和性失败：{err}", self.pid)),
        }
    }

    /// 按需读取属性对话框需要的重字段（`smaps_rollup` / `attr/current` / `wchan` / `cgroup`）。
    ///
    /// 这些字段只在打开属性对话框时读一次，不进入周期采样路径；即便这样，
    /// 可写内存也用 `smaps_rollup`（单行）而不是整份 `smaps`（4000 VMA 约 6.4ms）。
    pub fn details(self) -> ProcessDetails {
        let writable_bytes = fs::read_to_string(format!("/proc/{}/smaps_rollup", self.pid))
            .map(|raw| ParsedProcStat::parse_private_dirty(&raw))
            .unwrap_or(0);

        let security_context = fs::read_to_string(format!("/proc/{}/attr/current", self.pid))
            .map(|s| s.trim_end_matches(['\n', '\0']).to_owned())
            .unwrap_or_default();

        let wait_channel = fs::read_to_string(format!("/proc/{}/wchan", self.pid))
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();

        let cgroup = fs::read_to_string(format!("/proc/{}/cgroup", self.pid))
            .map(|s| ParsedProcStat::parse_cgroup(&s))
            .unwrap_or_default();

        ProcessDetails {
            writable_bytes,
            security_context,
            wait_channel,
            cgroup,
        }
    }

    /// 读取 `/proc/<pid>/maps` 的内存映射段；权限不足或进程已退出时为空。
    pub fn memory_maps(self) -> Vec<MemoryMapEntry> {
        let Ok(raw) = fs::read_to_string(format!("/proc/{}/maps", self.pid)) else {
            return Vec::new();
        };

        raw.lines().filter_map(MemoryMapEntry::parse).collect()
    }

    /// 读取 `/proc/<pid>/fd` 已打开的文件描述符目标（权限不足的条目跳过）。
    pub fn open_files(self) -> Vec<ProcessOpenFile> {
        let Ok(dir) = fs::read_dir(format!("/proc/{}/fd", self.pid)) else {
            return Vec::new();
        };

        let mut files = dir
            .flatten()
            .filter_map(|entry| {
                let fd = entry.file_name().to_string_lossy().into_owned();
                let target = fs::read_link(entry.path()).ok()?;

                Some(ProcessOpenFile {
                    fd,
                    target: target.to_string_lossy().into_owned(),
                })
            })
            .collect::<Vec<_>>();

        files.sort_by_key(|f| f.fd.parse::<i32>().unwrap_or(i32::MAX));

        files
    }
}

/// 动态长度 CPU 亲和性位图（`cpu_set_t` 在 glibc 中固定 1024 位，但核心数可在参数中裁剪）。
struct CpuMask {
    words: Vec<libc::c_ulong>,
    bits: usize,
}

impl CpuMask {
    /// 内核 CPU 编号的合理上限；`/proc/stat` 与 `/sys` 的解析共用这一约束，
    /// 用于拒掉解析出的垃圾值（曾把 user jiffies 当成核心号，分配 5.41 MiB 位图）。
    const MAX_CORES: usize = 8192;

    fn zeroed(bits: usize) -> Self {
        let words = bits.div_ceil(libc::c_ulong::BITS as usize).max(1);

        Self {
            words: vec![0; words],
            bits,
        }
    }

    /// 内核可能存在的 CPU 集合：优先读 `/sys/devices/system/cpu/possible`
    /// （形如 `0-23`、`0-3,4-7`），不可读时回退到在线核心 `/sys/.../online`，
    /// 再回退到 `/proc/stat` 的 `cpuN` 行。
    fn possible_cores() -> Vec<usize> {
        for path in [
            "/sys/devices/system/cpu/possible",
            "/sys/devices/system/cpu/online",
        ] {
            if let Ok(raw) = fs::read_to_string(path)
                && let Some(cores) = Self::parse_core_list(raw.trim())
                && !cores.is_empty()
            {
                return cores;
            }
        }

        fs::read_to_string("/proc/stat")
            .map(|raw| Self::parse_proc_stat_cores(&raw))
            .unwrap_or_default()
    }

    /// 从 `/proc/stat` 取 `cpuN` 行的核心号。
    ///
    /// 首行是聚合的 `cpu  <user> <nice> …`（`cpu` 后紧跟空白），其第一个字段是
    /// user jiffies 而不是核心号；必须要求 `cpu` 之后紧跟数字，否则会把上千万的
    /// 时间片当成核心号（进而分配数 MiB 的亲和性位图）。
    fn parse_proc_stat_cores(raw: &str) -> Vec<usize> {
        raw.lines()
            .filter_map(|line| line.strip_prefix("cpu"))
            .filter_map(|rest| {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

                if digits == 0 {
                    return None;
                }

                rest[..digits].parse::<usize>().ok()
            })
            .filter(|index| *index < Self::MAX_CORES)
            .collect()
    }

    /// 解析内核的 CPU 列表语法（`0-23`、`0-3,8-11`）。
    ///
    /// 该文件是外部输入，可能被篡改或在虚拟化环境下写出超范围区间；
    /// 任一编号达到 [`Self::MAX_CORES`] 即整体判为不可用（不截断成半份集合）。
    fn parse_core_list(raw: &str) -> Option<Vec<usize>> {
        let mut cores = Vec::new();

        for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('-') {
                Some((from, to)) => {
                    let from = from.parse::<usize>().ok()?;
                    let to = to.parse::<usize>().ok()?;

                    if from > to || to >= Self::MAX_CORES {
                        return None;
                    }

                    cores.extend(from..=to);

                    continue;
                }

                None => {
                    let core = part.parse::<usize>().ok()?;

                    if core >= Self::MAX_CORES {
                        return None;
                    }

                    cores.push(core);
                }
            }
        }

        Some(cores)
    }

    fn len(&self) -> usize {
        self.words.len() * mem::size_of::<libc::c_ulong>()
    }

    fn is_set(&self, bit: usize) -> bool {
        self.bit(bit)
            .is_some_and(|(word, mask)| self.words[word] & mask != 0)
    }

    fn set(&mut self, bit: usize) {
        if let Some((word, mask)) = self.bit(bit) {
            self.words[word] |= mask;
        }
    }

    fn bit(&self, bit: usize) -> Option<(usize, libc::c_ulong)> {
        if bit >= self.bits {
            return None;
        }

        let width = libc::c_ulong::BITS as usize;

        Some((bit / width, 1 << (bit % width)))
    }

    fn as_ptr(&self) -> *const libc::c_ulong {
        self.words.as_ptr()
    }

    fn as_mut_ptr(&mut self) -> *mut libc::c_ulong {
        self.words.as_mut_ptr()
    }
}

/// `/proc/<pid>/maps` 的一行，例如
/// `7f8c1a000000-7f8c1a021000 r-xp 00000000 08:02 123456 /usr/lib/x86_64-linux-gnu/libc.so.6`。
impl MemoryMapEntry {
    /// 解析一行 `maps`；匿名映射没有文件名，`path` 为空。
    fn parse(line: &str) -> Option<Self> {
        let mut cols = line.split_whitespace();

        let range = cols.next()?;
        let (start, end) = range.split_once('-')?;
        let perms = cols.next()?.to_owned();
        let offset = u64::from_str_radix(cols.next()?, 16).ok()?;
        let device = cols.next()?.to_owned();
        let inode = cols.next()?.parse::<u64>().ok()?;
        let path = cols.collect::<Vec<_>>().join(" ");

        Some(Self {
            start: u64::from_str_radix(start, 16).ok()?,
            end: u64::from_str_radix(end, 16).ok()?,
            perms,
            offset,
            device,
            inode,
            path,
        })
    }
}

impl OpenFileMatch {
    /// 按关键词搜索进程已打开的文件描述符（读取 `/proc/<pid>/fd/*` 符号链接，权限不足自动跳过）。
    pub fn search(query: &str, max_results: usize) -> Vec<Self> {
        let needle = query.trim().to_lowercase();

        if needle.is_empty() || max_results == 0 {
            return Vec::new();
        }

        let Ok(proc_dir) = fs::read_dir("/proc") else {
            return Vec::new();
        };

        let mut matches = Vec::new();

        for entry in proc_dir.flatten() {
            let file_name = entry.file_name();

            let Some(pid_str) = file_name.to_str() else {
                continue;
            };

            let Ok(pid) = pid_str.parse::<i32>() else {
                continue;
            };

            let comm = fs::read_to_string(entry.path().join("comm"))
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|_| pid_str.to_owned());

            let Ok(fd_dir) = fs::read_dir(entry.path().join("fd")) else {
                continue;
            };

            for fd_entry in fd_dir.flatten() {
                let Ok(target_path) = fs::read_link(fd_entry.path()) else {
                    continue;
                };

                let target = target_path.to_string_lossy().into_owned();

                if target.to_lowercase().contains(&needle) || comm.to_lowercase().contains(&needle)
                {
                    matches.push(Self {
                        pid,
                        process_name: comm.clone(),
                        fd: fd_entry.file_name().to_string_lossy().into_owned(),
                        target,
                    });

                    if matches.len() >= max_results {
                        return matches;
                    }
                }
            }
        }

        matches
    }
}

/// 有状态资源采样器：独立维护 CPU、网络、磁盘历史基线，避免与进程扫描锁竞争。
pub struct ResourceSampler {
    prev_cpu_total: Option<CpuJiffies>,
    prev_cpu_cores: Vec<CpuJiffies>,
    prev_net: Option<(u64, u64, Instant)>,
    prev_disk: Option<(u64, u64, Instant)>,

    last_sample_at: Option<Instant>,
    history: VecDeque<ResourcePoint>,
    history_points: usize,
    next_seq: u64,
}

impl Default for ResourceSampler {
    fn default() -> Self {
        Self::new(60)
    }
}

impl ResourceSampler {
    pub fn new(history_points: usize) -> Self {
        Self {
            prev_cpu_total: None,
            prev_cpu_cores: Vec::new(),
            prev_net: None,
            prev_disk: None,
            last_sample_at: None,
            history: VecDeque::with_capacity(MAX_HISTORY_CAPACITY + 2),
            history_points: history_points.clamp(20, MAX_HISTORY_CAPACITY),
            next_seq: 0,
        }
    }

    pub fn set_history_points(&mut self, points: usize) {
        self.history_points = points.clamp(20, MAX_HISTORY_CAPACITY);

        while self.history.len() > self.history_points + 2 {
            self.history.pop_front();
        }
    }

    /// 采集资源快照（若距上次采样不足 50ms 则跳过重复写入伪 0 历史点）。
    pub fn sample_resources(&mut self) -> Option<ResourceSnapshot> {
        let now = Instant::now();

        if let Some(prev) = self.last_sample_at
            && now.duration_since(prev) < Duration::from_millis(50)
        {
            return None;
        }

        self.last_sample_at = Some(now);

        let (cpu_total_percent, cpu_cores_percent) = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| CpuJiffies::parse_proc_stat(&s))
            .map(|(cur_total, cur_cores)| {
                let total_pct = self
                    .prev_cpu_total
                    .map(|prev| cur_total.delta_percent(prev))
                    .unwrap_or(0.0);

                let core_pcts = cur_cores
                    .iter()
                    .enumerate()
                    .map(|(idx, cur)| {
                        self.prev_cpu_cores
                            .get(idx)
                            .map(|prev| cur.delta_percent(*prev))
                            .unwrap_or(0.0)
                    })
                    .collect::<Vec<_>>();

                self.prev_cpu_total = Some(cur_total);
                self.prev_cpu_cores = cur_cores;

                (total_pct, core_pcts)
            })
            .unwrap_or_else(|| (0.0, vec![0.0]));

        let core_count = cpu_cores_percent.len().max(1);

        let (cg_max, cg_curr) = MemoryStats::read_cgroup_limits();

        let memory = fs::read_to_string("/proc/meminfo")
            .map(|s| MemoryStats::from_meminfo(&s, cg_max, cg_curr))
            .unwrap_or_default();

        let (net_rx_total, net_tx_total) = fs::read_to_string("/proc/net/dev")
            .map(|s| ProcIoCounters::parse_net_dev(&s))
            .unwrap_or((0, 0));

        let (net_rx_rate, net_tx_rate) = match self.prev_net {
            Some((prev_rx, prev_tx, prev_at)) => {
                let dt = now.duration_since(prev_at).as_secs_f64();

                if dt > 0.001 {
                    (
                        net_rx_total.saturating_sub(prev_rx) as f64 / dt,
                        net_tx_total.saturating_sub(prev_tx) as f64 / dt,
                    )
                } else {
                    (0.0, 0.0)
                }
            }

            None => (0.0, 0.0),
        };

        self.prev_net = Some((net_rx_total, net_tx_total, now));

        let (disk_read_total, disk_write_total) = fs::read_to_string("/proc/diskstats")
            .map(|s| ProcIoCounters::parse_diskstats(&s))
            .unwrap_or((0, 0));

        let (disk_read_rate, disk_write_rate) = match self.prev_disk {
            Some((prev_r, prev_w, prev_at)) => {
                let dt = now.duration_since(prev_at).as_secs_f64();

                if dt > 0.001 {
                    (
                        disk_read_total.saturating_sub(prev_r) as f64 / dt,
                        disk_write_total.saturating_sub(prev_w) as f64 / dt,
                    )
                } else {
                    (0.0, 0.0)
                }
            }

            None => (0.0, 0.0),
        };

        self.prev_disk = Some((disk_read_total, disk_write_total, now));

        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);

        self.history.push_back(ResourcePoint {
            seq,
            cpu_total: cpu_total_percent,
            cpu_cores: cpu_cores_percent.clone(),
            mem_percent: memory.used_percent(),
            swap_percent: memory.swap_percent(),
            net_rx_bytes_per_sec: net_rx_rate,
            net_tx_bytes_per_sec: net_tx_rate,
            disk_read_bytes_per_sec: disk_read_rate,
            disk_write_bytes_per_sec: disk_write_rate,
        });

        while self.history.len() > self.history_points + 2 {
            self.history.pop_front();
        }

        Some(ResourceSnapshot {
            latest_seq: seq,
            core_count,
            cpu_total_percent,
            cpu_cores_percent,
            memory,
            net_rx_rate,
            net_tx_rate,
            net_rx_total,
            net_tx_total,
            disk_read_rate,
            disk_write_rate,
            disk_read_total,
            disk_write_total,
            history: self.history.clone(),
        })
    }
}

/// 有状态进程采样器：按 `(pid, starttime)` 关联上一轮 CPU ticks 与进程 I/O。
pub struct ProcessSampler {
    prev_proc_ticks: HashMap<ProcessIdentity, (u64, Instant)>,
    prev_proc_io: HashMap<ProcessIdentity, (u64, u64, Instant)>,
    uid_cache: HashMap<u32, String>,
}

impl Default for ProcessSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessSampler {
    pub fn new() -> Self {
        let uid_cache = fs::read_to_string("/etc/passwd")
            .map(|s| ParsedProcStat::parse_passwd(&s))
            .unwrap_or_default();

        Self {
            prev_proc_ticks: HashMap::new(),
            prev_proc_io: HashMap::new(),
            uid_cache,
        }
    }

    /// 采集进程列表（按 `(pid, starttime)` 计算 CPU% 与磁盘读写速率）。
    pub fn sample_processes(
        &mut self,
        divide_by_cpu_count: bool,
        core_count: usize,
    ) -> Vec<ProcessEntry> {
        let now = Instant::now();
        let tck = SystemClock::clk_tck() as f64;
        let page = SystemClock::page_size();
        let divisor = if divide_by_cpu_count {
            core_count.max(1) as f64
        } else {
            1.0
        };

        let Ok(proc_dir) = fs::read_dir("/proc") else {
            return Vec::new();
        };

        let mut next_ticks = HashMap::new();
        let mut next_io = HashMap::new();
        let mut entries = Vec::new();

        for dir_entry in proc_dir.flatten() {
            let fname = dir_entry.file_name();

            let Some(pid_str) = fname.to_str() else {
                continue;
            };

            if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }

            let proc_path = dir_entry.path();

            let Ok(stat_raw) = fs::read_to_string(proc_path.join("stat")) else {
                continue;
            };

            let Some(stat) = ParsedProcStat::parse(&stat_raw) else {
                continue;
            };

            let identity = ProcessIdentity {
                pid: stat.pid,
                starttime_ticks: stat.starttime_ticks,
            };

            let cpu_percent = match self.prev_proc_ticks.get(&identity) {
                Some(&(prev_ticks, prev_at)) => {
                    let dt = now.duration_since(prev_at).as_secs_f64();

                    if dt > 0.001 && tck > 0.0 {
                        let d_ticks = stat.cpu_ticks.saturating_sub(prev_ticks) as f64;
                        let pct = (d_ticks / tck) / dt * 100.0 / divisor;

                        pct.clamp(0.0, 100.0 * core_count.max(1) as f64)
                    } else {
                        0.0
                    }
                }

                None => 0.0,
            };

            next_ticks.insert(identity, (stat.cpu_ticks, now));

            let (resident_bytes, shared_bytes) = fs::read_to_string(proc_path.join("statm"))
                .ok()
                .and_then(|s| ParsedProcStat::parse_statm(&s, page))
                .unwrap_or((stat.rss_pages.saturating_mul(page), 0));

            let memory_bytes = resident_bytes.saturating_sub(shared_bytes);

            let uid = fs::read_to_string(proc_path.join("status"))
                .ok()
                .and_then(|s| ParsedProcStat::parse_uid(&s))
                .unwrap_or(0);

            let user = self
                .uid_cache
                .get(&uid)
                .cloned()
                .unwrap_or_else(|| uid.to_string());

            let cmdline = fs::read(proc_path.join("cmdline"))
                .map(|bytes| {
                    bytes
                        .split(|&b| b == 0)
                        .filter(|s| !s.is_empty())
                        .map(|s| String::from_utf8_lossy(s).into_owned())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();

            let (disk_read_total, disk_write_total, disk_read_rate, disk_write_rate) =
                match fs::read_to_string(proc_path.join("io"))
                    .ok()
                    .and_then(|s| ParsedProcStat::parse_io(&s))
                {
                    Some((r_tot, w_tot)) => {
                        let (r_rate, w_rate) = match self.prev_proc_io.get(&identity) {
                            Some(&(pr, pw, prev_at)) => {
                                let dt = now.duration_since(prev_at).as_secs_f64();

                                if dt > 0.001 {
                                    (
                                        Some(r_tot.saturating_sub(pr) as f64 / dt),
                                        Some(w_tot.saturating_sub(pw) as f64 / dt),
                                    )
                                } else {
                                    (Some(0.0), Some(0.0))
                                }
                            }

                            None => (None, None),
                        };

                        next_io.insert(identity, (r_tot, w_tot, now));

                        (Some(r_tot), Some(w_tot), r_rate, w_rate)
                    }

                    None => (None, None, None, None),
                };

            let started_at_unix = stat.started_at_unix();

            entries.push(ProcessEntry {
                pid: stat.pid,
                ppid: stat.ppid,
                uid,
                user,
                name: stat.comm,
                cmdline,
                state: stat.state,
                starttime_ticks: stat.starttime_ticks,
                cpu_percent,
                virtual_bytes: stat.vsize_bytes,
                resident_bytes,
                shared_bytes,
                memory_bytes,
                disk_read_total,
                disk_write_total,
                disk_read_rate,
                disk_write_rate,
                nice: stat.nice,
                threads: stat.threads,
                cpu_time_ticks: stat.cpu_ticks,
                started_at_unix,
            });
        }

        self.prev_proc_ticks = next_ticks;
        self.prev_proc_io = next_io;

        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_pid_stat_with_spaces_and_parens_in_comm() {
        let sample = "4210 (Web Content ) (1)) S 4100 4210 4100 0 -1 4194304 123 0 0 0 150 45 0 0 20 -5 8 0 987654 1048576 512 18446744073709551615";
        let parsed = ParsedProcStat::parse(sample).expect("valid stat line");

        assert_eq!(parsed.pid, 4210);
        assert_eq!(parsed.comm, "Web Content ) (1)");
        assert_eq!(parsed.state, ProcessState::Sleeping);
        assert_eq!(parsed.ppid, 4100);
        assert_eq!(parsed.cpu_ticks, 195);
        assert_eq!(parsed.nice, -5);
        assert_eq!(parsed.threads, 8);
        assert_eq!(parsed.starttime_ticks, 987654);
        assert_eq!(parsed.vsize_bytes, 1048576);
        assert_eq!(parsed.rss_pages, 512);
    }

    #[test]
    fn computes_cpu_delta_and_handles_zero_or_wraparound() {
        let a = CpuJiffies {
            active: 100,
            total: 400,
        };
        let b = CpuJiffies {
            active: 150,
            total: 600,
        };

        assert!((b.delta_percent(a) - 25.0).abs() < 1e-6);
        assert_eq!(a.delta_percent(a), 0.0);
        assert_eq!(a.delta_percent(b), 0.0);
    }

    #[test]
    fn parses_proc_stat_total_and_cores() {
        let sample = "\
cpu  1000 100 300 8000 100 10 20 0 0 0
cpu0 500 50 150 4000 50 5 10 0 0 0
cpu1 500 50 150 4000 50 5 10 0 0 0
intr 12345
";
        let (total, cores) = CpuJiffies::parse_proc_stat(sample).expect("stat");

        assert_eq!(cores.len(), 2);
        assert_eq!(total.active, 1430);
        assert_eq!(total.total, 9530);
    }

    #[test]
    fn parses_proc_meminfo_and_net_dev_excluding_loopback() {
        let meminfo = "\
MemTotal:       16384000 kB
MemFree:         2000000 kB
MemAvailable:    8192000 kB
Buffers:          500000 kB
Cached:          4000000 kB
SReclaimable:     500000 kB
Shmem:            200000 kB
SwapTotal:       4096000 kB
SwapFree:        3072000 kB
";
        let mem = MemoryStats::from_meminfo(meminfo, Some(8_000_000_000), Some(2_000_000_000));

        assert_eq!(mem.total_bytes, 16_384_000 * 1024);
        assert_eq!(mem.used_bytes, 8_192_000 * 1024);
        assert_eq!(mem.swap_used_bytes, 1_024_000 * 1024);
        assert_eq!(mem.cgroup_limit_bytes, Some(8_000_000_000));

        let netdev = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 9999999   100    0    0    0     0          0         0  9999999   100    0    0    0     0       0          0
  eth0: 1000      10     0    0    0     0          0         0  2500      20     0    0    0     0       0          0
 wlan0: 500       5      0    0    0     0          0         0  300       3      0    0    0     0       0          0
";
        assert_eq!(ProcIoCounters::parse_net_dev(netdev), (1500, 2800));
    }

    #[test]
    fn parses_mounts_unescapes_spaces_and_utf8_and_filters_pseudo_fs() {
        let mounts = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
/dev/sdb1 /media/My\\040Drive exfat rw 0 0
/dev/sdc1 /media/\\346\\226\\207\\344\\273\\266 ext4 rw 0 0
";
        let parsed = ParsedMount::parse_all(mounts);

        assert_eq!(parsed.len(), 4);
        assert!(!parsed[0].is_pseudo);
        assert!(parsed[1].is_pseudo);
        assert_eq!(parsed[2].mount_point, PathBuf::from("/media/My Drive"));
        assert_eq!(parsed[3].mount_point, PathBuf::from("/media/文件"));
    }

    #[test]
    fn diskstats_excludes_dm_md_and_partitions() {
        let raw = "\
 259       0 nvme0n1 10 0 100 0 5 0 200 0 0 0 0
 259       1 nvme0n1p1 10 0 100 0 5 0 200 0 0 0 0
 253       0 dm-0 10 0 100 0 5 0 200 0 0 0 0
   9       0 md0 10 0 100 0 5 0 200 0 0 0 0
";
        assert_eq!(ProcIoCounters::parse_diskstats(raw), (100 * 512, 200 * 512));
    }

    #[test]
    fn parses_self_cgroup_v2_path() {
        assert_eq!(
            MemoryStats::parse_self_cgroup_v2_path("0::/user.slice/user-1000.slice\n").as_deref(),
            Some("user.slice/user-1000.slice")
        );
    }

    #[test]
    fn private_dirty_is_read_from_smaps_rollup() {
        // 与 GNOME 一致：可写内存取 `Private_Dirty` 汇总（kB），不是可写段 Rss 汇总。
        let raw = concat!(
            "55fe783c3000-55fe783c5000 r--p 00000000 00:25 15061906 /usr/bin/head\n",
            "Size:                  8 kB\n",
            "Rss:                   8 kB\n",
            "Pss:                   4 kB\n",
            "Private_Dirty:        96 kB\n",
        );

        assert_eq!(ParsedProcStat::parse_private_dirty(raw), 96 * 1024);

        // 没有该行（老内核缺 smaps_rollup）时为 0，而不是 panic。
        assert_eq!(ParsedProcStat::parse_private_dirty("Rss: 8 kB\n"), 0);
    }

    #[test]
    fn proc_stat_cores_skip_the_aggregate_line() {
        // 首行 `cpu  <jiffies>…` 的第一个字段是 user jiffies，不是核心号；
        // 曾因此给 available 塞进 4500 万的假核心号并分配 5.41 MiB 位图。
        let raw = concat!(
            "cpu  45347134 20455 12345 67890 1234 0 567 0 0 0\n",
            "cpu0 1893000 900 500 2800 40 0 20 0 0 0\n",
            "cpu1 1880000 800 480 2790 39 0 19 0 0 0\n",
        );

        assert_eq!(CpuMask::parse_proc_stat_cores(raw), vec![0, 1]);
    }

    #[test]
    fn possible_cores_rejects_absurd_indices() {
        // `/sys/devices/system/cpu/possible` 的区间语法，以及超出内核上限的垃圾值。
        assert_eq!(CpuMask::parse_core_list("0-3"), Some(vec![0, 1, 2, 3]));
        assert_eq!(CpuMask::parse_core_list("0-1,8-9"), Some(vec![0, 1, 8, 9]));

        let raw = concat!("cpu  45347134\n", "cpu0 1\n", "cpu99999 1\n");
        assert_eq!(CpuMask::parse_proc_stat_cores(raw), vec![0]);

        // `/sys` 与 `/proc/stat` 共用同一上限：超范围区间整体判为不可用，
        // 不展开成百万元素的 Vec，也不截断成半份集合。
        assert_eq!(CpuMask::parse_core_list("0-999999"), None);
        assert_eq!(CpuMask::parse_core_list("0-1,99999-100000"), None);
    }
}
