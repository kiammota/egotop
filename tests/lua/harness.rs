use egotop::lua::{
    CanvasBuffer, LuaCanvasHandle, LuaConfigBundle, configure_lua_vm, load_lua_config_str,
};
use egotop::system::{
    ActivityInfo, BatteryInfo, CpuArchitecture, CpuSnapshot, CpuTopology, CpuVendor, DiskInfo,
    DiskIoStats, FanInfo, GpuInfo, HardwareInfo, MemorySnapshot, MetricValue, NetworkInterfaceInfo,
    NetworkSnapshot, OsInfo, SensorSnapshot, SessionInfo, SystemCollector, SystemProvider,
    SystemSnapshot, ThermalSensor,
};
use egotop::ui::theme::Theme;
use mlua::Lua;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Reusable isolated test environment for loading, validating, and inspecting Lua configs.
pub struct LuaTestEnv;

impl LuaTestEnv {
    /// Loads a Lua configuration string inside an isolated, sandboxed VM with memory and hook limits.
    pub fn load_str(code: &str) -> Result<LuaConfigBundle, String> {
        load_lua_config_str(code, "test_config.lua", None)
    }

    /// Loads a Lua configuration file from disk relative to the repository root.
    pub fn load_file(rel_path: &str) -> Result<LuaConfigBundle, String> {
        let path = Path::new(rel_path);
        let code = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read fixture '{rel_path}': {e}"))?;
        load_lua_config_str(&code, rel_path, path.parent())
    }

    /// Asserts that a Lua configuration loads cleanly and returns the resulting `LuaConfigBundle`.
    pub fn assert_ok(code: &str) -> LuaConfigBundle {
        Self::load_str(code).unwrap_or_else(|err| {
            panic!("Expected valid Lua config, but loading failed:\n{err}\n--- SOURCE ---\n{code}")
        })
    }

    /// Asserts that a Lua configuration fails cleanly (no panic) and that the error message
    /// contains `expected_fragment` (case-insensitive).
    pub fn assert_err_contains(code: &str, expected_fragment: &str) -> String {
        match Self::load_str(code) {
            Ok(_) => panic!(
                "Expected Lua error containing '{expected_fragment}', but config loaded cleanly:\n{code}"
            ),
            Err(err) => {
                assert!(
                    err.to_ascii_lowercase()
                        .contains(&expected_fragment.to_ascii_lowercase()),
                    "Lua error did not contain expected context '{expected_fragment}'.\nActual error:\n{err}"
                );
                err
            }
        }
    }

    /// Creates a fresh sandboxed Lua VM with `egotop.math` and an isolated `Canvas` handle.
    pub fn make_canvas_vm(width: u16, height: u16) -> (Lua, Arc<Mutex<CanvasBuffer>>) {
        let lua = Lua::new();
        configure_lua_vm(&lua, None).expect("configure_lua_vm");
        let buf = Arc::new(Mutex::new(CanvasBuffer::new_named(
            "test_canvas",
            "Isolated test canvas",
            width,
            height,
        )));
        let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
        let handle = LuaCanvasHandle::new(buf.clone(), theme);
        lua.globals().set("canvas", handle).expect("set canvas");
        let math_tbl = egotop::lua::canvas::create_math_table(&lua).expect("create_math_table");
        lua.globals().set("emath", math_tbl).expect("set emath");
        (lua, buf)
    }
}

/// Deterministic, controllable `SystemProvider` for testing all metric states without relying on
/// real host CPU, RAM, or sensor readings.
#[derive(Clone)]
pub struct ControlledProvider {
    pub platform: &'static str,
    pub os: OsInfo,
    pub hardware: HardwareInfo,
    pub activity: ActivityInfo,
    pub network: NetworkSnapshot,
    pub session: SessionInfo,
    pub tick: u64,
}

