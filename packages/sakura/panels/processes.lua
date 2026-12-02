-- Interactive Live Process Table for Sakura Dashboard (with Per-Container Page Stack).
-- Consumes ONLY Egotop's public Lua APIs (`egotop.processes`, `egotop.line_editor`,
-- `canvas:region`, `canvas:text_region`, `ctx.set_capture`, `ctx.set_scroll`,
-- `ctx.push`, `ctx.pop`, `ctx.params`, `ctx.page_state`).
-- Features:
--   - `/` live search (name, PID, user) via `egotop.line_editor` + `capture = "text"`.
--   - PID-based row selection (never by index); cleared explicitly if PID exits/filtered.
--   - Click column headers (or press `s`/`S`) to sort asc/desc with ▲/▼ indicators.
--   - Click selected row (or double-click / Enter) to push `details` page onto the container stack.
--   - Inside `details`, click PPID (or press Enter / `p`) to push the parent process's `details`.

local details_page = require("panels.process_details")

local M = {}
local list_page = {}

local SORT_CYCLE = { "cpu", "memory", "pid", "name", "status" }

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

local function get_filtered_entries(state)
    local all = state.proc_view and state.proc_view:get() or {}
    local query = state.editor and state.editor:value() or ""
    if query == "" then
        return all
    end
    local q = string.lower(query)
    local out = {}
    for i = 1, #all do
        local p = all[i]
        local name_match = p.name and string.find(string.lower(p.name), q, 1, true)
        local pid_match = p.pid and string.find(tostring(p.pid), q, 1, true)
        local user_match = p.user and string.find(string.lower(p.user), q, 1, true)
        if name_match or pid_match or user_match then
            out[#out + 1] = p
        end
    end
    return out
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

local function toggle_sort(state, field)
    if state.sort_field == field then
        state.sort_order = (state.sort_order == "desc") and "asc" or "desc"
    else
        state.sort_field = field
        state.sort_order = (field == "name" or field == "pid" or field == "status") and "asc" or "desc"
    end
    if state.proc_view then
        state.proc_view:set_sort(state.sort_field, state.sort_order)
    end
end

function M.init(ctx)
    ctx.state = ctx.state or {}
    ctx.state.sort_field = ctx.state.sort_field or "cpu"
    ctx.state.sort_order = ctx.state.sort_order or "desc"
    ctx.state.selected_pid = nil
    ctx.state.visible_rows = 10
    if egotop and egotop.line_editor then
        ctx.state.editor = egotop.line_editor({
            id = "sakura_proc_search",
            placeholder = "Press / to filter (name, PID, user)...",
        })
    end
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
                field = ctx.state.sort_field,
                order = ctx.state.sort_order,
            },
        })
    end
end

