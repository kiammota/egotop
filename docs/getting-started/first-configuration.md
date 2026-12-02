# First Configuration

[← Installation](installation.md) · [Documentation Hub](../README.md) · [Next: Project Structure →](project-structure.md)

Egotop loads its primary configuration from `~/.config/egotop/egotop.lua` (or the active package's `egotop.lua` when a package is enabled via `egotop --activate <name>`).

## Step 1 — Global Settings

Every configuration starts with `egotop.config(options)` to set basic identity, refresh rate, visual FPS, and global border defaults:

```lua
egotop.config({
    name = "Workstation",
    refresh_rate_ms = 1000,
    fps = 24,
    border = {
        enabled = true,
        style = "rounded",
        color = "#5E81AC",
    },
})
```

## Step 2 — Theme & Background

```lua
local nord = require("themes.nord")
egotop.theme({ theme = nord.setup })
egotop.background({ color = "#1B1F2A", opacity = 1.0 })
```

## Step 3 — Register Containers & Layout

Use `egotop.container_registry()` to declare named containers, arrange them with `egotop.mosaic()`, and activate them with `registry:start()`:

```lua
local registry = egotop.container_registry()

registry:register("info", egotop.container({
    title = "Overview",
    padding = 1,
    content = {
        egotop.text({
            content = "Egotop is running.\nPress : for commands, ? for help, q to quit.",
            alignment = "left",
        }),
    },
}))

registry:register("stats", egotop.container({
    title = "Telemetry",
    padding = 1,
    content = egotop.telemetry({
        "os", "kernel", "uptime", "cpu", "topology",
        "cpu_usage", "temp", "ram", "swap", "gpu", "disk_io", "network", "storage:/",
    }),
}))

registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.35,
    children = { "info", "stats" },
}))

registry:start({ "info", "stats" })
```

Save the file and Egotop will automatically detect the change and hot-reload. If you introduce a typo or unknown key, Egotop reports the exact error and keeps the last known-good UI active.

## Next Steps

- Learn the directory layout in [Project Structure](project-structure.md).
- Explore all 9 runnable configs in [Progressive Examples](../examples/README.md).
- Dive into the [Lua API Reference](../lua-api/README.md).
