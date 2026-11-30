# Lua API kickstart

Egotop uses Lua because users often need more than static settings. A terminal interface is made from data, layout, rendering, and behavior. Lua can describe all of those without exposing the terminal driver or requiring users to rebuild Rust for every presentation change.

The API follows a clear division:

- **Lua** declares the application, selects resources, composes containers, formats values, and draws into provided canvases.
- **Rust** collects metrics, manages the terminal, calculates geometry, schedules frames, validates resources, and composites drawing surfaces.

Lua is therefore both a declarative configuration language and a programming interface. Simple screens can be described with tables; custom panels can use callbacks and Lua modules.

## The smallest interface: Hello, world!

On Linux, save this as `~/.config/egotop/egotop.lua`:

```lua
egotop.config({
    name = "Hello Egotop",
    refresh_rate_ms = 1000,
    border = { enabled = false },
})

egotop.layout({
    containers = {
        {
            id = "hello",
            title = "Hello",
            text = "Hello, world!",
        },
    },
})
```

The `egotop.config()` call sets application-wide options. `egotop.layout()` declares one text container. No predefined dashboard is required.

## A small system dashboard

The built-in `egotop.telemetry(fields)` constructor creates a Canvas declaration using the reusable panel in `lua/panels/telemetry.lua`:

```lua
egotop.config({
    name = "System overview",
    refresh_rate_ms = 1000,
    animation_fps = 30,
    border = { enabled = true, style = "rounded" },
})

egotop.layout({
    padding = 1,
    gap = 1,
    containers = {
        {
            id = "system",
            title = "System",
            content = egotop.telemetry({
                "os", "host", "kernel", "uptime", "cpu", "cpu_usage", "ram",
                "wm", "terminal", "shell", "storage:/",
            }),
        },
    },
})
```

The telemetry field names are interpreted by the bundled panel. It supports `os`, `host`, `kernel`, `uptime`, `cpu`, `cpu_usage`, `ram`/`memory`, `wm`, `protocol`, `display`, `terminal`, `shell`, `load`, `processes`, `storage:<mount>`, and `network:<interface>`. The panel reads `ctx.sys` and draws rows and usage bars. This is a convenient starting point, not a required dashboard layout.

## A custom system-information panel

For more control, use an inline callback. The `canvas` argument exposes drawing methods; `ctx` includes a metrics snapshot and the active theme:

```lua
egotop.config({ name = "My system", refresh_rate_ms = 1000 })

egotop.layout({
    containers = {
        {
            id = "summary",
            title = "System summary",
            render = function(canvas, ctx)
                local sys = ctx.sys
                local primary = ctx.theme.primary
                local text = ctx.theme.text

                canvas:text(0, 0, sys.os.distro or "Unknown distribution", primary)
                canvas:text(0, 1, "Kernel: " .. (sys.os.kernel or "N/A"), text)
                canvas:text(0, 2, "CPU: " .. (sys.cpu.model or "N/A"), text)
                canvas:text(0, 3, "CPU usage: " .. tostring(sys.cpu.usage or "N/A") .. "%", text)
                canvas:text(0, 4, "Memory: " .. tostring(sys.memory.usage or "N/A") .. "%", text)
                canvas:text(0, 5, "Uptime: " .. (sys.activity.uptime_human or "N/A"), text)
            end,
        },
    },
})
```

Metric values can be missing when the operating system or hardware does not provide them. Guard optional values rather than assuming every field exists.

## A Fastfetch-like composition

To create several independent panels and choose their spatial relationships, use the registry and mosaic API:

