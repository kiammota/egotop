# Progressive Lua Examples (1–9)

[← Examples Index](README.md) · [Lua API Reference](../lua-api/README.md)

Every snippet below uses exact keys validated by Egotop's current Lua 5.4 runtime.

## 1. First Configuration

```lua
egotop.config({
    name = "Hello Egotop",
    refresh_rate_ms = 1000,
    border = { enabled = true, style = "rounded" },
})

egotop.layout({
    padding = 1,
    containers = {
        egotop.container({
            id = "hello",
            title = "Welcome",
            padding = 1,
            content = {
                egotop.text({
                    content = "Hello, Egotop!",
                    alignment = "center",
                }),
            },
        }),
    },
})
```

## 2. Creating a Background

```lua
egotop.background({
    color = "#10121C",
    opacity = 1.0,
    effect = {
        name = "starfield",
        fps = 24,
        speed = 0.8,
        density = 0.6,
    },
})
```

## 3. Creating Containers

```lua
local registry = egotop.container_registry()

registry:register("left", egotop.container({
    title = "Status",
    padding = 1,
    transparent = true,
    effects = "allow",
    content = { egotop.text({ content = "Left panel" }) },
}))

registry:register("right", egotop.container({
    title = "Notes",
    padding = 1,
    transparent = true,
    effects = "allow",
    content = { egotop.text({ content = "Right panel" }) },
}))

registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.5,
    children = { "left", "right" },
}))
registry:start({ "left", "right" })
```

## 4. Adding Components

Combine heterogeneous `TextNode` and `AnimationNode` instances inside one Container with weighted vertical tiling:

```lua
registry:register("hero", egotop.container({
    title = "Node Composition",
    padding = 1,
    layout = { direction = "vertical", gap = 1 },
    content = {
        egotop.text({
            content = "Egotop Native Canvas\nStrict Container -> Canvas -> Node ownership",
            alignment = "left",
            foreground = { color = "#8AD8C4", opacity = 1.0 },
            layout = { weight = 70, min_size = 3 },
        }),
        egotop.animation({
            type = "spinner",
            style = "braille",
            fps = 12,
            text = "Telemetry Active",
            color = "#9CE0F6",
            layout = { weight = 30, min_size = 1 },
        }),
    },
}))
```

## 5. Displaying Metrics

Using the built-in `egotop.telemetry()` panel (supports Linux & macOS metrics with automatic scroll):

```lua
registry:register("telemetry", egotop.container({
    title = "Live Metrics",
    padding = 1,
    content = egotop.telemetry({
        "os", "kernel", "uptime", "cpu", "topology",
        "cpu_usage", "temp", "ram", "swap", "gpu",
        "disk_io", "network", "battery", "storage:/",
    }),
}))
```

Or a custom Lua panel module (`panels/custom_metrics.lua`) reading `ctx.sys` directly:

```lua
local M = {}
function M.render(canvas, ctx)
    local sys = ctx.sys or {}
    local cpu = sys.cpu or {}
    local mem = sys.memory or {}
    local temp = cpu.temp and string.format("%.1f°C", cpu.temp) or (cpu.temp_status or "N/A")
    canvas:text(0, 0, string.format("CPU: %5.1f%%  Temp: %s", cpu.usage or 0, temp), ctx.theme.primary)
    canvas:text(0, 1, string.format("RAM: %s / %s", mem.used_human or "?", mem.total_human or "?"), ctx.theme.accent)
end
return M
```

## 6. Elaborate Mosaic Layouts

```lua
egotop.header({
    enabled = true,
    format = "{name}  │  {time}  │  CPU {cpu}%  │  MEM {mem}%",
    align = "center",
})

registry:register("header", egotop.container({
    region = "top",
    height = 1,
    transparent = true,
    border = { enabled = false },
    kind = "header",
}))

registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.45,
    children = {
        {
            direction = "vertical",
            ratio = 0.40,
            children = { "hero", "left" },
        },
        "telemetry",
    },
}))
registry:start({ "header", "hero", "left", "telemetry" })
```

## 7. Using Animations

Attach a startup intro script with `egotop.intro()`:

```lua
egotop.intro({
    enabled = true,
    script = "animations.sakura_intro",
    duration_ms = 2400,
    skippable = true,
})
```

## 8. Creating Themes

Create `themes/my_theme.lua`:

```lua
local M = {}
function M.setup()
    return {
        name = "Midnight Mint",
        background = "#0D1117",
        panel_background = "#161B22",
        primary = "#39FF88",
        secondary = "#58A6FF",
        accent = "#F8D090",
        text = "#E6EDF3",
        muted = "#8B949E",
        border = "#30363D",
        danger = "#FF6E8A",
    }
end
return M
```

Load it in `egotop.lua`:

```lua
local my_theme = require("themes.my_theme")
egotop.theme({ theme = my_theme.setup })
```

## 9. Organizing Larger Configurations

Split complex dashboards into a self-contained package directory (modeled on `configs/sakura/`):

```text
my-dashboard/
├── manifest.toml
├── egotop.lua
├── themes/my_theme.lua
├── animations/my_intro.lua
├── effects/my_background.lua
└── panels/
    ├── system_info.lua
    └── live_telemetry.lua
```

Install and activate with `egotop install ./my-dashboard && egotop`.
