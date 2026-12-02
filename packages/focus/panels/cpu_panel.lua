-- Focus — CPU Telemetry Panel
-- Real-time smoothed CPU utilization, frequency, temperature, topology, per-core meters,
-- and monochrome Braille area history plot.
local ui = require("panels.common")
local C = ui.C

local M = {}

local SPARK = { "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█" }

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 4 then
        return
    end

    ctx.state = ctx.state or {}
    local sys = ctx.metrics or {}
    local cpu = sys.cpu or {}
    local act = sys.activity or {}
    local cpu_hist = sys.cpu_history or {}
    local per_core = cpu.per_core or {}
    local topo = cpu.topology or {}

    local raw_pct = cpu.usage or 0.0
    local prev_pct = ctx.state.smooth_cpu or raw_pct
    local smooth_pct = ui.lerp(prev_pct, raw_pct, 0.35)
    ctx.state.smooth_cpu = smooth_pct

    local temp_str = cpu.temp and string.format("%.1f°C", cpu.temp) or "—"
    local freq_str = cpu.freq_ghz and string.format("%.2f GHz", cpu.freq_ghz) or "—"
    local topo_str = ""
    if topo.performance_cores and topo.efficiency_cores then
        topo_str = string.format("%dP+%dE", topo.performance_cores, topo.efficiency_cores)
    elseif topo.physical_cores and topo.logical_cores then
        topo_str = string.format("%dc/%dt", topo.physical_cores, topo.logical_cores)
    elseif cpu.cores and cpu.cores > 0 then
        topo_str = string.format("%d cores", cpu.cores)
    end

    local max_scroll_x = 0
    local scroll_x = ctx.scroll_x or 0
    local function fit(s, max_len)
        local sw = ui.text_w(ctx, s)
        if max_len > 0 and sw > max_len and (sw - max_len) > max_scroll_x then
            max_scroll_x = sw - max_len
        end
        return ui.text_win(ctx, s, max_len, scroll_x)
    end

    local rows = {}

    -- Row 0: Total CPU % + sleek bar
    table.insert(rows, function(y)
        local head = string.format("TOTAL %5.1f%% ", smooth_pct)
        canvas:text(0, y, head, ui.mono_intensity(smooth_pct))
        ui.draw_bar(canvas, #head, y, math.max(4, w - #head), smooth_pct / 100.0)
    end)

    -- Row 1: Frequency, Temperature, Topology
    table.insert(rows, function(y)
        local parts = { "Freq " .. freq_str, "Temp " .. temp_str }
        if topo_str ~= "" then
            table.insert(parts, topo_str)
        end
        canvas:text(0, y, fit(table.concat(parts, "  │  "), w), C.silver)
    end)

    -- Row 2: Load Average
    if act.load1 then
        table.insert(rows, function(y)
            local lstr = string.format("Load  %.2f  %.2f  %.2f", act.load1 or 0, act.load5 or 0, act.load15 or 0)
            canvas:text(0, y, fit(lstr, w), C.muted)
        end)
    end

    -- Per-core compact meters (supports up to all cores cleanly in rows)
    if #per_core > 0 then
        local cores_per_row = (w >= 40) and math.min(8, #per_core) or math.min(4, #per_core)
        local slot_w = math.max(5, math.floor(w / cores_per_row))
        for start_i = 1, #per_core, cores_per_row do
            local s_idx = start_i
            table.insert(rows, function(y)
                local col = 0
                for ci = s_idx, math.min(#per_core, s_idx + cores_per_row - 1) do
                    local cp = per_core[ci] or 0.0
                    local bi = math.max(1, math.min(8, math.floor((cp / 100.0) * 7.99) + 1))
                    local lbl = string.format("C%-2d", ci - 1)
                    if col + #lbl + 1 <= w then
                        canvas:text(col, y, lbl, C.dim)
                        canvas:text(col + #lbl, y, SPARK[bi], ui.mono_intensity(cp))
                    end
                    col = col + slot_w
                end
            end)
        end
    end

    -- Reserve bottom area for Braille history graph when height permits
    local graph_h = (h >= 8) and math.min(5, math.max(2, h - #rows - 1)) or 0
    local list_h = (graph_h > 0) and math.max(1, h - graph_h - 1) or h

    local total_rows = #rows
    local needs_scroll = total_rows > list_h
    local visible_h = needs_scroll and math.max(1, list_h - 1) or list_h
    local max_scroll = math.max(0, total_rows - visible_h)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    for i = 0, visible_h - 1 do
        local fn = rows[scroll + i + 1]
        if not fn then
            break
        end
        fn(i)
    end
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end

    if needs_scroll then
        local hint = string.format("↑/↓ cores (%d-%d/%d)", scroll + 1, math.min(total_rows, scroll + visible_h), total_rows)
        canvas:text(0, list_h - 1, ui.text_win(ctx, hint, w, 0), C.dim)
    end

    -- Monochrome Braille Area History Graph
    if graph_h >= 2 then
        local gy = h - graph_h
        local vals = (#cpu_hist > 0) and cpu_hist or { smooth_pct }
        canvas:plot({
            x = 0,
            y = gy,
            w = w,
            h = graph_h,
            values = vals,
            min = 0.0,
            max = 100.0,
            mode = "braille_area",
            gradient = { "#3A3A42", "#8E8E98", "#F2F2F4" },
            z = 0.4,
        })
        local cap = string.format("CPU History · %.0f%%", smooth_pct)
        canvas:text(0, gy, ui.text_win(ctx, cap, w, 0), C.muted)
    end
end

return M
