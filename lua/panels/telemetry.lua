-- Pure-Lua telemetry panel. Consumes egotop.sys() metrics and draws via canvas.
local M = {}

local function bar(pct, width)
  width = math.max(4, width or 10)
  local filled = math.floor((pct or 0) / 100 * width + 0.5)
  filled = math.max(0, math.min(width, filled))
  return string.rep("█", filled) .. string.rep("░", width - filled)
end

local function fmt_pct(v)
  if v == nil then return "N/A" end
  return string.format("%.0f%%", v)
end

--- Build a render function for the given field list.
-- fields: array of keys e.g. { "os", "host", "cpu", "cpu_usage", "ram", ... }
function M.setup(fields)
  fields = fields or {
    "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
    "wm", "terminal", "shell", "storage:/",
  }

  return {
    kind = "canvas",
    init = function(_ctx) end,
    update = function(_dt, _t, _ctx) end,
    render = function(canvas, ctx)
      local sys = egotop.sys()
      local w = canvas.width or ctx.width or 40
      local y = 0
      local fg = (ctx.theme and ctx.theme.text) or "#c8d0d8"
      local dim = (ctx.theme and ctx.theme.muted) or "#6a7a82"
      local accent = (ctx.theme and ctx.theme.primary) or "#39FF88"

      local function line(label, value, color)
        if y >= (canvas.height or ctx.height or 20) then return end
        local text = string.format("%-10s %s", label, value or "N/A")
        canvas:text(0, y, text, color or fg)
        y = y + 1
      end

      local function barline(label, pct, extra)
        if y >= (canvas.height or ctx.height or 20) then return end
        local bw = math.max(6, math.min(16, w - 18))
        local text = string.format("%-10s %s %s%s", label, bar(pct, bw), fmt_pct(pct), extra or "")
        canvas:text(0, y, text, accent)
        y = y + 1
      end

      for _, key in ipairs(fields) do
        local k = tostring(key):lower()
        if k == "os" then
          line("OS", sys.os and sys.os.distro)
        elseif k == "host" then
          line("Host", (sys.os and (sys.os.hostname or sys.os.host_model)))
        elseif k == "kernel" then
          line("Kernel", sys.os and sys.os.kernel)
        elseif k == "uptime" then
          line("Uptime", sys.activity and sys.activity.uptime_human)
        elseif k == "cpu" then
          local model = sys.cpu and sys.cpu.model
          if model and #model > w - 12 then model = model:sub(1, w - 15) .. "…" end
          line("CPU", model or (sys.cpu and (tostring(sys.cpu.cores) .. " cores")))
        elseif k == "cpu_usage" or k == "cpu-usage" then
          local extra = ""
          if sys.cpu and sys.cpu.temp then
            extra = string.format(" %.0f°C", sys.cpu.temp)
          end
          barline("CPU use", sys.cpu and sys.cpu.usage, extra)
        elseif k == "ram" or k == "memory" then
          local extra = ""
          if sys.memory and sys.memory.used_human and sys.memory.total_human then
            extra = string.format(" %s/%s", sys.memory.used_human, sys.memory.total_human)
          end
          barline("Memory", sys.memory and sys.memory.usage, extra)
        elseif k == "wm" then
          line("WM", sys.session and (sys.session.wm or sys.session.desktop))
        elseif k == "protocol" then
          line("Protocol", sys.session and sys.session.type)
        elseif k == "display" then
          line("Display", sys.session and sys.session.display)
        elseif k == "terminal" then
          line("Terminal", sys.os and sys.os.terminal)
        elseif k == "shell" then
          line("Shell", sys.os and sys.os.shell)
        elseif k:match("^storage:") then
          local mount = k:match("^storage:(.+)$") or "/"
          local d = sys.disks and sys.disks[mount]
          if d then
            barline(mount, d.usage, string.format(" %s", d.used_human or ""))
          else
            line(mount, "N/A", dim)
          end
        elseif k:match("^network:") then
          local name = k:match("^network:(.+)$")
          local iface = sys.network and sys.network.interfaces and sys.network.interfaces[name]
          if iface then
            line(name, string.format("↓%d ↑%d KB/s",
              math.floor((iface.rx_bps or 0) / 1024),
              math.floor((iface.tx_bps or 0) / 1024)))
          else
            line(name or "net", "N/A", dim)
          end
        elseif k == "load" then
          local a = sys.activity
          if a then
            line("Load", string.format("%.2f %.2f %.2f", a.load1 or 0, a.load5 or 0, a.load15 or 0))
          end
        elseif k == "processes" then
          line("Procs", sys.activity and tostring(sys.activity.processes))
        end
      end
    end,
  }
end

return M
