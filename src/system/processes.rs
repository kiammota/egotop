//! Non-blocking cross-platform process monitoring subsystem.
//!
//! Collects running system processes on a dedicated background thread (Linux `/proc` and macOS
//! `libproc`) and publishes immutable `Arc<ProcessSnapshot>` values behind an `RwLock` so
//! rendering, animations, and input handling never block on OS process enumeration.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const DEFAULT_PROCESS_REFRESH_MS: u64 = 1000;
pub const MIN_PROCESS_REFRESH_MS: u64 = 200;
pub const MAX_PROCESS_REFRESH_MS: u64 = 60_000;
const MIN_CPU_DELTA_SECS: f64 = 0.05;

/// Normalized cross-platform process lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessStatus {
    Running,
    Sleeping,
    Idle,
    Stopped,
    Zombie,
    Dead,
    Unknown,
}

impl ProcessStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Sleeping => "sleeping",
            Self::Idle => "idle",
            Self::Stopped => "stopped",
            Self::Zombie => "zombie",
            Self::Dead => "dead",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_linux_state(ch: char) -> Self {
        match ch {
            'R' => Self::Running,
            'S' | 'D' => Self::Sleeping,
            'I' => Self::Idle,
            'T' | 't' => Self::Stopped,
            'Z' => Self::Zombie,
            'X' | 'x' => Self::Dead,
            _ => Self::Unknown,
        }
    }
}

/// Structured, platform-agnostic information for a single OS process.
/// Unavailable or permission-restricted attributes are represented explicitly as `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    /// CPU utilization percentage (`0.0..=100.0 * cores`). `None` during initial sampling
    /// until two readings separated by a meaningful interval exist.
    pub cpu_percent: Option<f32>,
    /// Resident memory usage in bytes.
    pub memory_bytes: Option<u64>,
    /// Percentage of total physical RAM (`0.0..=100.0`) when both values are available.
    pub memory_percent: Option<f32>,
    /// Process owner username when accessible.
    pub user: Option<String>,
    pub status: ProcessStatus,
    pub threads: Option<u32>,
}

/// Immutable point-in-time snapshot of all accessible system processes.
#[derive(Debug, Clone)]
pub struct ProcessSnapshot {
    /// Monotonically increasing generation counter; Lua consumers can skip re-building tables
    /// when the generation has not changed.
    pub generation: u64,
    /// Milliseconds elapsed since the monitor started.
    pub sampled_at_ms: u64,
    /// True once at least two samples have been collected so CPU deltas are meaningful.
    pub cpu_ready: bool,
    pub processes: Vec<ProcessInfo>,
}

impl Default for ProcessSnapshot {
    fn default() -> Self {
        Self {
            generation: 0,
            sampled_at_ms: 0,
            cpu_ready: false,
            processes: Vec::new(),
        }
    }
}

/// Stateful per-sample collector that computes CPU deltas between consecutive refreshes.
pub struct ProcessCollector {
    started_at: Instant,
    last_sample: Option<Instant>,
    prev_cpu_time_secs: HashMap<u32, f64>,
    uid_cache: HashMap<u32, String>,
    total_memory_bytes: Option<u64>,
    generation: u64,
}

