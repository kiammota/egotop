use egotop::lua::metrics::snapshot_to_lua;
use egotop::system::{
    ActivityInfo, BatteryInfo, CpuArchitecture, CpuSnapshot, CpuTopology, CpuVendor, DiskInfo,
    DiskIoStats, GpuInfo, HardwareInfo, MemorySnapshot, MetricValue, NetworkInterfaceInfo,
    NetworkSnapshot, OsInfo, SensorSnapshot, SessionInfo, SystemCollector, SystemProvider,
    ThermalSensor, hz_to_ghz, khz_to_ghz, mhz_to_ghz, millicelsius_to_celsius,
};
use mlua::{Lua, Table};

struct MockMacOsAppleSiliconProvider {
    ticks: u64,
}

impl SystemProvider for MockMacOsAppleSiliconProvider {
    fn platform_id(&self) -> &'static str {
        "macos"
    }

    fn collect_static_os(&self) -> OsInfo {
        OsInfo {
            distro_name: Some("macOS 15.2".to_string()),
            distro_id: Some("macos".to_string()),
            kernel: Some("Darwin 24.2.0".to_string()),
            arch: Some("arm64".to_string()),
            hostname: Some("studio-m3".to_string()),
            host_model: Some("Mac15,10".to_string()),
            username: Some("dev".to_string()),
            shell: Some("zsh".to_string()),
            terminal: Some("Ghostty".to_string()),
            ..Default::default()
        }
    }

    fn collect_hardware(&mut self) -> HardwareInfo {
        self.ticks += 1;
        let usage = 27.5 + (self.ticks as f32);
        let temp_status = MetricValue::PermissionRequired(
            "Apple SMC/IOHID thermal sensors require private IOKit entitlements".to_string(),
        );
        HardwareInfo {
            cpu: CpuSnapshot {
                model: Some("Apple M3 Pro".to_string()),
                cores: 12,
                freq_ghz: None,
                usage_percent: Some(usage),
                per_core_percent: vec![usage; 12],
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
                usage_status: MetricValue::Available(usage),
                temp_status: temp_status.clone(),
                freq_status: MetricValue::Unsupported,
            },
            memory: MemorySnapshot {
                total_bytes: Some(36 * 1024 * 1024 * 1024),
                used_bytes: Some(18 * 1024 * 1024 * 1024),
                available_bytes: Some(18 * 1024 * 1024 * 1024),
                cached_bytes: None,
                free_bytes: None,
                buffers_bytes: None,
                swap_total_bytes: Some(2 * 1024 * 1024 * 1024),
                swap_used_bytes: Some(256 * 1024 * 1024),
                compressed_bytes: Some(3 * 1024 * 1024 * 1024),
                pressure_status: MetricValue::Unsupported,
            },
            disks: vec![DiskInfo {
                mount_point: "/".to_string(),
                fs_type: "apfs".to_string(),
                total_bytes: 1_000_000_000_000,
                used_bytes: 420_000_000_000,
                available_bytes: 580_000_000_000,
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
                cpu_temp: temp_status,
                thermals: Vec::new(),
                fans: Vec::new(),
                battery: Some(BatteryInfo {
                    percent: MetricValue::Available(84.0),
                    charging: MetricValue::Available(false),
                    power_watts: MetricValue::Unsupported,
                    time_remaining_secs: MetricValue::Unsupported,
                    health_percent: MetricValue::Unsupported,
                }),
            },
            disk_io: MetricValue::Unsupported,
        }
    }

    fn collect_session(&self, cols: u16, rows: u16) -> SessionInfo {
        SessionInfo {
            desktop_env: Some("Aqua".to_string()),
            window_manager: Some("Quartz Compositor".to_string()),
            session_type: Some("Cocoa".to_string()),
            display: Some("Ghostty".to_string()),
            terminal_cols: cols,
            terminal_rows: rows,
            is_hyprland: false,
        }
    }

    fn collect_activity(&self) -> ActivityInfo {
        ActivityInfo {
            uptime_secs: Some(86_400),
            boot_time: None,
            load_1m: Some(1.42),
            load_5m: Some(1.18),
            load_15m: Some(0.95),
            process_count: None,
            thread_count: None,
            runnable_threads: None,
        }
    }

    fn collect_network(&mut self) -> NetworkSnapshot {
        NetworkSnapshot {
            interfaces: vec![NetworkInterfaceInfo {
                name: "en0".to_string(),
                ipv4: Some("192.168.1.42".to_string()),
                rx_bytes: 5_000_000,
                tx_bytes: 1_200_000,
                rx_bytes_per_sec: 128_000,
                tx_bytes_per_sec: 32_000,
            }],
            total_rx_bytes: 5_000_000,
            total_tx_bytes: 1_200_000,
            total_rx_bps: 128_000,
            total_tx_bps: 32_000,
        }
    }
}

