-- Process Details page for Sakura's `processes` container page stack.
-- Shares the container's single Canvas (zero overlays/pop-ups, focus never changes).
-- Uses `ctx.params.pid`, per-frame `ctx.page_state`, and `ctx.push("details", { pid = ppid })`
-- to inspect parent processes across multiple stack levels.

local M = {}

local function text_w(ctx, s)
    if not s then
        return 0
    end
    if ctx and ctx.text_width then
        return ctx.text_width(s)
    end
    return #s
end

local function text_win(ctx, s, max_len, scroll_x)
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

local function trunc(s, max_len)
    return text_win(nil, s, max_len, 0)
end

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
            filter = { pid = pid },
        })
    end
    local rows = ps.details_view and ps.details_view:get() or {}
    return pid, rows[1]
end

function M.on_event(ev, ctx)
    local ps = ctx.page_state or {}
    local _, p = get_proc(ctx)
    local ppid = p and p.ppid or nil

    -- Default keyboard selection to PPID when available so Enter immediately drills into parent
    if ps.selected_field == nil and ppid and ppid > 0 then
        ps.selected_field = "ppid"
    end

    if ev.type == "mouse" and ev.kind == "down" and ev.button == "left" then
        if ev.region == "details_back" then
            ctx.pop()
            return true
        elseif ev.region == "open_ppid" and ppid and ppid > 0 then
            ps.selected_field = "ppid"
            ctx.push("details", { pid = ppid })
            return true
        end
        return false
    end

    if ev.type == "key" then
        if ev.key == "backspace" then
            ctx.pop()
            return true
        elseif ev.key == "up" then
            ps.selected_field = "back"
            ctx.request_redraw()
            return true
        elseif ev.key == "down" then
            if ppid and ppid > 0 then
                ps.selected_field = "ppid"
            else
                ps.selected_field = "back"
            end
            ctx.request_redraw()
            return true
        elseif ev.key == "enter" then
            if ps.selected_field == "back" then
                ctx.pop()
                return true
            elseif ppid and ppid > 0 then
                ctx.push("details", { pid = ppid })
                return true
            end
        end
        -- Note: Esc is intentionally left unconsumed so the engine pops the frame (depth > 1).
    elseif ev.type == "text" and ev.text == "p" and ppid and ppid > 0 then
        ctx.push("details", { pid = ppid })
        return true
    end

    return false
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 20 or h < 5 then
        return
    end

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local gold = "#F8D090"
    local text = "#F8EAF2"
    local muted = "#C2A6C0"
    local danger = "#FF6E8A"
    local sel_bg = "#3A2242"

    local ps = ctx.page_state or {}
    local pid, p = get_proc(ctx)
    local depth = ctx.depth or 1

    local back_sel = (ps.selected_field == "back")
    local back_label = string.format("← Back (Esc / Backspace)  [depth %d]", depth)
    canvas:text_region("details_back", 0, 0, trunc(back_label, w), back_sel and text or gold, back_sel and sel_bg or nil)
    canvas:text(0, 1, string.rep("─", w), "#6D4C6E")

    if not pid then
        if ctx.set_scroll_max then
            ctx.set_scroll_max(0)
        end
        canvas:text(0, 2, "No process selected", muted)
        return
    end

    if not p then
        if ctx.set_scroll_max then
            ctx.set_scroll_max(0)
        end
        canvas:text(0, 3, string.format("PID %d — Process terminated", pid), danger)
        canvas:text(0, 5, trunc("Press Esc or Backspace to go back.", w), muted)
        return
    end

    if ps.selected_field == nil and p.ppid and p.ppid > 0 then
        ps.selected_field = "ppid"
    end

    local cpu_str = p.cpu and string.format("%.1f%%", p.cpu) or "Sampling..."
    local mem_str = p.memory_human or (p.memory and tostring(p.memory) .. " B") or "Unavailable"
    if p.memory_percent then
        mem_str = string.format("%s (%.1f%%)", mem_str, p.memory_percent)
    end
    local ppid_has_parent = (p.ppid ~= nil and p.ppid > 0)
    local ppid_str = ppid_has_parent
        and string.format("%d  [Enter / Click → parent]", p.ppid)
        or (p.ppid and tostring(p.ppid) or "Unavailable")

    local fields = {
        { "PID",     tostring(p.pid),                                    cyan,  nil },
        { "PPID",    ppid_str,                                           ppid_has_parent and gold or muted, ppid_has_parent and "open_ppid" or nil },
        { "Name",    p.name or "Unknown",                                text,  nil },
        { "Status",  p.status or "unknown",                              mint,  nil },
        { "User",    p.user or "Unavailable",                            text,  nil },
        { "CPU",     cpu_str,                                            gold,  nil },
        { "Memory",  mem_str,                                            mint,  nil },
        { "Threads", p.threads and tostring(p.threads) or "Unavailable", text,  nil },
        { "Exe",     p.exe or "Restricted / Unavailable",                muted, nil },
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
    for r = 1, #fields do
        local vw = text_w(ctx, fields[r][2])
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
        local bg = is_ppid_sel and sel_bg or nil
        if is_ppid_sel then
            canvas:fill(0, y, w, 1, " ", text, sel_bg)
        end
        canvas:text(0, y, string.format("%-9s", item[1]), pink, bg)
        canvas:text(9, y, "│ ", "#6D4C6E", bg)
        canvas:text(11, y, text_win(ctx, item[2], val_w, scroll_x), item[3], bg)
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
        canvas:text(0, h - 1, trunc("↑/↓ select │ Enter parent │ Esc/Backspace back", w), "#A989AA")
    end
end

return M
