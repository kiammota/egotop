pub mod contract;
pub mod hardware;
pub mod os;
pub mod processes;
pub mod providers;
pub mod session;
pub mod uptime;

use std::collections::VecDeque;

pub use contract::{
    BatteryInfo, CpuArchitecture, CpuTopology, CpuVendor, DiskIoStats, FanInfo, MetricValue,
    SensorSnapshot, SystemProvider, ThermalSensor, current_cpu_architecture, hz_to_ghz, khz_to_ghz,
    mhz_to_ghz, millicelsius_to_celsius,
};
pub use hardware::{CpuSnapshot, DiskInfo, GpuInfo, HardwareInfo, MemorySnapshot};
pub use os::{DisplayInfo, OsInfo};
pub use processes::{
    ProcessCollector, ProcessInfo, ProcessMonitor, ProcessSnapshot, ProcessStatus,
    ensure_global_process_monitor, global_process_monitor,
};
pub use providers::create_platform_provider;
pub use session::SessionInfo;
pub use uptime::{ActivityInfo, format_uptime};

const HISTORY_CAPACITY: usize = 60;

#[derive(Debug, Clone, Default)]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub ipv4: Option<String>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
}

#[derive(Debug, Clone, Default)]
pub struct NetworkSnapshot {
    pub interfaces: Vec<NetworkInterfaceInfo>,
    pub total_rx_bytes: u64,
    pub total_tx_bytes: u64,
    pub total_rx_bps: u64,
    pub total_tx_bps: u64,
}

#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub os: OsInfo,
    pub hardware: HardwareInfo,
    pub session: SessionInfo,
    pub activity: ActivityInfo,
    pub network: NetworkSnapshot,
    pub cpu_history: VecDeque<u64>,
    pub mem_history: VecDeque<u64>,
    pub net_rx_history: VecDeque<u64>,
    pub net_tx_history: VecDeque<u64>,
}

/// Platform-agnostic system metrics collector backed by the native `SystemProvider`
/// for the current operating system (`LinuxProvider` on Linux, `MacOsProvider` on macOS).
pub struct SystemCollector {
    provider: Box<dyn SystemProvider>,
    static_os: OsInfo,
    cpu_history: VecDeque<u64>,
    mem_history: VecDeque<u64>,
    net_rx_history: VecDeque<u64>,
    net_tx_history: VecDeque<u64>,
}

impl SystemCollector {
    pub fn new() -> Self {
        Self::with_provider(create_platform_provider())
    }

    /// Creates a `SystemCollector` using an explicit `SystemProvider` (useful for
    /// cross-platform contract testing across simulated Intel, AMD, and Apple Silicon hosts).
    pub fn with_provider(provider: Box<dyn SystemProvider>) -> Self {
        let static_os = provider.collect_static_os();
        Self {
            provider,
            static_os,
            cpu_history: VecDeque::with_capacity(HISTORY_CAPACITY),
            mem_history: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_rx_history: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_tx_history: VecDeque::with_capacity(HISTORY_CAPACITY),
        }
    }

    pub fn platform_id(&self) -> &'static str {
        self.provider.platform_id()
    }

    pub fn collect(&mut self, terminal_cols: u16, terminal_rows: u16) -> SystemSnapshot {
        let hardware = self.provider.collect_hardware();
        let session = self.provider.collect_session(terminal_cols, terminal_rows);
        let activity = self.provider.collect_activity();
        let network = self.provider.collect_network();

        if let Some(cpu_pct) = hardware.cpu.usage_percent {
            if self.cpu_history.len() >= HISTORY_CAPACITY {
                self.cpu_history.pop_front();
            }
            self.cpu_history
                .push_back(cpu_pct.round().clamp(0.0, 100.0) as u64);
        }

        if let Some(mem_pct) = hardware.memory.usage_percent() {
            if self.mem_history.len() >= HISTORY_CAPACITY {
                self.mem_history.pop_front();
            }
            self.mem_history
                .push_back(mem_pct.round().clamp(0.0, 100.0) as u64);
        }

        if self.net_rx_history.len() >= HISTORY_CAPACITY {
            self.net_rx_history.pop_front();
        }
        self.net_rx_history.push_back(network.total_rx_bps / 1024);

        if self.net_tx_history.len() >= HISTORY_CAPACITY {
            self.net_tx_history.pop_front();
        }
        self.net_tx_history.push_back(network.total_tx_bps / 1024);

        SystemSnapshot {
            os: self.static_os.clone(),
            hardware,
            session,
            activity,
            network,
            cpu_history: self.cpu_history.clone(),
            mem_history: self.mem_history.clone(),
            net_rx_history: self.net_rx_history.clone(),
            net_tx_history: self.net_tx_history.clone(),
        }
    }
}

impl Default for SystemCollector {
    fn default() -> Self {
        Self::new()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}
