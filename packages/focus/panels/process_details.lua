-- Focus — Process Details Page (Container-scoped page stack drill-down)
local ui = require("panels.common")
local C = ui.C

local M = {}

local function get_proc(ctx)
    local pid = ctx.params and ctx.params.pid or nil
    if not pid then
        return nil, nil
    end
    local ps = ctx.page_state or {}
    if ps.bound_pid ~= pid and egotop and egotop.processes then
        ps.bound_pid = pid
        ps.details_view = egotop.processes({
            refresh_interval = 1000,
            fields = {
                "pid", "ppid", "name", "cpu", "memory", "memory_percent",
                "user", "status", "threads", "exe",
            },
            filter = { pid = pid },
        })
    end
    if not ps.details_view then
        return pid, nil
    end
    local list = ps.details_view:get() or {}
    return pid, list[1]
end

function M.on_event(ev, ctx)
    local ps = ctx.page_state or {}
    local pid, p = get_proc(ctx)

    if ev.type == "key" then
        if ev.key == "backspace" or ev.key == "esc" then
            if ctx.pop then
                ctx.pop()
                return true
            end
        elseif ev.key == "up" or ev.key == "k" then
            ps.selected_field = "back"
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        elseif ev.key == "down" or ev.key == "j" then
            if p and p.ppid and p.ppid > 0 then
                ps.selected_field = "ppid"
            end
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        elseif ev.key == "enter" then
            if ps.selected_field == "ppid" and p and p.ppid and p.ppid > 0 and ctx.push then
                ctx.push("details", { pid = p.ppid })
                return true
            elseif ctx.pop then
                ctx.pop()
                return true
            end
        end
    elseif ev.type == "mouse" and ev.kind == "down" and ev.button == "left" then
        if ev.region == "details_back" and ctx.pop then
            ctx.pop()
            return true
        elseif ev.region == "open_ppid" and p and p.ppid and p.ppid > 0 and ctx.push then
            ctx.push("details", { pid = p.ppid })
            return true
        end
    end

    local _ = pid
    return false
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 18 or h < 4 then
        return
    end

    local ps = ctx.page_state or {}
    local pid, p = get_proc(ctx)
    local depth = ctx.page_depth or 2

    local back_sel = (ps.selected_field ~= "ppid")
    local back_label = string.format("← Back (depth %d) │ %s", depth, pid and ("PID " .. tostring(pid)) or "Process")
    canvas:text_region(
        "details_back",
        0,
        0,
        ui.text_win(ctx, back_label, w, 0),
        back_sel and C.white or C.silver,
        back_sel and C.bg_sel or nil
    )
    canvas:text(0, 1, string.rep("─", w), C.sep)

    if not pid then
        canvas:text(0, 2, "No process selected", C.muted)
        return
    end
    if not p then
        canvas:text(0, 3, string.format("PID %d — Process terminated", pid), C.silver)
        canvas:text(0, 5, ui.text_win(ctx, "Press Esc or Backspace to go back.", w, 0), C.muted)
        return
    end

    local cpu_str = p.cpu and string.format("%.1f%%", p.cpu) or "Sampling..."
    local mem_str = p.memory_human or (p.memory_bytes and ui.fmt_bytes(p.memory_bytes)) or "Unavailable"
    if p.memory_percent then
        mem_str = string.format("%s (%.1f%%)", mem_str, p.memory_percent)
    end
    local ppid_str = (p.ppid and p.ppid > 0) and string.format("%d  [Enter]", p.ppid) or "None (root)"

    local fields = {
        { "Name",    p.name or "Unknown",                                C.white,  nil },
        { "PID",     tostring(p.pid or pid),                             C.text,   nil },
        { "Parent",  ppid_str,                                           C.silver, (p.ppid and p.ppid > 0) and "open_ppid" or nil },
        { "Status",  p.status or "Unknown",                              C.text,   nil },
        { "User",    p.user or "Restricted",                             C.silver, nil },
        { "CPU",     cpu_str,                                            C.white,  nil },
        { "Memory",  mem_str,                                            C.silver, nil },
        { "Threads", p.threads and tostring(p.threads) or "Unavailable", C.text,   nil },
        { "Exe",     p.exe or "Restricted / Unavailable",                C.muted,  nil },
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

    local val_w = math.max(1, w - 11)
    local max_scroll_x = 0
    for r = 1, total do
        local vw = ui.text_w(ctx, fields[r][2])
        if vw > val_w and (vw - val_w) > max_scroll_x then
            max_scroll_x = vw - val_w
        end
    end
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end
    local scroll_x = math.min(ctx.scroll_x or 0, max_scroll_x)

    for i = 0, vis - 1 do
        local item = fields[scroll + i + 1]
        if not item then
            break
        end
        local y = body_top + i
        local is_ppid_sel = (item[4] == "open_ppid" and ps.selected_field == "ppid")
        local bg = is_ppid_sel and C.bg_sel or nil
        if is_ppid_sel then
            canvas:fill(0, y, w, 1, " ", C.white, C.bg_sel)
        end
        canvas:text(0, y, string.format("%-9s", item[1]), C.muted, bg)
        canvas:text(9, y, "│ ", C.sep, bg)
        canvas:text(11, y, ui.text_win(ctx, item[2], val_w, scroll_x), item[3], bg)
        if item[4] == "open_ppid" then
            canvas:region({
                id = "open_ppid",
                x = 0,
                y = y,
                w = w,
                h = 1,
                scrollable = false,
                data = p.ppid,
            })
        end
    end

    if needs_scroll then
        canvas:text(0, h - 1, ui.text_win(ctx, "↑/↓ select │ Enter parent │ Esc/Backspace back", w, 0), C.dim)
    end
end

return M
