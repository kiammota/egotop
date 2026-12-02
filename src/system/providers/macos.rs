//! Native macOS `SystemProvider` implementation using Mach kernel APIs, BSD `sysctl`,
//! `statvfs`, and `getifaddrs` (`AF_LINK` + `AF_INET`).
//!
//! Supports both Apple Silicon (ARM64) and Intel (x86_64) Macs without artificial `/proc`
//! emulation or mandatory external tools. Metrics that require private Apple SMC/IOKit
//! entitlements (such as CPU die temperature or fan RPM on Apple Silicon) report explicit
//! `MetricValue::PermissionRequired` or `MetricValue::Unsupported` rather than fake zeros.

use crate::system::contract::{
    BatteryInfo, CpuTopology, CpuVendor, DiskIoStats, MetricValue, SensorSnapshot, SystemProvider,
    current_cpu_architecture, hz_to_ghz,
};
use crate::system::hardware::{
    CpuSnapshot, DiskInfo, GpuInfo, HardwareInfo, MemorySnapshot, RawCpuTicks,
};
use crate::system::os::{DisplayInfo, OsInfo};
use crate::system::session::SessionInfo;
use crate::system::uptime::ActivityInfo;
use crate::system::{NetworkInterfaceInfo, NetworkSnapshot};
use chrono::{DateTime, Local};
use std::collections::BTreeMap;
use std::env;
use std::ffi::{CStr, CString};
use std::mem::{self, MaybeUninit};
use std::process::Command;
use std::ptr;
use std::time::Instant;

// ── Minimal Mach FFI bindings (zero extra crates required) ─────────────────────

type KernReturn = libc::c_int;
type MachPort = libc::c_uint;
type NaturalT = libc::c_uint;
type IntegerT = libc::c_int;

const KERN_SUCCESS: KernReturn = 0;
const PROCESSOR_CPU_LOAD_INFO: libc::c_int = 2;
const CPU_STATE_USER: usize = 0;
const CPU_STATE_SYSTEM: usize = 1;
const CPU_STATE_IDLE: usize = 2;
const CPU_STATE_NICE: usize = 3;
const CPU_STATE_MAX: usize = 4;