impl ProcessCollector {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            last_sample: None,
            prev_cpu_time_secs: HashMap::new(),
            uid_cache: HashMap::new(),
            total_memory_bytes: detect_total_memory_bytes(),
            generation: 0,
        }
    }

    /// Collects a fresh `ProcessSnapshot`. First sample yields `cpu_percent = None` for every
    /// process (`cpu_ready = false`) so initial readings never report misleading CPU percentages.
    pub fn collect(&mut self) -> ProcessSnapshot {
        let now = Instant::now();
        let elapsed_secs = self
            .last_sample
            .map(|prev| now.duration_since(prev).as_secs_f64());
        let cpu_ready = elapsed_secs.is_some_and(|dt| dt >= MIN_CPU_DELTA_SECS);

        let raw = collect_platform_raw_processes(&mut self.uid_cache);
        let mut next_cpu_map = HashMap::with_capacity(raw.len());
        let mut processes = Vec::with_capacity(raw.len());

        for entry in raw {
            let cpu_percent = match (cpu_ready, elapsed_secs, entry.cpu_time_secs) {
                (true, Some(dt), Some(cur_secs)) if dt >= MIN_CPU_DELTA_SECS => {
                    self.prev_cpu_time_secs.get(&entry.pid).map(|&prev_secs| {
                        let delta = (cur_secs - prev_secs).max(0.0);
                        ((delta / dt) * 100.0) as f32
                    })
                }
                _ => None,
            };

            if let Some(cur_secs) = entry.cpu_time_secs {
                next_cpu_map.insert(entry.pid, cur_secs);
            }

            let memory_percent = match (entry.memory_bytes, self.total_memory_bytes) {
                (Some(mem), Some(total)) if total > 0 => {
                    Some(((mem as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
                }
                _ => None,
            };

            processes.push(ProcessInfo {
                pid: entry.pid,
                ppid: entry.ppid,
                name: entry.name,
                exe: entry.exe,
                cpu_percent,
                memory_bytes: entry.memory_bytes,
                memory_percent,
                user: entry.user,
                status: entry.status,
                threads: entry.threads,
            });
        }

        self.prev_cpu_time_secs = next_cpu_map;
        self.last_sample = Some(now);
        self.generation = self.generation.saturating_add(1);

        ProcessSnapshot {
            generation: self.generation,
            sampled_at_ms: now.duration_since(self.started_at).as_millis() as u64,
            cpu_ready,
            processes,
        }
    }
}

impl Default for ProcessCollector {
    fn default() -> Self {
        Self::new()
    }
}

/// Thread-safe, non-blocking background process monitor.
pub struct ProcessMonitor {
    latest: Arc<RwLock<Arc<ProcessSnapshot>>>,
    refresh_interval_ms: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ProcessMonitor {
    /// Spawns a background thread that refreshes process snapshots periodically without
    /// ever blocking the UI or input loop.
    pub fn spawn(initial_refresh_ms: u64) -> Self {
        let clamped = initial_refresh_ms.clamp(MIN_PROCESS_REFRESH_MS, MAX_PROCESS_REFRESH_MS);
        let latest = Arc::new(RwLock::new(Arc::new(ProcessSnapshot::default())));
        let refresh_interval_ms = Arc::new(AtomicU64::new(clamped));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let latest_bg = Arc::clone(&latest);
        let interval_bg = Arc::clone(&refresh_interval_ms);
        let stop_bg = Arc::clone(&stop_flag);

        let worker = thread::Builder::new()
            .name("egotop-proc-mon".to_string())
            .spawn(move || {
                let mut collector = ProcessCollector::new();
                // Perform initial baseline sample immediately so process list is populated fast
                // (with cpu_percent = None until the second sample).
                let first = Arc::new(collector.collect());
                if let Ok(mut guard) = latest_bg.write() {
                    *guard = first;
                }

                while !stop_bg.load(Ordering::Relaxed) {
                    let target_ms = interval_bg
                        .load(Ordering::Relaxed)
                        .clamp(MIN_PROCESS_REFRESH_MS, MAX_PROCESS_REFRESH_MS);
                    let mut slept = 0u64;
                    while slept < target_ms && !stop_bg.load(Ordering::Relaxed) {
                        let chunk = (target_ms - slept).min(50);
                        thread::sleep(Duration::from_millis(chunk));
                        slept += chunk;
                        // React quickly if refresh interval was lowered dynamically.
                        let updated = interval_bg.load(Ordering::Relaxed);
                        if updated < target_ms && slept >= updated {
                            break;
                        }
                    }
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let snap = Arc::new(collector.collect());
                    if let Ok(mut guard) = latest_bg.write() {
                        *guard = snap;
                    }
                }
            })
            .ok();

        Self {
            latest,
            refresh_interval_ms,
            stop_flag,
            worker,
        }
    }

    /// Creates a non-threaded monitor seeded with a fixed snapshot (for deterministic testing).
    pub fn with_snapshot(snapshot: ProcessSnapshot) -> Self {
        Self {
            latest: Arc::new(RwLock::new(Arc::new(snapshot))),
            refresh_interval_ms: Arc::new(AtomicU64::new(DEFAULT_PROCESS_REFRESH_MS)),
            stop_flag: Arc::new(AtomicBool::new(true)),
            worker: None,
        }
    }

    /// Returns the latest published immutable snapshot without blocking on I/O.
    pub fn snapshot(&self) -> Arc<ProcessSnapshot> {
        self.latest
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(ProcessSnapshot::default()))
    }

    /// Replaces the latest snapshot atomically (used by tests and manual refresh hooks).
    pub fn publish_snapshot(&self, snapshot: ProcessSnapshot) {
        if let Ok(mut guard) = self.latest.write() {
            *guard = Arc::new(snapshot);
        }
    }

    /// Updates the background refresh interval in milliseconds (clamped to `[200, 60000]`).
    pub fn set_refresh_interval_ms(&self, ms: u64) {
        let clamped = ms.clamp(MIN_PROCESS_REFRESH_MS, MAX_PROCESS_REFRESH_MS);
        self.refresh_interval_ms.store(clamped, Ordering::Relaxed);
    }

    pub fn refresh_interval_ms(&self) -> u64 {
        self.refresh_interval_ms.load(Ordering::Relaxed)
    }

    /// Stops the background thread cleanly.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ProcessMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

static GLOBAL_MONITOR: OnceLock<ProcessMonitor> = OnceLock::new();

/// Returns the shared background `ProcessMonitor`, starting it lazily on first use.
pub fn global_process_monitor() -> &'static ProcessMonitor {
    GLOBAL_MONITOR.get_or_init(|| ProcessMonitor::spawn(DEFAULT_PROCESS_REFRESH_MS))
}

/// Ensures the global background process monitor is started with the requested interval.
pub fn ensure_global_process_monitor(refresh_ms: u64) {
    let mon = global_process_monitor();
    if refresh_ms < mon.refresh_interval_ms() {
        mon.set_refresh_interval_ms(refresh_ms);
    }
}

// ── Internal raw process representation ────────────────────────────────────────

struct RawProcessEntry {
    pid: u32,
    ppid: Option<u32>,
    name: String,
    exe: Option<String>,
    cpu_time_secs: Option<f64>,
    memory_bytes: Option<u64>,
    user: Option<String>,
    status: ProcessStatus,
    threads: Option<u32>,
}

fn resolve_uid_username(uid: u32, cache: &mut HashMap<u32, String>) -> Option<String> {
    if let Some(cached) = cache.get(&uid) {
        return Some(cached.clone());
    }
    let name = unsafe {
        let pwd = libc::getpwuid(uid as libc::uid_t);
        if pwd.is_null() || (*pwd).pw_name.is_null() {
            None
        } else {
            std::ffi::CStr::from_ptr((*pwd).pw_name)
                .to_str()
                .ok()
                .map(str::to_string)
        }
    }?;
    cache.insert(uid, name.clone());
    Some(name)
}

fn detect_total_memory_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if pages > 0 && page_size > 0 {
            return Some((pages as u64).saturating_mul(page_size as u64));
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let cname = std::ffi::CString::new("hw.memsize").ok()?;
        let mut val: u64 = 0;
        let mut size = std::mem::size_of::<u64>();
        let rc = unsafe {
            libc::sysctlbyname(
                cname.as_ptr(),
                (&mut val as *mut u64) as *mut libc::c_void,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0 && val > 0).then_some(val)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

// ── Linux /proc/<pid> Native Collector ─────────────────────────────────────────

#[cfg(target_os = "linux")]
fn collect_platform_raw_processes(uid_cache: &mut HashMap<u32, String>) -> Vec<RawProcessEntry> {
    use std::fs;
    use std::path::Path;

    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
    let clk_tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;

    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(256);
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(pid_str) = file_name.to_str() else {
            continue;
        };
        if pid_str.is_empty() || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };

        let proc_dir = entry.path();
        let Ok(stat_raw) = fs::read_to_string(proc_dir.join("stat")) else {
            // Process disappeared or permission denied — skip gracefully.
            continue;
        };

        let Some(parsed) = parse_linux_proc_stat(&stat_raw) else {
            continue;
        };

        let exe = fs::read_link(proc_dir.join("exe"))
            .ok()
            .map(|p| p.to_string_lossy().to_string());

        let uid = read_linux_proc_uid(&proc_dir);
        let user = uid.and_then(|u| resolve_uid_username(u, uid_cache));

        let cpu_time_secs = Some((parsed.utime.saturating_add(parsed.stime)) as f64 / clk_tck);
        let memory_bytes = parsed
            .rss_pages
            .map(|pages| pages.saturating_mul(page_size));

        out.push(RawProcessEntry {
            pid,
            ppid: parsed.ppid,
            name: parsed.name,
            exe,
            cpu_time_secs,
            memory_bytes,
            user,
            status: parsed.status,
            threads: parsed.threads,
        });
    }

    fn read_linux_proc_uid(proc_dir: &Path) -> Option<u32> {
        let status = fs::read_to_string(proc_dir.join("status")).ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                return rest.split_whitespace().next()?.parse::<u32>().ok();
            }
        }
        None
    }

    out
}