impl ControlledProvider {
    pub fn linux_full() -> Self {
        Self {
            platform: "linux",
            os: OsInfo {
                distro_name: Some("Arch Linux".to_string()),
                distro_id: Some("arch".to_string()),
                kernel: Some("6.12.1-arch1-1".to_string()),
                arch: Some("x86_64".to_string()),
                hostname: Some("egotop-test".to_string()),
                host_model: Some("ThinkPad X1".to_string()),
                username: Some("tester".to_string()),
                shell: Some("zsh".to_string()),
                terminal: Some("kitty".to_string()),
                locale: Some("en_US.UTF-8".to_string()),
                ..Default::default()
            },
            hardware: HardwareInfo {
                cpu: CpuSnapshot {
                    model: Some("AMD Ryzen 9 7950X".to_string()),
                    cores: 32,
                    freq_ghz: Some(4.95),
                    usage_percent: Some(42.5),
                    per_core_percent: vec![20.0, 40.0, 60.0, 80.0],
                    temp_celsius: Some(61.5),
                    power_watts: None,
                    topology: CpuTopology {
                        architecture: CpuArchitecture::X86_64,
                        vendor: CpuVendor::Amd,
                        physical_cores: Some(16),
                        logical_cores: 32,
                        performance_cores: None,
                        efficiency_cores: None,
                    },
                    usage_status: MetricValue::Available(42.5),
                    temp_status: MetricValue::Available(61.5),
                    freq_status: MetricValue::Available(4.95),
                },
                memory: MemorySnapshot {
                    total_bytes: Some(64 * 1024 * 1024 * 1024),
                    used_bytes: Some(24 * 1024 * 1024 * 1024),
                    available_bytes: Some(40 * 1024 * 1024 * 1024),
                    cached_bytes: None,
                    free_bytes: None,
                    buffers_bytes: None,
                    swap_total_bytes: Some(8 * 1024 * 1024 * 1024),
                    swap_used_bytes: Some(512 * 1024 * 1024),
                    compressed_bytes: None,
                    pressure_status: MetricValue::Unsupported,
                },
                disks: vec![
                    DiskInfo {
                        mount_point: "/".to_string(),
                        fs_type: "btrfs".to_string(),
                        total_bytes: 1_000_000_000_000,
                        used_bytes: 350_000_000_000,
                        available_bytes: 650_000_000_000,
                    },
                    DiskInfo {
                        mount_point: "/home".to_string(),
                        fs_type: "ext4".to_string(),
                        total_bytes: 2_000_000_000_000,
                        used_bytes: 900_000_000_000,
                        available_bytes: 1_100_000_000_000,
                    },
                ],
                gpus: vec![GpuInfo {
                    name: Some("AMD Radeon RX 7900 XTX".to_string()),
                    driver: Some("amdgpu".to_string()),
                    is_discrete: Some(true),
                    busy_percent: Some(38.0),
                    vram_used_bytes: Some(4 * 1024 * 1024 * 1024),
                    vram_total_bytes: Some(24 * 1024 * 1024 * 1024),
                    ..Default::default()
                }],
                sensors: SensorSnapshot {
                    cpu_temp: MetricValue::Available(61.5),
                    thermals: vec![ThermalSensor {
                        label: "k10temp:Tctl".to_string(),
                        temp_celsius: MetricValue::Available(61.5),
                    }],
                    fans: vec![FanInfo {
                        label: "nct6775:fan1".to_string(),
                        rpm: MetricValue::Available(1450),
                    }],
                    battery: Some(BatteryInfo {
                        percent: MetricValue::Available(78.0),
                        charging: MetricValue::Available(true),
                        power_watts: MetricValue::Available(24.5),
                        time_remaining_secs: MetricValue::Unsupported,
                        health_percent: MetricValue::Available(94.0),
                    }),
                },
                disk_io: MetricValue::Available(DiskIoStats {
                    read_bytes: 10 * 1024 * 1024,
                    write_bytes: 5 * 1024 * 1024,
                    read_bps: 128 * 1024,
                    write_bps: 64 * 1024,
                }),
            },
            activity: ActivityInfo {
                uptime_secs: Some(90_061),
                boot_time: None,
                load_1m: Some(1.25),
                load_5m: Some(0.90),
                load_15m: Some(0.75),
                process_count: Some(312),
                thread_count: Some(1420),
                runnable_threads: Some(3),
            },
            network: NetworkSnapshot {
                interfaces: vec![NetworkInterfaceInfo {
                    name: "enp4s0".to_string(),
                    ipv4: Some("10.0.0.15".to_string()),
                    rx_bytes: 50_000_000,
                    tx_bytes: 12_000_000,
                    rx_bytes_per_sec: 512_000,
                    tx_bytes_per_sec: 128_000,
                }],
                total_rx_bytes: 50_000_000,
                total_tx_bytes: 12_000_000,
                total_rx_bps: 512_000,
                total_tx_bps: 128_000,
            },
            session: SessionInfo {
                desktop_env: Some("Hyprland".to_string()),
                window_manager: Some("Hyprland".to_string()),
                session_type: Some("wayland".to_string()),
                display: Some("wayland-1".to_string()),
                terminal_cols: 120,
                terminal_rows: 40,
                is_hyprland: true,
            },
            tick: 0,
        }
    }

