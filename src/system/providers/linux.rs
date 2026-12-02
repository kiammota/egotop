//! Native Linux `SystemProvider` implementation backed by `/proc`, `/sys`, `procfs`,
//! `statvfs`, and `getifaddrs`. Preserves 100% of Egotop's existing Linux behavior while
//! populating the normalized cross-platform contract (topology, sensors, fans, battery, disk I/O).

use crate::system::contract::{
    BatteryInfo, CpuTopology, CpuVendor, DiskIoStats, FanInfo, MetricValue, SensorSnapshot,
    SystemProvider, ThermalSensor, current_cpu_architecture, millicelsius_to_celsius,
};
use crate::system::hardware::{self, HardwareInfo, RawCpuTicks};
use crate::system::os::{self, OsInfo};
use crate::system::session::{self, SessionInfo};
use crate::system::uptime::{self, ActivityInfo};
use crate::system::{NetworkInterfaceInfo, NetworkSnapshot};
use std::collections::BTreeSet;
use std::fs;
use std::time::Instant;

pub struct LinuxProvider {
    static_cpu_model: Option<String>,
    static_cpu_cores: usize,
    static_topology: CpuTopology,
    prev_cpu_total: Option<RawCpuTicks>,
    prev_cpu_cores: Vec<RawCpuTicks>,
    prev_net: Option<(Instant, Vec<(String, u64, u64)>)>,
    prev_disk_io: Option<(Instant, u64, u64)>,
}

impl LinuxProvider {
    pub fn new() -> Self {
        let (static_cpu_model, static_cpu_cores) = hardware::read_cpu_metadata();
        let static_topology =
            read_linux_cpu_topology(static_cpu_model.as_deref(), static_cpu_cores);
        let (prev_cpu_total, prev_cpu_cores) = hardware::read_raw_cpu_ticks();
        let initial_net = read_proc_net_dev();
        let initial_disk_io = read_proc_diskstats_totals().map(|(r, w)| (Instant::now(), r, w));

        Self {
            static_cpu_model,
            static_cpu_cores,
            static_topology,
            prev_cpu_total,
            prev_cpu_cores,
            prev_net: Some((Instant::now(), initial_net)),
            prev_disk_io: initial_disk_io,
        }
    }

    fn collect_disk_io(&mut self) -> MetricValue<DiskIoStats> {
        let Some((read_bytes, write_bytes)) = read_proc_diskstats_totals() else {
            return MetricValue::Unsupported;
        };
        let now = Instant::now();
        let (read_bps, write_bps) = match self.prev_disk_io {
            Some((prev_t, prev_r, prev_w)) => {
                let dt = now.duration_since(prev_t).as_secs_f64().max(0.05);
                let r_bps = ((read_bytes.saturating_sub(prev_r) as f64) / dt) as u64;
                let w_bps = ((write_bytes.saturating_sub(prev_w) as f64) / dt) as u64;
                (r_bps, w_bps)
            }
            None => (0, 0),
        };
        self.prev_disk_io = Some((now, read_bytes, write_bytes));
        MetricValue::Available(DiskIoStats {
            read_bytes,
            write_bytes,
            read_bps,
            write_bps,
        })
    }
}

