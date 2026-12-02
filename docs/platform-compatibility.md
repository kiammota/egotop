# Egotop Cross-Platform Hardware & Metrics Compatibility (Linux & macOS)

Egotop uses a single cross-platform telemetry engine backed by a normalized `SystemProvider` abstraction (`src/system/contract.rs`). Platform-specific APIs are isolated inside `src/system/providers/`, so the UI, animation runtime, and Lua API remain 100% platform-agnostic.

## Architecture

```text
                 EGOTOP ENGINE (src/system/mod.rs + src/lua/metrics.rs)
                                   |
                       SystemProvider & MetricValue<T>
                           (src/system/contract.rs)
                                   |
             +---------------------+---------------------+
             |                                           |
       LinuxProvider                               MacOsProvider
  (src/system/providers/linux.rs)          (src/system/providers/macos.rs)
             |                                           |
  /proc, /sys, procfs, hwmon,               Mach (host_processor_info,
  power_supply, statvfs,                    host_statistics64), BSD sysctl,
  getifaddrs                                statvfs, getifaddrs, sw_vers, pmset
```

## Metric Support Matrix

| Metric | Linux (`LinuxProvider`) | macOS Intel (`x86_64`) | macOS Apple Silicon (`arm64`) | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **CPU Model & Cores** | Full (`/proc/cpuinfo`) | Full (`sysctl`) | Full (`sysctl`) | Includes logical & physical counts |
| **CPU Topology (P/E Cores)** | Physical/logical (`/sys/devices/system/cpu`) | Physical/logical (`hw.physicalcpu`) | Full (`hw.perflevel0`/`perflevel1`) | Exposes `cpu.topology` to Lua |
| **CPU Usage (Total & Per-Core)** | Full (`/proc/stat`) | Full (`host_processor_info`) | Full (`host_processor_info`) | Normalized `0.0..=100.0` % |
| **CPU Frequency (GHz)** | Full (`cpufreq` / `/proc/cpuinfo`) | Full (`hw.cpufrequency`) | `Unsupported` | Apple Silicon omits public sysctl frequency |
| **CPU Temperature (°C)** | Full (`hwmon` / `thermal_zone`) | `PermissionRequired` | `PermissionRequired` | Never fabricates `0°C` |
| **Thermal & Fan Sensors** | Full (`hwmon` `temp*_input`, `fan*_input`) | `PermissionRequired` | `PermissionRequired` | Private Apple SMC/IOHID APIs |
| **RAM (Total / Used / Avail)** | Full (`/proc/meminfo`) | Full (`hw.memsize` + `host_statistics64`) | Full (`hw.memsize` + `host_statistics64`) | Bytes + human-readable strings |
| **Compressed Memory** | `None` (not exposed by default) | Full (`compressor_page_count`) | Full (`compressor_page_count`) | Exposed via `memory.compressed` |
| **Swap (Total / Used)** | Full (`/proc/meminfo`) | Full (`vm.swapusage`) | Full (`vm.swapusage`) | Normalized bytes |
| **Storage / Disks** | Full (`/proc/mounts` + `statvfs`) | Full (`statvfs` APFS) | Full (`statvfs` APFS) | Deduplicates APFS root/data container |
| **Disk I/O Throughput** | Full (`/proc/diskstats`) | `Unsupported` | `Unsupported` | Requires IOKit `IOBlockStorageDriver` |
| **Network (RX/TX, IPv4, B/s)** | Full (`/proc/net/dev` + `getifaddrs`) | Full (`getifaddrs` `AF_LINK` + `AF_INET`) | Full (`getifaddrs` `AF_LINK` + `AF_INET`) | Skips loopback (`lo` / `lo0`) |
| **GPU Identification** | Full (`/sys/class/drm`, NVIDIA `/proc`) | Partial | Integrated Metal GPU (`Apple Silicon`) | Busy % & VRAM are Linux DRM/AMD/Intel |
| **Battery** | Full (`/sys/class/power_supply`) | Full (`pmset -g batt`, cached 15s) | Full (`pmset -g batt`, cached 15s) | Zero per-frame subprocess overhead |
| **Uptime & Load Average** | Full (`/proc/uptime`, `/proc/loadavg`) | Full (`kern.boottime`, `getloadavg`) | Full (`kern.boottime`, `getloadavg`) | Normalized seconds & 1m/5m/15m |
| **Process / Thread Counts** | Full (`/proc` PIDs + loadavg) | `None` | `None` | Future `libproc` expansion |

## Explicit Unavailable States (`MetricValue<T>`)

Unavailable metrics never return fake zeros. Every normalized status exposed to Lua (`cpu.temp_status`, `cpu.freq_status`, `sensors.cpu_temp_status`, `disk_io.status`) uses one of:

- `available`
- `unsupported`
- `temporarily_unavailable`
- `permission_required` (with human-readable `reason`)
- `collection_error` (with human-readable `reason`)

## Building & Installing

### Linux (`x86_64` / `aarch64`)
```bash
cargo test --all-targets
cargo install --path . --force --locked
```

### macOS (Apple Silicon `aarch64-apple-darwin` & Intel `x86_64-apple-darwin`)
```bash
xcode-select --install # if Command Line Tools are not installed
cargo test --all-targets
cargo install --path . --force --locked
```
