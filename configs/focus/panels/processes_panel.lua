-- Focus — Interactive Process Monitor Panel
-- Displays total/running counts, live filter (/ via GapBuffer line_editor),
-- sortable columns, horizontal name scrolling, and drill-down page stack (Enter / double-click).
local ui = require("panels.common")
local C = ui.C
local details_page = require("panels.process_details")

local M = {}
local list_page = {}

local SORT_CYCLE = { "cpu", "memory", "pid", "name", "status" }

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
    if p.memory_bytes then
        return ui.fmt_bytes(p.memory_bytes)
    end
    return "--"
end

local function find_pid_index(entries, pid)
    if not pid then
        return nil
    end
    for i = 1, #entries do
        if entries[i].pid == pid then
            return i
        end
    end
    return nil
end

local function get_filtered_entries(st)
    if not st.proc_view then
        return {}
    end
    local entries = st.proc_view:get() or {}
    local query = st.editor and st.editor:value() or ""
    if query == "" or not (egotop and egotop.fuzzy) then
        return entries
    end
    local matches = egotop.fuzzy(query, entries, { key = "name" }) or {}
    local seen = {}
    for i = 1, #matches do
        seen[matches[i].pid] = true
    end
    local q_low = string.lower(query)
    for i = 1, #entries do
        local p = entries[i]
        if not seen[p.pid] then
            local pid_s = tostring(p.pid or "")
            local user_s = string.lower(p.user or "")
            if string.find(pid_s, q_low, 1, true) or string.find(user_s, q_low, 1, true) then
                table.insert(matches, p)
                seen[p.pid] = true
            end
        end
    end
    return matches
end

local function apply_sort(st, field)
    if st.sort_field == field then
        st.sort_order = (st.sort_order == "desc") and "asc" or "desc"
    else
        st.sort_field = field
        st.sort_order = (field == "pid" or field == "name" or field == "status") and "asc" or "desc"
    end
    if st.proc_view then
        st.proc_view:set_sort(st.sort_field, st.sort_order)
    end
end

local function ensure_selection_visible(st, ctx, entries, visible_rows)
    if #entries == 0 then
        st.selected_pid = nil
        if ctx.set_scroll then
            ctx.set_scroll(0)
        end
        return
    end
    local idx = find_pid_index(entries, st.selected_pid)
    if not idx then
        idx = 1
        st.selected_pid = entries[1].pid
    end
    local cur_scroll = ctx.scroll or 0
    if idx - 1 < cur_scroll then
        if ctx.set_scroll then
            ctx.set_scroll(idx - 1)
        end
    elseif idx - 1 >= cur_scroll + visible_rows then
        if ctx.set_scroll then
            ctx.set_scroll(idx - visible_rows)
        end
    end
end

M.pages = {
    list = list_page,
    details = details_page,
}

function M.init(ctx)
    ctx.state = ctx.state or {}
    local st = ctx.state
    st.sort_field = st.sort_field or "cpu"
    st.sort_order = st.sort_order or "desc"
    if not st.proc_view and egotop and egotop.processes then
        st.proc_view = egotop.processes({
            refresh_interval = 1000,
            fields = { "pid", "name", "cpu", "memory", "memory_percent", "user", "status" },
            sort = { field = st.sort_field, order = st.sort_order },
        })
    end
    if not st.editor and egotop and egotop.line_editor then
        st.editor = egotop.line_editor({
            id = "focus_processes_filter",
            placeholder = "/ filter (name, PID, user)",
            max_len = 96,
        })
    end
end

