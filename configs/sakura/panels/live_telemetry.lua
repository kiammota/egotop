-- Expanded Live Telemetry panel: CPU%, Temp, Freq, Load Avg, Processes/Threads,
-- Per-Core mini bars, Memory & Swap bars, GPU telemetry, Disk usage, Network RX/TX,
-- and dual real-time CPU & Memory history sparklines.

local M = {}

local BLOCKS = { " ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█" }

local function clamp(v, lo, hi)
    if v < lo then return lo end
    if v > hi then return hi end
    return v
end

local function load_color(pct, theme)
    if pct >= 80 then
        return (theme and theme.error) or "#FF6E8A"
    elseif pct >= 55 then
        return (theme and theme.warning) or "#F8D090"
    else
        return (theme and theme.primary) or "#F7A8C4"
    end
end

local function bar(pct, width)
    local filled = math.floor((clamp(pct, 0, 100) / 100.0) * width + 0.5)
    return string.rep("█", filled) .. string.rep("░", math.max(0, width - filled))
end

local function fmt_rate(bps)
    if not bps or bps <= 0 then
        return "0 B/s"
    elseif bps < 1024 then
        return string.format("%.0f B/s", bps)
    elseif bps < 1024 * 1024 then
        return string.format("%.1f KiB/s", bps / 1024)
    else
        return string.format("%.2f MiB/s", bps / (1024 * 1024))
    end
end

