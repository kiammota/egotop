-- Right Container Panel: Live Telemetry with real CPU utilization, temperature, frequency,
-- core info, memory utilization, and a continuously updated real CPU usage history graph.
local M = {}

local SPARK = { "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█" }
local MAX_HISTORY = 120

local function clamp(v, lo, hi)
    if v < lo then return lo end
    if v > hi then return hi end
    return v
end

local function bar(pct, width)
    local p = clamp(pct or 0, 0, 100)
    local filled = math.floor((p / 100.0) * width + 0.5)
    return string.rep("█", filled) .. string.rep("░", math.max(0, width - filled))
end

local function load_color(pct, theme)
    local p = pct or 0
    if p >= 80 then
        return (theme and theme.danger) or "#FF6E7F"
    elseif p >= 50 then
        return (theme and theme.accent) or "#FFD89B"
    else
        return (theme and theme.primary) or "#F7A8C4"
    end
end

function M.init(ctx)
    ctx.state.history = {}
    ctx.state.sample_accum = 0.0
end

function M.update(dt, elapsed, ctx)
    if not ctx.state.history then
        ctx.state.history = {}
        ctx.state.sample_accum = 0.0
    end
    ctx.state.sample_accum = (ctx.state.sample_accum or 0.0) + (dt or 0.05)
    -- Record real CPU telemetry at ~2 Hz (and immediately on first sample)
    if #ctx.state.history == 0 or ctx.state.sample_accum >= 0.5 then
        ctx.state.sample_accum = 0.0
        local cpu_usage = (ctx.sys and ctx.sys.cpu and ctx.sys.cpu.usage) or 0.0
        local hist = ctx.state.history
        hist[#hist + 1] = clamp(cpu_usage, 0.0, 100.0)
        if #hist > MAX_HISTORY then
            table.remove(hist, 1)
        end
    end
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w <= 0 or h <= 0 then return end

    local sys = ctx.sys or {}
    local cpu = sys.cpu or {}
    local mem = sys.memory or {}

    local pink = (ctx.theme and ctx.theme.primary) or "#F7A8C4"
    local cyan = (ctx.theme and ctx.theme.secondary) or "#88D4C8"
    local gold = (ctx.theme and ctx.theme.accent) or "#FFD89B"
    local text = (ctx.theme and ctx.theme.text) or "#F7EEF2"
    local muted = (ctx.theme and ctx.theme.muted) or "#A492AD"

    local cpu_pct = cpu.usage or 0.0
    local mem_pct = mem.usage or 0.0
    local temp_str = cpu.temp and string.format("%.1f°C", cpu.temp) or "N/A"
    local freq_str = cpu.freq_ghz and string.format("%.2f GHz", cpu.freq_ghz) or "N/A"
    local cores_str = cpu.cores and string.format("%d cores", cpu.cores) or "N/A"

    local bar_w = math.max(6, math.min(18, w - 16))
    local y = 0

    if y < h then
        canvas:text(0, y, string.format("CPU  %5.1f%% ", cpu_pct), pink)
        canvas:text(12, y, bar(cpu_pct, bar_w), load_color(cpu_pct, ctx.theme))
        y = y + 1
    end

    if y < h then
        canvas:text(0, y, "Temp ", muted)
        canvas:text(5, y, temp_str, gold)
        if w >= 22 then
            canvas:text(14, y, "Freq ", muted)
            canvas:text(19, y, freq_str, cyan)
        end
        y = y + 1
    end

    if y < h then
        canvas:text(0, y, "Core ", muted)
        canvas:text(5, y, cores_str, text)
        y = y + 1
    end

    -- Compact per-core mini telemetry bar row when real per-core data is available
    if y < h and cpu.per_core and #cpu.per_core > 0 then
        canvas:text(0, y, "Load ", muted)
        local x = 5
        for i = 1, #cpu.per_core do
            if x >= w then break end
            local cp = clamp(cpu.per_core[i] or 0, 0, 100)
            local idx = clamp(math.floor((cp / 100.0) * (#SPARK - 1) + 0.5) + 1, 1, #SPARK)
            canvas:put(x, y, SPARK[idx], load_color(cp, ctx.theme), nil, 1.0)
            x = x + 1
        end
        y = y + 1
    end

    if y < h then
        canvas:text(0, y, string.format("MEM  %5.1f%% ", mem_pct), cyan)
        canvas:text(12, y, bar(mem_pct, bar_w), cyan)
        y = y + 1
    end

    if y < h then
        local mem_detail = string.format(
            "%s / %s",
            mem.used_human or "?",
            mem.total_human or "?"
        )
        canvas:text(0, y, mem_detail, muted)
        y = y + 2
    end

    -- Real CPU Usage History Graph (multi-row block chart)
    local hist = ctx.state.history or {}
    if #hist == 0 then
        hist = { cpu_pct }
    end

    if y < h then
        local peak = 0.0
        local sum = 0.0
        for i = 1, #hist do
            sum = sum + hist[i]
            if hist[i] > peak then peak = hist[i] end
        end
        local avg = sum / #hist
        local hdr = string.format("CPU History  avg %.0f%%  peak %.0f%%", avg, peak)
        canvas:text(0, y, hdr, pink)
        y = y + 1
    end

    local graph_h = h - y
    if graph_h >= 1 then
        local cols = w
        local count = #hist
        for gx = 0, cols - 1 do
            -- Right-align newest real telemetry samples on the right edge of the graph
            local hist_idx = count - (cols - 1 - gx)
            local val = 0.0
            if hist_idx >= 1 and hist_idx <= count then
                val = hist[hist_idx]
            end
            local scaled = (clamp(val, 0.0, 100.0) / 100.0) * (graph_h * 8)
            local col = load_color(val, ctx.theme)
            for row = 0, graph_h - 1 do
                local py = (h - 1) - row
                local cell_fill = scaled - (row * 8)
                if cell_fill >= 8 then
                    canvas:put(gx, py, "█", col, nil, 1.0)
                elseif cell_fill > 0 then
                    local lvl = clamp(math.ceil(cell_fill), 1, 8)
                    canvas:put(gx, py, SPARK[lvl], col, nil, 1.0)
                elseif row == 0 then
                    canvas:put(gx, py, "▁", muted, nil, 0.45)
                end
            end
        end
    end
end

return M
