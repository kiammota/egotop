-- Shared monochrome helpers for Focus dashboard panels.
local M = {}

M.C = {
    bg = "#0B0B0D",
    bg_alt = "#131317",
    bg_sel = "#1E1E24",
    white = "#F2F2F4",
    text = "#EDEDEF",
    silver = "#B4B4BC",
    muted = "#72727A",
    dim = "#45454D",
    sep = "#2A2A31",
    bar_empty = "#232329",
}

function M.text_w(ctx, s)
    if not s then
        return 0
    end
    if ctx and ctx.text_width then
        return ctx.text_width(s)
    end
    return #s
end

function M.text_win(ctx, s, max_len, scroll_x)
    if not s or max_len <= 0 then
        return ""
    end
    if ctx and ctx.text_window then
        return ctx.text_window(s, max_len, scroll_x or 0)
    end
    if #s <= max_len then
        return s
    end
    if max_len <= 1 then
        return "…"
    end
    return string.sub(s, 1, max_len - 1) .. "…"
end

function M.lerp(a, b, t)
    return a + (b - a) * math.max(0.0, math.min(1.0, t))
end

function M.fmt_rate(bps)
    if not bps or bps < 0 then
        return "0 B/s"
    end
    if bps < 1024 then
        return string.format("%.0f B/s", bps)
    elseif bps < 1024 * 1024 then
        return string.format("%.1f KB/s", bps / 1024)
    elseif bps < 1024 * 1024 * 1024 then
        return string.format("%.2f MB/s", bps / (1024 * 1024))
    else
        return string.format("%.2f GB/s", bps / (1024 * 1024 * 1024))
    end
end

function M.fmt_bytes(bytes)
    if not bytes or bytes < 0 then
        return "0 B"
    end
    if bytes < 1024 then
        return string.format("%.0f B", bytes)
    elseif bytes < 1024 * 1024 then
        return string.format("%.1f KiB", bytes / 1024)
    elseif bytes < 1024 * 1024 * 1024 then
        return string.format("%.1f MiB", bytes / (1024 * 1024))
    elseif bytes < 1024 * 1024 * 1024 * 1024 then
        return string.format("%.2f GiB", bytes / (1024 * 1024 * 1024))
    else
        return string.format("%.2f TiB", bytes / (1024 * 1024 * 1024 * 1024))
    end
end

function M.fmt_uptime(secs)
    if not secs or secs <= 0 then
        return "N/A"
    end
    local d = math.floor(secs / 86400)
    local h = math.floor((secs % 86400) / 3600)
    local m = math.floor((secs % 3600) / 60)
    if d > 0 then
        return string.format("%dd %dh %dm", d, h, m)
    elseif h > 0 then
        return string.format("%dh %dm", h, m)
    else
        return string.format("%dm", m)
    end
end

function M.mono_intensity(pct)
    if not pct or pct < 35 then
        return M.C.silver
    elseif pct < 75 then
        return M.C.text
    else
        return M.C.white
    end
end

function M.draw_bar(canvas, x, y, w, ratio)
    if w < 3 then
        return
    end
    canvas:bar({
        x = x,
        y = y,
        w = w,
        ratio = math.max(0.0, math.min(1.0, ratio or 0.0)),
        filled_char = "━",
        empty_char = "─",
        gradient = { "#5A5A63", "#A4A4AE", "#F2F2F4" },
        empty_color = M.C.bar_empty,
        z = 0.5,
    })
end

return M