const HOST_VM_INFO64: libc::c_int = 4;
const HOST_VM_INFO64_COUNT: NaturalT =
    (mem::size_of::<VmStatistics64>() / mem::size_of::<IntegerT>()) as NaturalT;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct VmStatistics64 {
    free_count: NaturalT,
    active_count: NaturalT,
    inactive_count: NaturalT,
    wire_count: NaturalT,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: NaturalT,
    speculative_count: NaturalT,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: NaturalT,
    throttled_count: NaturalT,
    external_page_count: NaturalT,
    internal_page_count: NaturalT,
    total_uncompressed_pages_in_compressor: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XswUsage {
    xsu_total: u64,
    xsu_avail: u64,
    xsu_used: u64,
    xsu_pagesize: u32,
    xsu_encrypted: bool,
}

unsafe extern "C" {
    fn mach_host_self() -> MachPort;
    static mach_task_self_: MachPort;
    fn host_processor_info(
        host: MachPort,
        flavor: libc::c_int,
        out_processor_count: *mut NaturalT,
        out_processor_info: *mut *mut IntegerT,
        out_processor_info_cnt: *mut NaturalT,
    ) -> KernReturn;
    fn vm_deallocate(target_task: MachPort, address: usize, size: usize) -> KernReturn;
    fn host_statistics64(
        host_priv: MachPort,
        flavor: libc::c_int,
        host_info_out: *mut IntegerT,
        host_info_cnt: *mut NaturalT,
    ) -> KernReturn;
}

pub struct MacOsProvider {
    static_cpu_model: Option<String>,
    static_topology: CpuTopology,
    static_gpus: Vec<GpuInfo>,
    prev_cpu_total: Option<RawCpuTicks>,
    prev_cpu_cores: Vec<RawCpuTicks>,
    prev_net: Option<(Instant, BTreeMap<String, (u64, u64)>)>,
    last_battery_poll: Option<(Instant, Option<BatteryInfo>)>,
}

impl MacOsProvider {
    pub fn new() -> Self {
        let static_cpu_model =
            sysctl_string("machdep.cpu.brand_string").or_else(|| sysctl_string("hw.model"));
        let static_topology = read_macos_cpu_topology(static_cpu_model.as_deref());
        let static_gpus = detect_macos_gpus(static_cpu_model.as_deref(), &static_topology);
        let (prev_cpu_total, prev_cpu_cores) = read_mach_cpu_ticks();
        let initial_net = read_macos_net_bytes();

        Self {
            static_cpu_model,
            static_topology,
            static_gpus,
            prev_cpu_total,
            prev_cpu_cores,
            prev_net: Some((Instant::now(), initial_net)),
            last_battery_poll: None,
        }
    }

    fn collect_battery_cached(&mut self) -> Option<BatteryInfo> {
        let now = Instant::now();
        if let Some((last, ref cached)) = self.last_battery_poll
            && now.duration_since(last).as_secs() < 15
        {
            return cached.clone();
        }
        let fresh = read_macos_battery();
        self.last_battery_poll = Some((now, fresh.clone()));
        fresh
    }
}

impl Default for MacOsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProvider for MacOsProvider {
    fn platform_id(&self) -> &'static str {
        "macos"
    }

    fn collect_static_os(&self) -> OsInfo {
        let product_name =
            run_cmd_trimmed("sw_vers", &["-productName"]).unwrap_or_else(|| "macOS".to_string());
        let product_ver = run_cmd_trimmed("sw_vers", &["-productVersion"]);
        let distro_name = match product_ver {
            Some(v) => Some(format!("{product_name} {v}")),
            None => Some(product_name),
        };
        let kernel = sysctl_string("kern.osrelease").map(|v| format!("Darwin {v}"));
        let hostname = sysctl_string("kern.hostname").or_else(|| env::var("HOSTNAME").ok());
        let host_model = sysctl_string("hw.model");
        let username = env::var("USER").ok();
        let shell = env::var("SHELL")
            .ok()
            .and_then(|p| p.rsplit('/').next().map(str::to_string));
        let terminal = env::var("TERM_PROGRAM").or_else(|_| env::var("TERM")).ok();
        let locale = env::var("LANG").or_else(|_| env::var("LC_ALL")).ok();

        OsInfo {
            distro_name,
            distro_id: Some("macos".to_string()),
            kernel,
            arch: Some(current_cpu_architecture().as_str().to_string()),
            hostname,
            host_model,
            username,
            shell,
            terminal,
            terminal_font: None,
            packages: Vec::new(),
            locale,
            gtk_theme: None,
            icons: None,
            ui_font: None,
            cursor_theme: None,
            displays: Vec::<DisplayInfo>::new(),
        }
    }

    fn collect_hardware(&mut self) -> HardwareInfo {
        let (cur_total, cur_cores) = read_mach_cpu_ticks();
        let usage_percent = match (cur_total, self.prev_cpu_total) {
            (Some(c), Some(p)) => c.usage_since(p),
            _ => None,
        };
        let mut per_core_percent = Vec::with_capacity(cur_cores.len());
        for (idx, c) in cur_cores.iter().enumerate() {
            let pct = self
                .prev_cpu_cores
                .get(idx)
                .and_then(|p| c.usage_since(*p))
                .unwrap_or(0.0);
            per_core_percent.push(pct);
        }
        self.prev_cpu_total = cur_total;
        self.prev_cpu_cores = cur_cores;

        let freq_ghz = sysctl_u64("hw.cpufrequency")
            .or_else(|| sysctl_u64("hw.cpufrequency_max"))
            .filter(|&hz| hz > 0)
            .map(|hz| hz_to_ghz(hz as f64));
        let freq_status = match freq_ghz {
            Some(v) => MetricValue::Available(v),
            None => MetricValue::Unsupported,
        };

        // Direct CPU die temperature & fan RPM on macOS require private Apple SMC / IOHID APIs
        // or elevated privileges; report PermissionRequired honestly instead of fabricating 0°C.
        let temp_status = MetricValue::PermissionRequired(
            "Apple SMC/IOHID thermal sensors require private IOKit entitlements or elevated privileges".into(),
        );

        let cpu = CpuSnapshot {
            model: self.static_cpu_model.clone(),
            cores: self.static_topology.logical_cores,
            freq_ghz,
            usage_percent,
            per_core_percent,
            temp_celsius: None,
            power_watts: None,
            topology: self.static_topology.clone(),
            usage_status: MetricValue::from_option(
                usage_percent,
                MetricValue::TemporarilyUnavailable,
            ),
            temp_status: temp_status.clone(),
            freq_status,
        };

        let memory = read_macos_memory();
        let disks = read_macos_disks();
        let battery = self.collect_battery_cached();

        HardwareInfo {
            cpu,
            memory,
            disks,
            gpus: self.static_gpus.clone(),
            sensors: SensorSnapshot {
                cpu_temp: temp_status,
                thermals: Vec::new(),
                fans: Vec::new(),
                battery,
            },
            disk_io: MetricValue::Unsupported,
        }
    }

    fn collect_session(&self, terminal_cols: u16, terminal_rows: u16) -> SessionInfo {
        SessionInfo {
            desktop_env: Some("Aqua".to_string()),
            window_manager: Some("Quartz Compositor".to_string()),
            session_type: Some("Cocoa".to_string()),
            display: env::var("TERM_PROGRAM").ok(),
            terminal_cols,
            terminal_rows,
            is_hyprland: false,
        }
    }

    fn collect_activity(&self) -> ActivityInfo {
        let boot_time = read_macos_boottime();
        let uptime_secs = boot_time.map(|bt| {
            let secs = Local::now().signed_duration_since(bt).num_seconds();
            secs.max(0) as u64
        });

        let mut loads = [0.0f64; 3];
        let (load_1m, load_5m, load_15m) =
            if unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) } == 3 {
                (
                    Some(loads[0] as f32),
                    Some(loads[1] as f32),
                    Some(loads[2] as f32),
                )
            } else {
                (None, None, None)
            };

        ActivityInfo {
            uptime_secs,
            boot_time,
            load_1m,
            load_5m,
            load_15m,
            process_count: None,
            thread_count: None,
            runnable_threads: None,
        }
    }

    fn collect_network(&mut self) -> NetworkSnapshot {
        let now = Instant::now();
        let raw = read_macos_net_bytes();
        let elapsed_secs = self
            .prev_net
            .as_ref()
            .map(|(t, _)| now.duration_since(*t).as_secs_f64().max(0.05))
            .unwrap_or(1.0);

        let ipv4_map = read_macos_ipv4s();
        let mut interfaces = Vec::new();
        let mut total_rx_bytes = 0u64;
        let mut total_tx_bytes = 0u64;
        let mut total_rx_bps = 0u64;
        let mut total_tx_bps = 0u64;

        for (name, (rx, tx)) in &raw {
            if name.starts_with("lo") {
                continue;
            }
            let (prev_rx, prev_tx) = self
                .prev_net
                .as_ref()
                .and_then(|(_, prev)| prev.get(name).copied())
                .unwrap_or((*rx, *tx));
            let rx_bps = ((rx.saturating_sub(prev_rx) as f64) / elapsed_secs) as u64;
            let tx_bps = ((tx.saturating_sub(prev_tx) as f64) / elapsed_secs) as u64;

            total_rx_bytes = total_rx_bytes.saturating_add(*rx);
            total_tx_bytes = total_tx_bytes.saturating_add(*tx);
            total_rx_bps = total_rx_bps.saturating_add(rx_bps);
            total_tx_bps = total_tx_bps.saturating_add(tx_bps);

            interfaces.push(NetworkInterfaceInfo {
                name: name.clone(),
                ipv4: ipv4_map.get(name).cloned(),
                rx_bytes: *rx,
                tx_bytes: *tx,
                rx_bytes_per_sec: rx_bps,
                tx_bytes_per_sec: tx_bps,
            });
        }

        self.prev_net = Some((now, raw));
        NetworkSnapshot {
            interfaces,
            total_rx_bytes,
            total_tx_bytes,
            total_rx_bps,
            total_tx_bps,
        }
    }
}

