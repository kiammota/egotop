-- Responsive fastfetch-style System Information panel.
-- Adaptive layout rules (zero data loss across terminal sizes):
--   1. Redistribute horizontally into 2 balanced columns when content > height and width allows.
--   2. Reflow vertically into 1 column when the container is narrow.
--   3. Reduce spacing/separators gracefully when tight without sacrificing legibility.
--   4. Activate viewport scrolling (Up/Down, j/k, mouse wheel) ONLY when content still overflows.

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

local function fmt_uptime(secs)
    if not secs or secs <= 0 then
        return "N/A"
    end
    local days = math.floor(secs / 86400)
    local hours = math.floor((secs % 86400) / 3600)
    local mins = math.floor((secs % 3600) / 60)
    if days > 0 then
        return string.format("%dd %dh %dm", days, hours, mins)
    elseif hours > 0 then
        return string.format("%dh %dm", hours, mins)
    else
        return string.format("%dm", mins)
    end
end

local function primary_ipv4(net)
    if not net or not net.interfaces then
        return nil, nil
    end
    for i = 1, #net.interfaces do
        local iface = net.interfaces[i]
        if iface and iface.ipv4 and iface.name ~= "lo" and iface.name ~= "lo0" then
            return iface.name, iface.ipv4
        end
    end
    return nil, nil
end

