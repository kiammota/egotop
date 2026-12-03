# Repository guide for AI agents

This file is the practical technical orientation map for agents working in Egotop. Read it before making architectural or cross-subsystem changes. For product overview, consult [`docs/project.md`](docs/project.md); for detailed subsystem design, consult [`docs/architecture.md`](docs/architecture.md); for public Lua signatures, consult [`docs/api/README.md`](docs/api/README.md), [`docs/api/render-core.md`](docs/api/render-core.md), and [`docs/api/canvas.md`](docs/api/canvas.md).

## Core architectural model

Egotop is a Rust terminal application configured exclusively through **Lua**. TOML configuration and TOML resource packages have been completely removed; Lua (`egotop.lua`, `themes/*.lua`, `animations/*.lua`, `effects/*.lua`, `fonts/*.lua`, `panels/*.lua`, `layouts/*.lua`) is the single configuration and scripting language (alongside FIGlet `.flf` font files).

Rust owns terminal I/O, system metrics collection, Container layout geometry, Canvas ownership and automatic tiling, the **Render Core v2** deterministic CPU graphics and simulation engine (`src/render/`), drawing buffers, the event loop, file watching, validation, and atomic resource commits. Lua declares configuration, themes, containers, typed Canvas nodes, compiled `Kernel` expression graphs, and scene orchestration.

### Strict Container–Canvas–Node ownership hierarchy

```text
Container (ContainerConfig, ResourceTracker, optional backdrop)
└── Canvas (src/ui/canvas.rs)
    ├── CanvasNode::Text(TextNode)
    ├── CanvasNode::Animation(AnimationNode)
    └── Render Core v2 slot resources (Surface, CellLayer, Encoder, Field, Points, Kernel, Mesh, Scene3D)
```

This hierarchy is enforced natively in Rust:

- Every **Container** owns exactly one **Canvas** (`ContainerConfig.canvas`) and a container-scoped `ResourceTracker` (`64 MiB` native allocation cap).
- Every **Canvas** belongs to exactly one Container (`owner_id`) and operates strictly on abstract local dimensions supplied by its owning Container after border and padding rules are applied.
- A **Canvas** is not another Container; it owns **Nodes**, computes deterministic automatic tiling allocations, and coordinates node rendering.
- Every **Node** (`CanvasNode::Text(TextNode)` or `CanvasNode::Animation(AnimationNode)`) belongs to one Canvas and cannot render independently or write directly to the terminal. Node rendering methods are module-private inside `src/ui/canvas.rs` and are invoked solely by `Canvas::render(...)` inside isolated, clipped buffers.
- Containers cannot contain other containers (`children` and nested containers in `content` are rejected).
- Container `backdrop = { dim, blur, tint }` is applied in `src/ui/widgets.rs` across the container interior *before* container Canvas content and text render.

Global borders live in `Config.border`. A container with no local `border` inherits that default; a local border table replaces the global border for that container (`enabled = false` disables it locally). `container_styles` applies final style/color/backdrop overrides.

