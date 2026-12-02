# System Metrics & Snapshots Reference

[← Canvas & Drawing](canvas.md) · [Lua API Index](README.md) · [Backgrounds →](backgrounds.md)

Rust collects hardware and OS telemetry via the native `SystemProvider` (`LinuxProvider` on Linux, `MacOsProvider` on macOS) and publishes a normalized snapshot to Lua on every refresh cycle (`refresh_rate_ms`).

## Accessing the Snapshot

- **Anywhere in `egotop.lua` or isolated VMs**: `local sys = egotop.sys()` (or its exact alias `egotop.metrics()`).
- **Inside panel / effect / animation callbacks**: `local sys = ctx.sys` (or `ctx.metrics`).

Before the first collection tick, all top-level tables (`os`, `cpu`, `memory`, `mem`, `disks`, `gpus`, `session`, `activity`, `network`, `sensors`, `disk_io`, and `*_history`) exist as empty tables with status labels set to `"temporarily_unavailable"`, so defensive Lua code never crashes on startup.

## Explicit Availability States (`*_status`)

Unavailable metrics never fabricate `0°C` or `0 RPM`. Every status field uses one of five normalized strings:

| Status Value | Meaning |
| :--- | :--- |
| `"available"` | Real value collected and present. |
| `"unsupported"` | Hardware or OS does not expose this metric (e.g., Apple Silicon CPU frequency, macOS disk I/O). |
| `"temporarily_unavailable"` | Metric requires two samples (e.g., first CPU tick delta) or has not been sampled yet. |
| `"permission_required"` | Restricted by OS entitlements or privileges (e.g., Apple SMC/IOHID thermal/fan sensors). |
| `"collection_error"` | Kernel/API read failed at runtime. |

---

## Complete Field Reference

### 1. `sys.cpu`
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `cpu.model` | `string` | — | Yes | Cleaned processor brand string (e.g., `"Apple M3 Pro"`, `"AMD Ryzen 9 7950X"`). |
| `cpu.cores` | `integer` | count | No | Logical CPU thread count. |
| `cpu.freq_ghz` | `number` | GHz | Yes | Current/max frequency in GHz (`nil` on Apple Silicon). |
| `cpu.usage` | `number` | `%` (`0..100`) | Yes | Aggregate CPU utilization percentage across all cores. |
| `cpu.per_core` | `table<integer, number>` | `%` (`0..100`) | No (may be empty) | 1-based array of per-logical-core utilization percentages. |
| `cpu.temp` | `number` | `°C` | Yes | Primary CPU package/die temperature (`nil` when `permission_required` or `unsupported`). |
| `cpu.usage_status` | `string` | enum | No | Availability status for `cpu.usage`. |
| `cpu.temp_status` | `string` | enum | No | Availability status for `cpu.temp`. |
| `cpu.freq_status` | `string` | enum | No | Availability status for `cpu.freq_ghz`. |
| `cpu.topology.architecture` | `string` | enum | No | `"x86_64"`, `"arm64"`, or `"unknown"`. |
| `cpu.topology.vendor` | `string` | enum | No | `"Intel"`, `"AMD"`, `"Apple"`, `"ARM"`, or `"Unknown"`. |
| `cpu.topology.physical_cores` | `integer` | count | Yes | Physical core count. |
| `cpu.topology.logical_cores` | `integer` | count | No | Logical thread count. |
| `cpu.topology.performance_cores` | `integer` | count | Yes | P-core count (populated on Apple Silicon via `hw.perflevel0.physicalcpu`). |
| `cpu.topology.efficiency_cores` | `integer` | count | Yes | E-core count (populated on Apple Silicon via `hw.perflevel1.physicalcpu`). |

### 2. `sys.memory` (alias: `sys.mem`)
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `memory.total` | `integer` | bytes | Yes | Total physical RAM. |
| `memory.used` | `integer` | bytes | Yes | Used RAM (Linux: `total - available`; macOS: active + wired + compressed). |
| `memory.available` | `integer` | bytes | Yes | Available/reclaimable RAM. |
| `memory.usage` | `number` | `%` (`0..100`) | Yes | `(used / total) * 100`. |
| `memory.total_human` | `string` | formatted | Yes | Human-readable total RAM (e.g., `"32.0 GiB"`). |
| `memory.used_human` | `string` | formatted | Yes | Human-readable used RAM. |
| `memory.swap_total` | `integer` | bytes | Yes | Total swap size (`nil` if no swap configured). |
| `memory.swap_used` | `integer` | bytes | Yes | Used swap size. |
| `memory.compressed` | `integer` | bytes | Yes | Compressed memory pages in bytes (macOS Mach VM compressor; `nil` on Linux). |
| `memory.compressed_human` | `string` | formatted | Yes | Human-readable compressed memory (macOS). |

### 3. `sys.gpus` (1-based array)
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `gpus[i].name` | `string` | — | Yes | GPU model name (e.g., `"Apple M3 Pro Integrated GPU"`, `"RTX 4070"`). |
| `gpus[i].driver` | `string` | — | Yes | Driver/API name (`"amdgpu"`, `"i915"`, `"nvidia"`, `"Metal"`). |
| `gpus[i].discrete` | `boolean` | — | Yes | `true` for discrete GPUs, `false` for integrated. |
| `gpus[i].busy` | `number` | `%` (`0..100`) | Yes | GPU utilization percentage (Linux DRM sysfs; `nil` on NVIDIA/macOS). |
| `gpus[i].vram_used` | `integer` | bytes | Yes | Used VRAM (Linux DRM sysfs). |
| `gpus[i].vram_total` | `integer` | bytes | Yes | Total VRAM (Linux DRM sysfs). |

