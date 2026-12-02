-- In-container Process Details Page for Sakura's `processes` container.
-- Rendered inside the SAME Canvas as `processes.lua` (`ctx.state.view == "details"`).
-- Uses ONLY Egotop's generic `egotop.processes({ filter = { pid = X } })` API.
-- Updates live while open; displays "Process terminated" (never fake zeros) if PID exits.

local M = {}

local function trunc(s, max_len)
    if not s or max_len <= 0 then return "" end
    if #s <= max_len then return s end
    if max_len <= 2 then return string.sub(s, 1, max_len) end
    return string.sub(s, 1, max_len - 1) .. "…"
end

function M.render(canvas, ctx, pid)
    local w = canvas.width
    local h = canvas.height
    if w < 20 or h < 5 then return end

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local gold = "#F8D090"
    local text = "#F8EAF2"
    local muted = "#C2A6C0"
    local danger = "#FF6E8A"

    canvas:text_region("details_back", 0, 0, "← Back (Esc / Backspace)", gold, nil)
    canvas:text(0, 1, string.rep("─", w), "#6D4C6E")

    if not pid then
        canvas:text(0, 2, "No process selected", muted)
        return
    end

    ctx.state = ctx.state or {}
    if ctx.state.details_bound_pid ~= pid and egotop and egotop.processes then
        ctx.state.details_bound_pid = pid
        ctx.state.details_view = egotop.processes({
            refresh_interval = 1000,
            filter = { pid = pid },
        })
    end

    local rows = ctx.state.details_view and ctx.state.details_view:get() or {}
    local p = rows[1]

    if not p then
        if ctx.set_scroll_max then ctx.set_scroll_max(0) end
        canvas:text(0, 3, string.format("PID %d — Process terminated", pid), danger)
        canvas:text(0, 5, "Press Esc or Backspace to return to the process list.", muted)
        return
    end

    local cpu_str = p.cpu and string.format("%.1f%%", p.cpu) or "Sampling..."
    local mem_str = p.memory_human or (p.memory and tostring(p.memory) .. " B") or "Unavailable"
    if p.memory_percent then
        mem_str = string.format("%s (%.1f%%)", mem_str, p.memory_percent)
    end

    local fields = {
        { "PID",     tostring(p.pid),                                  cyan },
        { "PPID",    p.ppid and tostring(p.ppid) or "Unavailable",     muted },
        { "Name",    p.name or "Unknown",                              text },
        { "Status",  p.status or "unknown",                            mint },
        { "User",    p.user or "Unavailable",                          text },
        { "CPU",     cpu_str,                                          gold },
        { "Memory",  mem_str,                                          mint },
        { "Threads", p.threads and tostring(p.threads) or "Unavailable", text },
        { "Exe",     p.exe or "Restricted / Unavailable",              muted },
    }

    local body_top = 2
    local body_avail = math.max(1, h - body_top)
    local total = #fields
    local needs_scroll = total > body_avail
    local vis = needs_scroll and math.max(1, body_avail - 1) or body_avail
    local max_scroll = math.max(0, total - vis)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    for i = 0, vis - 1 do
        local item = fields[scroll + i + 1]
        if not item then break end
        local y = body_top + i
        canvas:text(0, y, string.format("%-9s", item[1]), pink)
        canvas:text(9, y, "│ ", "#6D4C6E")
        canvas:text(11, y, trunc(item[2], w - 11), item[3])
    end

    if needs_scroll then
        canvas:text(0, h - 1, trunc("↑/↓ scroll details │ Esc/Backspace back", w), "#A989AA")
    end
end

return M
