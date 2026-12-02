-- Focus — Memory Telemetry Panel
-- RAM used / total / available, percentage, Swap, compressed memory, and monochrome Braille history.
local ui = require("panels.common")
local C = ui.C

local M = {}

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 4 then
        return
    end

    ctx.state = ctx.state or {}
    local sys = ctx.metrics or {}
    local mem = sys.memory or {}
    local mem_hist = sys.mem_history or {}

    local raw_pct = mem.usage or 0.0
    local prev_pct = ctx.state.smooth_mem or raw_pct
    local smooth_pct = ui.lerp(prev_pct, raw_pct, 0.35)
    ctx.state.smooth_mem = smooth_pct

    local used_str = mem.used_human or "0 B"
    local total_str = mem.total_human or "0 B"
    local free_str = mem.free_human or "—"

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

    table.insert(rows, function(y)
        local head = string.format("RAM   %5.1f%% ", smooth_pct)
        canvas:text(0, y, head, ui.mono_intensity(smooth_pct))
        ui.draw_bar(canvas, #head, y, math.max(4, w - #head), smooth_pct / 100.0)
    end)

    table.insert(rows, function(y)
        canvas:text(0, y, fit(string.format("Used  %s / %s", used_str, total_str), w), C.text)
    end)

    table.insert(rows, function(y)
        local line = "Free  " .. free_str
        if mem.compressed_human then
            line = line .. "  ·  Cmp " .. mem.compressed_human
        end
        canvas:text(0, y, fit(line, w), C.silver)
    end)

    if mem.swap_total and mem.swap_total > 0 then
        local su = mem.swap_used or 0
        local spct = (su / mem.swap_total) * 100.0
        table.insert(rows, function(y)
            local head = string.format("SWAP  %5.1f%% ", spct)
            canvas:text(0, y, head, C.silver)
            ui.draw_bar(canvas, #head, y, math.max(4, w - #head), spct / 100.0)
        end)
        table.insert(rows, function(y)
            canvas:text(0, y, fit(string.format("Swap  %s / %s", ui.fmt_bytes(su), ui.fmt_bytes(mem.swap_total)), w), C.muted)
        end)
    else
        table.insert(rows, function(y)
            canvas:text(0, y, fit("Swap  Inactive", w), C.dim)
        end)
    end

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

    if graph_h >= 2 then
        local gy = h - graph_h
        local vals = (#mem_hist > 0) and mem_hist or { smooth_pct }
        canvas:plot({
            x = 0,
            y = gy,
            w = w,
            h = graph_h,
            values = vals,
            min = 0.0,
            max = 100.0,
            mode = "braille_area",
            gradient = { "#34343C", "#82828C", "#E8E8EC" },
            z = 0.4,
        })
        local cap = string.format("Memory History · %.0f%%", smooth_pct)
        canvas:text(0, gy, ui.text_win(ctx, cap, w, 0), C.muted)
    end
end

return M