// ── Native sysctl / Mach / BSD Helpers ─────────────────────────────────────────

fn sysctl_string(name: &str) -> Option<String> {
    let cname = CString::new(name).ok()?;
    let mut size: libc::size_t = 0;
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            ptr::null_mut(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }
    let mut buf = vec![0u8; size];
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    while buf.last() == Some(&0) {
        buf.pop();
    }
    let s = String::from_utf8_lossy(&buf).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn sysctl_u64(name: &str) -> Option<u64> {
    let cname = CString::new(name).ok()?;
    let mut val: u64 = 0;
    let mut size = mem::size_of::<u64>();
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&mut val as *mut u64) as *mut libc::c_void,
            &mut size,
            ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Some(val);
    }
    let mut val32: u32 = 0;
    let mut size32 = mem::size_of::<u32>();
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&mut val32 as *mut u32) as *mut libc::c_void,
            &mut size32,
            ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Some(val32 as u64);
    }
    None
}

fn read_macos_cpu_topology(model: Option<&str>) -> CpuTopology {
    let logical_cores = sysctl_u64("hw.ncpu").unwrap_or(1) as usize;
    let physical_cores = sysctl_u64("hw.physicalcpu").map(|v| v as usize);
    let performance_cores = sysctl_u64("hw.perflevel0.physicalcpu").map(|v| v as usize);
    let efficiency_cores = sysctl_u64("hw.perflevel1.physicalcpu").map(|v| v as usize);
    let arch = current_cpu_architecture();
    let vendor = model
        .map(CpuVendor::detect_from_brand)
        .filter(|v| *v != CpuVendor::Unknown)
        .unwrap_or_else(|| {
            if matches!(arch, crate::system::contract::CpuArchitecture::Arm64) {
                CpuVendor::Apple
            } else {
                CpuVendor::Intel
            }
        });

    CpuTopology {
        architecture: arch,
        vendor,
        physical_cores,
        logical_cores,
        performance_cores,
        efficiency_cores,
    }
}

