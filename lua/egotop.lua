-- Default dashboard — entirely defined in Lua. Rust only supplies metrics + canvas primitives.
local registry = egotop.container_registry()
local matrix = require("themes.matrix")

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
    -- Let the active theme choose the preset unless a user overrides it.
    border = {
        enabled = true,
    },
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
    border = { enabled = false },
    kind = "header",
})

registry:register("distro", {
    title = "Arch Linux",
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

-- Use the egotop.telemetry() constructor so init/update/render callbacks are
-- captured into InlineLuaScript the same way the documented examples do.
registry:register("system", {
    title = "System",
    padding = 1,
    content = egotop.telemetry({
        "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
        "wm", "protocol", "display", "terminal", "shell", "storage:/",
    }),
})

registry:register("delorian.gif", {
    title = "DeLorean DMC-12",
    transparent = false,
    content = egotop.canvas("delorean"),
})

registry:register("status_footer", {
    region = "bottom",
    height = 1,
    transparent = true,
    border = { enabled = false },
    kind = "spinner",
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
