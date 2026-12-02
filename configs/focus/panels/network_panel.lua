-- Focus — Network Panel
-- Download/upload throughput, accumulated RX/TX totals, dual monochrome sparklines, and interfaces.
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
    local net = sys.network or {}
    local ifaces = net.interfaces or {}
    local rx_hist = sys.net_rx_history or {}
    local tx_hist = sys.net_tx_history or {}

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
        local rx_s = "↓ " .. ui.fmt_rate(net.rx_bps or 0)
        local tx_s = "↑ " .. ui.fmt_rate(net.tx_bps or 0)
        canvas:text(0, y, fit(rx_s .. "   " .. tx_s, w), C.white)
    end)

    if net.rx_bytes or net.tx_bytes then
        table.insert(rows, function(y)
            local tot = string.format(
                "Total  RX %s  ·  TX %s",
                ui.fmt_bytes(net.rx_bytes or 0),
                ui.fmt_bytes(net.tx_bytes or 0)
            )
            canvas:text(0, y, fit(tot, w), C.muted)
        end)
    end

    if #rx_hist > 1 and h >= 6 and w >= 20 then
        table.insert(rows, function(y)
            canvas:text(0, y, "RX ", C.silver)
            canvas:plot({
                x = 3,
                y = y,
                w = w - 3,
                h = 1,
                values = rx_hist,
                mode = "braille_line",
                gradient = { "#484852", "#D8D8DF" },
                z = 0.4,
            })
        end)
    end

    if #tx_hist > 1 and h >= 7 and w >= 20 then
        table.insert(rows, function(y)
            canvas:text(0, y, "TX ", C.muted)
            canvas:plot({
                x = 3,
                y = y,
                w = w - 3,
                h = 1,
                values = tx_hist,
                mode = "braille_line",
                gradient = { "#3A3A42", "#A4A4AE" },
                z = 0.4,
            })
        end)
    end

    local shown_if = 0
    for i = 1, #ifaces do
        local inf = ifaces[i]
        if inf and inf.name ~= "lo" and inf.name ~= "lo0" then
            shown_if = shown_if + 1
            table.insert(rows, function(y)
                local ip = inf.ipv4 and ("  " .. inf.ipv4) or ""
                local line = string.format(
                    "%s%s  ↓%s ↑%s",
                    inf.name,
                    ip,
                    ui.fmt_rate(inf.rx_bps or 0),
                    ui.fmt_rate(inf.tx_bps or 0)
                )
                canvas:text(0, y, fit(line, w), C.silver)
            end)
        end
    end
    if shown_if == 0 then
        table.insert(rows, function(y)
            canvas:text(0, y, "No active non-loopback interfaces", C.dim)
        end)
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
