-- Pure-Lua telemetry panel. Rust supplies a read-only metrics snapshot and Canvas API.
-- Callback functions are dumped as bytecode and loaded in an isolated VM, so avoid
-- outer-scope captures. Per-panel options are copied into ctx.state.fields.
local M = {}

local DEFAULT_FIELDS = {
  "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
  "wm", "terminal", "shell", "storage:/",
}

function M.setup(fields)
  return { fields = fields or DEFAULT_FIELDS }
end

function M.init(_ctx)
end

function M.update(_dt, _elapsed, _ctx)
end

function M.render(canvas, ctx)
  -- This callback is serialized independently; keep fallback data local so it has
  -- no dependency on module-scope closure upvalues in the isolated Canvas VM.
  local fallback_fields = {
    "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
    "wm", "terminal", "shell", "storage:/",
  }
  local fields = (ctx.state and ctx.state.fields) or fallback_fields
  local sys = ctx.sys or egotop.sys()
  local width = canvas.width or ctx.width or 40
  local height = canvas.height or ctx.height or 20
  local fg = (ctx.theme and ctx.theme.text) or "#c8d0d8"
  local dim = (ctx.theme and ctx.theme.muted) or "#6a7a82"
  local accent = (ctx.theme and ctx.theme.primary) or "#39FF88"
  local fmt_bytes = sys.format_bytes or function(n) return tostring(n or 0) .. " B" end

  local function bar(pct, bar_width)
    bar_width = math.max(4, bar_width or 10)
    local filled = math.floor((pct or 0) / 100 * bar_width + 0.5)
    filled = math.max(0, math.min(bar_width, filled))
    return string.rep("█", filled) .. string.rep("░", bar_width - filled)
  end

  local function fmt_pct(value)
    if value == nil then return "N/A" end
    return string.format("%.0f%%", value)
  end

  local function fmt_rate(bps)
    if not bps or bps <= 0 then return "0 B/s" end
    if bps < 1024 then return string.format("%.0f B/s", bps) end
    if bps < 1024 * 1024 then return string.format("%.1f KiB/s", bps / 1024) end
    return string.format("%.2f MiB/s", bps / (1024 * 1024))
  end

  local lines = {}
  local function add_line(label, value, color)
    table.insert(lines, { text = string.format("%-10s %s", label, value or "N/A"), color = color or fg })
  end

  local function add_barline(label, pct, extra)
    local bar_width = math.max(6, math.min(16, width - 18))
    local text = string.format("%-10s %s %s%s", label, bar(pct, bar_width), fmt_pct(pct), extra or "")
    table.insert(lines, { text = text, color = accent })
  end

  for _, key in ipairs(fields) do
    local name = tostring(key):lower()
    if name == "os" then
      add_line("OS", sys.os and sys.os.distro)
    elseif name == "host" then
      add_line("Host", sys.os and (sys.os.hostname or sys.os.host_model))
    elseif name == "kernel" then
      add_line("Kernel", sys.os and sys.os.kernel)
    elseif name == "uptime" then
      add_line("Uptime", sys.activity and sys.activity.uptime_human)
    elseif name == "boot_time" then
      add_line("Boot", sys.activity and sys.activity.boot_time)
    elseif name == "cpu" then
      local model = sys.cpu and sys.cpu.model
      if model and #model > width - 12 then model = model:sub(1, width - 15) .. "…" end
      add_line("CPU", model or (sys.cpu and (tostring(sys.cpu.cores) .. " cores")))
    elseif name == "topology" then
      local topo = sys.cpu and sys.cpu.topology
      if topo then
        local cores_s = (topo.performance_cores and topo.efficiency_cores)
          and string.format("%dP+%dE", topo.performance_cores, topo.efficiency_cores)
          or string.format("%s/%s", tostring(topo.physical_cores or "?"), tostring(topo.logical_cores or "?"))
        add_line("Topology", string.format("%s %s (%s)", topo.vendor or "?", topo.architecture or "?", cores_s))
      else
        add_line("Topology", "N/A", dim)
      end
    elseif name == "cpu_usage" or name == "cpu-usage" then
      local extra = ""
      if sys.cpu and sys.cpu.temp then extra = string.format(" %.0f°C", sys.cpu.temp) end
      add_barline("CPU use", sys.cpu and sys.cpu.usage, extra)
    elseif name == "temp" or name == "thermals" then
      if sys.cpu and sys.cpu.temp then
        add_line("CPU Temp", string.format("%.1f°C", sys.cpu.temp))
      else
        add_line("CPU Temp", (sys.cpu and sys.cpu.temp_status) or "N/A", dim)
      end
    elseif name == "ram" or name == "memory" then
      local extra = ""
      if sys.memory and sys.memory.used_human and sys.memory.total_human then
        extra = string.format(" %s/%s", sys.memory.used_human, sys.memory.total_human)
      end
      if sys.memory and sys.memory.compressed_human then
        extra = extra .. " (cmp " .. sys.memory.compressed_human .. ")"
      end
      add_barline("Memory", sys.memory and sys.memory.usage, extra)
    elseif name == "swap" then
      if sys.memory and sys.memory.swap_total and sys.memory.swap_total > 0 then
        local spct = ((sys.memory.swap_used or 0) / sys.memory.swap_total) * 100.0
        add_barline("Swap", spct, string.format(" %s/%s", fmt_bytes(sys.memory.swap_used or 0), fmt_bytes(sys.memory.swap_total)))
      else
        add_line("Swap", "None", dim)
      end
    elseif name == "gpu" then
      local g = sys.gpus and sys.gpus[1]
      if g and g.name then
        local s = g.name
        if g.busy then s = string.format("%s %.0f%%", s, g.busy) end
        if g.vram_used and g.vram_total and g.vram_total > 0 then
          s = string.format("%s (%s/%s)", s, fmt_bytes(g.vram_used), fmt_bytes(g.vram_total))
        end
        add_line("GPU", s)
      else
        add_line("GPU", "N/A", dim)
      end
    elseif name == "disk_io" then
      local dio = sys.disk_io
      if dio and dio.status == "available" then
        add_line("Disk I/O", string.format("R %s  W %s", fmt_rate(dio.read_bps), fmt_rate(dio.write_bps)))
      else
        add_line("Disk I/O", (dio and dio.status) or "unsupported", dim)
      end
    elseif name == "battery" then
      local b = sys.sensors and sys.sensors.battery
      if b and b.percent then
        add_barline("Battery", b.percent, b.charging and " (Charging)" or "")
      else
        add_line("Battery", "N/A", dim)
      end
    elseif name == "fans" then
      local fans = sys.sensors and sys.sensors.fans
      if fans and #fans > 0 and fans[1].rpm then
        add_line("Fan", string.format("%s %d RPM", fans[1].label or "fan1", fans[1].rpm))
      else
        add_line("Fan", "N/A", dim)
      end
    elseif name == "wm" then
      add_line("WM", sys.session and (sys.session.wm or sys.session.desktop))
    elseif name == "protocol" then
      add_line("Protocol", sys.session and sys.session.type)
    elseif name == "display" then
      add_line("Display", sys.session and sys.session.display)
    elseif name == "terminal" then
      add_line("Terminal", sys.os and sys.os.terminal)
    elseif name == "shell" then
      add_line("Shell", sys.os and sys.os.shell)
    elseif name:match("^storage:") then
      local mount = name:match("^storage:(.+)$") or "/"
      local disk = sys.disks and sys.disks[mount]
      if disk then
        add_barline(mount, disk.usage, string.format(" %s", disk.used_human or ""))
      else
        add_line(mount, "N/A", dim)
      end
    elseif name == "network" then
      local net = sys.network
      if net then
        add_line("Network", string.format("↓%s ↑%s", fmt_rate(net.rx_bps), fmt_rate(net.tx_bps)))
      else
        add_line("Network", "N/A", dim)
      end
    elseif name:match("^network:") then
      local iface_name = name:match("^network:(.+)$")
      local iface = sys.network and sys.network.interfaces and sys.network.interfaces[iface_name]
      if iface then
        add_line(iface_name, string.format("↓%s ↑%s", fmt_rate(iface.rx_bps), fmt_rate(iface.tx_bps)))
      else
        add_line(iface_name or "net", "N/A", dim)
      end
    elseif name == "load" then
      local activity = sys.activity
      if activity then
        add_line("Load", string.format("%.2f %.2f %.2f",
          activity.load1 or 0, activity.load5 or 0, activity.load15 or 0))
      end
    elseif name == "processes" then
      add_line("Procs", sys.activity and sys.activity.processes and tostring(sys.activity.processes))
    elseif name == "threads" then
      add_line("Threads", sys.activity and sys.activity.threads and tostring(sys.activity.threads))
    end
  end

  local total = #lines
  local needs_scroll = total > height
  local visible_h = needs_scroll and math.max(1, height - 1) or height
  local max_scroll = math.max(0, total - visible_h)
  if ctx.set_scroll_max then
    ctx.set_scroll_max(needs_scroll and max_scroll or 0)
  end
  local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0

  for i = 0, visible_h - 1 do
    local item = lines[scroll + i + 1]
    if not item then break end
    canvas:text(0, i, item.text, item.color)
  end
  if needs_scroll then
    canvas:text(0, height - 1, string.format("↑/↓ (%d-%d/%d)", scroll + 1, math.min(total, scroll + visible_h), total), dim)
  end
end

return M