struct MockIntelLinuxProvider;

impl SystemProvider for MockIntelLinuxProvider {
    fn platform_id(&self) -> &'static str {
        "linux"
    }

    fn collect_static_os(&self) -> OsInfo {
        OsInfo {
            distro_name: Some("Arch Linux".to_string()),
            distro_id: Some("arch".to_string()),
            kernel: Some("6.12.0-arch1-1".to_string()),
            arch: Some("x86_64".to_string()),
            hostname: Some("workstation".to_string()),
            ..Default::default()
        }
    }

    fn collect_hardware(&mut self) -> HardwareInfo {
        HardwareInfo {
            cpu: CpuSnapshot {
                model: Some("Intel(R) Core(TM) i7-13700K".to_string()),
                cores: 24,
                freq_ghz: Some(4.85),
                usage_percent: Some(33.0),
                per_core_percent: vec![33.0; 24],
                temp_celsius: Some(54.5),
                power_watts: None,
                topology: CpuTopology {
                    architecture: CpuArchitecture::X86_64,
                    vendor: CpuVendor::Intel,
                    physical_cores: Some(16),
                    logical_cores: 24,
                    performance_cores: None,
                    efficiency_cores: None,
                },
                usage_status: MetricValue::Available(33.0),
                temp_status: MetricValue::Available(54.5),
                freq_status: MetricValue::Available(4.85),
            },
            memory: MemorySnapshot {
                total_bytes: Some(32 * 1024 * 1024 * 1024),
                used_bytes: Some(12 * 1024 * 1024 * 1024),
                available_bytes: Some(20 * 1024 * 1024 * 1024),
                cached_bytes: None,
                free_bytes: None,
                buffers_bytes: None,
                swap_total_bytes: Some(8 * 1024 * 1024 * 1024),
                swap_used_bytes: Some(0),
                compressed_bytes: None,
                pressure_status: MetricValue::Unsupported,
            },
            disks: Vec::new(),
            gpus: Vec::new(),
            sensors: SensorSnapshot {
                cpu_temp: MetricValue::Available(54.5),
                thermals: vec![ThermalSensor {
                    label: "coretemp:Package id 0".to_string(),
                    temp_celsius: MetricValue::Available(54.5),
                }],
                fans: Vec::new(),
                battery: None,
            },
            disk_io: MetricValue::Available(DiskIoStats {
                read_bytes: 1024 * 1024,
                write_bytes: 512 * 1024,
                read_bps: 4096,
                write_bps: 2048,
            }),
        }
    }

    fn collect_session(&self, cols: u16, rows: u16) -> SessionInfo {
        SessionInfo {
            desktop_env: Some("Hyprland".to_string()),
            window_manager: Some("Hyprland".to_string()),
            session_type: Some("wayland".to_string()),
            display: Some("wayland-1".to_string()),
            terminal_cols: cols,
            terminal_rows: rows,
            is_hyprland: true,
        }
    }

    fn collect_activity(&self) -> ActivityInfo {
        ActivityInfo {
            uptime_secs: Some(7200),
            boot_time: None,
            load_1m: Some(0.5),
            load_5m: Some(0.4),
            load_15m: Some(0.3),
            process_count: Some(210),
            thread_count: Some(980),
            runnable_threads: Some(2),
        }
    }

    fn collect_network(&mut self) -> NetworkSnapshot {
        NetworkSnapshot::default()
    }
}

