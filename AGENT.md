# Repository guide for AI agents

This file is the practical technical orientation map for agents working in Egotop. Read it before making architectural or cross-subsystem changes. For product overview, consult [`docs/project.md`](docs/project.md); for detailed subsystem design, consult [`docs/architecture.md`](docs/architecture.md); for public Lua signatures, consult [`docs/api/README.md`](docs/api/README.md) and [`docs/api/canvas.md`](docs/api/canvas.md).

## Core architectural model

Egotop is a Rust terminal application configured exclusively through **Lua**. TOML configuration and TOML resource packages have been completely removed; Lua (`egotop.lua`, `themes/*.lua`, `animations/*.lua`, `effects/*.lua`, `fonts/*.lua`, `panels/*.lua`, `layouts/*.lua`) is the single configuration and scripting language (alongside FIGlet `.flf` font files).

Rust owns terminal I/O, system metrics collection, Container layout geometry, Canvas ownership and automatic tiling, node rendering, drawing buffers, the event loop, file watching, validation, and atomic resource commits. Lua declares configuration, themes, animations, and typed Canvas nodes.

### Strict Container–Canvas–Node ownership hierarchy

```text
Container (ContainerConfig)
└── Canvas (src/ui/canvas.rs)
    ├── CanvasNode::Text(TextNode)
    ├── CanvasNode::Animation(AnimationNode)
    └── ...
```

This hierarchy is enforced natively in Rust:

- Every **Container** owns exactly one **Canvas** (`ContainerConfig.canvas`).
- Every **Canvas** belongs to exactly one Container (`owner_id`) and operates strictly on abstract local dimensions supplied by its owning Container after border and padding rules are applied.
- A **Canvas** is not another Container; it owns **Nodes**, computes deterministic automatic tiling allocations, and coordinates node rendering.
- Every **Node** (`CanvasNode::Text(TextNode)` or `CanvasNode::Animation(AnimationNode)`) belongs to one Canvas and cannot render independently or write directly to the terminal. Node rendering methods are module-private inside `src/ui/canvas.rs` and are invoked solely by `Canvas::render(...)` inside isolated, clipped buffers.
- Containers cannot contain other containers (`children` and nested containers in `content` are rejected).

Global borders live in `Config.border`. A container with no local `border` inherits that default; a local border table replaces the global border for that container (`enabled = false` disables it locally). `container_styles` applies final style/color overrides.

## Repository map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Binary entry point; delegates to `egotop::cli::run()`. |
| `src/lib.rs` | Crate root declaring all application modules. |
| `src/app.rs` | Main app state, event loop, rendering orchestration, commands, and runtime integration. |
| `src/cli/` | Flat Unix-style `clap` CLI (`parser.rs`, `target.rs`, `ui.rs`, `selector.rs`, `install.rs`, `update.rs`), package ops (`-i`, `-u`, `-r`, `-l`, `--publish`, `--activate`), config inspection/validation (`--show-config`, `--config-path`, `--check-config`, `--print-default-config`), fonts, doctor (`-d`), contexts, and TTY launch guard. |
| `src/command/` | Interactive command registry, parser, and completion. |
| `src/config/` | Native `Config` schema, Lua-only config loader, active/isolated resource path context, theme and animation data models. |
| `src/packages/` | Configuration Core & package manager: canonical `hash.egotop` SHA-256 integrity (`compute_package_hash`), `manifest.toml` (`[package].authors`), `.egotop-origin.toml` & `registry.toml`, remote Git/HTTP fetch & package discovery (`remote.rs`), smart 3-way merge updates (`update.rs`), atomic ZIP publish/install, isolated profiles, `:config`/`:configs off` runtime switching & rollback. |
| `src/lua/` | Public Lua API (`egotop.text`, `egotop.animation`, `egotop.container`, etc.), embedded modules, VM setup, canvas primitives, effects, animation runtime, metrics, fonts, serialization. |
| `src/runtime/` | Resource registry, Lua-only parse/validation pipeline, diagnostics, last-known-good state, file watcher, debouncer, reload coordinator. |
| `src/system/` | System snapshot collection and Linux/desktop/session helpers. |
| `src/terminal/` | Crossterm terminal lifecycle, input abstraction, centralized frame renderer, diagnostics. |
| `src/ui/interaction.rs` | Runtime-owned focus model, capture mode, pointer capture, per-container page stack (`PageStack`/`PageFrame`, no Lua overlays), and circuit-breaker. |
| `src/lua/editor.rs` | Native `egotop.line_editor`, `egotop.fuzzy`, grapheme clusters, and per-invocation sandbox hooks. |
| `src/ui/canvas.rs` | Native `Canvas`, `CanvasNode`, `TextNode`, `AnimationNode`, `CanvasLayoutConfig`, `NodeLayout`, and deterministic automatic tiling layout engine (`compute_canvas_layout`). |
| `src/ui/container.rs` | `ContainerConfig` owning `Canvas`, border resolution, container style/size types. |
| `src/ui/layout.rs` | Outer/inner container rect geometry, flat and mosaic layout solvers, exclusion masks. |
| `src/ui/components.rs` | `ComponentAnimationStore` managing independent per-container and per-`AnimationNode` animation states (`<container>::node::<index>`) and rendering. |
| `src/ui/widgets.rs` | Container outer surface painting (border, background, gradient) and isolated Canvas rendering handoff. |
| `src/animation/` | Native animation/effect primitives, easing, geometry, timelines, scenes, built-in native transitions. |
| `lua/egotop.lua` | Embedded default Lua configuration using `egotop.container`, `egotop.text`, and `egotop.animation`. |
| `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/fonts/`, `lua/panels/` | Bundled Lua resources. |
| `tests/` | Unit and integration test suites (including `tests/node_canvas_architecture.rs`). |
| `docs/` | Architecture documentation and Lua API reference (`docs/api/canvas.md`, `docs/api/README.md`). |

