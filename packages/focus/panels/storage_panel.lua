-- Focus — Storage Panel
-- Mounted filesystems, used/available/total capacities, occupancy bars, and Disk I/O throughput.
local ui = require("panels.common")
local C = ui.C

local M = {}

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 14 or h < 2 then
        return
    end

    local sys = ctx.metrics or {}
    local disks = sys.disks or {}
    local dio = sys.disk_io or {}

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
    if dio.read_bps or dio.write_bps then
        table.insert(rows, function(y)
            local line = string.format("I/O   R %s  ·  W %s", ui.fmt_rate(dio.read_bps or 0), ui.fmt_rate(dio.write_bps or 0))
            canvas:text(0, y, fit(line, w), C.silver)
        end)
    end

    if #disks == 0 then
        table.insert(rows, function(y)
            canvas:text(0, y, "No mounted filesystems reported", C.muted)
        end)
    else
        for i = 1, #disks do
            local d = disks[i]
            if d then
                local pct = d.usage or 0.0
                local avail_str = d.available and ui.fmt_bytes(d.available) or "?"
                local used_str = d.used_human or "?"
                local total_str = d.total_human or "?"
                local mount = d.mount or "/"
                local fs = d.fs or ""

                table.insert(rows, function(y)
                    local pct_str = string.format("%5.1f%%", pct)
                    local bar_w = (w >= 32) and math.min(14, math.max(5, math.floor(w * 0.28))) or 0
                    local right_reserved = #pct_str + (bar_w > 0 and (bar_w + 2) or 0)
                    local mount_w = math.max(4, w - right_reserved - 1)
                    canvas:text(0, y, fit(mount, mount_w), C.text)
                    local px = w - #pct_str
                    canvas:text(px, y, pct_str, ui.mono_intensity(pct))
                    if bar_w > 0 then
                        ui.draw_bar(canvas, px - bar_w - 1, y, bar_w, pct / 100.0)
                    end
                end)

                table.insert(rows, function(y)
                    local detail = string.format("  %s / %s  (free %s)%s", used_str, total_str, avail_str, fs ~= "" and (" · " .. fs) or "")
                    canvas:text(0, y, fit(detail, w), C.muted)
                end)
            end
        end
    end

    local total = #rows
    local needs_scroll = total > h
    local visible_h = needs_scroll and math.max(1, h - 1) or h
    local max_scroll = math.max(0, total - visible_h)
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
        local hint = string.format("↑/↓ %d-%d/%d", scroll + 1, math.min(total, scroll + visible_h), total)
        canvas:text(0, h - 1, ui.text_win(ctx, hint, w, 0), C.dim)
    end
end

return M