fn read_mach_cpu_ticks() -> (Option<RawCpuTicks>, Vec<RawCpuTicks>) {
    let mut cpu_count: NaturalT = 0;
    let mut info_ptr: *mut IntegerT = ptr::null_mut();
    let mut info_cnt: NaturalT = 0;

    let kr = unsafe {
        host_processor_info(
            mach_host_self(),
            PROCESSOR_CPU_LOAD_INFO,
            &mut cpu_count,
            &mut info_ptr,
            &mut info_cnt,
        )
    };
    if kr != KERN_SUCCESS || info_ptr.is_null() || cpu_count == 0 {
        return (None, Vec::new());
    }

    let n = cpu_count as usize;
    let slice = unsafe { std::slice::from_raw_parts(info_ptr, info_cnt as usize) };
    let mut per_core = Vec::with_capacity(n);
    let mut tot_active = 0u64;
    let mut tot_total = 0u64;

    for i in 0..n {
        let base = i * CPU_STATE_MAX;
        if base + CPU_STATE_MAX > slice.len() {
            break;
        }
        let user = slice[base + CPU_STATE_USER].max(0) as u64;
        let system = slice[base + CPU_STATE_SYSTEM].max(0) as u64;
        let idle = slice[base + CPU_STATE_IDLE].max(0) as u64;
        let nice = slice[base + CPU_STATE_NICE].max(0) as u64;
        let active = user.saturating_add(system).saturating_add(nice);
        let total = active.saturating_add(idle);
        tot_active = tot_active.saturating_add(active);
        tot_total = tot_total.saturating_add(total);
        per_core.push(RawCpuTicks { active, total });
    }

    unsafe {
        let byte_len = (info_cnt as usize) * mem::size_of::<IntegerT>();
        let _ = vm_deallocate(mach_task_self_, info_ptr as usize, byte_len);
    }

    (
        Some(RawCpuTicks {
            active: tot_active,
            total: tot_total,
        }),
        per_core,
    )
}

fn read_macos_memory() -> MemorySnapshot {
    let total_bytes = sysctl_u64("hw.memsize");
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;

    let mut vm_stat = VmStatistics64::default();
    let mut count = HOST_VM_INFO64_COUNT;
    let kr = unsafe {
        host_statistics64(
            mach_host_self(),
            HOST_VM_INFO64,
            (&mut vm_stat as *mut VmStatistics64) as *mut IntegerT,
            &mut count,
        )
    };

    let (used_bytes, available_bytes, compressed_bytes) = if kr == KERN_SUCCESS {
        let active = (vm_stat.active_count as u64).saturating_mul(page_size);
        let wired = (vm_stat.wire_count as u64).saturating_mul(page_size);
        let compressed = (vm_stat.compressor_page_count as u64).saturating_mul(page_size);
        let used = active.saturating_add(wired).saturating_add(compressed);
        let avail = total_bytes.map(|t| t.saturating_sub(used));
        (Some(used), avail, Some(compressed))
    } else {
        (None, None, None)
    };

    let (swap_total_bytes, swap_used_bytes) = read_macos_swap();

    MemorySnapshot {
        total_bytes,
        used_bytes,
        available_bytes,
        swap_total_bytes,
        swap_used_bytes,
        compressed_bytes,
        pressure_status: MetricValue::Unsupported,
    }
}