impl Default for LinuxProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProvider for LinuxProvider {
    fn platform_id(&self) -> &'static str {
        "linux"
    }

    fn collect_static_os(&self) -> OsInfo {
        os::collect_static_os_info()
    }

    fn collect_hardware(&mut self) -> HardwareInfo {
        let mut hw = hardware::collect_hardware_info(
            &self.static_cpu_model,
            self.static_cpu_cores,
            &mut self.prev_cpu_total,
            &mut self.prev_cpu_cores,
        );
        hw.cpu.topology = self.static_topology.clone();
        hw.cpu.usage_status =
            MetricValue::from_option(hw.cpu.usage_percent, MetricValue::TemporarilyUnavailable);
        hw.cpu.temp_status =
            MetricValue::from_option(hw.cpu.temp_celsius, MetricValue::Unsupported);
        hw.cpu.freq_status = MetricValue::from_option(hw.cpu.freq_ghz, MetricValue::Unsupported);
        hw.sensors = collect_linux_sensors(hw.cpu.temp_celsius);
        hw.disk_io = self.collect_disk_io();
        hw
    }

    fn collect_session(&self, terminal_cols: u16, terminal_rows: u16) -> SessionInfo {
        session::collect_session_info(terminal_cols, terminal_rows)
    }

    fn collect_activity(&self) -> ActivityInfo {
        uptime::collect_activity_info()
    }

    fn collect_network(&mut self) -> NetworkSnapshot {
        let now = Instant::now();
        let raw = read_proc_net_dev();
        let elapsed_secs = self
            .prev_net
            .as_ref()
            .map(|(t, _)| now.duration_since(*t).as_secs_f64().max(0.05))
            .unwrap_or(1.0);

        let mut interfaces = Vec::new();
        let ipv4_map = read_interface_ipv4s();
        let mut total_rx_bytes = 0u64;
        let mut total_tx_bytes = 0u64;
        let mut total_rx_bps = 0u64;
        let mut total_tx_bps = 0u64;

        for (name, rx, tx) in &raw {
            if name == "lo" {
                continue;
            }
            let (prev_rx, prev_tx) = self
                .prev_net
                .as_ref()
                .and_then(|(_, prev_list)| {
                    prev_list
                        .iter()
                        .find(|(n, _, _)| n == name)
                        .map(|(_, prx, ptx)| (*prx, *ptx))
                })
                .unwrap_or((*rx, *tx));

            let rx_bps = ((rx.saturating_sub(prev_rx) as f64) / elapsed_secs) as u64;
            let tx_bps = ((tx.saturating_sub(prev_tx) as f64) / elapsed_secs) as u64;
            total_rx_bytes = total_rx_bytes.saturating_add(*rx);
            total_tx_bytes = total_tx_bytes.saturating_add(*tx);
            total_rx_bps = total_rx_bps.saturating_add(rx_bps);
            total_tx_bps = total_tx_bps.saturating_add(tx_bps);

            let ipv4 = ipv4_map
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, ip)| ip.clone());
            interfaces.push(NetworkInterfaceInfo {
                name: name.clone(),
                ipv4,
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

fn read_linux_cpu_topology(model: Option<&str>, logical_cores: usize) -> CpuTopology {
    let mut unique_cores: BTreeSet<(String, String)> = BTreeSet::new();
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(rest) = name.strip_prefix("cpu")
                && !rest.is_empty()
                && rest.bytes().all(|b| b.is_ascii_digit())
            {
                let topo = entry.path().join("topology");
                let pkg = fs::read_to_string(topo.join("physical_package_id"))
                    .unwrap_or_else(|_| "0".into());
                if let Ok(cid) = fs::read_to_string(topo.join("core_id")) {
                    unique_cores.insert((pkg.trim().to_string(), cid.trim().to_string()));
                }
            }
        }
    }
    let physical_cores = if !unique_cores.is_empty() {
        Some(unique_cores.len())
    } else if logical_cores > 0 {
        Some(logical_cores)
    } else {
        None
    };

    CpuTopology {
        architecture: current_cpu_architecture(),
        vendor: model
            .map(CpuVendor::detect_from_brand)
            .unwrap_or(CpuVendor::Unknown),
        physical_cores,
        logical_cores,
        performance_cores: None,
        efficiency_cores: None,
    }
}

fn collect_linux_sensors(cpu_temp: Option<f32>) -> SensorSnapshot {
    let mut thermals = Vec::new();
    let mut fans = Vec::new();

    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let chip = fs::read_to_string(dir.join("name"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "hwmon".into());
            if let Ok(files) = fs::read_dir(&dir) {
                for f in files.flatten() {
                    let fname = f.file_name().to_string_lossy().to_string();
                    if fname.starts_with("temp") && fname.ends_with("_input") {
                        if let Ok(raw) = fs::read_to_string(f.path())
                            && let Ok(mc) = raw.trim().parse::<f64>()
                            && mc > 0.0
                        {
                            let prefix = fname.trim_end_matches("_input");
                            let label = fs::read_to_string(dir.join(format!("{prefix}_label")))
                                .map(|s| s.trim().to_string())
                                .unwrap_or_else(|_| format!("{chip}:{prefix}"));
                            thermals.push(ThermalSensor {
                                label,
                                temp_celsius: MetricValue::Available(millicelsius_to_celsius(mc)),
                            });
                        }
                    } else if fname.starts_with("fan") && fname.ends_with("_input") {
                        if let Ok(raw) = fs::read_to_string(f.path())
                            && let Ok(rpm) = raw.trim().parse::<u32>()
                        {
                            let prefix = fname.trim_end_matches("_input");
                            let label = fs::read_to_string(dir.join(format!("{prefix}_label")))
                                .map(|s| s.trim().to_string())
                                .unwrap_or_else(|_| format!("{chip}:{prefix}"));
                            fans.push(FanInfo {
                                label,
                                rpm: MetricValue::Available(rpm),
                            });
                        }
                    }
                }
            }
        }
    }

    let battery = read_linux_battery();

    SensorSnapshot {
        cpu_temp: MetricValue::from_option(cpu_temp, MetricValue::Unsupported),
        thermals,
        fans,
        battery,
    }
}