function list_page.on_event(ev, ctx)
    ctx.state = ctx.state or {}
    if not ctx.state.proc_view and egotop and egotop.processes then
        M.init(ctx)
    end
    local st = ctx.state

    -- 1. Active text capture mode (search input)
    if ctx.capture == "text" then
        if ev.type == "key" and ev.key == "enter" then
            ctx.set_capture("none")
            ctx.request_redraw()
            return true
        elseif ev.type == "key" and ev.key == "esc" then
            if st.editor then
                st.editor:clear()
            end
            ctx.set_capture("none")
            ctx.request_redraw()
            return true
        elseif st.editor and (ev.type == "text" or ev.type == "paste" or ev.type == "key") then
            if st.editor:handle(ev) then
                ctx.set_scroll(0)
                local entries = get_filtered_entries(st)
                if not find_pid_index(entries, st.selected_pid) then
                    st.selected_pid = nil
                end
                ctx.request_redraw()
            end
            return true
        end
    end

    -- 2. Mouse interactions (header sort, search bar click, row select / push details)
    if ev.type == "mouse" and ev.kind == "down" and ev.button == "left" then
        if ev.region == "search_bar" then
            ctx.set_capture("text")
            ctx.request_redraw()
            return true
        elseif ev.region == "sort_pid" then
            toggle_sort(st, "pid")
            ctx.request_redraw()
            return true
        elseif ev.region == "sort_name" then
            toggle_sort(st, "name")
            ctx.request_redraw()
            return true
        elseif ev.region == "sort_cpu" then
            toggle_sort(st, "cpu")
            ctx.request_redraw()
            return true
        elseif ev.region == "sort_memory" then
            toggle_sort(st, "memory")
            ctx.request_redraw()
            return true
        elseif ev.region == "sort_status" then
            toggle_sort(st, "status")
            ctx.request_redraw()
            return true
        elseif ev.region and string.sub(ev.region, 1, 4) == "pid:" then
            local pid = tonumber(string.sub(ev.region, 5))
            if pid then
                if st.selected_pid == pid or (ev.clicks and ev.clicks >= 2) then
                    st.selected_pid = pid
                    ctx.push("details", { pid = pid })
                else
                    st.selected_pid = pid
                end
                ctx.request_redraw()
                return true
            end
        end
        return false
    end

    -- 3. Keyboard navigation & shortcuts (full mouse parity)
    if ev.type == "text" then
        if ev.text == "/" then
            ctx.set_capture("text")
            ctx.request_redraw()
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
            toggle_sort(st, next_field)
            ctx.request_redraw()
            return true
        elseif ev.text == "S" then
            toggle_sort(st, st.sort_field)
            ctx.request_redraw()
            return true
        end
    elseif ev.type == "key" then
        local entries = get_filtered_entries(st)
        local total = #entries
        if total == 0 then
            st.selected_pid = nil
            return false
        end

        local cur_idx = find_pid_index(entries, st.selected_pid)
        local vis = math.max(1, st.visible_rows or 10)
        local target_idx = nil

        if ev.key == "down" then
            target_idx = cur_idx and math.min(total, cur_idx + 1) or 1
        elseif ev.key == "up" then
            target_idx = cur_idx and math.max(1, cur_idx - 1) or 1
        elseif ev.key == "pagedown" then
            target_idx = cur_idx and math.min(total, cur_idx + vis) or math.min(total, vis)
        elseif ev.key == "pageup" then
            target_idx = cur_idx and math.max(1, cur_idx - vis) or 1
        elseif ev.key == "home" then
            target_idx = 1
        elseif ev.key == "end" then
            target_idx = total
        elseif ev.key == "enter" and st.selected_pid then
            ctx.push("details", { pid = st.selected_pid })
            return true
        end

        if target_idx then
            st.selected_pid = entries[target_idx].pid
            local scroll = ctx.scroll or 0
            if target_idx - 1 < scroll then
                ctx.set_scroll(target_idx - 1)
            elseif target_idx - 1 >= scroll + vis then
                ctx.set_scroll(math.max(0, target_idx - vis))
            end
            ctx.request_redraw()
            return true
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
        canvas:text(0, 0, "Process monitor unavailable", "#A989AA")
        return
    end

    local entries = get_filtered_entries(st)
    local meta = st.proc_view:meta()
    local total = #entries

    -- Explicitly clear selection if the previously selected PID vanished while deeper pages were open
    if st.selected_pid and not find_pid_index(entries, st.selected_pid) then
        st.selected_pid = nil
    end

    local pink = "#F7A8C4"
    local cyan = "#9CE0F6"
    local mint = "#8AD8C4"
    local gold = "#F8D090"
    local text = "#F8EAF2"
    local muted = "#C2A6C0"
    local sep_col = "#6D4C6E"
    local sel_bg = "#3A2242"

    -- Row 0: Interactive Search Bar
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
            local prefix = "/ "
            canvas:text(0, 0, prefix, gold, nil)
            local x = 2
            local avail = math.max(0, w - x)
            if avail > 0 then
                local before_fit = text_win(ctx, before, avail, 0)
                canvas:text(x, 0, before_fit, gold, nil)
                x = x + text_w(ctx, before_fit)
                if x < w then
                    if under_cursor ~= "" then
                        local uw = math.max(1, text_w(ctx, under_cursor))
                        if x + uw <= w then
                            if vis then
                                canvas:text(x, 0, under_cursor, "#120F21", gold)
                            else
                                canvas:text(x, 0, under_cursor, gold, nil)
                            end
                            x = x + uw
                        end
                        if x < w and rest ~= "" then
                            canvas:text(x, 0, text_win(ctx, rest, w - x, 0), gold, nil)
                        end
                    else
                        canvas:text(x, 0, cglyph, gold, nil)
                    end
                end
            end
        elseif st.editor and st.editor.render_value then
            local before, cglyph, after = st.editor:render_value(ctx.time)
            local line = (after == "") and ("/ " .. before .. cglyph) or ("/ " .. before .. after)
            canvas:text(0, 0, trunc(line, w), gold, nil)
        else
            canvas:text(0, 0, trunc("/ " .. query .. "▏", w), gold, nil)
        end
    else
        local search_line
        if query ~= "" then
            search_line = "/ " .. query .. "  (Esc clear)"
        else
            search_line = "/ Filter (name, PID, user)  [s] sort  [Enter] details"
        end
        canvas:text_region("search_bar", 0, 0, trunc(search_line, w), muted, nil)
    end

    -- Adaptive column layout (row 1 = headers, row 2 = separator)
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

    canvas:text_region("sort_pid", x_pid, 1, string.format("%7s", col_label("PID", "pid")), st.sort_field == "pid" and gold or pink, nil)
    canvas:text_region("sort_name", x_name, 1, trunc(col_label("PROCESS", "name"), name_w), st.sort_field == "name" and gold or pink, nil)
    canvas:text_region("sort_cpu", x_cpu, 1, string.format("%6s", col_label("CPU", "cpu")), st.sort_field == "cpu" and gold or pink, nil)
    canvas:text_region("sort_memory", x_mem, 1, string.format("%9s", col_label("MEMORY", "memory")), st.sort_field == "memory" and gold or pink, nil)
    if show_status then
        canvas:text_region("sort_status", x_status, 1, trunc(col_label("STATUS", "status"), status_w), st.sort_field == "status" and gold or pink, nil)
    end

    canvas:text(0, 2, string.rep("─", w), sep_col)

    local body_top = 3
    local body_avail = math.max(0, h - body_top)
    if body_avail == 0 then
        return
    end

    if total == 0 then
        if ctx.set_scroll_max then
            ctx.set_scroll_max(0)
        end
        st.visible_rows = body_avail
        local empty_msg = (query ~= "") and "No processes match filter" or "Collecting processes..."
        canvas:text(0, body_top, trunc(empty_msg, w), muted)
        return
    end

    local needs_scroll = total > body_avail
    local visible_rows = needs_scroll and math.max(1, body_avail - 1) or body_avail
    st.visible_rows = visible_rows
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
        local nw = text_w(ctx, p.name or "?")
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
        local row_bg = is_sel and sel_bg or nil
        if is_sel then
            canvas:fill(0, y, w, 1, " ", text, sel_bg)
        end
        canvas:text(x_pid, y, string.format("%7d", p.pid or 0), is_sel and gold or cyan, row_bg)
        canvas:text(x_name, y, text_win(ctx, p.name or "?", name_w, scroll_x), text, row_bg)
        canvas:text(x_cpu, y, fmt_cpu(p.cpu), cpu_color(p.cpu), row_bg)
        canvas:text(x_mem, y, string.format("%9s", text_win(ctx, fmt_mem(p), mem_w - 1, 0)), mint, row_bg)
        if show_status then
            canvas:text(x_status, y, text_win(ctx, p.status or "unknown", status_w, 0), status_color(p.status), row_bg)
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
        local cpu_note = (meta and not meta.cpu_ready) and " │ sampling CPU..." or ""
        local footer = string.format("↑/↓ (%d-%d/%d procs)%s", first_v, last_v, total, cpu_note)
        canvas:text(0, h - 1, trunc(footer, w), "#A989AA")
    end
end

M.initial_page = "list"
M.pages = {
    list = list_page,
    details = details_page,
}
-- Direct aliases for callers that invoke M.render / M.on_event outside a paged host
M.render = list_page.render
M.on_event = list_page.on_event

return M