local function format_display(os_info, session)
    if os_info.displays and #os_info.displays > 0 then
        local d = os_info.displays[1]
        local parts = {}
        if d.resolution then table.insert(parts, d.resolution) end
        if d.size_inches then table.insert(parts, string.format('%.0f"', d.size_inches)) end
        if d.refresh_hz then table.insert(parts, string.format("%.0f Hz", d.refresh_hz)) end
        local label = (d.name and #d.name > 0) and (d.name .. ": ") or ""
        if #parts > 0 then
            return label .. table.concat(parts, ", ")
        end
    end
    return session.display or "N/A"
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 3 then
        return
    end

    local sys = ctx.sys or {}
    local os_info = sys.os or {}
    local cpu = sys.cpu or {}
    local mem = sys.memory or {}
    local session = sys.session or {}
    local activity = sys.activity or {}
    local disks = sys.disks or {}
    local gpus = sys.gpus or {}
    local net = sys.network or {}

    local pink = "#F7A8C4"
    local gold = "#F8D090"
    local cyan = "#9CE0F6"
    local mint = "#A4E6C2"
    local muted = "#C2A6C0"
    local text = "#F8EAF2"

    local distro = (os_info.distro or "Linux") .. (os_info.arch and (" " .. os_info.arch) or "")
    local host_val = os_info.host_model or os_info.hostname or "unknown"
    local wm_val = (session.wm or session.desktop or "TTY")
        .. (session.type and (" (" .. session.type .. ")") or "")
    local topo = cpu.topology or {}
    local sensors = sys.sensors or {}
    local fmt_bytes = sys.format_bytes or function(n) return tostring(n or 0) .. " B" end
    local cpu_str = cpu.model or "Unknown CPU"
    if topo.performance_cores and topo.efficiency_cores then
        cpu_str = string.format("%s (%dP+%dE)", cpu_str, topo.performance_cores, topo.efficiency_cores)
    elseif topo.physical_cores and topo.logical_cores then
        cpu_str = string.format("%s (%dc/%dt)", cpu_str, topo.physical_cores, topo.logical_cores)
    elseif cpu.cores then
        cpu_str = string.format("%s (%d)", cpu_str, cpu.cores)
    end
    if cpu.freq_ghz then
        cpu_str = string.format("%s @ %.2f GHz", cpu_str, cpu.freq_ghz)
    end

    local gpu_str = nil
    if gpus[1] and gpus[1].name then
        local tags = {}
        if gpus[1].discrete then table.insert(tags, "Discrete") end
        if gpus[1].driver then table.insert(tags, gpus[1].driver) end
        if gpus[1].vram_total and gpus[1].vram_total > 0 then
            table.insert(tags, fmt_bytes(gpus[1].vram_total))
        end
        gpu_str = (#tags > 0) and (gpus[1].name .. " [" .. table.concat(tags, ", ") .. "]") or gpus[1].name
    end

    local mem_pct = mem.usage or 0.0
    local mem_str = string.format("%s / %s (%.0f%%)", mem.used_human or "0 B", mem.total_human or "0 B", mem_pct)

    local swap_str = nil
    if mem.swap_total and mem.swap_total > 0 and sys.format_bytes then
        local spct = ((mem.swap_used or 0) / mem.swap_total) * 100.0
        swap_str = string.format(
            "%s / %s (%.0f%%)",
            sys.format_bytes(mem.swap_used or 0),
            sys.format_bytes(mem.swap_total),
            spct
        )
    end

    local root_disk = disks["/"] or disks[1]
    local disk_str = "N/A"
    if root_disk then
        disk_str = string.format(
            "%s / %s (%.0f%%)%s",
            root_disk.used_human or "0 B",
            root_disk.total_human or "0 B",
            root_disk.usage or 0,
            root_disk.fs and (" - " .. root_disk.fs) or ""
        )
    end

    local if_name, ip_addr = primary_ipv4(net)

    local rows = {
        { label = "OS",       value = distro,                              color = text },
        { label = "Host",     value = host_val,                            color = text },
        { label = "Kernel",   value = os_info.kernel or "unknown",         color = cyan },
        { label = "Uptime",   value = fmt_uptime(activity.uptime),         color = gold },
    }
    if os_info.packages_human then
        table.insert(rows, { label = "Packages", value = os_info.packages_human, color = text })
    end
    table.insert(rows, { label = "Shell",    value = os_info.shell or "N/A",              color = text })
    table.insert(rows, { label = "Display",  value = format_display(os_info, session),    color = cyan })
    table.insert(rows, { label = "WM",       value = wm_val,                              color = text })
    if os_info.gtk_theme then
        table.insert(rows, { label = "Theme", value = os_info.gtk_theme, color = pink })
    end
    if os_info.icons then
        table.insert(rows, { label = "Icons", value = os_info.icons, color = muted })
    end
    if os_info.ui_font then
        table.insert(rows, { label = "Font", value = os_info.ui_font, color = muted })
    end
    if os_info.cursor_theme then
        table.insert(rows, { label = "Cursor", value = os_info.cursor_theme, color = muted })
    end
    table.insert(rows, { label = "Terminal", value = os_info.terminal or "N/A", color = text })
    if os_info.terminal_font then
        table.insert(rows, { label = "TermFont", value = os_info.terminal_font, color = muted })
    end
    table.insert(rows, { label = "CPU",      value = cpu_str,                  color = text })
    if gpu_str then
        table.insert(rows, { label = "GPU", value = gpu_str, color = pink })
    end
    table.insert(rows, { label = "Memory",   value = mem_str,                  color = mint })
    if swap_str then
        table.insert(rows, { label = "Swap", value = swap_str, color = muted })
    end
    table.insert(rows, { label = "Disk /",   value = disk_str,                 color = gold })
    if ip_addr then
        table.insert(rows, { label = "Local IP", value = string.format("%s (%s)", ip_addr, if_name), color = cyan })
    end
    if sensors.battery and sensors.battery.percent then
        local b = sensors.battery
        local b_str = string.format("%.0f%% (%s)", b.percent, b.charging and "Charging" or "Discharging")
        if b.health_percent then
            b_str = b_str .. string.format(" • Health %.0f%%", b.health_percent)
        end
        table.insert(rows, { label = "Battery", value = b_str, color = mint })
    end
    if activity.boot_time then
        table.insert(rows, { label = "Boot", value = activity.boot_time, color = muted })
    end
    if os_info.username then
        table.insert(rows, { label = "User", value = os_info.username, color = muted })
    end
    if os_info.locale then
        table.insert(rows, { label = "Locale", value = os_info.locale, color = muted })
    end

    local total = #rows

    -- Rule 1 & 2: Redistribute into 2 columns ONLY when rows overflow height AND both
    -- columns can hold the full values without avoidable truncation; otherwise keep 1 full-width column.
    local col_gap = (w >= 72) and 3 or 2
    local compact_one = (w < 34)
    local label_w = compact_one and 8 or 10
    local sep = compact_one and ":" or "│"
    local val_offset = compact_one and (label_w + 1) or (label_w + 2)

    local max_val_w = 0
    for i = 1, total do
        local vw = text_w(ctx, rows[i].value)
        if vw > max_val_w then
            max_val_w = vw
        end
    end

    local two_col_w = math.floor((w - col_gap) / 2)
    local two_col_val_w = two_col_w - val_offset
    local use_two_cols = (total > h) and (w >= 54) and (two_col_val_w >= max_val_w)
    local num_cols = use_two_cols and 2 or 1
    local visual_rows = use_two_cols and math.ceil(total / 2) or total

    -- Rule 3: Adapt spacing smoothly when tight, preserving legibility
    local col_w = use_two_cols and two_col_w or w
    local val_w = math.max(4, col_w - val_offset)

    -- Rule 4: Activate vertical/horizontal scroll ONLY when content truly cannot fit
    local max_scroll_x = math.max(0, max_val_w - val_w)
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end
    local scroll_x = math.min(ctx.scroll_x or 0, max_scroll_x)

    local needs_scroll = visual_rows > h
    local visible_h = needs_scroll and math.max(1, h - 1) or h
    local max_scroll = math.max(0, visual_rows - visible_h)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    local function draw_item(x0, y, row)
        canvas:text(x0, y, text_win(ctx, row.label, label_w, 0), pink)
        canvas:text(x0 + label_w, y, sep, "#6D4C6E")
        canvas:text(x0 + val_offset, y, text_win(ctx, row.value, val_w, scroll_x), row.color)
    end

    for row_idx = 0, visible_h - 1 do
        local vr = scroll + row_idx + 1
        if vr > visual_rows then
            break
        end
        if num_cols == 2 then
            local left_row = rows[vr]
            local right_row = rows[vr + visual_rows]
            if left_row then
                draw_item(0, row_idx, left_row)
            end
            if right_row then
                draw_item(col_w + col_gap, row_idx, right_row)
            end
        else
            local item = rows[vr]
            if item then
                draw_item(0, row_idx, item)
            end
        end
    end

    if needs_scroll then
        local first_vis = scroll + 1
        local last_vis = math.min(visual_rows, scroll + visible_h)
        local hint = string.format("↑/↓ scroll (%d-%d/%d)", first_vis, last_vis, visual_rows)
        canvas:text(0, h - 1, text_win(ctx, hint, w, 0), "#A989AA")
    end
end

return M