#[test]
fn metric_value_distinguishes_all_unavailable_states_without_fake_zeros() {
    let avail: MetricValue<f32> = MetricValue::Available(42.5);
    assert_eq!(avail.as_option(), Some(&42.5));
    assert_eq!(avail.status_label(), "available");
    assert_eq!(avail.reason(), None);

    let unsup: MetricValue<f32> = MetricValue::Unsupported;
    assert_eq!(unsup.as_option(), None);
    assert_eq!(unsup.status_label(), "unsupported");

    let temp: MetricValue<f32> = MetricValue::TemporarilyUnavailable;
    assert_eq!(temp.as_option(), None);
    assert_eq!(temp.status_label(), "temporarily_unavailable");

    let perm: MetricValue<f32> = MetricValue::PermissionRequired("SMC restricted".into());
    assert_eq!(perm.as_option(), None);
    assert_eq!(perm.status_label(), "permission_required");
    assert_eq!(perm.reason(), Some("SMC restricted"));

    let err: MetricValue<f32> = MetricValue::CollectionError("ioctl failed".into());
    assert_eq!(err.as_option(), None);
    assert_eq!(err.status_label(), "collection_error");
    assert_eq!(err.reason(), Some("ioctl failed"));
}

#[test]
fn unit_normalization_helpers_convert_consistently() {
    assert!((khz_to_ghz(3_600_000.0) - 3.6).abs() < 1e-4);
    assert!((mhz_to_ghz(4_250.0) - 4.25).abs() < 1e-4);
    assert!((hz_to_ghz(2_400_000_000.0) - 2.4).abs() < 1e-4);
    assert!((millicelsius_to_celsius(56_250.0) - 56.25).abs() < 1e-4);
}

#[test]
fn cpu_vendor_detection_covers_intel_amd_apple_and_arm() {
    assert_eq!(
        CpuVendor::detect_from_brand("Apple M3 Max"),
        CpuVendor::Apple
    );
    assert_eq!(
        CpuVendor::detect_from_brand("Intel(R) Core(TM) i9-14900K"),
        CpuVendor::Intel
    );
    assert_eq!(
        CpuVendor::detect_from_brand("AMD Ryzen 9 7950X 16-Core Processor"),
        CpuVendor::Amd
    );
    assert_eq!(
        CpuVendor::detect_from_brand("ARM Neoverse N2"),
        CpuVendor::Arm
    );
    assert_eq!(
        CpuVendor::detect_from_brand("Unknown Custom SoC"),
        CpuVendor::Unknown
    );
}

