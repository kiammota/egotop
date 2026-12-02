# macOS Platform Support

[← Documentation Hub](../README.md) · [Linux Support →](linux.md) · [Compatibility Matrix](../platform-compatibility.md)

On macOS (`aarch64-apple-darwin` for Apple Silicon and `x86_64-apple-darwin` for Intel Macs), Egotop uses `MacOsProvider` (`src/system/providers/macos.rs`) built directly on Mach kernel APIs and BSD interfaces—without emulating `/proc` or requiring Homebrew tools.

## Data Sources

| Domain | macOS Source | Notes |
| :--- | :--- | :--- |
| **OS & Host** | `sw_vers`, `sysctlbyname("kern.osrelease" / "kern.hostname" / "hw.model")` | Reports `macOS <version>`, `Darwin <release>`, and Mac model ID. |
| **CPU Model & Topology** | `sysctlbyname("machdep.cpu.brand_string")`, `hw.ncpu`, `hw.physicalcpu`, `hw.perflevel0.physicalcpu`, `hw.perflevel1.physicalcpu` | Exposes P-cores and E-cores on Apple Silicon via `cpu.topology`. |
| **CPU Usage (Total & Per-Core)** | Mach `host_processor_info(PROCESSOR_CPU_LOAD_INFO)` + `vm_deallocate` | Delta ticks across user, system, nice, and idle states (`0.0..=100.0` %). |
| **CPU Frequency** | `sysctlbyname("hw.cpufrequency")` / `hw.cpufrequency_max` | Available on Intel Macs; reports `unsupported` on Apple Silicon (no public sysctl). |
| **Memory & Compressed RAM** | `sysctlbyname("hw.memsize")` + Mach `host_statistics64(HOST_VM_INFO64)` | Computes active + wired + compressed memory; exposes `memory.compressed` & `memory.compressed_human`. |
| **Swap** | `sysctlbyname("vm.swapusage")` (`xsw_usage`) | Total and used swap in bytes. |
| **Storage** | `libc::statvfs` on `/` (fallback `/System/Volumes/Data`) | Deduplicates the shared APFS container. |
| **Network** | `libc::getifaddrs` (`AF_LINK` `if_data` + `AF_INET`) | Excludes `lo*`; reports RX/TX B/s, cumulative bytes, and IPv4 per interface (`en0`, etc.). |
| **GPU** | Apple Silicon SoC identification | Reports integrated Metal GPU on Apple Silicon. |
| **Battery** | `pmset -g batt` (cached every 15 seconds) | Charge % and charging status without per-frame subprocess overhead. |
| **Uptime & Load** | `sysctlbyname("kern.boottime")`, `libc::getloadavg` | Boot timestamp, uptime seconds, and 1m/5m/15m load averages. |

## Hardware & Permission Limitations

Egotop never fabricates `0°C` or `0 RPM` when macOS restricts hardware access:

- **CPU Temperature & Fan RPM**: Direct reading requires private Apple SMC / IOHID / IOKit APIs or elevated privileges. `cpu.temp` is `nil`, `cpu.temp_status` is `"permission_required"`, and `sensors.cpu_temp_reason` explains the restriction.
- **Disk I/O Throughput**: `disk_io.status` is `"unsupported"` (requires IOKit `IOBlockStorageDriver` bindings planned for future releases).
- **Process / Thread Counts**: `activity.processes` and `activity.threads` are `nil` on macOS (future `libproc` expansion).
