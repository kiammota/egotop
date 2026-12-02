# Egotop Architecture

Egotop is a Rust terminal application configured exclusively through **Lua**. Rust owns process lifetime, terminal I/O, system metrics collection, Container layout geometry, the native node-based Canvas composition and tiling engine, animation runtimes, file watching, validation, and centralized terminal rendering. Lua declares configuration, themes, animations, and typed Canvas nodes.

## High-level pipeline

```text
Lua Configuration (egotop.lua)
       |
       v
Lua API (egotop.text / egotop.animation / egotop.container)
       |
       v
Typed Node Construction (LuaCanvasNode -> CanvasNode)
       |
       v
Container (ContainerConfig)
       |
       v
Container-Owned Canvas (src/ui/canvas.rs)
       |
       +------ TextNode
       |
       +------ AnimationNode
       |
       v
Automatic Tiling Layout (compute_canvas_layout)
       |
       v
Node-Specific Rendering (isolated clipped buffers)
       |
       v
Centralized Terminal Composition (src/terminal/renderer.rs)
       |
       v
Terminal Output
```

## Ownership hierarchy

```text
Container
└── Canvas
    ├── TextNode
    ├── AnimationNode
    └── ...
```

The ownership invariants are enforced directly by Rust types and module privacy in `src/ui/canvas.rs` and `src/ui/container.rs`:

1. **Container**: Every `ContainerConfig` owns exactly one `Canvas` (`canvas: Canvas`). Containers are leaf visual units and cannot contain other Containers (`children` and nested containers inside `content` are rejected).
2. **Canvas**: Every `Canvas` records its owning Container ID (`owner_id`) and cannot render without a valid parent Container. A Canvas is **not** another Container—it does not draw borders, does not own global terminal coordinates, and does not manage outer region placement.
3. **Nodes**: Every `CanvasNode` (`CanvasNode::Text(TextNode)` or `CanvasNode::Animation(AnimationNode)`) is owned exclusively by its parent `Canvas`. Node rendering methods (`render_in_allocation`) are module-private inside `src/ui/canvas.rs`, so ownerless nodes cannot render independently, cannot bypass their Canvas, and cannot write directly to the terminal.

## Subsystem responsibilities

### Container (`src/ui/container.rs`, `src/ui/layout.rs`, `src/ui/widgets.rs`)

- Represents a positioned panel in a flat layout (`egotop.layout`) or mosaic tree (`container_registry:layout` / `egotop.mosaic`).
- Owns outer geometry (`outer_rect`), border inheritance (`Config.border` -> local `border` -> `container_styles`), background/gradient/opacity painting, and padding.
- Computes `inner_rect` after subtracting borders and padding, and hands only those abstract local dimensions (`0..inner.width, 0..inner.height`) to its owned `Canvas`.
- Owns `Canvas` lifecycle: destroying, replacing, or reloading a Container automatically drops its Canvas, Nodes, and associated per-node animation state.

### Canvas (`src/ui/canvas.rs`)

- Owned by a single Container; never inspects global terminal dimensions.
- Owns an ordered list of typed `CanvasNode` values and a `CanvasLayoutConfig` (`direction`: `horizontal` | `vertical`, `gap`: `u16`).
- Computes deterministic node allocations via `compute_canvas_layout`:
  - **Automatic tiling**: Equal distribution by default (each node defaults to `weight = 1.0`). Two equal nodes split 50/50; three split evenly up to terminal-cell rounding.
  - **Weighted distribution & constraints**: Supports per-node `weight`, `min_size`, and `max_size`. An iterative constraint solver locks nodes that hit `min_size` or `max_size` bounds and distributes remaining cells proportionally using Hamilton's largest-remainder method with lowest-index tie breaking.
  - **Edge cases**: Zero-sized areas produce zero-sized allocations safely; insufficient space for gaps falls back cleanly to zero gap; unsatisfied minimums fall back proportionally so allocations never overlap or exceed Canvas boundaries.
  - **Resizing**: `Canvas::resolve_layout(area)` caches allocations by `(area, nodes.len())` and automatically recalculates whenever the Container resizes or nodes change.
- Coordinates rendering by invoking each node inside an isolated `blit_isolated_canvas` scratch buffer sized strictly to that node's `NodeAllocation.rect`, preventing any node from drawing outside its bounds.

### Nodes (`CanvasNode`)

`CanvasNode` is a native Rust enum (`Text(TextNode)` | `Animation(AnimationNode)`). The engine dispatches node-specific layout preferences, animation updates, and rendering behavior by variant while keeping ownership and spatial distribution inside `Canvas`. Adding a new node type requires adding a variant and its self-contained renderer without rewriting the Canvas tiling engine.

#### `TextNode`