local function trunc(s, max_len)
    if not s or max_len <= 0 then return "" end
    if #s <= max_len then return s end
    if max_len <= 3 then return string.sub(s, 1, max_len) end
    return string.sub(s, 1, max_len - 1) .. "…"
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 6 then
        return
    end

    local sys = ctx.sys or {}
    local cpu = sys.cpu or {}
    local mem = sys.memory or {}
    local activity = sys.activity or {}
    local disks = sys.disks or {}
    local gpus = sys.gpus or {}
    local net = sys.network or {}
    local cpu_hist = sys.cpu_history or {}
    local mem_hist = sys.mem_history or {}

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local gold = "#F8D090"
    local muted = "#C2A6C0"
    local text = "#F8EAF2"

    local cpu_pct = cpu.usage or 0.0
    local mem_pct = mem.usage or 0.0
    local temp_str = cpu.temp and string.format("%.1f°C", cpu.temp) or "N/A"
    local freq_str = cpu.freq_ghz and string.format("%.2f GHz", cpu.freq_ghz) or "N/A"
    local cores_str = cpu.cores and string.format("%d threads", cpu.cores) or "N/A"

    local bar_w = math.max(8, math.min(24, w - 16))
    local y = 0

    -- 1. CPU Headline + Bar
    if y < h then
        canvas:text(0, y, string.format("CPU  %5.1f%% ", cpu_pct), pink)
        canvas:text(12, y, bar(cpu_pct, bar_w), load_color(cpu_pct, ctx.theme))
        y = y + 1
    end

    -- 2. Temp + Frequency + Core Count
    if y < h then
        canvas:text(0, y, "Temp ", muted)
        canvas:text(5, y, temp_str, gold)
        if w >= 24 then
            canvas:text(14, y, "Freq ", muted)
            canvas:text(19, y, freq_str, cyan)
        end
        if w >= 36 then
            canvas:text(30, y, trunc(cores_str, w - 30), text)
        end
        y = y + 1
    end

    -- 3. Load Average + Process / Thread Counts
    if y < h then
        local l1 = activity.load1 or 0.0
        local l5 = activity.load5 or 0.0
        local l15 = activity.load15 or 0.0
        local load_str = string.format("%.2f  %.2f  %.2f", l1, l5, l15)
        canvas:text(0, y, "Load ", muted)
        canvas:text(5, y, load_str, text)
        if w >= 34 and activity.processes then
            local proc_str = string.format("Procs %d", activity.processes)
            if activity.threads then
                proc_str = proc_str .. string.format(" (%d thr)", activity.threads)
            end
            canvas:text(24, y, trunc(proc_str, w - 24), muted)
        end
        y = y + 1
    end

    -- 4. Per-Core Live Mini Load Bars
    if y < h and cpu.per_core and #cpu.per_core > 0 then
        canvas:text(0, y, "Core ", muted)
        local x = 5
        for i = 1, #cpu.per_core do
            if x >= w then break end
            local cp = clamp(cpu.per_core[i] or 0, 0, 100)
            local bi = math.floor((cp / 100.0) * (#BLOCKS - 1) + 0.5) + 1
            canvas:text(x, y, BLOCKS[bi], load_color(cp, ctx.theme))
            x = x + 1
        end
        y = y + 1
    end

    -- 5. Memory Usage + Bar + Used/Total + Swap
    if y < h then
        canvas:text(0, y, string.format("MEM  %5.1f%% ", mem_pct), mint)
        canvas:text(12, y, bar(mem_pct, bar_w), mint)
        y = y + 1
    end
    if y < h then
        local m_str = string.format("%s / %s", mem.used_human or "0 B", mem.total_human or "0 B")
        if mem.swap_total and mem.swap_total > 0 and sys.format_bytes then
            m_str = m_str .. string.format(
                "  │  Swap %s/%s",
                sys.format_bytes(mem.swap_used or 0),
                sys.format_bytes(mem.swap_total)
            )
        end
        canvas:text(0, y, trunc(m_str, w), muted)
        y = y + 1
    end

    -- 6. GPU Telemetry (if detected)
    if y < h and gpus[1] and gpus[1].name then
        local g = gpus[1]
        local g_info = g.name
        if g.busy then
            g_info = string.format("%s  %.0f%%", g_info, g.busy)
        end
        if g.vram_used and g.vram_total and g.vram_total > 0 and sys.format_bytes then
            g_info = g_info .. string.format(
                "  (%s/%s)",
                sys.format_bytes(g.vram_used),
                sys.format_bytes(g.vram_total)
            )
        end
        canvas:text(0, y, "GPU  ", pink)
        canvas:text(5, y, trunc(g_info, w - 5), text)
        y = y + 1
    end

    -- 7. Disk '/' Usage Bar
    local root_disk = disks["/"] or disks[1]
    if y < h and root_disk then
        local dpct = root_disk.usage or 0.0
        canvas:text(0, y, string.format("DISK %5.1f%% ", dpct), gold)
        canvas:text(12, y, bar(dpct, math.min(14, bar_w)), gold)
        if w >= 30 then
            local d_str = string.format(" %s/%s", root_disk.used_human or "?", root_disk.total_human or "?")
            canvas:text(12 + math.min(14, bar_w), y, trunc(d_str, w - 12 - math.min(14, bar_w)), muted)
        end
        y = y + 1
    end

    -- 8. Network Live Throughput (RX / TX)
    if y < h then
        local rx = fmt_rate(net.rx_bps or 0)
        local tx = fmt_rate(net.tx_bps or 0)
        canvas:text(0, y, "NET  ", cyan)
        canvas:text(5, y, trunc(string.format("↓ %s   ↑ %s", rx, tx), w - 5), cyan)
        y = y + 1
    end

    -- 9. Compact Memory History Sparkline (single row)
    if y + 1 < h and #mem_hist > 0 then
        y = y + 1
        canvas:text(0, y, "MEM History ", mint)
        local sx = 12
        local avail = w - sx
        if avail > 4 then
            local n = #mem_hist
            local start_i = math.max(1, n - avail + 1)
            local x = sx
            for i = start_i, n do
                if x >= w then break end
                local v = clamp(mem_hist[i] or 0, 0, 100)
                local bi = math.floor((v / 100.0) * (#BLOCKS - 1) + 0.5) + 1
                canvas:text(x, y, BLOCKS[bi], mint)
                x = x + 1
            end
        end
        y = y + 1
    end

    -- 10. Real-Time CPU History Graph (multi-row area sparkline anchored cleanly at bottom)
    local graph_h = math.min(5, h - y - 2)
    if graph_h >= 2 then
        local peak, sum = 0.0, 0.0
        for i = 1, #cpu_hist do
            local v = cpu_hist[i] or 0.0
            if v > peak then peak = v end
            sum = sum + v
        end
        local avg = (#cpu_hist > 0) and (sum / #cpu_hist) or cpu_pct
        local title_y = h - graph_h - 1
        canvas:text(
            0,
            title_y,
            trunc(string.format("CPU History  avg %.0f%%  peak %.0f%%", avg, peak), w),
            pink
        )

        local graph_top = title_y + 1
        local n = #cpu_hist
        local start_idx = math.max(1, n - w + 1)
        local span = math.max(1, n - start_idx + 1)
        local x_offset = math.max(0, w - span)

        for i = start_idx, n do
            local col_x = x_offset + (i - start_idx)
            if col_x >= 0 and col_x < w then
                local val = clamp(cpu_hist[i] or 0.0, 0.0, 100.0)
                local scaled = (val / 100.0) * graph_h
                for row = 0, graph_h - 1 do
                    local py = graph_top + (graph_h - 1 - row)
                    local cell_fill = clamp(scaled - row, 0.0, 1.0)
                    if cell_fill > 0.04 then
                        local bi = math.floor(cell_fill * (#BLOCKS - 1) + 0.5) + 1
                        canvas:text(col_x, py, BLOCKS[bi], load_color(val, ctx.theme))
                    end
                end
            end
        end
    end
end

return M
