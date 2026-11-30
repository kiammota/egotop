# Egotop Architecture

Egotop is a **Lua-first** terminal UI framework. Lua defines the entire interface; Rust supplies the execution engine.

## Philosophy

- **Lua decides**: containers, layout, background, header, footer, animations, metrics presentation, graphs, colors, borders, and every visual decision.
- **Rust executes**: terminal I/O, canvas buffers, event capture, timing, low-level system metrics collection, drawing primitives, and the Lua runtime.

## Core Concepts

### Background
Exactly one Background per instance. It is a permanent rendering layer (always present) controlled only by `color` and `opacity` via `egotop.background({ color, opacity })`. Not a container.

### Container
Independent screen rectangle with one canvas, optional borders, title, and description. **Cannot nest.** Flat only.

### Canvas
Rendering surface owned by exactly one container or the Background. All visual content is drawn here (including animations).

### Header / Footer
Optional single-line regions configured from Lua (`egotop.header`, `egotop.footer`, or region containers). Content is textual / small indicators.

### Layout (Mosaic)
Geometry only. Hyprland-inspired tiling via `egotop.container_registry()` + `egotop.mosaic({ ... })`. Registration is inert; `:start` activates IDs.

## System Metrics

Rust collects metrics (`SystemCollector`). Each frame the snapshot is published for Lua:

```lua
local sys = egotop.sys()  -- or egotop.metrics()
print(sys.cpu.usage, sys.memory.usage, sys.os.distro)
```

Lua builds panels, bars, and graphs from this data. See `lua/panels/telemetry.lua`.

## Animation Categories

All animations render on a canvas:

1. Startup (once, may wait for input)
2. Canvas (per-container, loop or once)
3. Background (Background canvas only)

## Module Map

| Module | Responsibility |
|--------|----------------|
| `src/lua/` | API, canvas, metrics bridge, effects, animations |
| `src/ui/` | Container model, mosaic layout, borders, compositing |
| `src/system/` | Metrics collection (data only) |
| `src/terminal/` | Terminal I/O and frame composition |
| `src/app.rs` | Event loop, tick rates, command routing |

## Guarantees

- One Background
- Flat containers (no recursion)
- One canvas per owner
- Layout = geometry only
- Default dashboard is pure Lua (`lua/egotop.lua`)