fn read_macos_swap() -> (Option<u64>, Option<u64>) {
    let Ok(cname) = CString::new("vm.swapusage") else {
        return (None, None);
    };
    let mut swap = XswUsage::default();
    let mut size = mem::size_of::<XswUsage>();
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&mut swap as *mut XswUsage) as *mut libc::c_void,
            &mut size,
            ptr::null_mut(),
            0,
        )
    } == 0
    {
        (Some(swap.xsu_total), Some(swap.xsu_used))
    } else {
        (None, None)
    }
}

fn read_macos_boottime() -> Option<DateTime<Local>> {
    let cname = CString::new("kern.boottime").ok()?;
    let mut tv = MaybeUninit::<libc::timeval>::zeroed();
    let mut size = mem::size_of::<libc::timeval>();
    if unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            tv.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let tv = unsafe { tv.assume_init() };
    DateTime::from_timestamp(tv.tv_sec as i64, 0).map(|dt| dt.with_timezone(&Local))
}

fn read_macos_disks() -> Vec<DiskInfo> {
    let mut out = Vec::new();
    for mount in ["/", "/System/Volumes/Data"] {
        let Ok(cmount) = CString::new(mount) else {
            continue;
        };
        let mut stat = MaybeUninit::<libc::statvfs>::zeroed();
        if unsafe { libc::statvfs(cmount.as_ptr(), stat.as_mut_ptr()) } == 0 {
            let s = unsafe { stat.assume_init() };
            let block = s.f_frsize.max(1) as u64;
            let total = (s.f_blocks as u64).saturating_mul(block);
            let avail = (s.f_bavail as u64).saturating_mul(block);
            let used = total.saturating_sub((s.f_bfree as u64).saturating_mul(block));
            if total > 0 {
                out.push(DiskInfo {
                    mount_point: mount.to_string(),
                    fs_type: "apfs".to_string(),
                    total_bytes: total,
                    used_bytes: used,
                    available_bytes: avail,
                });
                break; // On macOS APFS, / and /System/Volumes/Data share the same container
            }
        }
    }
    out
}

fn read_macos_net_bytes() -> BTreeMap<String, (u64, u64)> {
    let mut out = BTreeMap::new();
    let mut ifap: *mut libc::ifaddrs = ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 || ifap.is_null() {
        return out;
    }
    let mut cur = ifap;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() && !ifa.ifa_data.is_null() {
            let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            if family == libc::AF_LINK {
                let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .to_string();
                let data = unsafe { &*(ifa.ifa_data as *const libc::if_data) };
                out.insert(name, (data.ifi_ibytes as u64, data.ifi_obytes as u64));
            }
        }
        cur = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(ifap) };
    out
}

fn read_macos_ipv4s() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut ifap: *mut libc::ifaddrs = ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 || ifap.is_null() {
        return out;
    }
    let mut cur = ifap;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
            let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            if family == libc::AF_INET {
                let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .to_string();
                let addr = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = std::net::Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                out.insert(name, ip.to_string());
            }
        }
        cur = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(ifap) };
    out
}

fn detect_macos_gpus(cpu_model: Option<&str>, topo: &CpuTopology) -> Vec<GpuInfo> {
    if topo.vendor == CpuVendor::Apple {
        let name = cpu_model
            .map(|m| format!("{m} Integrated GPU"))
            .unwrap_or_else(|| "Apple Silicon GPU".to_string());
        return vec![GpuInfo {
            name: Some(name),
            driver: Some("Metal".to_string()),
            is_discrete: Some(false),
            busy_percent: None,
            vram_used_bytes: None,
            vram_total_bytes: None,
            ..Default::default()
        }];
    }
    Vec::new()
}

fn read_macos_battery() -> Option<BatteryInfo> {
    let output = run_cmd_trimmed("pmset", &["-g", "batt"])?;
    let batt_line = output.lines().find(|l| l.contains("InternalBattery"))?;
    let pct_str = batt_line
        .split_whitespace()
        .find(|tok| tok.contains('%'))?
        .trim_end_matches(';')
        .trim_end_matches('%');
    let pct = pct_str.parse::<f32>().ok()?;
    let charging = batt_line.contains("charging;") && !batt_line.contains("discharging");
    Some(BatteryInfo {
        percent: MetricValue::Available(pct.clamp(0.0, 100.0)),
        charging: MetricValue::Available(charging),
        power_watts: MetricValue::Unsupported,
        time_remaining_secs: MetricValue::Unsupported,
        health_percent: MetricValue::Unsupported,
    })
}

fn run_cmd_trimmed(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}