#[cfg(target_os = "linux")]
struct LinuxStatFields {
    name: String,
    status: ProcessStatus,
    ppid: Option<u32>,
    utime: u64,
    stime: u64,
    threads: Option<u32>,
    rss_pages: Option<u64>,
}

/// Parses `/proc/<pid>/stat` safely even when the process `comm` name contains spaces or `)`.
#[cfg(target_os = "linux")]
fn parse_linux_proc_stat(raw: &str) -> Option<LinuxStatFields> {
    let lparen = raw.find('(')?;
    let rparen = raw.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let name = raw[lparen + 1..rparen].to_string();
    let rest = raw.get(rparen + 2..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After `comm`:
    // 0: state, 1: ppid, 11: utime, 12: stime, 17: num_threads, 21: rss
    if fields.len() < 22 {
        return None;
    }
    let state_ch = fields[0].chars().next().unwrap_or('?');
    let ppid = fields[1].parse::<u32>().ok();
    let utime = fields[11].parse::<u64>().unwrap_or(0);
    let stime = fields[12].parse::<u64>().unwrap_or(0);
    let threads = fields[17].parse::<u32>().ok();
    let rss_pages = fields[21].parse::<i64>().ok().map(|v| v.max(0) as u64);

    Some(LinuxStatFields {
        name,
        status: ProcessStatus::from_linux_state(state_ch),
        ppid,
        utime,
        stime,
        threads,
        rss_pages,
    })
}

// ── macOS libproc Native Collector ─────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn collect_platform_raw_processes(uid_cache: &mut HashMap<u32, String>) -> Vec<RawProcessEntry> {
    use std::ffi::CStr;
    use std::mem;

    const PROC_PIDTASKALLINFO: libc::c_int = 2;
    const MAXCOMLEN: usize = 16;
    const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ProcBsdInfo {
        pbi_flags: u32,
        pbi_status: u32,
        pbi_xstatus: u32,
        pbi_pid: u32,
        pbi_ppid: u32,
        pbi_uid: libc::uid_t,
        pbi_gid: libc::gid_t,
        pbi_ruid: libc::uid_t,
        pbi_rgid: libc::gid_t,
        pbi_svuid: libc::uid_t,
        pbi_svgid: libc::gid_t,
        rfu_1: u32,
        pbi_comm: [libc::c_char; MAXCOMLEN],
        pbi_name: [libc::c_char; 2 * MAXCOMLEN],
        pbi_nfiles: u32,
        pbi_pgid: u32,
        pbi_pjobc: u32,
        e_tdev: u32,
        e_tpgid: u32,
        pbi_nice: i32,
        pbi_start_tvsec: u64,
        pbi_start_tvusec: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ProcTaskInfo {
        pti_virtual_size: u64,
        pti_resident_size: u64,
        pti_total_user: u64,
        pti_total_system: u64,
        pti_threads_user: u64,
        pti_threads_system: u64,
        pti_policy: i32,
        pti_faults: i32,
        pti_pageins: i32,
        pti_cow_faults: i32,
        pti_messages_sent: i32,
        pti_messages_received: i32,
        pti_syscalls_mach: i32,
        pti_syscalls_unix: i32,
        pti_csw: i32,
        pti_threadnum: i32,
        pti_numrunning: i32,
        pti_priority: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ProcTaskAllInfo {
        pbsd: ProcBsdInfo,
        ptinfo: ProcTaskInfo,
    }

    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
        fn proc_pidinfo(
            pid: libc::c_int,
            flavor: libc::c_int,
            arg: u64,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
        fn proc_pidpath(
            pid: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: u32,
        ) -> libc::c_int;
    }

    let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0i32; (count as usize).saturating_add(64)];
    let bytes_len = (pids.len() * mem::size_of::<i32>()) as libc::c_int;
    let filled = unsafe { proc_listallpids(pids.as_mut_ptr() as *mut libc::c_void, bytes_len) };
    if filled <= 0 {
        return Vec::new();
    }
    let n = (filled as usize).min(pids.len());
    let mut out = Vec::with_capacity(n);
    let mut path_buf = vec![0u8; PROC_PIDPATHINFO_MAXSIZE];

    for &pid in &pids[..n] {
        if pid <= 0 {
            continue;
        }
        let mut info: ProcTaskAllInfo = unsafe { mem::zeroed() };
        let rc = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDTASKALLINFO,
                0,
                (&mut info as *mut ProcTaskAllInfo) as *mut libc::c_void,
                mem::size_of::<ProcTaskAllInfo>() as libc::c_int,
            )
        };
        if rc <= 0 {
            continue;
        }

        let name = unsafe { CStr::from_ptr(info.pbsd.pbi_name.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_string();
        let name = if name.is_empty() {
            unsafe { CStr::from_ptr(info.pbsd.pbi_comm.as_ptr()) }
                .to_string_lossy()
                .trim()
                .to_string()
        } else {
            name
        };
        if name.is_empty() {
            continue;
        }

        let path_len = unsafe {
            proc_pidpath(
                pid,
                path_buf.as_mut_ptr() as *mut libc::c_void,
                path_buf.len() as u32,
            )
        };
        let exe = if path_len > 0 {
            let slice = &path_buf[..(path_len as usize).min(path_buf.len())];
            Some(String::from_utf8_lossy(slice).to_string())
        } else {
            None
        };

        let status = match info.pbsd.pbi_status {
            1 => ProcessStatus::Idle,
            2 => ProcessStatus::Running,
            3 => ProcessStatus::Sleeping,
            4 => ProcessStatus::Stopped,
            5 => ProcessStatus::Zombie,
            _ => ProcessStatus::Unknown,
        };

        let total_ns = info
            .ptinfo
            .pti_total_user
            .saturating_add(info.ptinfo.pti_total_system);
        let cpu_time_secs = Some(total_ns as f64 / 1_000_000_000.0);
        let user = resolve_uid_username(info.pbsd.pbi_uid, uid_cache);

        out.push(RawProcessEntry {
            pid: pid as u32,
            ppid: Some(info.pbsd.pbi_ppid),
            name,
            exe,
            cpu_time_secs,
            memory_bytes: Some(info.ptinfo.pti_resident_size),
            user,
            status,
            threads: (info.ptinfo.pti_threadnum >= 0).then_some(info.ptinfo.pti_threadnum as u32),
        });
    }

    out
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn collect_platform_raw_processes(_uid_cache: &mut HashMap<u32, String>) -> Vec<RawProcessEntry> {
    Vec::new()
}
