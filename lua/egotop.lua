-- Default dashboard — Lua-only configuration using the native node-based Canvas architecture.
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
egotop.background({ color = "#050A07", opacity = 1.0 })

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

registry:register("header", egotop.container({
    region = "top",
    height = 1,
    transparent = true,
    border = { enabled = false },
    kind = "header",
}))

-- Demonstrates heterogeneous nodes (TextNode + AnimationNode) in a single Container-owned Canvas
-- with vertical automatic tiling and 70/30 weighted distribution.
registry:register("distro", egotop.container({
    title = "Arch Linux",
    padding = 1,
    layout = {
        direction = "vertical",
        gap = 1,
    },
    content = {
        egotop.text({
            content = "    /\\\n   /__\\\n\nCanvas      :canvas\nBackground  :background\nIntro       :intro\nWrite/Quit  :write / :quit",
            alignment = "left",
            foreground = {
                color = "#39FF88",
                opacity = 1.0,
            },
            layout = {
                weight = 70,
                min_size = 5,
            },
        }),
        egotop.animation({
            type = "spinner",
            style = "braille",
            fps = 12,
            text = "System Ready",
            color = "#00D9FF",
            alignment = "left",
            layout = {
                weight = 30,
                min_size = 1,
            },
        }),
    },
}))

-- Live telemetry container using the telemetry panel constructor.
registry:register("system", egotop.container({
    title = "System",
    padding = 1,
    content = egotop.telemetry({
        "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
        "wm", "protocol", "display", "terminal", "shell", "storage:/",
    }),
}))

-- Demonstrates a native AnimationNode powered by the existing DeLorean animation script.
registry:register("delorian.gif", egotop.container({
    title = "DeLorean DMC-12",
    transparent = false,
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "delorean",
            fps = 30,
        }),
    },
}))

-- Demonstrates horizontal automatic tiling with default equal distribution (50/50) across two nodes.
registry:register("status_footer", egotop.container({
    region = "bottom",
    height = 1,
    transparent = true,
    border = { enabled = false },
    layout = {
        direction = "horizontal",
        gap = 1,
    },
    content = {
        egotop.animation({
            type = "spinner",
            style = "braille",
            fps = 12,
            text = "Monitoring system telemetry",
            color = "#39FF88",
            alignment = "left",
        }),
        egotop.text({
            content = "Press : for commands  │  ? for help",
            alignment = "right",
            foreground = {
                color = "#5F7D6B",
                opacity = 1.0,
            },
        }),
    },
}))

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
