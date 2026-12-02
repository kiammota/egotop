-- Responsive Live Telemetry panel:
--   1. Exploits all real metrics exposed by the Egotop engine (CPU + topology + per-core,
--      RAM + Swap + compressed memory, GPU + VRAM + driver, multi-mount storage + Disk I/O,
--      Network throughput + totals + per-interface stats + sparklines, thermals, fans, battery,
--      uptime, load, processes & threads).
--   2. Respects explicit availability states (never fabricates 0°C or fake values).
--   3. Redistributes metric pairs horizontally when height is tight and width allows.
--   4. Activates viewport scroll ONLY when logical rows truly exceed visible height.

local M = {}

local BLOCKS = { " ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█" }

local function clamp(v, lo, hi)
    if v < lo then return lo end
    if v > hi then return hi end
    return v
end

local function load_color(pct, theme)
    if pct >= 80 then
        return (theme and theme.danger) or "#FF6E8A"
    elseif pct >= 55 then
        return (theme and theme.accent) or "#F8D090"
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

local function fmt_status(status)
    if status == "permission_required" then
        return "Perm req"
    elseif status == "unsupported" then
        return "Unsupported"
    elseif status == "temporarily_unavailable" then
        return "Pending"
    elseif status == "collection_error" then
        return "Error"
    end
    return "N/A"
end

local function text_w(ctx, s)
    if not s then return 0 end
    if ctx and ctx.text_width then return ctx.text_width(s) end
    return #s
end

local function text_win(ctx, s, max_len, scroll_x)
    if not s or max_len <= 0 then return "" end
    if ctx and ctx.text_window then
        return ctx.text_window(s, max_len, scroll_x or 0)
    end
    if #s <= max_len then return s end
    if max_len <= 1 then return "…" end
    return string.sub(s, 1, max_len - 1) .. "…"
end