    pub fn macos_restricted() -> Self {
        let temp_perm = MetricValue::PermissionRequired(
            "Apple SMC/IOHID thermal sensors require private entitlements".to_string(),
        );
        Self {
            platform: "macos",
            os: OsInfo {
                distro_name: Some("macOS 15.2".to_string()),
                distro_id: Some("macos".to_string()),
                kernel: Some("Darwin 24.2.0".to_string()),
                arch: Some("arm64".to_string()),
                hostname: Some("macbook-pro".to_string()),
                host_model: Some("Mac15,10".to_string()),
                username: Some("dev".to_string()),
                ..Default::default()
            },
            hardware: HardwareInfo {
                cpu: CpuSnapshot {
                    model: Some("Apple M3 Pro".to_string()),
                    cores: 12,
                    freq_ghz: None,
                    usage_percent: Some(19.0),
                    per_core_percent: vec![15.0; 12],
                    temp_celsius: None,
                    power_watts: None,
                    topology: CpuTopology {
                        architecture: CpuArchitecture::Arm64,
                        vendor: CpuVendor::Apple,
                        physical_cores: Some(12),
                        logical_cores: 12,
                        performance_cores: Some(6),
                        efficiency_cores: Some(6),
                    },
                    usage_status: MetricValue::Available(19.0),
                    temp_status: temp_perm.clone(),
                    freq_status: MetricValue::Unsupported,
                },
                memory: MemorySnapshot {
                    total_bytes: Some(36 * 1024 * 1024 * 1024),
                    used_bytes: Some(20 * 1024 * 1024 * 1024),
                    available_bytes: Some(16 * 1024 * 1024 * 1024),
                    cached_bytes: None,
                    free_bytes: None,
                    buffers_bytes: None,
                    swap_total_bytes: Some(4 * 1024 * 1024 * 1024),
                    swap_used_bytes: Some(128 * 1024 * 1024),
                    compressed_bytes: Some(2 * 1024 * 1024 * 1024),
                    pressure_status: MetricValue::Unsupported,
                },
                disks: vec![DiskInfo {
                    mount_point: "/".to_string(),
                    fs_type: "apfs".to_string(),
                    total_bytes: 512_000_000_000,
                    used_bytes: 200_000_000_000,
                    available_bytes: 312_000_000_000,
                }],
                gpus: vec![GpuInfo {
                    name: Some("Apple M3 Pro Integrated GPU".to_string()),
                    driver: Some("Metal".to_string()),
                    is_discrete: Some(false),
                    busy_percent: None,
                    vram_used_bytes: None,
                    vram_total_bytes: None,
                    ..Default::default()
                }],
                sensors: SensorSnapshot {
                    cpu_temp: temp_perm,
                    thermals: Vec::new(),
                    fans: Vec::new(),
                    battery: Some(BatteryInfo {
                        percent: MetricValue::Available(91.0),
                        charging: MetricValue::Available(false),
                        power_watts: MetricValue::Unsupported,
                        time_remaining_secs: MetricValue::Unsupported,
                        health_percent: MetricValue::Unsupported,
                    }),
                },
                disk_io: MetricValue::Unsupported,
            },
            activity: ActivityInfo {
                uptime_secs: Some(3600),
                load_1m: Some(2.1),
                load_5m: Some(1.8),
                load_15m: Some(1.5),
                ..Default::default()
            },
            network: NetworkSnapshot {
                interfaces: vec![NetworkInterfaceInfo {
                    name: "en0".to_string(),
                    ipv4: Some("192.168.1.25".to_string()),
                    rx_bytes: 1_000_000,
                    tx_bytes: 500_000,
                    rx_bytes_per_sec: 16_384,
                    tx_bytes_per_sec: 8_192,
                }],
                total_rx_bytes: 1_000_000,
                total_tx_bytes: 500_000,
                total_rx_bps: 16_384,
                total_tx_bps: 8_192,
            },
            session: SessionInfo {
                desktop_env: Some("Aqua".to_string()),
                window_manager: Some("Quartz Compositor".to_string()),
                session_type: Some("Cocoa".to_string()),
                display: Some("Ghostty".to_string()),
                terminal_cols: 120,
                terminal_rows: 40,
                is_hyprland: false,
            },
            tick: 0,
        }
    }

