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
  local y = 0
  local fg = (ctx.theme and ctx.theme.text) or "#c8d0d8"
  local dim = (ctx.theme and ctx.theme.muted) or "#6a7a82"
  local accent = (ctx.theme and ctx.theme.primary) or "#39FF88"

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

  local function line(label, value, color)
    if y >= height then return end
    canvas:text(0, y, string.format("%-10s %s", label, value or "N/A"), color or fg)
    y = y + 1
  end

  local function barline(label, pct, extra)
    if y >= height then return end
    local bar_width = math.max(6, math.min(16, width - 18))
    local text = string.format("%-10s %s %s%s", label, bar(pct, bar_width), fmt_pct(pct), extra or "")
    canvas:text(0, y, text, accent)
    y = y + 1
  end

  for _, key in ipairs(fields) do
    local name = tostring(key):lower()
    if name == "os" then
      line("OS", sys.os and sys.os.distro)
    elseif name == "host" then
      line("Host", sys.os and (sys.os.hostname or sys.os.host_model))
    elseif name == "kernel" then
      line("Kernel", sys.os and sys.os.kernel)
    elseif name == "uptime" then
      line("Uptime", sys.activity and sys.activity.uptime_human)
    elseif name == "cpu" then
      local model = sys.cpu and sys.cpu.model
      if model and #model > width - 12 then model = model:sub(1, width - 15) .. "…" end
      line("CPU", model or (sys.cpu and (tostring(sys.cpu.cores) .. " cores")))
    elseif name == "cpu_usage" or name == "cpu-usage" then
      local extra = ""
      if sys.cpu and sys.cpu.temp then extra = string.format(" %.0f°C", sys.cpu.temp) end
      barline("CPU use", sys.cpu and sys.cpu.usage, extra)
    elseif name == "ram" or name == "memory" then
      local extra = ""
      if sys.memory and sys.memory.used_human and sys.memory.total_human then
        extra = string.format(" %s/%s", sys.memory.used_human, sys.memory.total_human)
      end
      barline("Memory", sys.memory and sys.memory.usage, extra)
    elseif name == "wm" then
      line("WM", sys.session and (sys.session.wm or sys.session.desktop))
    elseif name == "protocol" then
      line("Protocol", sys.session and sys.session.type)
    elseif name == "display" then
      line("Display", sys.session and sys.session.display)
    elseif name == "terminal" then
      line("Terminal", sys.os and sys.os.terminal)
    elseif name == "shell" then
      line("Shell", sys.os and sys.os.shell)
    elseif name:match("^storage:") then
      local mount = name:match("^storage:(.+)$") or "/"
      local disk = sys.disks and sys.disks[mount]
      if disk then
        barline(mount, disk.usage, string.format(" %s", disk.used_human or ""))
      else
        line(mount, "N/A", dim)
      end
    elseif name:match("^network:") then
      local iface_name = name:match("^network:(.+)$")
      local iface = sys.network and sys.network.interfaces and sys.network.interfaces[iface_name]
      if iface then
        line(iface_name, string.format("↓%d ↑%d KB/s",
          math.floor((iface.rx_bps or 0) / 1024),
          math.floor((iface.tx_bps or 0) / 1024)))
      else
        line(iface_name or "net", "N/A", dim)
      end
    elseif name == "load" then
      local activity = sys.activity
      if activity then
        line("Load", string.format("%.2f %.2f %.2f",
          activity.load1 or 0, activity.load5 or 0, activity.load15 or 0))
      end
    elseif name == "processes" then
      line("Procs", sys.activity and tostring(sys.activity.processes))
    end
  end
end

return M
