# Lua API Reference

[← Documentation Hub](../README.md) · [Getting Started](../getting-started/first-configuration.md) · [Progressive Examples →](../examples/README.md)

Egotop embeds **Lua 5.4** (`mlua`) and exposes the global `egotop` table. Lua declares configuration, themes, containers, typed nodes, and custom drawing callbacks; Rust validates every key, enforces ownership, computes layout geometry, collects system metrics, and renders frames.

## Reference Sections

| Page | Covers |
| :--- | :--- |
| [Engine & Global Configuration](engine.md) | `egotop.config`, `egotop.wait`, `egotop.intro`, `egotop.header`, `egotop.footer`, `egotop.options`, `egotop.container_styles` |
| [Containers & Layouts](containers.md) | `egotop.container`, `egotop.layout`, `egotop.container_registry`, `egotop.mosaic`, borders |
| [Components & Nodes](components.md) | `egotop.text`, `egotop.animation`, `egotop.telemetry`, `egotop.canvas`, `egotop.distro_logo`, `LuaCanvasNode` |
| [Canvas & Drawing Primitives](canvas.md) | `Canvas` fields (7), drawing/surface methods (33), `egotop.math` (11), callback `ctx` |
| [System Metrics & Snapshots](metrics.md) | Complete field-by-field reference for `egotop.sys()`, `egotop.metrics()`, and `ctx.sys` |
| [Process Monitoring](processes.md) | Non-blocking `egotop.processes(options)`, fields, filtering, sorting, and live updates |
| [Backgrounds & Effects](backgrounds.md) | `egotop.background`, background effects, and isolated effect modules |
| [Animations & Intros](animations.md) | `egotop.intro`, animation runtime helpers (`tween`, `timeline`, `parallel`, `reveal`) |
| [Themes](themes.md) | `egotop.theme`, palette schema, borders, glyphs, and custom theme modules |
| [Keyboard & Mouse Interactivity](interaction.md) | Focus model, `M.on_event`, `canvas:region`, `egotop.line_editor`, `egotop.fuzzy`, stateful pages |
| [Events, Scroll & Commands](events.md) | Decoupled input, `ctx.scroll`, `ctx.set_scroll_max`, keybindings, and `:` commands |

## Core Architectural Rules

1. **Strict Key Validation**: Configuration functions (`egotop.config`, `egotop.container`, `egotop.text`, `egotop.animation`, `egotop.background`, `egotop.intro`, `egotop.theme`, `egotop.mosaic`, `egotop.layout`, `egotop.header`, `egotop.footer`, `egotop.wait`, `border`) reject unknown or misspelled keys immediately with a Lua runtime error listing the valid keys.
2. **Strict Ownership (`Container -> Canvas -> Node`)**: Nodes returned by `egotop.text()` and `egotop.animation()` cannot render standalone; they must be placed inside a Container's `content`.
3. **No Nested Containers**: A Container is a leaf visual unit. Passing `children` or nesting another `egotop.container()` inside `content` raises a Lua runtime error. Use `egotop.mosaic()` for recursive spatial splits.
4. **Explicit Activation**: Containers registered on `egotop.container_registry()` only render when listed in `registry:start(ids)`.
5. **Isolated Callback VMs**: Inline `init` / `update` / `render` / `resize` callbacks are serialized as Lua bytecode and executed in isolated VMs—do not capture outer-scope local upvalues inside inline callbacks; use `ctx.state` instead.
