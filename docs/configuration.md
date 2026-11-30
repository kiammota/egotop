# Configuration

All Egotop configuration lives under `~/.config/egotop/` (resolved via `$XDG_CONFIG_HOME/egotop`, falling back to `~/.config/egotop`).

**Egotop uses a Lua-based configuration architecture.** The primary entry point is `egotop.lua`. TOML is no longer used for application configuration.

## Directory Structure

```text
~/.config/egotop/
├── egotop.lua          # Primary Lua configuration (entry point)
├── themes/             # User and shared colorscheme modules (*.lua)
├── animations/         # Animation scripts (*.lua) and optional community packages
├── effects/            # Background / canvas effect modules (*.lua)
├── fonts/              # Custom FIGlet font files (*.flf) and Lua font modules
└── layouts/            # Layout preset files (optional)
```

On first launch without `--config`, Egotop creates these directories automatically, writes the default `egotop.lua`, and installs the bundled Lua themes, effects, animations, and fonts. It never modifies your shell or compositor files.

## Primary Configuration (`~/.config/egotop/egotop.lua`)

Configuration is expressed through the `egotop.*` Lua API. See [LUA_API.md](LUA_API.md) for the complete reference.

A minimal example:

```lua
-- Default dashboard — entirely defined in Lua.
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

-- Header / footer and container registration follow...
```

Omitted fields fall back to documented defaults. Validation is performed after the Lua script finishes executing.

For the full set of configuration tables, container registry usage, mosaic layouts, and runtime commands, consult the Lua API documentation and the other guides in this directory.

## Legacy TOML support

TOML was the previous configuration format. It is no longer supported for the main application configuration (`egotop.lua` is required). Some community animation packages may still ship declarative `animation.toml` manifests; those continue to be loaded by the animation package loader for backward compatibility with existing packages.

