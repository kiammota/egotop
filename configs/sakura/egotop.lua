-- Egotop — Sakura Landscape Dashboard
-- A living Japanese twilight landscape with a sculpted Sakura tree on the RIGHT,
-- layered Mount Fuji & misty hills, drifting cherry blossom petals, and a 3-panel
-- translucent Arch Linux & real-time telemetry dashboard.

local registry = egotop.container_registry()
local sakura_theme = require("themes.sakura")

egotop.config({
    name = "sakura",
    greeting = "Sakura Twilight",
    message = "Japanese landscape telemetry dashboard",
    refresh_rate_ms = 1000,
    animation_fps = 24,
    time_format = "%H:%M:%S",
    date_format = "%Y-%m-%d",
    view_mode = "dashboard",
    startup_animation = "none",
    use_nerd_fonts = true,
    border = {
        enabled = true,
        style = "rounded",
        color = "#7B5378",
    },
})

egotop.theme({ theme = sakura_theme.setup })

-- Dedicated animated background canvas: living Japanese Sakura landscape behind all containers.
egotop.background({
    color = "#141226",
    opacity = 1.0,
    effect = {
        name = "sakura_landscape",
        fps = 24,
        speed = 1.0,
        density = 0.85,
    },
})

egotop.header({
    enabled = true,
    format = "✿ {name}  │  {time}  │  CPU {cpu}%  │  MEM {mem}%",
    color = "#F7A8C4",
    align = "center",
})

egotop.footer({
    enabled = false,
})

-- Subtle transparent top bar letting the twilight sky breathe
registry:register("header", egotop.container({
    region = "top",
    height = 1,
    transparent = true,
    effects = "allow",
    border = { enabled = false },
    kind = "header",
}))

-- Left Container: Arch Linux Identity (narrow, transparent over moonlit sky & mountains)
registry:register("arch_identity", egotop.container({
    title = "✿ Arch Linux",
    padding = 1,
    transparent = true,
    effects = "allow",
    border = {
        enabled = true,
        style = "rounded",
        color = "#7B5378",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.arch_identity",
            fps = 4,
        }),
    },
}))

-- Center Container: Real System Information (OS, Host, Kernel, Uptime, CPU, Memory, WM, Display, Terminal, Shell, Disk /)
registry:register("system_info", egotop.container({
    title = "✿ System Information",
    padding = 1,
    transparent = true,
    effects = "allow",
    border = {
        enabled = true,
        style = "rounded",
        color = "#8C5E86",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.system_info",
            fps = 4,
        }),
    },
}))

-- Right Container: Live Telemetry (CPU%, Temp, Freq, Cores, Memory, Real CPU History Graph)
-- Positioned over the sweeping Sakura tree on the right with full transparency.
registry:register("live_telemetry", egotop.container({
    title = "✿ Live Telemetry",
    padding = 1,
    transparent = true,
    effects = "allow",
    border = {
        enabled = true,
        style = "rounded",
        color = "#B06D94",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.live_telemetry",
            fps = 6,
        }),
    },
}))

-- 3-column balanced dashboard composition leaving generous breathing room for the landscape
registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.22,
    children = {
        "arch_identity",
        {
            direction = "horizontal",
            ratio = 0.56,
            children = { "system_info", "live_telemetry" },
        },
    },
}))

registry:start({ "header", "arch_identity", "system_info", "live_telemetry" })
