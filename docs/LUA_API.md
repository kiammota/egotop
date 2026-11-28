# EgoTop Lua API Reference

All configuration, visual styling, effects, animations, fonts, container definitions, and mosaic layouts in **EgoTop** are written in **Lua 5.4** under `~/.config/egotop/`.

---

## Directory Structure

```text
~/.config/egotop/
├── egotop.lua          # Main entrypoint and composition script
├── themes/             # Importable theme modules (`setup(overrides) -> table`)
├── effects/            # Background & container canvas effect modules (`setup(opts) -> effect`)
├── animations/         # Isolated startup / boxed animations (`setup(api)`)
└── fonts/              # ASCII / block font modules (`setup() -> font`)
```

---

## 1. General Configuration: `egotop.config(tbl)`

```lua
egotop.config({
    name = "egotop",
    greeting = "Hello, {user}!",
    user_override = nil,
    message = "Welcome back to your Linux environment.",
    refresh_rate_ms = 1000,
    animation_fps = 30,
    time_format = "%H:%M:%S",
    date_format = "%m/%d/%Y",
    hide_unavailable = false,
    view_mode = "dashboard", -- "dashboard" | "compact" | "minimal"
    default_page = 1,
    startup_animation = "matrix_boot",
    font = "ANSI Shadow",
    ascii_fallback = false,
    use_nerd_fonts = true,
    marquee_speed = 12.0,
})
```

---

## 2. Wait Gate: `egotop.wait(tbl)` (Optional)

```lua
egotop.wait({
    enabled = true,
    trigger = "any", -- "key" | "mouse" | "any"
    message = "Press any key to start",
    animation = "cursor_expand",
    cursor = {
        enabled = true,
        character = "▌",
        color = "#39FF88",
        blink = true,
        blink_interval_ms = 500,
    },
})
```

---

## 3. Themes API: `egotop.theme(tbl)`

```lua
local bamboo = require("themes.bamboo")

egotop.theme({
    theme = bamboo.setup,
    background = "transparent",
    panel_background = "transparent",
    border_type = "rounded", -- "rounded" | "plain" | "double" | "thick" | "ascii" | "none"
})
```

---

## 4. Independent Background Layer: `egotop.background(tbl)`

The background is **not a container** and does not participate in container layout. It renders on its own dedicated background canvas behind containers:

```lua
egotop.background({
    base = {
        type = "gradient", -- "theme" | "transparent" | "solid" | "gradient"
        opacity = 1.0,
        gradient = {
            from = "#050A07",
            to = "#08110C",
            direction = "vertical",
        },
    },
    effects = {
        require("effects.matrix").setup({
            speed = 1.0,
            density = 0.6,
        }),
    },
})
```

---

## 5. Container Registry & Mosaic Layout

The registry separates three operations: `register` stores an inert definition, `layout` declares spatial relationships, and `start` activates the selected IDs. Registration does not create a renderer or run callbacks. Only active, visible containers get layout space and animation instances.

Lua describes the tree; Rust calculates all positions and dimensions, reclaims branches with no active containers, and recomputes geometry when the terminal resizes. Splits accept `direction = "auto" | "horizontal" | "vertical"`, `ratio`, and a `children` list. Lists longer than two are normalized into binary splits by the engine-facing API.

```lua
local containers = egotop.container_registry()
containers:register("system", {
    title = "System",
    content = egotop.telemetry({ "os", "host", "cpu", "ram" }),
})
containers:register("processes", { title = "Processes", type = "processes" })
containers:register("network", { title = "Network", type = "network" })
containers:register("clock", { title = "Clock", text = "local clock widget" })

containers:layout({
    gap = 1,
    split = "auto",
    default_ratio = 0.5,
    children = {
        "system",
        { direction = "vertical", children = { "processes", "network", "clock" } },
    },
})
containers:start({ "system", "processes" }) -- network and clock remain registered but inactive
```

`egotop.mosaic({ containers = { ... }, split = "auto", default_ratio = 0.5, gap = 1 })` is shorthand for a simple recursive tile. A nested split may set its own direction and ratio. `auto` chooses the split axis using the terminal cell aspect ratio.

### Inline Isolated Lua Canvas Containers

A container can define `init(ctx)`, `update(dt, t, ctx)`, `resize(ctx)`, and `render(canvas, ctx)` directly. Each inline script runs in an **isolated Lua VM** bound exclusively to that container's `canvas`:

```lua
containers:register("custom_widget", {
    title = "Custom",
    description = "Self-contained Lua canvas widget",
    render = function(canvas, ctx)
        canvas:clear(" ", nil, nil)
        canvas:text(0, 0, canvas.name .. " (" .. canvas.width .. "x" .. canvas.height .. ")", ctx.theme.primary)
        canvas:text(0, 1, canvas.description, ctx.theme.muted)
    end,
})
containers:layout({ children = { "custom_widget" } })
containers:start({ "custom_widget" })
```

---

## 6. Isolated Canvas API (`canvas` & `ctx`)

Every rendering unit (each container, the background, and each animation) receives an isolated `LuaCanvasHandle` bound strictly to its own `CanvasBuffer`:

- **Identity & Bounds (Read-Only)**:
  - `canvas.name` — owning unit's `name`
  - `canvas.description` — owning unit's `description`
  - `canvas.width`, `canvas.height` — current local dimensions (updated automatically on terminal resize)
- **Clipped Drawing Methods** (local coordinates `[0..width, 0..height)`, never global):
  - `canvas:clear(ch, fg, bg)`
  - `canvas:put(x, y, ch, fg, bg, intensity)`
  - `canvas:put_z(x, y, z, ch, fg, bg, intensity)`
  - `canvas:text(x, y, str, fg, bg, intensity)`
  - `canvas:ascii(x, y, str_or_lines, fg, bg, intensity)`
  - `canvas:fill(x, y, w, h, ch, fg, bg)`
  - `canvas:blend(c1, c2, t)`
- **Context (`ctx`)**:
  - `ctx.name`, `ctx.description`, `ctx.width`, `ctx.height`, `ctx.dt`, `ctx.t`, `ctx.fps`, `ctx.state`, `ctx.theme`, `ctx.math` (`sin`, `cos`, `clamp`, `lerp`, `smoothstep`, `hsv_to_rgb`, `rgb_scale`, `rgb_lerp`, `rgb_hex`, `noise`, `hash`).
  - There is **no** `ctx.screen`, global canvas registry, or cross-container access.

---

## 7. Footer API: `egotop.footer(tbl)`

```lua
egotop.footer({
    enabled = true,
    text = "Monitoring system telemetry",
    icon = "activity",
    color = "#39FF88",
    align = "left",
    animation = "spinner",
    fps = 12,
})
```

---

## 8. Isolated Animations API (`animations/*.lua`)

EgoTop exposes three separate animation slots. Declare the slot explicitly on the Lua module as `type = "intro"`, `type = "background"`, or `type = "canvas"`; a module assigned to another slot must be rejected. Intro modules are finite and play at startup (or via `:intro replay`); background modules loop behind panels; canvas modules render into the named panel's inner clipped rectangle. `--no-intro` starts directly in the dashboard.

The slot hooks are `init(ctx)`, `update(dt, t, ctx)`, and `render(...)`. Intro `render(screen, ui_buffer, ctx)` may compose a full-screen transition and should finish by returning `finished = true` from update or by reaching its duration. Background `render(canvas, ctx)` receives only the background canvas. Canvas `render(canvas, ctx)` receives a panel-sized canvas with `width`, `height`, `clear`, `put`, `put_z`, and `text`.

Interactive controls are `:intro <name|replay|off>`, `:background <name|off|pause|resume>`, and `:canvas <container_id> <name|off|pause|resume>`. Canvas layouts can designate a panel with `type = "canvas"`, `title = "delorian.gif"`, and `script = "delorean"`.

Animations receive `setup(api)` and return a module table with `init(ctx)`, `update(dt, t, ctx)`, `resize(ctx)`, and `render(canvas, ctx)` (plus optional `layer = "background" | "boxed" | "overlay"`, `title`, `fps`, `duration`):

```lua
local animation = {}

function animation.setup(api)
    api.ui.reveal(0.0)
    return {
        name = "my_boot",
        description = "Isolated startup animation",
        layer = "overlay",
        fps = 30,
        duration = 1.0,
        render = function(canvas, ctx)
            local p = math.min(1.0, ctx.t / 1.0)
            ctx.reveal(p)
            canvas:text(0, math.floor(canvas.height / 2), ("─"):rep(canvas.width), ctx.theme.primary)
        end,
    }
end

return animation
```

---

## System Metrics API (Lua)

```lua
local sys = egotop.sys()   -- alias: egotop.metrics()

sys.os.distro / .kernel / .hostname / .shell / .terminal
sys.cpu.model / .cores / .usage / .temp / .per_core
sys.memory.usage / .used_human / .total_human
sys.activity.uptime_human / .load1 / .processes
sys.session.wm / .type / .display
sys.network.rx_bps / .interfaces[name]
sys.disks["/"]  -- mount-indexed
sys.cpu_history / sys.mem_history  -- for graphs
sys.time / sys.date
sys.format_bytes(n) / sys.format_uptime(n)
```

Rust only collects; Lua presents.

## Header / Footer

```lua
egotop.header({
  enabled = true,
  format = "{name} | {time} | CPU {cpu}%",
  show_clock = true,
})

egotop.footer({
  enabled = true,
  text = "status line",
  color = "#39FF88",
  align = "left",
})
```

Or implement as `region = "top"` / `"bottom"` canvas containers with an inline `render` function.

## Pure-Lua Panels

```lua
local telemetry = require("panels.telemetry").setup({
  "os", "host", "cpu", "cpu_usage", "ram", "storage:/",
})

registry:register("system", {
  title = "System",
  border = { enabled = true },
  init = telemetry.init,
  update = telemetry.update,
  render = telemetry.render,  -- draws via canvas + egotop.sys()
})
```

Inline `render(canvas, ctx)` sets `kind = Canvas` automatically.

## Complete Example

See bundled `lua/egotop.lua` — the default dashboard is defined entirely in Lua using the registry, mosaic layout, header/footer, telemetry panel, and canvas scripts.