## Rendering and execution pipeline

```text
Lua Configuration (egotop.lua)
  -> Lua API (egotop.text / egotop.animation / egotop.container)
  -> Typed Node Construction (LuaCanvasNode -> CanvasNode)
  -> Container Construction (ContainerConfig owning Canvas)
  -> Container Layout (outer_rect -> inner_rect after border/padding)
  -> Canvas Automatic Tiling Engine (compute_canvas_layout -> NodeAllocation)
  -> Node-Specific Rendering (TextNode / AnimationNode in isolated clipped buffers)
  -> Centralized Terminal Composition (src/terminal/renderer.rs)
  -> Terminal Output
```

## Where to work

- Native Canvas, Nodes, text rendering, and tiling layout: `src/ui/canvas.rs`.
- Container ownership, borders, and outer/inner geometry: `src/ui/container.rs`, `src/ui/layout.rs`, `src/ui/widgets.rs`.
- Public Lua API (`egotop.text`, `egotop.animation`, `egotop.container`, registry, mosaic): `src/lua/api.rs`.
- Animation engine and per-node animation state lifecycle: `src/ui/components.rs`, `src/animation/`.
- Lua VM, embedded builtins, and config loading: `src/lua/mod.rs`, `src/lua/builtins.rs`, `src/config/loader.rs`.
- Watch/reload/validation pipeline: `src/runtime/coordinator.rs`, `src/runtime/pipeline.rs`, `src/runtime/watcher.rs`.
- Centralized frame composition: `src/terminal/renderer.rs`.
- Lua resources: `lua/egotop.lua`, `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/panels/`.
- API documentation: `docs/api/canvas.md`, `docs/api/containers.md`, `docs/api/README.md`.

## Architectural constraints (do not violate)

1. **Lua-only configuration**: Do not reintroduce TOML parsers, TOML dependencies, or TOML configuration paths.
2. **Strict Container–Canvas–Node ownership**: Every Container owns one Canvas; every Node belongs to one Canvas. Never allow Nodes to render standalone, bypass Canvas, or write directly to the terminal.
3. **Abstract Canvas dimensions**: Canvas must only consume local dimensions supplied by its owning Container (`inner_rect`), never global terminal dimensions.
4. **No duplicate rendering or animation engines**: `AnimationNode` must reuse the existing animation engines via `ComponentAnimationStore`; `TextNode` opacity must composite through the existing color helpers (`parse_color`, `blend_color`, `apply_color_opacity`).
5. **Display-width correctness**: Never compute terminal text alignment, wrapping, or clipping using UTF-8 byte length; always use terminal display width (`unicode-width`) and handle double-width and combining characters.
6. **Border and background separation**: Borders and container backgrounds belong to Container, never duplicated inside Canvas. Absent `TextNode.background` must never overwrite the Container's background.
7. **Reload safety**: Full reloads build fresh state and preserve the last-known-good runtime on validation failure. Stopping or replacing a Container must clean up its Canvas and per-node animation state.

## Build and validation

Run from the repository root:

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets --all-features
```
