-- Center Container Panel: Real System Information with clean alignment and visual hierarchy.
local M = {}

local function fmt_uptime(secs)
    if not secs then return "N/A" end
    local s = math.floor(secs)
    local days = math.floor(s / 86400)
    local hours = math.floor((s % 86400) / 3600)
    local mins = math.floor((s % 3600) / 60)
    if days > 0 then
        return string.format("%dd %dh %dm", days, hours, mins)
    elseif hours > 0 then
        return string.format("%dh %dm", hours, mins)
    else
        return string.format("%dm", mins)
    end
end

local function mini_bar(pct, width)
    local p = math.max(0, math.min(100, pct or 0))
    local filled = math.floor((p / 100.0) * width + 0.5)
    return string.rep("█", filled) .. string.rep("░", math.max(0, width - filled))
end

local function find_root_disk(disks)
    if not disks then return nil end
    for i = 1, #disks do
        if disks[i].mount == "/" then
            return disks[i]
        end
    end
    return disks[1]
end

local function clip(str, max_len)
    if max_len <= 0 then return "" end
    if #str <= max_len then return str end
    if max_len <= 1 then return string.sub(str, 1, max_len) end
    return string.sub(str, 1, max_len - 1) .. "…"
end

function M.init(ctx) end
function M.update(dt, elapsed, ctx) end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w <= 0 or h <= 0 then return end

    local sys = ctx.sys or {}
    local os_info = sys.os or {}
    local cpu = sys.cpu or {}
    local mem = sys.memory or {}
    local session = sys.session or {}
    local activity = sys.activity or {}
    local root_disk = find_root_disk(sys.disks)

    local pink = (ctx.theme and ctx.theme.primary) or "#F7A8C4"
    local cyan = (ctx.theme and ctx.theme.secondary) or "#88D4C8"
    local gold = (ctx.theme and ctx.theme.accent) or "#FFD89B"
    local text = (ctx.theme and ctx.theme.text) or "#F7EEF2"
    local muted = (ctx.theme and ctx.theme.muted) or "#A492AD"

    local cpu_pct = cpu.usage or 0
    local mem_pct = mem.usage or 0
    local mem_str = string.format(
        "%s / %s (%.0f%%)",
        mem.used_human or "?",
        mem.total_human or "?",
        mem_pct
    )
    local disk_str = "N/A"
    if root_disk then
        disk_str = string.format(
            "%s / %s (%.0f%%)",
            root_disk.used_human or "?",
            root_disk.total_human or "?",
            root_disk.usage or 0
        )
    end

    local rows = {
        { label = "OS",       value = os_info.distro or "Linux",              color = text },
        { label = "Host",     value = os_info.hostname or "unknown",          color = text },
        { label = "Kernel",   value = os_info.kernel or "unknown",            color = cyan },
        { label = "Uptime",   value = fmt_uptime(activity.uptime),            color = gold },
        { label = "CPU",      value = cpu.model or "Unknown CPU",             color = text },
        { label = "CPU Load", value = string.format("%.1f%%  %s", cpu_pct, mini_bar(cpu_pct, 10)), color = pink },
        { label = "Memory",   value = mem_str,                                color = cyan },
        { label = "WM",       value = session.wm or session.desktop or "TTY", color = text },
        { label = "Display",  value = session.display or "N/A",               color = text },
        { label = "Terminal", value = os_info.terminal or "N/A",              color = text },
        { label = "Shell",    value = os_info.shell or "N/A",                 color = text },
        { label = "Disk /",   value = disk_str,                               color = gold },
    }

    local label_w = 10
    local val_x = label_w + 2
    local val_w = math.max(1, w - val_x)

    for i = 1, #rows do
        local y = i - 1
        if y >= h then break end
        local row = rows[i]
        canvas:text(0, y, string.format("%-10s", row.label), pink)
        canvas:text(label_w, y, "│ ", muted)
        canvas:text(val_x, y, clip(row.value, val_w), row.color)
    end
end

return M
