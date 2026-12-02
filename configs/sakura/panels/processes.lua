-- Responsive Live Process Table for Sakura Dashboard.
-- Consumes Egotop's generic `egotop.processes(...)` API with zero engine-specific coupling.
-- Displays all accessible processes sorted by CPU usage, with adaptive columns and immediate scroll.

local M = {}

local function trunc(s, max_len)
    if not s or max_len <= 0 then
        return ""
    end
    if #s <= max_len then
        return s
    end
    if max_len <= 2 then
        return string.sub(s, 1, max_len)
    end
    return string.sub(s, 1, max_len - 1) .. "…"
end

local function fmt_cpu(cpu)
    if cpu == nil then
        return "   -- "
    end
    return string.format("%5.1f%%", cpu)
end

local function fmt_mem(p)
    if p.memory_human then
        return p.memory_human
    end
    if p.memory == nil then
        return "N/A"
    end
    local m = p.memory
    if m < 1024 then
        return string.format("%d B", m)
    elseif m < 1024 * 1024 then
        return string.format("%.1f KiB", m / 1024)
    elseif m < 1024 * 1024 * 1024 then
        return string.format("%.1f MiB", m / (1024 * 1024))
    else
        return string.format("%.2f GiB", m / (1024 * 1024 * 1024))
    end
end

local function status_color(status)
    if status == "running" then
        return "#8AD8C4"
    elseif status == "zombie" or status == "dead" then
        return "#FF6E8A"
    elseif status == "stopped" then
        return "#F8D090"
    end
    return "#C2A6C0"
end

local function cpu_color(cpu)
    if cpu == nil then
        return "#A989AA"
    elseif cpu >= 60.0 then
        return "#FF6E8A"
    elseif cpu >= 25.0 then
        return "#F8D090"
    end
    return "#F7A8C4"
end

function M.init(ctx)
    ctx.state = ctx.state or {}
    if egotop and egotop.processes then
        ctx.state.proc_view = egotop.processes({
            refresh_interval = 1000,
            fields = {
                "pid",
                "name",
                "cpu",
                "memory",
                "memory_human",
                "status",
                "user",
            },
            sort = {
                field = "cpu",
                order = "desc",
            },
        })
    end
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 24 or h < 3 then
        return
    end

    ctx.state = ctx.state or {}
    if not ctx.state.proc_view and egotop and egotop.processes then
        M.init(ctx)
    end
    local view = ctx.state.proc_view
    if not view then
        canvas:text(0, 0, "Process monitor unavailable", "#A989AA")
        return
    end

    local entries = view:get()
    local meta = view:meta()
    local total = #entries

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local text = "#F8EAF2"
    local muted = "#C2A6C0"
    local sep_col = "#6D4C6E"

    -- Adaptive column layout based on available terminal width
    local show_status = (w >= 46)
    local pid_w = 7
    local cpu_w = 7
    local mem_w = 10
    local status_w = show_status and 9 or 0
    local gaps = show_status and 4 or 3
    local name_w = math.max(8, w - pid_w - cpu_w - mem_w - status_w - gaps)

    local x_pid = 0
    local x_name = x_pid + pid_w + 1
    local x_cpu = x_name + name_w + 1
    local x_mem = x_cpu + cpu_w + 1
    local x_status = x_mem + mem_w + 1

    -- Header row (y = 0)
    canvas:text(x_pid, 0, string.format("%7s", "PID"), pink)
    canvas:text(x_name, 0, trunc("PROCESS", name_w), pink)
    canvas:text(x_cpu, 0, string.format("%6s", "CPU"), pink)
    canvas:text(x_mem, 0, string.format("%9s", "MEMORY"), pink)
    if show_status then
        canvas:text(x_status, 0, trunc("STATUS", status_w), pink)
    end

    -- Separator row (y = 1)
    canvas:text(0, 1, string.rep("─", w), sep_col)

    local body_top = 2
    local body_avail = math.max(0, h - body_top)
    if body_avail == 0 then
        return
    end

    if total == 0 then
        if ctx.set_scroll_max then ctx.set_scroll_max(0) end
        canvas:text(0, body_top, "Collecting processes...", muted)
        return
    end

    -- Reserve bottom row for scroll/status footer when rows exceed available height
    local needs_scroll = total > body_avail
    local visible_rows = needs_scroll and math.max(1, body_avail - 1) or body_avail
    local max_scroll = math.max(0, total - visible_rows)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    for i = 0, visible_rows - 1 do
        local p = entries[scroll + i + 1]
        if not p then
            break
        end
        local y = body_top + i
        canvas:text(x_pid, y, string.format("%7d", p.pid or 0), cyan)
        canvas:text(x_name, y, trunc(p.name or "?", name_w), text)
        canvas:text(x_cpu, y, fmt_cpu(p.cpu), cpu_color(p.cpu))
        canvas:text(x_mem, y, string.format("%9s", trunc(fmt_mem(p), mem_w - 1)), mint)
        if show_status then
            canvas:text(x_status, y, trunc(p.status or "unknown", status_w), status_color(p.status))
        end
    end

    if needs_scroll then
        local first_v = scroll + 1
        local last_v = math.min(total, scroll + visible_rows)
        local cpu_note = (meta and not meta.cpu_ready) and " │ sampling CPU..." or ""
        local footer = string.format("↑/↓ scroll (%d-%d/%d procs)%s", first_v, last_v, total, cpu_note)
        canvas:text(0, h - 1, trunc(footer, w), "#A989AA")
    end
end

return M