## Repository map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Binary entry point; delegates to `egotop::cli::run()`. |
| `src/lib.rs` | Crate root declaring all application modules (`animation`, `app`, `cli`, `command`, `config`, `lua`, `packages`, `render`, `runtime`, `system`, `terminal`, `ui`). |
| `src/app.rs` | Main app state, event loop, rendering orchestration, commands, and runtime integration. |
| `src/render/` | **Render Core v2** deterministic CPU graphics & simulation engine: `math.rs`, `color.rs`, `noise.rs`, `budget.rs`, `surface.rs`, `cells.rs`, `encoder.rs`, `kernel.rs`, `field.rs`, `points.rs`, `mesh.rs`, `scene3d.rs`, `volume.rs`, `post.rs`, `dump.rs`. |
| `src/cli/` | Flat Unix-style `clap` CLI (`parser.rs`, `target.rs`, `ui.rs`, `selector.rs`, `install.rs`, `update.rs`), package ops (`-i`, `-u`, `-r`, `-l`, `--publish`, `--activate`), config inspection/validation (`--show-config`, `--config-path`, `--check-config`, `--print-default-config`), fonts, doctor (`-d`), contexts, and TTY launch guard. |
| `src/command/` | Interactive command registry, parser, and completion. |
| `src/config/` | Native `Config` schema, Lua-only config loader, active/isolated resource path context, theme and animation data models. |
| `src/packages/` | Configuration Core & package manager: canonical `hash.egotop` SHA-256 integrity (`compute_package_hash`), `manifest.toml` (`[package].authors`, `[egotop].api`), `.egotop-origin.toml` & `registry.toml`, remote Git/HTTP fetch & package discovery (`remote.rs`), smart 3-way merge updates (`update.rs`), atomic ZIP publish/install, isolated profiles, `:config`/`:configs off` runtime switching & rollback. |
| `src/lua/` | Public Lua API (`api.rs`, `render_api.rs`, `render_surface.rs`, `render_kernel.rs`, `render_sim.rs`, `render_3d.rs`), embedded modules (`builtins.rs`), VM setup, canvas/effects/animation runtime, metrics, fonts, serialization. |
| `src/runtime/` | Resource registry, Lua-only parse/validation pipeline, diagnostics, last-known-good state, file watcher, debouncer, reload coordinator. |
| `src/system/` | System snapshot collection and Linux/macOS providers (`providers/`). |
| `src/terminal/` | Crossterm terminal lifecycle, input abstraction, centralized frame renderer, diagnostics. |
| `src/ui/interaction.rs` | Runtime-owned focus model, capture mode, pointer capture, per-container page stack (`PageStack`/`PageFrame`, no Lua overlays), and circuit-breaker. |
| `src/lua/editor.rs` | Native `egotop.line_editor`, `egotop.fuzzy`, grapheme clusters, and per-invocation sandbox hooks. |
| `src/ui/canvas.rs` | Native `Canvas`, `CanvasNode`, `TextNode`, `AnimationNode`, `CanvasLayoutConfig`, `NodeLayout`, and deterministic automatic tiling layout engine (`compute_canvas_layout`). |
| `src/ui/container.rs` | `ContainerConfig` owning `Canvas`, `ContainerBackdrop`, border resolution, container style/size types. |
| `src/ui/layout.rs` | Outer/inner container rect geometry, flat and mosaic layout solvers, exclusion masks. |
| `src/ui/components.rs` | `ComponentAnimationStore` managing independent per-container and per-`AnimationNode` animation states (`<container>::node::<index>`) and rendering. |
| `src/ui/widgets.rs` | Container outer surface painting (border, background, gradient, `apply_cell_backdrop`) and isolated Canvas rendering handoff. |
| `src/animation/` | Timeline, easing, transition, and legacy background modules (legacy native scene shaders scheduled for M8 removal once all packages migrate to Render Core v2). |
| `lua/egotop.lua` | Embedded default Lua configuration using `egotop.container`, `egotop.text`, and `egotop.animation`. |
| `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/fonts/`, `lua/panels/` | Bundled Lua resources. |
| `tests/` | Unit and integration test suites (including `tests/node_canvas_architecture.rs`, `tests/render_v2_m1.rs`–`m6.rs`, and `tests/render_v2_bench.rs`). |
| `docs/` | Architecture documentation, Render Core v2 spec (`docs/specs/render-core-v2.md`), and Lua API reference (`docs/api/`, `docs/lua-api/`). |

## Rendering and execution pipeline

```text
Lua Configuration (egotop.lua)
  -> Lua API (egotop.text / egotop.animation / egotop.container / egotop.kernel / ...)
  -> Typed Node Construction (LuaCanvasNode -> CanvasNode)
  -> Container Construction (ContainerConfig owning Canvas + ResourceTracker)
  -> Container Layout (outer_rect -> inner_rect after border/padding)
  -> Canvas Automatic Tiling Engine (compute_canvas_layout -> NodeAllocation)
  -> Node-Specific & Render Core v2 Execution:
       Lua orchestrates Surface / Field / Points / Scene3D / Kernel
       -> Parallel Rust Kernel VM & Rasterizers (rayon + libm, bounded by WorkBudget)
       -> Post-Process + CellLayer + Pluggable Encoder -> CanvasBuffer
  -> Container Backdrop (dim/blur/tint) + Centralized Terminal Composition (src/terminal/renderer.rs)
  -> Terminal Output
```

