-- Comprehensive fastfetch-style System Information panel using generic ctx.sys telemetry.

local M = {}

local function trunc(s, max_len)
    if not s or max_len <= 0 then
        return ""
    end
    if #s <= max_len then
        return s
    end
    if max_len <= 3 then
        return string.sub(s, 1, max_len)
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
        return string.format("%d hours, %d mins", hours, mins)
    else
        return string.format("%d mins", mins)
    end
end

local function primary_ipv4(net)
    if not net or not net.interfaces then
        return nil, nil
    end
    for i = 1, #net.interfaces do
        local iface = net.interfaces[i]
        if iface and iface.ipv4 and iface.name ~= "lo" then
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
    if w < 18 or h < 4 then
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
    local cpu_str = cpu.model or "Unknown CPU"
    if cpu.cores then
        cpu_str = string.format("%s (%d)", cpu_str, cpu.cores)
    end
    if cpu.freq_ghz then
        cpu_str = string.format("%s @ %.2f GHz", cpu_str, cpu.freq_ghz)
    end

    local gpu_str = nil
    if gpus[1] and gpus[1].name then
        gpu_str = gpus[1].name .. (gpus[1].discrete and " [Discrete]" or "")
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
    if os_info.locale then
        table.insert(rows, { label = "Locale", value = os_info.locale, color = muted })
    end

    local label_w = 10
    local val_x = label_w + 2
    local val_w = math.max(4, w - val_x)

    for i = 1, #rows do
        local y = i - 1
        if y >= h then
            break
        end
        local row = rows[i]
        canvas:text(0, y, trunc(row.label, label_w), pink)
        canvas:text(label_w, y, "│", "#6D4C6E")
        canvas:text(val_x, y, trunc(row.value, val_w), row.color)
    end
end

return M