### 4. `sys.disks` (1-based array AND indexed by mount path, e.g., `sys.disks["/"]`)
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `disks[i].mount` | `string` | path | No | Mount point (e.g., `"/"`, `"/home"`). |
| `disks[i].fs` | `string` | — | No | Filesystem type (`"ext4"`, `"btrfs"`, `"apfs"`, etc.). |
| `disks[i].total` | `integer` | bytes | No | Total partition capacity. |
| `disks[i].used` | `integer` | bytes | No | Used space. |
| `disks[i].available` | `integer` | bytes | No | Available space for unprivileged users. |
| `disks[i].usage` | `number` | `%` (`0..100`) | No | Used percentage. |
| `disks[i].total_human` | `string` | formatted | No | Human-readable total capacity. |
| `disks[i].used_human` | `string` | formatted | No | Human-readable used capacity. |

### 5. `sys.disk_io`
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `disk_io.status` | `string` | enum | No | `"available"` on Linux (`/proc/diskstats`), `"unsupported"` on macOS. |
| `disk_io.read_bytes` | `integer` | bytes | Yes | Cumulative bytes read across block devices (present when `available`). |
| `disk_io.write_bytes` | `integer` | bytes | Yes | Cumulative bytes written across block devices. |
| `disk_io.read_bps` | `integer` | bytes/s | Yes | Current read throughput in **bytes per second**. |
| `disk_io.write_bps` | `integer` | bytes/s | Yes | Current write throughput in **bytes per second**. |

### 6. `sys.network`
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `network.rx_bps` | `integer` | bytes/s | No | Aggregate download rate in **bytes/second** (not bits/s). |
| `network.tx_bps` | `integer` | bytes/s | No | Aggregate upload rate in **bytes/second**. |
| `network.rx_bytes` | `integer` | bytes | No | Cumulative bytes received across non-loopback interfaces. |
| `network.tx_bytes` | `integer` | bytes | No | Cumulative bytes transmitted across non-loopback interfaces. |
| `network.interfaces` | `table` | — | No | 1-based array AND name-indexed map (`network.interfaces["en0"]`). Each entry has `name`, `ipv4` (nullable), `rx_bps`, `tx_bps`, `rx_bytes`, `tx_bytes`. |

### 7. `sys.sensors`
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `sensors.cpu_temp_status` | `string` | enum | No | Mirrors `cpu.temp_status`. |
| `sensors.cpu_temp_reason` | `string` | — | Yes | Human-readable reason when `permission_required` or `collection_error`. |
| `sensors.thermals` | `table` | — | No | 1-based array of `{ label: string, temp: number?, status: string }` (°C; Linux `hwmon`). |
| `sensors.fans` | `table` | — | No | 1-based array of `{ label: string, rpm: integer?, status: string }` (RPM; Linux `hwmon`). |
| `sensors.battery` | `table` | — | Yes | Present on laptops/UPS: `{ percent: number?, percent_status: string, charging: boolean?, power_watts: number?, health_percent: number? }`. |

### 8. `sys.activity`
| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `activity.uptime` | `integer` | seconds | Yes | System uptime in seconds. |
| `activity.uptime_human` | `string` | formatted | Yes | Formatted uptime (e.g., `"2d 4h 15m"`). |
| `activity.boot_time` | `string` | timestamp | Yes | Local boot timestamp (`YYYY-MM-DD HH:MM:SS`). |
| `activity.load1` / `load5` / `load15` | `number` | load avg | Yes | 1-, 5-, and 15-minute load averages. |
| `activity.processes` | `integer` | count | Yes | Total processes (Linux `/proc`; `nil` on macOS). |
| `activity.threads` | `integer` | count | Yes | Total kernel threads (Linux; `nil` on macOS). |
| `activity.runnable_threads` | `integer` | count | Yes | Currently runnable threads (Linux; `nil` on macOS). |

### 9. `sys.os` & `sys.session`
- **`sys.os`**: `distro`, `distro_id`, `kernel`, `arch`, `hostname`, `host_model`, `username`, `shell`, `terminal`, `terminal_font`, `locale`, `gtk_theme`, `icons`, `ui_font`, `cursor_theme`, `packages` (`{ { manager, count }, ... }`), `packages_human`, `displays` (`{ { name, resolution, refresh_hz, size_inches, internal }, ... }`).
- **`sys.session`**: `desktop`, `wm`, `type`, `display`, `cols`, `rows`, `hyprland` (`boolean`).

### 10. Histories & Helpers
- `sys.cpu_history`, `sys.mem_history`: 1-based arrays (up to 60 samples, `0..100` %).
- `sys.net_rx_history`, `sys.net_tx_history`: 1-based arrays (up to 60 samples, KiB/s).
- `sys.format_bytes(bytes)` -> `string` (e.g., `"1.50 GiB"`).
- `sys.format_uptime(seconds)` -> `string` (e.g., `"3h 12m 05s"`).
- `sys.time`, `sys.date`, `sys.datetime`: formatted local clock strings.
