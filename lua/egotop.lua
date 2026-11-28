-- Default dashboard — entirely defined in Lua. Rust only supplies metrics + canvas primitives.
local registry = egotop.container_registry()
local matrix = require("themes.matrix")
local telemetry_panel = require("panels.telemetry")

egotop.config({
    name = "egotop",
    greeting = "Welcome to egotop",
    message = "System monitor",
    refresh_rate_ms = 1000,
    animation_fps = 30,
    time_format = "%H:%M:%S",
    date_format = "%m/%d/%Y",
    view_mode = "dashboard",
    startup_animation = "none",
    font = "ANSI Shadow",
    use_nerd_fonts = true,
})
egotop.theme({ theme = matrix.setup })
egotop.background({ base = { type = "theme", opacity = 1.0 } })

-- Header: single-line, pure Lua
egotop.header({
    enabled = true,
    format = "{name}  │  {time}  │  CPU {cpu}%  │  MEM {mem}%",
})

-- Footer: single-line, pure Lua
egotop.footer({
    enabled = true,
    text = "Monitoring system telemetry",
    color = "#39FF88",
    align = "left",
})

registry:register("header", {
    region = "top",
    height = 1,
    transparent = true,
    render = function(canvas, ctx)
        local sys = egotop.sys()
        local name = "egotop"
        local time = sys.time or "--:--:--"
        local cpu = sys.cpu and sys.cpu.usage and string.format("%.0f", sys.cpu.usage) or "--"
        local mem = sys.memory and sys.memory.usage and string.format("%.0f", sys.memory.usage) or "--"
        local line = string.format("%s  │  %s  │  CPU %s%%  │  MEM %s%%", name, time, cpu, mem)
        local fg = (ctx.theme and ctx.theme.primary) or "#39FF88"
        canvas:text(0, 0, line, fg)
    end,
})

local sys_panel = telemetry_panel.setup({
    "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
    "wm", "protocol", "display", "terminal", "shell", "storage:/",
})

registry:register("distro", {
    title = "Arch Linux",
    border = { enabled = true },
    render = function(canvas, ctx)
        local fg = (ctx.theme and ctx.theme.primary) or "#39FF88"
        local dim = (ctx.theme and ctx.theme.muted) or "#6a7a82"
        canvas:text(0, 0, "    /\\", fg)
        canvas:text(0, 1, "   /__\\", fg)
        canvas:text(0, 3, "Canvas      :canvas", dim)
        canvas:text(0, 4, "Background  :background", dim)
        canvas:text(0, 5, "Intro       :intro", dim)
        canvas:text(0, 6, "Write/Quit  :write / :quit", dim)
    end,
})

registry:register("system", {
    title = "System",
    border = { enabled = true },
    padding = 1,
    init = sys_panel.init,
    update = sys_panel.update,
    render = sys_panel.render,
})

registry:register("delorian.gif", {
    title = "DeLorean DMC-12",
    border = { enabled = true },
    transparent = false,
    content = egotop.canvas("delorean"),
})

registry:register("status_footer", {
    region = "bottom",
    height = 1,
    transparent = true,
    render = function(canvas, ctx)
        local fg = (ctx.theme and ctx.theme.primary) or "#39FF88"
        local text = "Monitoring system telemetry"
        canvas:text(0, 0, "● " .. text, fg)
    end,
})

registry:layout(egotop.mosaic({
    gap = 1,
    split = "auto",
    default_ratio = 0.34,
    children = {
        {
            direction = "vertical",
            ratio = 0.32,
            children = { "distro", "system" },
        },
        "delorian.gif",
    },
}))
registry:start({ "header", "distro", "system", "delorian.gif", "status_footer" })
