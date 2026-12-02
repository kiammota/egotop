> **Note:** The complete, up-to-date Lua API & Metrics Reference has moved to [`../lua-api/metrics.md`](../lua-api/metrics.md).

# System metrics API

Rust collects system information and publishes the latest `SystemSnapshot` to Lua. The configuration VM exposes two equivalent functions:

```lua
local sys = egotop.sys()
local same_shape = egotop.metrics()
```

Both calls return a new Lua table representing the latest published snapshot. The API is read-only in the sense that it provides data tables and formatter functions, not setters for the system collector. Before the first collection, the top-level tables and history arrays are present but unavailable scalar values are omitted/nil.

## Snapshot structure

| Field | Contents |
| --- | --- |
| `os` | `distro`, `distro_id`, `kernel`, `arch`, `hostname`, `host_model`, `shell`, `terminal`. |
| `cpu` | `model`, `cores`, `freq_ghz`, `usage`, `temp`, and one-based `per_core` usage array. |
| `memory` | `total`, `used`, `available`, `usage`, `swap_total`, `swap_used`, and optional `total_human`, `used_human`. |
| `mem` | Alias of the `memory` table. |
| `disks` | One-based array and mount-path keys; each item has `mount`, `fs`, `total`, `used`, `available`, `usage`, `total_human`, `used_human`. |
| `gpus` | One-based array; each item has `name`, `driver`, `discrete`, `busy`, `vram_used`, `vram_total`. |
| `session` | `desktop`, `wm`, `type`, `display`, `cols`, `rows`, `hyprland`. |
| `activity` | `uptime`, `uptime_human`, `load1`, `load5`, `load15`, `processes`, `threads`. |
| `network` | Aggregate `rx_bps`, `tx_bps`, `rx_bytes`, `tx_bytes`, and `interfaces`. |
| `cpu_history` | One-based history sequence for CPU usage. |
| `mem_history` | One-based history sequence for memory usage. |
| `net_rx_history` | One-based receive-rate history sequence. |
| `net_tx_history` | One-based transmit-rate history sequence. |
| `time`, `date`, `datetime` | Local clock strings formatted as `%H:%M:%S`, `%Y-%m-%d`, and `%Y-%m-%d %H:%M:%S`. |
| `format_bytes` | Function `format_bytes(bytes)` returning a human-readable byte string. |
| `format_uptime` | Function `format_uptime(seconds)` returning a human-readable uptime string. |

Each `network.interfaces` entry is available both in a one-based sequence and by interface name. An interface has `name`, `rx_bps`, `tx_bps`, `rx_bytes`, `tx_bytes`, and `ipv4`. Despite the `bps` field names, the current collector calculates these rates from byte-counter deltas per second; they are bytes/second, not bits/second.

## Callback contexts

Container Canvas and Lua animation contexts also expose the latest snapshot as `ctx.sys` and `ctx.metrics`. These are convenience fields attached to the callback context; they have the same data shape as the functions above.

## Defensive access

Metric collection depends on the host environment and hardware. A missing device or unavailable kernel interface can result in nil values. Check each field before formatting it:

```lua
render = function(canvas, ctx)
    local usage = ctx.sys.cpu.usage
    local label = usage and (string.format("%.0f%%", usage)) or "N/A"
    canvas:text(0, 0, "CPU: " .. label, ctx.theme.primary)
end
```

Arrays use Lua's one-based indexing. Disk and network tables additionally support string keys for mount points and interface names.

The implementation is Linux-oriented; metric availability varies by hardware, driver, and session. See the [project overview](../project.md#current-limitations-verified-in-source).
