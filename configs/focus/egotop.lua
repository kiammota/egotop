-- Egotop — Focus Dashboard
-- Minimalist, monochrome obsidian-and-graphite system telemetry workspace.
-- Architecture: every Container owns a single Canvas and all Nodes belong strictly to it.

local registry = egotop.container_registry()
local focus_theme = require("themes.focus")

egotop.config({
    name = "focus",
    greeting = "Focus",
    message = "Monochrome precision telemetry",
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
        color = "#28282E",
    },
})

egotop.theme({ theme = focus_theme.setup })

egotop.input_cursor({
    style = "line",
    blink = true,
    blink_ms = 530,
})

egotop.intro({
    enabled = true,
    script = "animations.focus_intro",
    duration_ms = 2400,
    skippable = true,
})

egotop.background({
    color = "#050505",
    opacity = 1.0,
    effect = {
        name = "focus_backdrop",
        fps = 12,
        speed = 0.6,
        density = 0.35,
    },
})

egotop.header({
    enabled = true,
    format = "FOCUS  │  {name}  │  {time}  │  CPU {cpu}%  │  MEM {mem}%",
    color = "#EDEDEF",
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

registry:register("system_overview", egotop.container({
    title = "System Overview",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#28282E",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.system_overview",
            fps = 2,
        }),
    },
}))

registry:register("cpu", egotop.container({
    title = "CPU",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#2E2E35",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.cpu_panel",
            fps = 12,
        }),
    },
}))

registry:register("memory", egotop.container({
    title = "Memory",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#2E2E35",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.memory_panel",
            fps = 12,
        }),
    },
}))

registry:register("storage", egotop.container({
    title = "Storage",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#28282E",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.storage_panel",
            fps = 2,
        }),
    },
}))

registry:register("network", egotop.container({
    title = "Network",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#28282E",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.network_panel",
            fps = 6,
        }),
    },
}))

registry:register("processes", egotop.container({
    title = "Processes",
    padding = 1,
    transparent = false,
    background = "#0B0B0D",
    effects = "exclude",
    border = {
        enabled = true,
        style = "rounded",
        color = "#32323A",
    },
    layout = {
        direction = "vertical",
        gap = 0,
    },
    content = {
        egotop.animation({
            type = "script",
            script = "panels.processes_panel",
            fps = 6,
        }),
    },
}))

-- Balanced btop-inspired mosaic:
-- Left column (38%): System Overview / Storage / Network
-- Right column (62%): CPU + Memory on top, Processes on bottom
registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.38,
    children = {
        {
            direction = "vertical",
            ratio = 0.36,
            children = {
                "system_overview",
                {
                    direction = "vertical",
                    ratio = 0.50,
                    children = { "storage", "network" },
                },
            },
        },
        {
            direction = "vertical",
            ratio = 0.48,
            children = {
                {
                    direction = "horizontal",
                    ratio = 0.56,
                    children = { "cpu", "memory" },
                },
                "processes",
            },
        },
    },
}))

registry:start({ "header", "system_overview", "cpu", "memory", "storage", "network", "processes" })