    pub fn collection_error_and_incomplete() -> Self {
        let err = MetricValue::CollectionError("ioctl EIO".to_string());
        Self {
            platform: "linux",
            os: OsInfo::default(),
            hardware: HardwareInfo {
                cpu: CpuSnapshot {
                    cores: 0,
                    usage_status: MetricValue::TemporarilyUnavailable,
                    temp_status: err.clone(),
                    freq_status: MetricValue::Unsupported,
                    ..Default::default()
                },
                memory: MemorySnapshot::default(),
                disks: Vec::new(),
                gpus: Vec::new(),
                sensors: SensorSnapshot {
                    cpu_temp: err,
                    thermals: Vec::new(),
                    fans: Vec::new(),
                    battery: None,
                },
                disk_io: MetricValue::CollectionError("procfs unreadable".to_string()),
            },
            activity: ActivityInfo::default(),
            network: NetworkSnapshot::default(),
            session: SessionInfo {
                desktop_env: None,
                window_manager: None,
                session_type: None,
                display: None,
                terminal_cols: 120,
                terminal_rows: 40,
                is_hyprland: false,
            },
            tick: 0,
        }
    }

    pub fn collect_once(self) -> SystemSnapshot {
        let mut collector = SystemCollector::with_provider(Box::new(self));
        collector.collect(120, 40)
    }
}

impl SystemProvider for ControlledProvider {
    fn platform_id(&self) -> &'static str {
        self.platform
    }

    fn collect_static_os(&self) -> OsInfo {
        self.os.clone()
    }

    fn collect_hardware(&mut self) -> HardwareInfo {
        self.tick += 1;
        let mut hw = self.hardware.clone();
        if let Some(u) = hw.cpu.usage_percent {
            let next = (u + (self.tick as f32)).min(100.0);
            hw.cpu.usage_percent = Some(next);
            hw.cpu.usage_status = MetricValue::Available(next);
        }
        hw
    }

    fn collect_session(&self, cols: u16, rows: u16) -> SessionInfo {
        let mut s = self.session.clone();
        s.terminal_cols = cols;
        s.terminal_rows = rows;
        s
    }

    fn collect_activity(&self) -> ActivityInfo {
        self.activity.clone()
    }

    fn collect_network(&mut self) -> NetworkSnapshot {
        self.network.clone()
    }
}