```lua
local registry = egotop.container_registry()

egotop.config({
    name = "Terminal system profile",
    refresh_rate_ms = 1000,
    border = { enabled = true, style = "rounded" },
})

registry:register("identity", {
    title = "Identity",
    render = function(canvas, ctx)
        canvas:text(0, 0, "Linux workstation", ctx.theme.primary)
        canvas:text(0, 1, ctx.sys.os.hostname or "unknown host")
        canvas:text(0, 2, ctx.sys.os.kernel or "unknown kernel")
        canvas:text(0, 3, ctx.sys.os.terminal or "unknown terminal")
    end,
})

registry:register("hardware", {
    title = "Hardware",
    content = egotop.telemetry({ "cpu", "cpu_usage", "ram", "storage:/" }),
})

registry:register("session", {
    title = "Session",
    render = function(canvas, ctx)
        canvas:text(0, 0, "WM: " .. (ctx.sys.session.wm or "N/A"))
        canvas:text(0, 1, "Shell: " .. (ctx.sys.os.shell or "N/A"))
        canvas:text(0, 2, "Display: " .. (ctx.sys.session.display or "N/A"))
    end,
})

registry:layout({
    gap = 1,
    padding = 1,
    split = "horizontal",
    default_ratio = 0.38,
    children = {
        "identity",
        {
            direction = "vertical",
            ratio = 0.5,
            children = { "hardware", "session" },
        },
    },
})

registry:start({ "identity", "hardware", "session" })
```

This creates a left identity panel and a vertically split right column. The mosaic tree contains container IDs and split nodes; a container itself cannot contain another container.

## From configuration to a running screen

The main configuration is evaluated once during initial load and again during reload. The API functions mutate a native configuration bundle; the runtime validates that result and then the app creates or updates the required renderers and resources.

For registry-based layouts, the lifecycle is explicit:

1. `egotop.container_registry()` opts into explicit activation.
2. `registry:register(id, definition)` stores a container definition.
3. `registry:layout(tree)` stores the spatial mosaic tree.
4. `registry:start(ids)` selects the registered containers that participate.

For a simple flat layout, `egotop.layout({ containers = {...} })` performs the declaration directly.

## Writing a Canvas callback

A callback uses a per-container Canvas, not the terminal's global coordinate system:

```lua
render = function(canvas, ctx)
    canvas:clear(" ")
    canvas:text(0, 0, "CPU", ctx.theme.primary)
    canvas:rect_uv(0.0, 0.35, 0.8, 0.12, ctx.theme.accent, nil, true)
end
```

The `canvas` object has local `width` and `height`; drawing outside those dimensions is clipped by the surface. `ctx` includes `name`, `description`, dimensions, timing/state fields, `theme`, `sys`, and `metrics` where applicable. See [rendering](rendering.md) and [metrics](metrics.md) for exact fields and functions.

## Callback isolation: an important restriction

Inline callbacks are dumped to Lua bytecode and loaded into a separate VM. Captured local variables (upvalues) from the configuration's outer scope are not retained. This does not work as a way to pass arbitrary closures:

```lua
local label = "CPU"
render = function(canvas, ctx)
    canvas:text(0, 0, label) -- `label` is an outer-scope upvalue and is not preserved.
end
```

Prefer literal values inside the callback, read metrics from `ctx`, use `ctx.state.fields` for configured string fields, or require modules available to the isolated VM. Inline callbacks should be self-contained.

## Declarative versus programmable behavior

Use declarative tables for properties that the parser already exposes: app settings, container dimensions, border settings, theme colors, and layout trees. Use callbacks/modules when the desired behavior is dynamic or visual: formatting metrics, drawing custom shapes, animating a Canvas, or scheduling an intro sequence.

There are boundaries. Lua cannot currently create arbitrary native collectors or access every internal Rust object. A feature that requires new system collection, new terminal input semantics, a new layout primitive, or new native rendering behavior may require a Rust change and a corresponding Lua API addition.

## Where to continue

- Exact settings and defaults: [configuration](configuration.md).
- All container fields, inheritance, and mosaic behavior: [containers](containers.md).
- Canvas methods and callback context: [rendering](rendering.md).
- Available metrics: [metrics](metrics.md).
- Canvas and typed Nodes (`egotop.text`, `egotop.animation`, `egotop.container`): [canvas](canvas.md).
- Lua animations and native transitions: [animations](animations.md).