#[test]
fn lua_api_exposes_identical_normalized_contract_for_macos_and_linux() {
    let lua = Lua::new();

    // 1. Simulated Apple Silicon macOS host
    let mut mac_collector =
        SystemCollector::with_provider(Box::new(MockMacOsAppleSiliconProvider { ticks: 0 }));
    assert_eq!(mac_collector.platform_id(), "macos");
    let mac_snap = mac_collector.collect(120, 40);
    let mac_tbl = snapshot_to_lua(&lua, &mac_snap).expect("macOS snapshot_to_lua failed");

    let mac_cpu: Table = mac_tbl.get("cpu").unwrap();
    assert_eq!(mac_cpu.get::<String>("model").unwrap(), "Apple M3 Pro");
    assert_eq!(mac_cpu.get::<usize>("cores").unwrap(), 12);
    assert_eq!(
        mac_cpu.get::<String>("temp_status").unwrap(),
        "permission_required"
    );
    assert_eq!(mac_cpu.get::<Option<f32>>("temp").unwrap(), None);
    assert_eq!(mac_cpu.get::<String>("freq_status").unwrap(), "unsupported");

    let mac_topo: Table = mac_cpu.get("topology").unwrap();
    assert_eq!(mac_topo.get::<String>("architecture").unwrap(), "arm64");
    assert_eq!(mac_topo.get::<String>("vendor").unwrap(), "Apple");
    assert_eq!(
        mac_topo.get::<Option<usize>>("performance_cores").unwrap(),
        Some(6)
    );
    assert_eq!(
        mac_topo.get::<Option<usize>>("efficiency_cores").unwrap(),
        Some(6)
    );

    let mac_mem: Table = mac_tbl.get("memory").unwrap();
    assert_eq!(
        mac_mem.get::<Option<u64>>("compressed").unwrap(),
        Some(3 * 1024 * 1024 * 1024)
    );
    assert!(
        mac_mem
            .get::<Option<String>>("compressed_human")
            .unwrap()
            .is_some()
    );

    let mac_sensors: Table = mac_tbl.get("sensors").unwrap();
    assert_eq!(
        mac_sensors.get::<String>("cpu_temp_status").unwrap(),
        "permission_required"
    );
    assert!(
        mac_sensors
            .get::<Option<String>>("cpu_temp_reason")
            .unwrap()
            .is_some()
    );
    let mac_batt: Table = mac_sensors.get("battery").unwrap();
    assert_eq!(mac_batt.get::<Option<f32>>("percent").unwrap(), Some(84.0));
    assert_eq!(
        mac_batt.get::<Option<bool>>("charging").unwrap(),
        Some(false)
    );

    let mac_dio: Table = mac_tbl.get("disk_io").unwrap();
    assert_eq!(mac_dio.get::<String>("status").unwrap(), "unsupported");

    // 2. Simulated Intel Linux host
    let mut lin_collector = SystemCollector::with_provider(Box::new(MockIntelLinuxProvider));
    assert_eq!(lin_collector.platform_id(), "linux");
    let lin_snap = lin_collector.collect(120, 40);
    let lin_tbl = snapshot_to_lua(&lua, &lin_snap).expect("Linux snapshot_to_lua failed");

    let lin_cpu: Table = lin_tbl.get("cpu").unwrap();
    assert_eq!(lin_cpu.get::<String>("temp_status").unwrap(), "available");
    assert_eq!(lin_cpu.get::<Option<f32>>("temp").unwrap(), Some(54.5));
    let lin_topo: Table = lin_cpu.get("topology").unwrap();
    assert_eq!(lin_topo.get::<String>("architecture").unwrap(), "x86_64");
    assert_eq!(lin_topo.get::<String>("vendor").unwrap(), "Intel");
    assert_eq!(
        lin_topo.get::<Option<usize>>("physical_cores").unwrap(),
        Some(16)
    );

    let lin_dio: Table = lin_tbl.get("disk_io").unwrap();
    assert_eq!(lin_dio.get::<String>("status").unwrap(), "available");
    assert_eq!(lin_dio.get::<u64>("read_bps").unwrap(), 4096);
    assert_eq!(lin_dio.get::<u64>("write_bps").unwrap(), 2048);
}

#[test]
fn native_platform_collector_runs_without_panicking_and_preserves_host_platform() {
    let mut collector = SystemCollector::new();
    #[cfg(target_os = "linux")]
    assert_eq!(collector.platform_id(), "linux");
    #[cfg(target_os = "macos")]
    assert_eq!(collector.platform_id(), "macos");

    let snap = collector.collect(100, 30);
    assert!(snap.hardware.cpu.cores > 0);
    assert!(snap.hardware.memory.total_bytes.unwrap_or(0) > 0);
    assert_eq!(snap.session.terminal_cols, 100);
    assert_eq!(snap.session.terminal_rows, 30);
}

