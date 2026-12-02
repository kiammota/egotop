# Guide: Working with Metrics

[← Building Layouts](building-layouts.md) · [Metrics Reference](../lua-api/metrics.md) · [Next: Creating Animations →](creating-animations.md)

## Defensive Access & Status Labels

Always handle optional fields gracefully and inspect `*_status` fields when distinguishing unavailable metrics:

```lua
local function fmt_temp(cpu)
    if cpu.temp then
        return string.format("%.1f°C", cpu.temp)
    elseif cpu.temp_status == "permission_required" then
        return "Permission required"
    elseif cpu.temp_status == "unsupported" then
        return "Unsupported"
    end
    return "Pending"
end
```

## Using Histories & Formatting Helpers

Use `ctx.sys.format_bytes(bytes)` and `ctx.sys.format_uptime(secs)` instead of reimplementing unit conversions, and render `cpu_history`, `mem_history`, `net_rx_history`, and `net_tx_history` with Unicode block characters (`▁▂▃▄▅▆▇█`). See `packages/sakura/panels/live_telemetry.lua` for a production reference.
