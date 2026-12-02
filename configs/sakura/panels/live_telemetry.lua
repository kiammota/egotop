-- Responsive Live Telemetry panel:
--   1. Redistributes metric pairs horizontally when height is tight and width allows.
--   2. Keeps vertical layout when narrow.
--   3. Compacts bar widths and spacing gracefully without sacrificing legibility.
--   4. Enables scroll ONLY when the telemetry lines truly exceed visible height.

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
    if w < 16 or h < 4 then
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
    local cores_str = cpu.cores and string.format("%d thr", cpu.cores) or "N/A"

    local tight_h = h < 14
    local wide_for_pair = tight_h and (w >= 52)
    local bar_w = tight_h and math.max(6, math.min(14, w - 16)) or math.max(8, math.min(24, w - 16))

    -- Build logical rows as render closures so we can compact horizontally or scroll cleanly
    local entries = {}

    if wide_for_pair then
        -- Rule 1: Redistribute horizontally into paired rows when height is short and width allows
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
                canvas:text(0, y, trunc("GPU " .. gpus[1].name, half), pink)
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
        -- Rule 2: Clean vertical stack when tall enough or narrow
        table.insert(entries, function(y)
            canvas:text(0, y, string.format("CPU  %5.1f%% ", cpu_pct), pink)
            canvas:text(12, y, bar(cpu_pct, bar_w), load_color(cpu_pct, ctx.theme))
        end)
        table.insert(entries, function(y)
            canvas:text(0, y, "Temp ", muted)
            canvas:text(5, y, temp_str, gold)
            if w >= 24 then
                canvas:text(14, y, "Freq ", muted)
                canvas:text(19, y, freq_str, cyan)
            end
            if w >= 34 then
                canvas:text(30, y, trunc(cores_str, w - 30), text)
            end
        end)
        table.insert(entries, function(y)
            local load_str = string.format("%.2f  %.2f  %.2f", activity.load1 or 0, activity.load5 or 0, activity.load15 or 0)
            canvas:text(0, y, "Load ", muted)
            canvas:text(5, y, load_str, text)
            if w >= 32 and activity.processes then
                canvas:text(24, y, trunc(string.format("Procs %d", activity.processes), w - 24), muted)
            end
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
        table.insert(entries, function(y)
            canvas:text(0, y, string.format("MEM  %5.1f%% ", mem_pct), mint)
            canvas:text(12, y, bar(mem_pct, bar_w), mint)
        end)
        table.insert(entries, function(y)
            local m_str = string.format("%s / %s", mem.used_human or "0 B", mem.total_human or "0 B")
            if mem.swap_total and mem.swap_total > 0 and sys.format_bytes then
                m_str = m_str .. string.format(" │ Swap %s/%s", sys.format_bytes(mem.swap_used or 0), sys.format_bytes(mem.swap_total))
            end
            canvas:text(0, y, trunc(m_str, w), muted)
        end)
        if gpus[1] and gpus[1].name then
            table.insert(entries, function(y)
                local g = gpus[1]
                local g_info = g.name
                if g.busy then g_info = string.format("%s %.0f%%", g_info, g.busy) end
                canvas:text(0, y, "GPU  ", pink)
                canvas:text(5, y, trunc(g_info, w - 5), text)
            end)
        end
        local root_disk = disks["/"] or disks[1]
        if root_disk then
            table.insert(entries, function(y)
                local dpct = root_disk.usage or 0.0
                local dbw = math.min(12, bar_w)
                canvas:text(0, y, string.format("DISK %5.1f%% ", dpct), gold)
                canvas:text(12, y, bar(dpct, dbw), gold)
                if w >= 28 then
                    canvas:text(12 + dbw, y, trunc(string.format(" %s/%s", root_disk.used_human or "?", root_disk.total_human or "?"), w - 12 - dbw), muted)
                end
            end)
        end
        table.insert(entries, function(y)
            canvas:text(0, y, "NET  ", cyan)
            canvas:text(5, y, trunc(string.format("↓ %s  ↑ %s", fmt_rate(net.rx_bps or 0), fmt_rate(net.tx_bps or 0)), w - 5), cyan)
        end)
    end

    if #mem_hist > 0 then
        table.insert(entries, function(y)
            canvas:text(0, y, "MEM Hist ", mint)
            local sx = 9
            local avail = w - sx
            if avail > 3 then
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
        end)
    end

    -- Rule 4: Scroll ONLY if entries truly exceed height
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