#[test]
fn sakura_and_builtin_telemetry_panels_render_cleanly_across_linux_and_macos_snapshots() {
    let lua = Lua::new();

    for (label, provider) in [
        (
            "macos",
            Box::new(MockMacOsAppleSiliconProvider { ticks: 0 }) as Box<dyn SystemProvider>,
        ),
        (
            "linux",
            Box::new(MockIntelLinuxProvider) as Box<dyn SystemProvider>,
        ),
    ] {
        let mut collector = SystemCollector::with_provider(provider);
        let snap = collector.collect(120, 40);
        let sys_tbl = snapshot_to_lua(&lua, &snap).expect("snapshot_to_lua");

        let sakura_root = if std::path::Path::new("packages/sakura").is_dir() {
            std::path::PathBuf::from("packages/sakura")
        } else {
            std::path::PathBuf::from("../egotop-official-packages/packages/sakura")
        };
        let sakura_live = sakura_root.join("panels/live_telemetry.lua");
        let sakura_sys = sakura_root.join("panels/system_info.lua");
        for panel_path in [
            sakura_live.to_string_lossy().into_owned(),
            sakura_sys.to_string_lossy().into_owned(),
            "lua/panels/telemetry.lua".to_string(),
        ] {
            let src = std::fs::read_to_string(&panel_path)
                .unwrap_or_else(|e| panic!("failed to read {panel_path}: {e}"));
            let module: Table = lua
                .load(&src)
                .set_name(&panel_path)
                .eval()
                .unwrap_or_else(|e| panic!("failed to eval {panel_path} for {label}: {e}"));
            let render: mlua::Function = module.get("render").expect("panel must export render");

            for (w, h) in [(64u16, 26u16), (56u16, 10u16), (28u16, 8u16)] {
                let canvas = lua.create_table().unwrap();
                canvas.set("width", w).unwrap();
                canvas.set("height", h).unwrap();
                canvas
                    .set(
                        "text",
                        lua
                            .create_function(
                                |_,
                                 (_c, _x, _y, _s, _col): (
                                    Table,
                                    i32,
                                    i32,
                                    String,
                                    Option<String>,
                                )| Ok(()),
                            )
                            .unwrap(),
                    )
                    .unwrap();

                let ctx = lua.create_table().unwrap();
                ctx.set("sys", sys_tbl.clone()).unwrap();
                ctx.set("scroll", 0usize).unwrap();
                ctx.set(
                    "set_scroll_max",
                    lua.create_function(|_, _max: usize| Ok(())).unwrap(),
                )
                .unwrap();
                let theme = lua.create_table().unwrap();
                theme.set("primary", "#F7A8C4").unwrap();
                theme.set("accent", "#F8D090").unwrap();
                theme.set("danger", "#FF6E8A").unwrap();
                theme.set("text", "#F8EAF2").unwrap();
                theme.set("muted", "#C2A6C0").unwrap();
                ctx.set("theme", theme).unwrap();

                if panel_path == "lua/panels/telemetry.lua" {
                    let state = lua.create_table().unwrap();
                    let fields = lua.create_table().unwrap();
                    for (idx, key) in [
                        "os",
                        "host",
                        "kernel",
                        "uptime",
                        "boot_time",
                        "cpu",
                        "topology",
                        "cpu_usage",
                        "temp",
                        "ram",
                        "swap",
                        "gpu",
                        "disk_io",
                        "network",
                        "battery",
                        "fans",
                        "load",
                        "processes",
                        "threads",
                        "storage:/",
                    ]
                    .iter()
                    .enumerate()
                    {
                        fields.set(idx + 1, *key).unwrap();
                    }
                    state.set("fields", fields).unwrap();
                    ctx.set("state", state).unwrap();
                }

                render.call::<()>((canvas, ctx)).unwrap_or_else(|e| {
                    panic!("{panel_path} render failed ({label}, {w}x{h}): {e}")
                });
            }
        }
    }
}