- Constructed in Lua via `egotop.text(options)` returning opaque `LuaCanvasNode` userdata.
- Supports static strings, multiline strings, explicit `\n` breaks, empty strings, consecutive/trailing newlines, Unicode, double-width characters, combining marks, display-width-aware word wrapping (`wrap`), and horizontal alignment (`left`, `center`, `right`, `justify`) within its allocated region.
- Never computes positions using UTF-8 byte length; segments text into terminal display clusters using `unicode-width`, attaching zero-width combining characters to their base cell and preventing double-width glyphs from overflowing allocation boundaries.
- Composites `foreground` (`color`, `opacity`) and optional `background` (`color`, `opacity`) through the existing theme color helpers (`parse_color`, `blend_color`, `apply_color_opacity`). When `background` is omitted, the owning Container's background is preserved untouched.

#### `AnimationNode`

- Constructed in Lua via `egotop.animation(options)` returning opaque `LuaCanvasNode` userdata.
- Reuses Egotop's existing animation engines (`SpinnerState`, `TypewriterState`, `FramesState`, `MatrixEffect`, `ParticlesEffect`, `AsciiObjectState`, and `LuaCanvasInstance` scripts) via `ComponentAnimationStore` (`src/ui/components.rs`).
- Stores per-node state under deterministic keys (`<container>::node::<index>`) so multiple animation nodes update independently at their configured FPS/speed without recreating unrelated sibling nodes.
- Renders strictly within its Canvas-allocated `Rect` with automatic clipping.

## Module map

| Module | Responsibility |
| --- | --- |
| `src/config/` | Native `Config` schema, Lua-only config loader (`egotop.lua`), isolated active resource root context (`paths.rs`), theme/animation data structures. |
| `src/packages/` | Shareable configuration package manager: `hash.egotop` canonical SHA-256 integrity/EDITED hashing (`compute_package_hash`), `manifest.toml`/`registry.toml`, dependency discovery, atomic ZIP publish/install, doctor diagnostics, and runtime profile switching with rollback. |
| `src/lua/` | Lua 5.4 VM, `egotop.*` public API (`api.rs`), embedded builtins (`builtins.rs`), low-level `CanvasBuffer`, effects, intro animation runtime, metrics, fonts, serializer. |
| `src/ui/canvas.rs` | Native `Canvas`, `CanvasNode`, `TextNode`, `AnimationNode`, and automatic tiling layout engine. |
| `src/ui/container.rs` | `ContainerConfig` (owning `Canvas`), border resolution, container styles and sizes. |
| `src/ui/layout.rs` | Outer/inner container layout geometry, flat/mosaic solvers, and `ExclusionMask`. |
| `src/ui/components.rs` | `ComponentAnimationStore` managing per-container and per-node animation state lifecycles and rendering. |
| `src/ui/widgets.rs` | Container outer surface painting (borders, backgrounds, gradients) and Canvas rendering dispatch. |
| `src/runtime/` | Resource registry, Lua-only parse/validation pipeline (`pipeline.rs`), diagnostics, last-known-good state, file watcher, debouncer, and full-reload coordinator (`coordinator.rs`). |
| `src/terminal/` | Crossterm terminal management, input handling, and centralized frame composition (`renderer.rs`). |
| `src/animation/` | Native animation primitives, easing, geometry, timelines, scenes, and built-in native transitions. |
| `src/system/` | Linux-oriented system snapshot collector (CPU, memory, disks, GPUs, network, session, uptime). |

## Configuration and reload lifecycle

1. **Lua-only loading**: `src/config/loader.rs` and `src/runtime/pipeline.rs` accept only `.lua` configuration/theme/layout files (plus `.flf` FIGlet fonts). Non-Lua configuration files are rejected with diagnostic `E1001`.
2. **Watch and debounce**: `src/runtime/watcher.rs` and `src/runtime/debouncer.rs` watch `~/.config/egotop/` and trigger full reloads through `ConfigurationRuntime`.
3. **Last-known-good protection**: On syntax, schema, or semantic validation errors, the runtime records structured diagnostics and keeps the previous valid configuration active.
4. **State cleanup**: When a Container is removed, hidden, replaced, or reloaded, `ComponentAnimationStore::update_all` prunes all inactive container and `<container>::node::<index>` animation states so no stale rendering state remains.

## Interactivity & Focus Architecture

Focus, text capture, pointer capture, per-container page stacks (`PageStack`/`PageFrame` with per-`(container, frame)` scroll and zero Lua overlays), and handler circuit-breakers are owned in Rust (`src/ui/interaction.rs`), while Lua panels implement `M.on_event(ev, ctx)` and register local-coordinate regions via `canvas:region` / `canvas:text_region`. See [docs/specs/interaction.md](specs/interaction.md) and [docs/lua-api/interaction.md](lua-api/interaction.md).