fn read_linux_battery() -> Option<BatteryInfo> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let kind = fs::read_to_string(dir.join("type")).unwrap_or_default();
        if !kind.trim().eq_ignore_ascii_case("Battery") {
            continue;
        }
        let percent = fs::read_to_string(dir.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .map(|v| MetricValue::Available(v.clamp(0.0, 100.0)))
            .unwrap_or(MetricValue::TemporarilyUnavailable);
        let charging = fs::read_to_string(dir.join("status"))
            .ok()
            .map(|s| MetricValue::Available(s.trim().eq_ignore_ascii_case("Charging")))
            .unwrap_or(MetricValue::TemporarilyUnavailable);
        let power_watts = fs::read_to_string(dir.join("power_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| MetricValue::Available((uw / 1_000_000.0) as f32))
            .unwrap_or(MetricValue::Unsupported);
        let health_percent = match (
            fs::read_to_string(dir.join("energy_full"))
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok()),
            fs::read_to_string(dir.join("energy_full_design"))
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok()),
        ) {
            (Some(full), Some(design)) if design > 0.0 => {
                MetricValue::Available(((full / design) * 100.0).clamp(0.0, 100.0) as f32)
            }
            _ => MetricValue::Unsupported,
        };
        return Some(BatteryInfo {
            percent,
            charging,
            power_watts,
            time_remaining_secs: MetricValue::Unsupported,
            health_percent,
        });
    }
    None
}

fn read_proc_diskstats_totals() -> Option<(u64, u64)> {
    let content = fs::read_to_string("/proc/diskstats").ok()?;
    let mut read_sectors = 0u64;
    let mut write_sectors = 0u64;
    for line in content.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 {
            continue;
        }
        let dev = cols[2];
        // Count whole physical block devices (nvme0n1, sda, vda, mmcblk0) avoiding partition double-counting
        let is_whole = (dev.starts_with("sd") && dev.len() == 3)
            || (dev.starts_with("vd") && dev.len() == 3)
            || (dev.starts_with("nvme") && !dev.contains('p'));
        if !is_whole {
            continue;
        }
        read_sectors = read_sectors.saturating_add(cols[5].parse::<u64>().unwrap_or(0));
        write_sectors = write_sectors.saturating_add(cols[9].parse::<u64>().unwrap_or(0));
    }
    Some((
        read_sectors.saturating_mul(512),
        write_sectors.saturating_mul(512),
    ))
}

fn read_proc_net_dev() -> Vec<(String, u64, u64)> {
    let Ok(content) = fs::read_to_string("/proc/net/dev") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in content.lines().skip(2) {
        let Some((iface, stats)) = line.split_once(':') else {
            continue;
        };
        let cols: Vec<&str> = stats.split_whitespace().collect();
        if cols.len() >= 9 {
            let rx = cols[0].parse::<u64>().unwrap_or(0);
            let tx = cols[8].parse::<u64>().unwrap_or(0);
            out.push((iface.trim().to_string(), rx, tx));
        }
    }
    out
}

fn read_interface_ipv4s() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 || ifap.is_null() {
        return out;
    }
    let mut cur = ifap;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
            let sa_family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            if sa_family == libc::AF_INET {
                let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .to_string();
                if name != "lo" {
                    let addr_in = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                    let ip = std::net::Ipv4Addr::from(u32::from_be(addr_in.sin_addr.s_addr));
                    out.push((name, ip.to_string()));
                }
            }
        }
        cur = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(ifap) };
    out
}