local function sparkline(canvas, x0, y, w, values, color, max_val)
    local avail = w - x0
    if avail <= 2 or not values or #values == 0 then return end
    if canvas.plot then
        canvas:plot({
            x = x0,
            y = y,
            w = avail,
            h = 1,
            values = values,
            min = 0.0,
            max = max_val,
            mode = "braille_area",
            gradient = { "#8AD8C4", color or "#F7A8C4", "#F8D090", "#FF6E8A" },
        })
        return
    end
    local n = #values
    local start_i = math.max(1, n - avail + 1)
    local ceiling = max_val
    if not ceiling or ceiling <= 0 then
        ceiling = 1
        for i = start_i, n do
            local v = values[i] or 0
            if v > ceiling then ceiling = v end
        end
    end
    local x = x0
    for i = start_i, n do
        if x >= w then break end
        local v = clamp(values[i] or 0, 0, ceiling)
        local bi = math.floor((v / ceiling) * (#BLOCKS - 1) + 0.5) + 1
        canvas:text(x, y, BLOCKS[bi], color)
        x = x + 1
    end
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 4 then
        return
    end

    local sys = ctx.sys or {}
    local cpu = sys.cpu or {}
    local topo = cpu.topology or {}
    local mem = sys.memory or {}
    local activity = sys.activity or {}
    local disks = sys.disks or {}
    local disk_io = sys.disk_io or {}
    local gpus = sys.gpus or {}
    local net = sys.network or {}
    local sensors = sys.sensors or {}
    local cpu_hist = sys.cpu_history or {}
    local mem_hist = sys.mem_history or {}
    local net_rx_hist = sys.net_rx_history or {}
    local net_tx_hist = sys.net_tx_history or {}
    local fmt_bytes = sys.format_bytes or function(n) return tostring(n or 0) .. " B" end

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local gold = "#F8D090"
    local muted = "#C2A6C0"
    local text = "#F8EAF2"
    local sep_col = "#6D4C6E"

    local cpu_pct = cpu.usage or 0.0
    local mem_pct = mem.usage or 0.0
    local temp_str = cpu.temp and string.format("%.1f°C", cpu.temp) or fmt_status(cpu.temp_status)
    local freq_str = cpu.freq_ghz and string.format("%.2f GHz", cpu.freq_ghz) or fmt_status(cpu.freq_status)

    local topo_str = ""
    if topo.performance_cores and topo.efficiency_cores then
        topo_str = string.format("%dP+%dE", topo.performance_cores, topo.efficiency_cores)
    elseif topo.physical_cores and topo.logical_cores then
        topo_str = string.format("%dc/%dt", topo.physical_cores, topo.logical_cores)
    elseif cpu.cores and cpu.cores > 0 then
        topo_str = string.format("%d thr", cpu.cores)
    end

    local tight_h = h < 14
    local wide_for_pair = tight_h and (w >= 84)
    local bar_w = tight_h and math.max(6, math.min(14, w - 16)) or math.max(8, math.min(24, w - 16))

    local max_scroll_x = 0
    local scroll_x = ctx.scroll_x or 0
    local function trunc(s, max_len)
        local sw = text_w(ctx, s)
        if max_len > 0 and sw > max_len then
            local ov = sw - max_len
            if ov > max_scroll_x then
                max_scroll_x = ov
            end
        end
        return text_win(ctx, s, max_len, scroll_x)
    end

    local entries = {}

    if wide_for_pair then
        -- Compact paired rows when height is short and width allows
        local half = math.floor((w - 2) / 2)
        local sb = math.max(4, math.min(10, half - 13))
        table.insert(entries, function(y)
            canvas:text(0, y, string.format("CPU %5.1f%% ", cpu_pct), pink)
            canvas:text(11, y, bar(cpu_pct, sb), load_color(cpu_pct, ctx.theme))
            canvas:text(half + 2, y, string.format("MEM %5.1f%% ", mem_pct), mint)
            canvas:text(half + 13, y, bar(mem_pct, sb), mint)
        end)
        table.insert(entries, function(y)
            canvas:text(0, y, trunc(string.format("Temp %s  Freq %s", temp_str, freq_str), half), gold)
            local m_str = string.format("%s/%s", mem.used_human or "0", mem.total_human or "0")
            if mem.compressed_human then
                m_str = m_str .. " (cmp " .. mem.compressed_human .. ")"
            end
            canvas:text(half + 2, y, trunc(m_str, w - half - 2), muted)
        end)
        table.insert(entries, function(y)
            local lstr = string.format("Load %.2f %.2f %.2f", activity.load1 or 0, activity.load5 or 0, activity.load15 or 0)
            canvas:text(0, y, trunc(lstr, half), text)
            local nstr = string.format("NET ↓%s ↑%s", fmt_rate(net.rx_bps or 0), fmt_rate(net.tx_bps or 0))
            canvas:text(half + 2, y, trunc(nstr, w - half - 2), cyan)
        end)
        local root_disk = disks["/"] or disks[1]
        table.insert(entries, function(y)
            if gpus[1] and gpus[1].name then
                local g_str = "GPU " .. gpus[1].name
                if gpus[1].busy then g_str = string.format("%s %.0f%%", g_str, gpus[1].busy) end
                canvas:text(0, y, trunc(g_str, half), pink)
            end
            if root_disk then
                canvas:text(
                    half + 2,
                    y,
                    trunc(string.format("DISK %.0f%% (%s/%s)", root_disk.usage or 0, root_disk.used_human or "?", root_disk.total_human or "?"), w - half - 2),
                    gold
                )
            end
        end)
    else
        -- ── Section 1: Processor & Load ──────────────────────────────────────────
        table.insert(entries, function(y)
            canvas:text(0, y, string.format("CPU  %5.1f%% ", cpu_pct), pink)
            canvas:text(12, y, bar(cpu_pct, bar_w), load_color(cpu_pct, ctx.theme))
        end)
        table.insert(entries, function(y)
            canvas:text(0, y, "Temp ", muted)
            canvas:text(5, y, trunc(temp_str, 11), gold)
            if w >= 26 then
                canvas:text(17, y, "Freq ", muted)
                canvas:text(22, y, trunc(freq_str, w - 22), cyan)
            end
        end)
        if topo_str ~= "" or topo.vendor or topo.architecture then
            table.insert(entries, function(y)
                local parts = {}
                if topo.vendor and topo.vendor ~= "Unknown" then table.insert(parts, topo.vendor) end
                if topo.architecture and topo.architecture ~= "unknown" then table.insert(parts, topo.architecture) end
                if topo_str ~= "" then table.insert(parts, topo_str) end
                canvas:text(0, y, "Topo ", muted)
                canvas:text(5, y, trunc(table.concat(parts, " │ "), w - 5), text)
            end)
        end
        table.insert(entries, function(y)
            local load_str = string.format("%.2f %.2f %.2f", activity.load1 or 0, activity.load5 or 0, activity.load15 or 0)
            local proc_parts = {}
            if activity.processes then table.insert(proc_parts, string.format("%dp", activity.processes)) end
            if activity.threads then table.insert(proc_parts, string.format("%dt", activity.threads)) end
            if activity.runnable_threads then table.insert(proc_parts, string.format("%d run", activity.runnable_threads)) end
            local full = (#proc_parts > 0) and (load_str .. " │ " .. table.concat(proc_parts, " ")) or load_str
            canvas:text(0, y, "Load ", muted)
            canvas:text(5, y, trunc(full, w - 5), text)
        end)
        if cpu.per_core and #cpu.per_core > 0 then
            table.insert(entries, function(y)
                canvas:text(0, y, "Core ", muted)
                local x = 5
                for i = 1, #cpu.per_core do
                    if x >= w then break end
                    local cp = clamp(cpu.per_core[i] or 0, 0, 100)
                    local bi = math.floor((cp / 100.0) * (#BLOCKS - 1) + 0.5) + 1
                    canvas:text(x, y, BLOCKS[bi], load_color(cp, ctx.theme))
                    x = x + 1
                end
            end)
        end

        -- ── Section 2: Memory, Swap & Compressed RAM ─────────────────────────────
        table.insert(entries, function(y)
            canvas:text(0, y, string.format("MEM  %5.1f%% ", mem_pct), mint)
            canvas:text(12, y, bar(mem_pct, bar_w), mint)
        end)
        table.insert(entries, function(y)
            local m_str = string.format("%s / %s", mem.used_human or "0 B", mem.total_human or "0 B")
            if mem.available then
                m_str = m_str .. string.format(" (avail %s)", fmt_bytes(mem.available))
            end
            canvas:text(0, y, trunc(m_str, w), muted)
        end)
        if (mem.swap_total and mem.swap_total > 0) or mem.compressed_human then
            table.insert(entries, function(y)
                local parts = {}
                if mem.swap_total and mem.swap_total > 0 then
                    table.insert(parts, string.format("Swap %s/%s", fmt_bytes(mem.swap_used or 0), fmt_bytes(mem.swap_total)))
                end
                if mem.compressed_human then
                    table.insert(parts, "Compressed " .. mem.compressed_human)
                end
                canvas:text(0, y, trunc(table.concat(parts, " │ "), w), muted)
            end)
        end

        -- ── Section 3: GPUs (Model, Driver, Busy %, VRAM) ────────────────────────
        for i = 1, #gpus do
            local g = gpus[i]
            if g and g.name then
                local label = (#gpus > 1) and string.format("GPU%d ", i - 1) or "GPU  "
                table.insert(entries, function(y)
                    local parts = { g.name }
                    if g.driver then table.insert(parts, "[" .. g.driver .. "]") end
                    if g.busy then table.insert(parts, string.format("%.0f%%", g.busy)) end
                    if g.vram_used and g.vram_total and g.vram_total > 0 then
                        table.insert(parts, string.format("VRAM %s/%s", fmt_bytes(g.vram_used), fmt_bytes(g.vram_total)))
                    elseif g.vram_total and g.vram_total > 0 then
                        table.insert(parts, "VRAM " .. fmt_bytes(g.vram_total))
                    end
                    canvas:text(0, y, label, pink)
                    canvas:text(5, y, trunc(table.concat(parts, " "), w - 5), text)
                end)
            end
        end

        -- ── Section 4: Storage Mounts & Disk I/O ─────────────────────────────────
        local max_disks = math.min(#disks, 3)
        for i = 1, max_disks do
            local d = disks[i]
            if d then
                table.insert(entries, function(y)
                    local dpct = d.usage or 0.0
                    local dbw = math.min(10, bar_w)
                    local mount_lbl = (d.mount == "/") and "DISK" or trunc(d.mount, 4)
                    canvas:text(0, y, string.format("%-4s %5.1f%% ", mount_lbl, dpct), gold)
                    canvas:text(12, y, bar(dpct, dbw), gold)
                    if w >= 26 then
                        canvas:text(
                            12 + dbw,
                            y,
                            trunc(string.format(" %s/%s (%s)", d.used_human or "?", d.total_human or "?", d.fs or ""), w - 12 - dbw),
                            muted
                        )
                    end
                end)
            end
        end
        if disk_io.status == "available" then
            table.insert(entries, function(y)
                local io_str = string.format(
                    "R %s  W %s (tot %s/%s)",
                    fmt_rate(disk_io.read_bps or 0),
                    fmt_rate(disk_io.write_bps or 0),
                    fmt_bytes(disk_io.read_bytes or 0),
                    fmt_bytes(disk_io.write_bytes or 0)
                )
                canvas:text(0, y, "I/O  ", gold)
                canvas:text(5, y, trunc(io_str, w - 5), muted)
            end)
        end

        -- ── Section 5: Network Totals, Per-Interface & Sparklines ────────────────
        table.insert(entries, function(y)
            local n_str = string.format(
                "↓ %s  ↑ %s (Σ %s / %s)",
                fmt_rate(net.rx_bps or 0),
                fmt_rate(net.tx_bps or 0),
                fmt_bytes(net.rx_bytes or 0),
                fmt_bytes(net.tx_bytes or 0)
            )
            canvas:text(0, y, "NET  ", cyan)
            canvas:text(5, y, trunc(n_str, w - 5), cyan)
        end)
        if net.interfaces and #net.interfaces > 0 then
            local shown = 0
            for i = 1, #net.interfaces do
                local iface = net.interfaces[i]
                if iface and iface.name and iface.name ~= "lo" and iface.name ~= "lo0" then
                    shown = shown + 1
                    if shown > 2 then break end
                    table.insert(entries, function(y)
                        local ip_part = iface.ipv4 and (" " .. iface.ipv4) or ""
                        local line = string.format(
                            "%s%s │ ↓%s ↑%s",
                            iface.name,
                            ip_part,
                            fmt_rate(iface.rx_bps or 0),
                            fmt_rate(iface.tx_bps or 0)
                        )
                        canvas:text(0, y, "  └ ", sep_col)
                        canvas:text(4, y, trunc(line, w - 4), muted)
                    end)
                end
            end
        end

        -- ── Section 6: Sensors (Battery, Fans, Additional Thermals) ──────────────
        if sensors.battery and sensors.battery.percent then
            table.insert(entries, function(y)
                local b = sensors.battery
                local state = b.charging and "Charging" or "Discharging"
                local parts = { string.format("%.0f%% (%s)", b.percent, state) }
                if b.power_watts then table.insert(parts, string.format("%.1fW", b.power_watts)) end
                if b.health_percent then table.insert(parts, string.format("Health %.0f%%", b.health_percent)) end
                canvas:text(0, y, "BAT  ", mint)
                canvas:text(5, y, trunc(table.concat(parts, " │ "), w - 5), text)
            end)
        end
        if sensors.fans and #sensors.fans > 0 then
            local fan_parts = {}
            for i = 1, math.min(#sensors.fans, 3) do
                local f = sensors.fans[i]
                if f and f.rpm then
                    table.insert(fan_parts, string.format("%s %d RPM", f.label or ("fan" .. i), f.rpm))
                end
            end
            if #fan_parts > 0 then
                table.insert(entries, function(y)
                    canvas:text(0, y, "FAN  ", cyan)
                    canvas:text(5, y, trunc(table.concat(fan_parts, " │ "), w - 5), muted)
                end)
            end
        end
        if sensors.thermals and #sensors.thermals > 0 then
            local th_parts = {}
            for i = 1, math.min(#sensors.thermals, 3) do
                local th = sensors.thermals[i]
                if th and th.temp then
                    table.insert(th_parts, string.format("%s %.0f°C", th.label or ("th" .. i), th.temp))
                end
            end
            if #th_parts > 0 then
                table.insert(entries, function(y)
                    canvas:text(0, y, "THM  ", gold)
                    canvas:text(5, y, trunc(table.concat(th_parts, " │ "), w - 5), muted)
                end)
            end
        end
    end

    -- ── Sparklines (Memory & Network RX/TX Histories) ────────────────────────────
    if #mem_hist > 0 then
        table.insert(entries, function(y)
            canvas:text(0, y, "MEM Hist ", mint)
            sparkline(canvas, 9, y, w, mem_hist, mint, 100)
        end)
    end
    if #net_rx_hist > 0 then
        table.insert(entries, function(y)
            canvas:text(0, y, "NET ↓    ", cyan)
            sparkline(canvas, 9, y, w, net_rx_hist, cyan, nil)
        end)
    end
    if #net_tx_hist > 0 then
        table.insert(entries, function(y)
            canvas:text(0, y, "NET ↑    ", pink)
            sparkline(canvas, 9, y, w, net_tx_hist, pink, nil)
        end)
    end

    -- Scroll ONLY if entries truly exceed height
    local total_rows = #entries
    local needs_scroll = total_rows > h
    local visible_h = needs_scroll and math.max(1, h - 1) or h
    local max_scroll = math.max(0, total_rows - visible_h)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    local y_used = 0
    for i = 0, visible_h - 1 do
        local idx = scroll + i + 1
        if idx > total_rows then break end
        entries[idx](i)
        y_used = i + 1
    end
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end

    if needs_scroll then
        local hint = string.format("↑/↓ scroll (%d-%d/%d)", scroll + 1, math.min(total_rows, scroll + visible_h), total_rows)
        canvas:text(0, h - 1, trunc(hint, w), "#A989AA")
        return
    end

    -- Real-time multi-row CPU History Graph anchored at bottom when space remains
    local graph_h = math.min(5, h - y_used - 2)
    if graph_h >= 2 then
        local peak, sum = 0.0, 0.0
        for i = 1, #cpu_hist do
            local v = cpu_hist[i] or 0.0
            if v > peak then peak = v end
            sum = sum + v
        end
        local avg = (#cpu_hist > 0) and (sum / #cpu_hist) or cpu_pct
        local title_y = h - graph_h - 1
        canvas:text(0, title_y, trunc(string.format("CPU History  avg %.0f%%  peak %.0f%%", avg, peak), w), pink)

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
