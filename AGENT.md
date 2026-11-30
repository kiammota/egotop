# Repository guide for AI agents

This file is the short technical map for agents working in Egotop. Read it before making broad repository changes. For a project overview, consult [`docs/project.md`](docs/project.md); for subsystem relationships, consult [`docs/architecture.md`](docs/architecture.md); for public Lua signatures, use [`docs/api/README.md`](docs/api/README.md).

## Project model

Egotop is a Rust terminal application configured and extended through Lua. Rust owns terminal I/O, Linux-oriented system collection, layout geometry, drawing buffers, the app event loop, file watching, validation, and resource commits. Lua declares configuration and provides theme, animation, effect, font, and per-container drawing modules; static TOML themes and FIGlet font files are also supported resource formats. It does not own terminal coordinates or the native event loop.

A container is a leaf visual unit. Containers cannot contain other containers. Spatial composition can be flat (`egotop.layout`) or represented as a recursive mosaic tree (`container_registry:layout` / `egotop.mosaic`). Registering a container is not the same as activating it; `registry:start(ids)` selects render participants.

Global borders live in `Config.border`. A container with no local `border` inherits that default. A local border table replaces the global border configuration for that container; `enabled = false` is an explicit local disable. `container_styles` can apply later border style/color overrides. The background canvas has its own independent border setting.

## Repository map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Binary entry point; delegates to `egotop::cli::run()`. |
| `src/lib.rs` | Declares the application modules. |
| `src/app.rs` | Main app state, event loop, rendering orchestration, commands, and runtime integration. |
| `src/cli/` | Clap CLI, configuration inspection/validation, fonts, doctor, and context command. |
| `src/command/` | Interactive command registry, parser, and completion. |
| `src/config/` | Config schema, Lua config loading, path resolution, theme and animation package loading. |
| `src/lua/` | Public Lua API, embedded modules, VM setup, canvas, effects, animation runtime, metrics, fonts, serialization. |
| `src/runtime/` | Resource registry, parse/validation pipeline, diagnostics, last-known-good state, watcher, debouncer, reload coordinator. |
| `src/system/` | System snapshot collection and Linux/desktop/session helpers. |
| `src/terminal/` | Crossterm terminal lifecycle, input abstraction, renderer, compatibility diagnostics. |
| `src/ui/` | Container model, layout geometry, widgets, theme, borders, fonts, typography, customizer. |
| `src/animation/` | Native animation/effect primitives, easing, geometry, timelines, scenes, transitions. |
| `lua/egotop.lua` | Embedded default application configuration. |
| `lua/themes/` | Built-in Lua theme modules. |
| `lua/animations/` | Built-in Lua startup/intro animation modules. |
| `lua/effects/` | Built-in Lua background-effect modules. |
| `lua/fonts/` | Built-in FIGlet/font modules. |
| `lua/panels/` | Built-in reusable Canvas panels, including telemetry. |
| `assets/animations/` | Built-in declarative TOML animation packages and their assets. |
| `tests/` | Integration tests for configuration, rendering, reload, input, and resource behavior. |
| `docs/` | User documentation, architecture notes, and API reference. |

## Main execution flow

1. `src/main.rs` calls `cli::run()`.
2. The CLI handles inspection/validation subcommands or loads the Lua application config and launches the TUI.
3. `config::load_or_create` resolves the config path, seeds the default Lua tree if appropriate, and evaluates `egotop.lua`.
4. The Lua loader classifies source errors, creates a configured Lua VM, registers the `egotop` API, evaluates the file, and returns a `LuaConfigBundle`.
5. `App::new` creates the application state and starts the configuration runtime and system collector.
6. The app event loop reads terminal events, updates snapshots and animations, polls the runtime watcher, processes commands, and draws frames.
7. The renderer composes background surfaces, animation layers, container widgets/canvases, and overlays into the terminal buffer.

See [`docs/architecture.md`](docs/architecture.md) for the detailed data flow and lifecycle.

## Where to work

- Public Lua function or parser behavior: `src/lua/api.rs`; tests in the same module and `tests/`.
- Main configuration fields/defaults: `src/config/schema.rs`, `src/config/loader.rs`.
- Lua VM package lookup and built-in modules: `src/lua/mod.rs`, `src/lua/builtins.rs`.
- Container dimensions, border inheritance, and mosaic geometry: `src/ui/container.rs`, `src/ui/layout.rs`.
- Drawing methods and surface isolation: `src/lua/canvas.rs`, `src/ui/components.rs`, `src/terminal/renderer.rs`.
- App commands and key handling: `src/command/`, `src/app.rs`.
- Metrics exposed to Lua: `src/system/`, `src/lua/metrics.rs`.
- Lua effect or inline Canvas lifecycle: `src/lua/effects.rs`.
- Lua animation timing and composition: `src/lua/animation_runtime.rs`.
- TOML animation package schema/validation: `src/config/animation_loader.rs`, `src/animation/`.
- Watch/reload/last-known-good behavior: `src/runtime/`.
- Terminal lifecycle/input: `src/terminal/` and the app event loop in `src/app.rs`.

## Architectural constraints

- Inspect the relevant source before changing behavior. Documentation is an orientation layer, not a higher authority than implementation.
- Do not conflate Lua startup animations, Lua background effects, inline/container Canvas scripts, and declarative TOML animation packages. They have separate resource slots and lifecycles.
- The primary application configuration is Lua (`egotop.lua`); do not reintroduce a TOML main-config path without an explicit product decision.
- Keep terminal I/O and global coordinates in Rust. Lua Canvas callbacks draw into isolated surfaces.
- Resolve effective container borders in the shared container/layout path. Do not duplicate precedence logic in individual renderers.
- Keep global border defaults, optional local overrides, `container_styles` adjustments, theme glyphs, and background-canvas borders conceptually separate.
- A full reload builds fresh resource state. Failed validation must preserve the last-known-good runtime.
- Watcher events are debounced and lead to a full reload; do not document or assume automatic incremental reload for ordinary file changes.
- Do not claim platform support beyond what the collectors and terminal integration currently implement.

## Build and validation

Run from the repository root:

```sh
cargo fmt -- --check
cargo check
cargo test --all-targets
```

For configuration work, also validate a user file with `egotop config validate` or `egotop --check-config`. For changes to docs, verify Markdown links and search for stale API names/examples. Review the complete diff and ensure unrelated source files are untouched.

## Documentation map

- [`docs/AGENT.md`](docs/AGENT.md): orientation for agents that need an architectural overview without an immediate full source audit.
- [`docs/project.md`](docs/project.md): purpose, philosophy, intended users, and limitations.
- [`docs/architecture.md`](docs/architecture.md): implementation-level subsystem relationships.
- [`docs/api/README.md`](docs/api/README.md): index of user-facing API documents.