## Where to work

- Render Core v2 engine modules (`math`, `color`, `noise`, `budget`, `surface`, `cells`, `encoder`, `kernel`, `field`, `points`, `mesh`, `scene3d`, `volume`, `post`, `dump`): `src/render/`.
- Render Core v2 Lua bindings (`egotop.math`, `egotop.color`, `egotop.surface`, `egotop.cells`, `egotop.encoder`, `egotop.glyph`, `egotop.kernel`/`K`, `egotop.field`, `egotop.points`, `egotop.mesh`, `egotop.scene3d`, `quality`, `reduce_motion`): `src/lua/render_api.rs`, `src/lua/render_surface.rs`, `src/lua/render_kernel.rs`, `src/lua/render_sim.rs`, `src/lua/render_3d.rs`.
- Native Canvas, Nodes, text rendering, and tiling layout: `src/ui/canvas.rs`.
- Container ownership, borders, backdrop, and outer/inner geometry: `src/ui/container.rs`, `src/ui/layout.rs`, `src/ui/widgets.rs`.
- Public Lua API (`egotop.text`, `egotop.animation`, `egotop.container`, registry, mosaic): `src/lua/api.rs`.
- Animation engine and per-node animation state lifecycle: `src/ui/components.rs`, `src/animation/`.
- Lua VM, embedded builtins, and config loading: `src/lua/mod.rs`, `src/lua/builtins.rs`, `src/config/loader.rs`.
- Watch/reload/validation pipeline: `src/runtime/coordinator.rs`, `src/runtime/pipeline.rs`, `src/runtime/watcher.rs`.
- Centralized frame composition: `src/terminal/renderer.rs`.
- Lua resources: `lua/egotop.lua`, `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/panels/`.
- API documentation: `docs/api/render-core.md`, `docs/api/rendering.md`, `docs/api/canvas.md`, `docs/api/containers.md`, `docs/api/README.md`, `docs/lua-api/`.

## Architectural constraints (do not violate)

1. **Lua-only configuration**: Do not reintroduce TOML parsers, TOML dependencies, or TOML configuration paths.
2. **Strict Container–Canvas–Node ownership**: Every Container owns one Canvas; every Node belongs to one Canvas. Never allow Nodes to render standalone, bypass Canvas, or write directly to the terminal.
3. **Abstract Canvas dimensions**: Canvas must only consume local dimensions supplied by its owning Container (`inner_rect`), never global terminal dimensions.
4. **Test of the Noun (Render Core v2)**: Never add scene-specific nouns (`rain`, `wind`, `wave`, `hill`, `moon`, `star`, `petal`, `tree`, `fluid`, `fire`, `cloud`, `car`, `snow`, `lightning`) to public Rust Render Core APIs. Scene logic belongs strictly in Lua.
5. **CPU-only & cross-platform determinism**: No GPU APIs, Sixel, or Kitty graphics protocol in Render Core v2. Route all scalar transcendental math through `libm`, avoid non-deterministic parallel reductions or `HashMap` iteration in render paths, and keep identical `(seed, time, size)` outputs bit-identical across Linux and macOS.
6. **Native `WorkBudget` & `ResourceTracker` enforcement**: Every native allocation must register with the container's `ResourceTracker` (`64 MiB` cap) and every native dispatch must charge `WorkBudget` against `RenderCaps` so hostile Lua scripts degrade or abort cleanly without hanging or panicking.
7. **Display-width correctness**: Never compute terminal text alignment, wrapping, or clipping using UTF-8 byte length; always use terminal display width (`unicode-width`) and handle double-width and combining characters.
8. **Border, backdrop, and background separation**: Borders, container backgrounds, and `backdrop = { dim, blur, tint }` belong to Container, never duplicated inside Canvas. Absent `TextNode.background` must never overwrite the Container's background.
9. **Reload safety**: Full reloads build fresh state and preserve the last-known-good runtime on validation failure. Stopping or replacing a Container must clean up its Canvas, Render Core v2 allocations, and per-node animation state.

## Build and validation

Run from the repository root:

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets --all-features
```
