# Process Monitoring API (`egotop.processes`)

[← Metrics & Snapshots](metrics.md) · [Lua API Index](README.md) · [Events & Scroll →](events.md)

Egotop includes a non-blocking, cross-platform process monitoring subsystem in Rust (`src/system/processes.rs`) paired with a composable Lua API (`egotop.processes(options)`). Rust handles OS enumeration and CPU delta sampling on a dedicated background thread; Lua controls field selection, filtering, sorting, limiting, and rendering.

## Architecture & Live Sampling

- **Non-Blocking Background Thread**: `ProcessMonitor` enumerates processes on a dedicated thread (`egotop-proc-mon`)—Linux via `/proc/<pid>/{stat,status,exe}`, macOS via native `libproc` (`proc_listallpids`, `proc_pidinfo`, `proc_pidpath`).
- **Atomic Snapshots**: Each refresh publishes an immutable `Arc<ProcessSnapshot>` behind an `RwLock`. Rendering, animations, and input never block on OS I/O and never observe torn data.
- **Accurate CPU Sampling**: CPU percentage is calculated from elapsed per-PID CPU time deltas between consecutive refreshes. On the **initial sample** (or for a newly spawned process), `cpu` is `nil` (`meta.cpu_ready == false`) rather than fabricating misleading `0.0%` values.
- **Zero-Allocation Caching**: When no custom Lua predicate filter is attached and `snapshot.generation` has not changed since the last `:get()`, Egotop returns the cached Lua result table without reallocating rows.

---

## `egotop.processes(options?)`

Creates a composable `LuaProcessView` handle backed by the shared background process monitor.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `refresh_interval` / `refresh_interval_ms` | `integer` | No | `1000` | Background refresh interval in ms (`200..=60000`). |
| `fields` | `table<string>` | No | All 11 fields | Non-empty array of field names to expose on each process row. |
| `sort` | `table` | No | `{ field = "cpu", order = "desc" }` | `{ field = "<field>", order = "asc"\|"desc" }`. Unavailable (`nil`) values always sort to the bottom. |
| `limit` | `integer\|nil` | No | `nil` (all) | Maximum number of rows returned by `:get()` (`>= 1`). |
| `filter` | `table\|function` | No | `nil` | Declarative filter `{ name, user, status, pid, min_cpu, min_memory }` OR custom predicate `function(proc) -> boolean`. |

- **Returns**: `LuaProcessView` UserData handle.
- **Errors**: Rejects unknown keys, unknown field/sort names, invalid sort order, out-of-range `refresh_interval`, `limit < 1`, or invalid filter types with a clear Lua error.

### Handle Methods

| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `get` | `view:get()` | `table[]` | Returns 1-based array of matching, sorted, limited process tables. |
| `count` | `view:count()` | `integer` | Total matching processes (before `limit`). |
| `meta` | `view:meta()` | `table` | `{ generation, total, matched, cpu_ready, refresh_interval_ms, sampled_at_ms }`. |
| `set_sort` | `view:set_sort(field, order?)` | `nil` | Dynamically changes sort field/order and invalidates cache. |
| `set_limit` | `view:set_limit(limit?)` | `nil` | Dynamically sets or clears (`nil`) the row limit. |
| `set_refresh_interval` | `view:set_refresh_interval(ms)` | `nil` | Updates background refresh interval (`200..=60000` ms). |

---

## Available Process Fields

| Field | Type | Unit | Nullable? | Description |
| :--- | :--- | :--- | :--- | :--- |
| `pid` | `integer` | ID | No | Process ID. |
| `ppid` | `integer` | ID | Yes | Parent process ID. |
| `name` | `string` | — | No | Process name (`comm` / `pbi_name`). |
| `exe` | `string` | path | Yes | Executable path (`nil` when restricted by permissions). |
| `cpu` | `number` | `%` | Yes | CPU usage percentage (`nil` during initial sample or for newly spawned PIDs). |
| `memory` | `integer` | bytes | Yes | Resident set size (RSS) in bytes. |
| `memory_human` | `string` | formatted | Yes | Human-readable RSS (e.g., `"142.5 MiB"`). |
| `memory_percent` | `number` | `%` (`0..100`) | Yes | Percentage of total physical RAM. |
| `user` | `string` | — | Yes | Owner username (resolved via cached UID lookup; `nil` if inaccessible). |
| `status` | `string` | enum | No | `"running"`, `"sleeping"`, `"idle"`, `"stopped"`, `"zombie"`, `"dead"`, or `"unknown"`. |
| `threads` | `integer` | count | Yes | Thread count when exposed by the OS. |

---

## Building a Custom Process Table from Scratch

```lua
-- panels/my_processes.lua
local M = {}

function M.init(ctx)
    ctx.state.procs = egotop.processes({
        refresh_interval = 1000,
        fields = { "pid", "name", "cpu", "memory_human", "status" },
        sort = { field = "cpu", order = "desc" },
        limit = 30,
    })
end

function M.render(canvas, ctx)
    local rows = ctx.state.procs:get()
    canvas:text(0, 0, "   PID  PROCESS                 CPU     MEMORY   STATUS", ctx.theme.primary)
    for i, p in ipairs(rows) do
        if i >= canvas.height then break end
        local cpu = p.cpu and string.format("%5.1f%%", p.cpu) or "   -- "
        local line = string.format("%6d  %-20s %s  %9s  %s",
            p.pid, p.name:sub(1, 20), cpu, p.memory_human or "N/A", p.status)
        canvas:text(0, i, line, ctx.theme.text)
    end
end

return M
```

## Example in `packages/sakura`

`packages/sakura/panels/processes.lua` demonstrates a full, scrollable process table built exclusively on `egotop.processes(...)` with adaptive columns (`PID`, `PROCESS`, `CPU`, `MEMORY`, `STATUS`), truncation for long names, `"--"` during initial CPU sampling, and immediate viewport scrolling via `ctx.scroll` / `ctx.set_scroll_max`.
