-- Egotop — Sakura Landscape Dashboard
-- Left column: Detailed Arch Linux ASCII Logo stacked above full fastfetch-style System Information.
-- Right column: Expanded Real-Time Telemetry floating cleanly over the high-density ASCII Sakura tree.

local registry = egotop.container_registry()
local sakura_theme = require("themes.sakura")

egotop.config({
    name = "sakura",
    greeting = "Sakura Twilight",
    message = "Japanese landscape telemetry dashboard",
    refresh_rate_ms = 1000,
    fps = 24,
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

-- Customize text input cursor globally ("block" | "line" | "underline", blink = true | false)
egotop.input_cursor({
    style = "line",
    blink = true,
    blink_ms = 530,
})

-- Dedicated startup intro animation (runs once at launch for 2.4s, skippable with Esc/Enter/Space)
egotop.intro({
    enabled = true,
    script = "animations.sakura_intro",
    duration_ms = 2400,
    skippable = true,
})


-- Dedicated animated background canvas: living Sakura landscape composed 100% in Lua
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

registry:register("header", egotop.container({
    region = "top",
    height = 1,
    transparent = true,
    effects = "allow",
    border = { enabled = false },
    kind = "header",
}))

-- Top-Left Container: Detailed fastfetch-style Arch Linux ASCII Logo
registry:register("arch_identity", egotop.container({
    title = "✿ Arch Linux",
    padding = 1,
    transparent = true,
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#9C648C",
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

-- Bottom-Left Container: Comprehensive fastfetch-style System Information
registry:register("system_info", egotop.container({
    title = "✿ System Information",
    padding = 1,
    transparent = true,
    effects = "exclude",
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
            fps = 2,
        }),
    },
}))

-- Right Container: Detailed Real-Time Telemetry (CPU, Load, Per-Core, MEM, Swap, GPU, Disk, Net, Sparklines)
registry:register("live_telemetry", egotop.container({
    title = "✿ Live Telemetry",
    padding = 1,
    transparent = true,
    effects = "exclude",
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


-- Bottom-Right Container: Live Process Monitor Table (uses generic egotop.processes() API)
registry:register("processes", egotop.container({
    title = "✿ Processes",
    padding = 1,
    transparent = true,
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#9C648C",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.processes",
            fps = 4,
        }),
    },
}))



-- 2-column layout: Arch Logo + System Info on the left, Live Telemetry + Processes on the right
registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.46,
    children = {
        {
            direction = "vertical",
            ratio = 0.44,
            children = { "arch_identity", "system_info" },
        },
        {
            direction = "vertical",
            ratio = 0.54,
            children = { "live_telemetry", "processes" },
        },
    },
}))

registry:start({ "header", "arch_identity", "system_info", "live_telemetry", "processes" })
