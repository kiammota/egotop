-- Focus — System Overview Panel
-- Displays Hostname, OS, Kernel, Architecture, Uptime, CPU model, GPU, Primary IPv4, and Load.
local ui = require("panels.common")
local C = ui.C

local M = {}

local function primary_ipv4(net)
    if not net or not net.interfaces then
        return nil, nil
    end
    for i = 1, #net.interfaces do
        local iface = net.interfaces[i]
        if iface and iface.ipv4 and iface.name ~= "lo" and iface.name ~= "lo0" then
            return iface.ipv4, iface.name
        end
    end
    return nil, nil
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 14 or h < 2 then
        return
    end

    local sys = ctx.metrics or {}
    local os_t = sys.os or {}
    local cpu = sys.cpu or {}
    local gpus = sys.gpus or {}
    local act = sys.activity or {}
    local sess = sys.session or {}

    local host = os_t.hostname or "localhost"
    local os_str = os_t.distro or os_t.name or "Unknown OS"
    local kernel = os_t.kernel or "N/A"
    local arch = os_t.arch or "unknown"
    local uptime = act.uptime_human or ui.fmt_uptime(act.uptime)
    local cpu_model = cpu.model or "Unknown CPU"
    local gpu_name = (gpus[1] and gpus[1].name) or nil
    local ip, iface_name = primary_ipv4(sys.network)
    local env_str = sess.wm or sess.desktop or sess.type

    local rows = {
        { label = "Host",   value = host,                                 color = C.white },
        { label = "OS",     value = os_str,                               color = C.text },
        { label = "Kernel", value = kernel,                               color = C.silver },
        { label = "Arch",   value = arch,                                 color = C.silver },
        { label = "Uptime", value = uptime,                               color = C.text },
        { label = "CPU",    value = cpu_model,                            color = C.silver },
    }
    if gpu_name then
        table.insert(rows, { label = "GPU", value = gpu_name, color = C.silver })
    end
    if ip then
        local net_lbl = iface_name and (ip .. " (" .. iface_name .. ")") or ip
        table.insert(rows, { label = "IPv4", value = net_lbl, color = C.silver })
    end
    if env_str and env_str ~= "" then
        table.insert(rows, { label = "Session", value = env_str, color = C.muted })
    end
    if act.load1 then
        table.insert(rows, {
            label = "Load",
            value = string.format("%.2f  %.2f  %.2f", act.load1 or 0, act.load5 or 0, act.load15 or 0),
            color = C.text,
        })
    end

    local total = #rows
    local label_w = (w < 30) and 7 or 8
    local sep = (w < 30) and ":" or "│"
    local val_offset = (w < 30) and (label_w + 1) or (label_w + 2)
    local val_w = math.max(4, w - val_offset)

    local max_val_w = 0
    for i = 1, total do
        local vw = ui.text_w(ctx, rows[i].value)
        if vw > max_val_w then
            max_val_w = vw
        end
    end

    local max_scroll_x = math.max(0, max_val_w - val_w)
    if ctx.set_scroll_x_max then
        ctx.set_scroll_x_max(max_scroll_x)
    end
    local scroll_x = math.min(ctx.scroll_x or 0, max_scroll_x)

    local needs_scroll = total > h
    local visible_h = needs_scroll and math.max(1, h - 1) or h
    local max_scroll = math.max(0, total - visible_h)
    if ctx.set_scroll_max then
        ctx.set_scroll_max(needs_scroll and max_scroll or 0)
    end
    local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

    for i = 0, visible_h - 1 do
        local row = rows[scroll + i + 1]
        if not row then
            break
        end
        canvas:text(0, i, ui.text_win(ctx, row.label, label_w, 0), C.muted)
        canvas:text(label_w, i, sep, C.sep)
        canvas:text(val_offset, i, ui.text_win(ctx, row.value, val_w, scroll_x), row.color)
    end

    if needs_scroll then
        local hint = string.format("↑/↓ %d-%d/%d", scroll + 1, math.min(total, scroll + visible_h), total)
        canvas:text(0, h - 1, ui.text_win(ctx, hint, w, 0), C.dim)
    end
end

return M
