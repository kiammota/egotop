# Linux Platform Support

[← Documentation Hub](../README.md) · [macOS Support →](macos.md) · [Compatibility Matrix](../platform-compatibility.md)

On Linux (`x86_64` and `aarch64`), Egotop uses `LinuxProvider` (`src/system/providers/linux.rs`), backed directly by native kernel interfaces with zero external polling binaries required.

## Data Sources

| Domain | Linux Source | Notes |
| :--- | :--- | :--- |
| **CPU Model & Cores** | `/proc/cpuinfo` (`procfs`) | Cleaned model name + logical core count. |
| **CPU Topology** | `/sys/devices/system/cpu/cpu*/topology/{physical_package_id,core_id}` | Physical vs. logical core detection + vendor/architecture. |
| **CPU Usage (Total & Per-Core)** | `/proc/stat` (`procfs`) | Delta ticks between snapshots (`0.0..=100.0` %). |
| **CPU Frequency** | `/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq` -> `/proc/cpuinfo` | Normalized to GHz. |
| **CPU Temperature** | `/sys/class/hwmon` (`coretemp`, `k10temp`, `zenpower`, `cpu_thermal`, `acpitz`) -> `/sys/class/thermal` | Normalized from millidegrees to °C. |
| **Thermal & Fan Sensors** | `/sys/class/hwmon/hwmon*/temp*_input`, `fan*_input` | Populates `sensors.thermals` and `sensors.fans`. |
| **Memory & Swap** | `/proc/meminfo` (`procfs`) | Uses `MemAvailable` when present; falls back to `MemFree + Buffers + Cached`. |
| **GPU & VRAM** | `/sys/class/drm/card*/device/{gpu_busy_percent,mem_info_vram_*,uevent}`, `/proc/driver/nvidia/gpus` | Model, driver, discrete flag, busy %, VRAM used/total (AMD/Intel DRM; NVIDIA model via `/proc`). |
| **Storage Mounts** | `/proc/mounts` + `libc::statvfs` | Real filesystems (`ext4`, `btrfs`, `xfs`, `zfs`, `vfat`, `ntfs`, etc.), skipping pseudo-fs. |
| **Disk I/O** | `/proc/diskstats` | Aggregates real block devices (`sd*`, `nvme*n*`, `vd*`, `mmcblk*`) in bytes and B/s. |
| **Network** | `/proc/net/dev` + `libc::getifaddrs` (`AF_INET`) | Excludes `lo`; computes RX/TX B/s deltas, cumulative bytes, and IPv4. |
| **Battery** | `/sys/class/power_supply/BAT*` | Charge %, charging state, power draw (W), and battery health %. |
| **Uptime, Load & Processes** | `/proc/uptime`, `/proc/stat` (`btime`), `/proc/loadavg`, `/proc/<pid>` | Uptime, boot timestamp, 1m/5m/15m load, process count, threads, runnable threads. |
| **Displays & Desktop** | `/sys/class/drm/*/edid`, `XDG_CURRENT_DESKTOP`, `HYPRLAND_INSTANCE_SIGNATURE` | Detects Wayland/X11, Hyprland, GTK theme, icons, cursor, and packages. |

## Known Hardware Variations

- **NVIDIA GPU busy % / VRAM**: Linux DRM sysfs exposes `gpu_busy_percent` and `mem_info_vram_*` on `amdgpu` and modern Intel drivers; proprietary NVIDIA drivers do not expose those sysfs files without NVML, so `busy` and `vram_*` remain `nil` on NVIDIA.
- **Containers / VMs**: Thermal (`hwmon`) and battery (`power_supply`) entries may not exist inside VMs or containers; Egotop reports `unsupported` rather than fabricating zeros.