function list_page.on_event(ev, ctx)
    ctx.state = ctx.state or {}
    if not ctx.state.proc_view and egotop and egotop.processes then
        M.init(ctx)
    end
    local st = ctx.state

    if ctx.capture == "text" and st.editor then
        if ev.type == "text" or ev.type == "paste" then
            local handled = st.editor:handle(ev)
            if handled then
                if ctx.set_scroll then
                    ctx.set_scroll(0)
                end
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
            end
            return handled
        elseif ev.type == "key" then
            if ev.key == "esc" or ev.key == "enter" then
                if ev.key == "esc" then
                    st.editor:clear()
                    if ctx.set_scroll then
                        ctx.set_scroll(0)
                    end
                end
                if ctx.set_capture then
                    ctx.set_capture("none")
                end
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
                return true
            end
            local handled = st.editor:handle(ev)
            if handled then
                if ctx.set_scroll then
                    ctx.set_scroll(0)
                end
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
            end
            return handled
        end
    end

    if ev.type == "text" then
        if ev.text == "/" then
            if ctx.set_capture then
                ctx.set_capture("text")
            end
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        elseif ev.text == "s" then
            local cur_idx = 1
            for i = 1, #SORT_CYCLE do
                if SORT_CYCLE[i] == st.sort_field then
                    cur_idx = i
                    break
                end
            end
            local next_field = SORT_CYCLE[(cur_idx % #SORT_CYCLE) + 1]
            apply_sort(st, next_field)
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        end
    elseif ev.type == "key" then
        local entries = get_filtered_entries(st)
        local visible_rows = math.max(1, (ctx.height or 12) - 4)
        if ev.key == "up" or ev.key == "k" then
            local idx = find_pid_index(entries, st.selected_pid) or 1
            if idx > 1 then
                st.selected_pid = entries[idx - 1].pid
                ensure_selection_visible(st, ctx, entries, visible_rows)
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
            end
            return true
        elseif ev.key == "down" or ev.key == "j" then
            local idx = find_pid_index(entries, st.selected_pid) or 0
            if idx < #entries then
                st.selected_pid = entries[idx + 1].pid
                ensure_selection_visible(st, ctx, entries, visible_rows)
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
            end
            return true
        elseif ev.key == "enter" then
            local pid = st.selected_pid or (entries[1] and entries[1].pid)
            if pid and ctx.push then
                ctx.push("details", { pid = pid })
                return true
            end
        elseif ev.key == "esc" and st.editor and st.editor:value() ~= "" then
            st.editor:clear()
            if ctx.set_scroll then
                ctx.set_scroll(0)
            end
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        end
    elseif ev.type == "mouse" and ev.kind == "down" and ev.button == "left" then
        if ev.region == "search_bar" then
            if ctx.set_capture then
                ctx.set_capture("text")
            end
            if ctx.request_redraw then
                ctx.request_redraw()
            end
            return true
        elseif ev.region == "sort_pid" then
            apply_sort(st, "pid")
            return true
        elseif ev.region == "sort_name" then
            apply_sort(st, "name")
            return true
        elseif ev.region == "sort_cpu" then
            apply_sort(st, "cpu")
            return true
        elseif ev.region == "sort_memory" then
            apply_sort(st, "memory")
            return true
        elseif ev.region == "sort_status" then
            apply_sort(st, "status")
            return true
        elseif ev.region and string.sub(ev.region, 1, 4) == "pid:" then
            local pid = tonumber(string.sub(ev.region, 5))
            if pid then
                st.selected_pid = pid
                if (ev.clicks or 1) >= 2 and ctx.push then
                    ctx.push("details", { pid = pid })
                end
                if ctx.request_redraw then
                    ctx.request_redraw()
                end
                return true
            end
        end
    end

    return false
end

function list_page.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 24 or h < 4 then
        return
    end

    ctx.state = ctx.state or {}
    if not ctx.state.proc_view and egotop and egotop.processes then
        M.init(ctx)
    end
    local st = ctx.state
    if not st.proc_view then
        canvas:text(0, 0, "Process monitor unavailable", C.muted)
        return
    end

    local entries = get_filtered_entries(st)
    local meta = st.proc_view:meta()
    local total = #entries
    local running_count = 0
    for i = 1, total do
        if string.lower(entries[i].status or "") == "running" then
            running_count = running_count + 1
        end
    end

    if st.selected_pid and not find_pid_index(entries, st.selected_pid) then
        st.selected_pid = nil
    end

    -- Row 0: Interactive Search Bar + Live Counts
    local query = st.editor and st.editor:value() or ""
    local searching = (ctx.capture == "text")
    if searching then
        canvas:region({
            id = "search_bar",
            x = 0,
            y = 0,
            w = w,
            h = 1,
            scrollable = false,
        })
        if st.editor and st.editor.render_segments then
            local before, under_cursor, rest, cglyph, vis = st.editor:render_segments(ctx.time)
            canvas:text(0, 0, "/ ", C.white, nil)
            local x = 2
            local avail = math.max(0, w - x)
            if avail > 0 then
                local before_fit = ui.text_win(ctx, before, avail, 0)
                canvas:text(x, 0, before_fit, C.white, nil)
                x = x + ui.text_w(ctx, before_fit)
                if x < w then
                    if under_cursor ~= "" then
                        local uw = math.max(1, ui.text_w(ctx, under_cursor))
                        if x + uw <= w then
                            if vis then
                                canvas:text(x, 0, under_cursor, "#050505", C.white)
                            else
                                canvas:text(x, 0, under_cursor, C.white, nil)
                            end
                            x = x + uw
                        end
                        if x < w and rest ~= "" then
                            canvas:text(x, 0, ui.text_win(ctx, rest, w - x, 0), C.white, nil)
                        end
                    else
                        canvas:text(x, 0, cglyph, C.white, nil)
                    end
                end
            end
        end
    else
        local stats = string.format("%d proc · %d run", total, running_count)
        local left_text = (query ~= "")
            and ("/ " .. query .. "  (Esc clear)")
            or "/ filter  ·  [s] sort  ·  [Enter] details"
        local max_left = math.max(8, w - #stats - 2)
        canvas:text_region("search_bar", 0, 0, ui.text_win(ctx, left_text, max_left, 0), C.muted, nil)
        if #stats + 2 <= w then
            canvas:text(w - #stats, 0, stats, C.silver, nil)
        end
    end

    -- Row 1: Column Headers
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

    local function col_label(base, field)
        if st.sort_field == field then
            return base .. (st.sort_order == "asc" and "▲" or "▼")
        end
        return base
    end

    canvas:text_region("sort_pid", x_pid, 1, string.format("%7s", col_label("PID", "pid")), st.sort_field == "pid" and C.white or C.silver, nil)
    canvas:text_region("sort_name", x_name, 1, ui.text_win(ctx, col_label("PROCESS", "name"), name_w, 0), st.sort_field == "name" and C.white or C.silver, nil)
    canvas:text_region("sort_cpu", x_cpu, 1, string.format("%6s", col_label("CPU", "cpu")), st.sort_field == "cpu" and C.white or C.silver, nil)
    canvas:text_region("sort_memory", x_mem, 1, string.format("%9s", col_label("MEMORY", "memory")), st.sort_field == "memory" and C.white or C.silver, nil)
    if show_status then
        canvas:text_region("sort_status", x_status, 1, ui.text_win(ctx, col_label("STATUS", "status"), status_w, 0), st.sort_field == "status" and C.white or C.silver, nil)
    end

    -- Row 2: Subtle Hairline Divider
    canvas:text(0, 2, string.rep("─", w), C.sep)

    local body_top = 3
    local body_avail = math.max(1, h - body_top)
    local needs_scroll = total > body_avail
    local visible_rows = needs_scroll and math.max(1, body_avail - 1) or body_avail

    if total == 0 then
        if ctx.set_scroll_max then
            ctx.set_scroll_max(0)
        end
        if ctx.set_scroll_x_max then
            ctx.set_scroll_x_max(0)
        end
        local empty_msg = (query ~= "") and "No processes match filter" or "Collecting processes..."
        canvas:text(0, body_top, ui.text_win(ctx, empty_msg, w, 0), C.muted)
        return
    end

    local max_scroll = math.max(0, total - visible_rows)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    local max_scroll_x = 0
    for i = 0, visible_rows - 1 do
        local p = entries[scroll + i + 1]
        if not p then
            break
        end
        local nw = ui.text_w(ctx, p.name or "?")
        if nw > name_w and (nw - name_w) > max_scroll_x then
            max_scroll_x = nw - name_w
        end
    end
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end
    local scroll_x = math.min(ctx.scroll_x or 0, max_scroll_x)

    for i = 0, visible_rows - 1 do
        local p = entries[scroll + i + 1]
        if not p then
            break
        end
        local y = body_top + i
        local is_sel = (st.selected_pid == p.pid)
        local row_bg = is_sel and C.bg_sel or nil
        if is_sel then
            canvas:fill(0, y, w, 1, " ", C.text, C.bg_sel)
        end
        canvas:text(x_pid, y, string.format("%7d", p.pid or 0), is_sel and C.white or C.muted, row_bg)
        canvas:text(x_name, y, ui.text_win(ctx, p.name or "?", name_w, scroll_x), is_sel and C.white or C.text, row_bg)
        canvas:text(x_cpu, y, fmt_cpu(p.cpu), ui.mono_intensity(p.cpu), row_bg)
        canvas:text(x_mem, y, string.format("%9s", ui.text_win(ctx, fmt_mem(p), mem_w - 1, 0)), C.silver, row_bg)
        if show_status then
            local st_col = (string.lower(p.status or "") == "running") and C.white or C.muted
            canvas:text(x_status, y, ui.text_win(ctx, p.status or "unknown", status_w, 0), st_col, row_bg)
        end
        canvas:region({
            id = "pid:" .. tostring(p.pid),
            x = 0,
            y = y,
            w = w,
            h = 1,
            scrollable = false,
            data = p.pid,
        })
    end

    if needs_scroll then
        local first_v = scroll + 1
        local last_v = math.min(total, scroll + visible_rows)
        local cpu_note = (meta and not meta.cpu_ready) and " · sampling CPU..." or ""
        local footer = string.format("↑/↓ %d-%d/%d%s", first_v, last_v, total, cpu_note)
        canvas:text(0, h - 1, ui.text_win(ctx, footer, w, 0), C.dim)
    end
end

return M
