# Egotop architecture

This document describes the architecture implemented by the current source tree. It is intended for developers and agents changing subsystem behavior. The root [`AGENT.md`](../AGENT.md) provides a shorter repository map.

## System boundary

Egotop is a Rust terminal application with an embedded Lua 5.4 runtime. Rust owns process startup, terminal lifecycle, system collection, geometry, frame composition, input dispatch, resource loading, validation, watching, and reload commits. Lua configures the application and supplies user-extensible presentation modules and callbacks.

```mermaid
flowchart TD
    CLI[src/main.rs / CLI] --> LOAD[Config loader]
    LOAD --> VM[Lua VM + egotop API]
    VM --> BUNDLE[LuaConfigBundle + validated config]
    BUNDLE --> APP[App event loop]
    APP --> SYS[System collector]
    APP --> RUNTIME[ConfigurationRuntime]
    APP --> LAYOUT[Container and layout engine]
    SYS --> METRICS[Published metric snapshot]
    METRICS --> VM
    LAYOUT --> DRAW[Frame composition]
    RUNTIME -->|validated commit| APP
    DRAW --> TERM[TerminalRenderer]
    TERM --> TUI[Terminal]
```

## Entry points and top-level flow

### Binary entry

- `src/main.rs` calls `egotop::cli::run()`.
- `src/lib.rs` declares the library modules.
- `src/cli/mod.rs` parses command-line arguments and either runs a CLI subcommand or launches the TUI.
- The TUI launch path calls `config::load_or_create`, applies CLI overrides, collects initial terminal dimensions, constructs `App`, and runs the event loop.

### Application loop

`src/app.rs` is the central orchestrator. It owns application state, the terminal guard, system collector and current snapshot, theme/layout state, active animation instances, command registry and command-line state, customizer and diagnostics views, and the `ConfigurationRuntime`.

Each loop iteration handles terminal input, updates or refreshes metrics according to the configured interval, advances animation runtimes, polls configuration changes, processes pending commits/diagnostics, and draws the current frame. The app coordinates subsystems; detailed layout and painting remain in their own modules.

## Module map

The module boundaries below describe the current source layout, not a proposed future design. The `App` coordinates the subsystems, while the specialized modules own the data structures and operations they expose.

| Module / path | Responsibility and reason for the boundary | Consumes | Exposes to other modules |
| --- | --- | --- | --- |
| `src/main.rs`, `src/lib.rs` | Separate the executable entry point from the reusable crate/module root. | Process arguments and crate declarations. | `main()` delegates to `egotop::cli::run()`; `lib.rs` makes the application modules available. |
| `src/app.rs` | Owns application orchestration rather than low-level drawing or resource parsing. | Config bundle, terminal input, system snapshots, commands, runtime commits, animation instances. | `App` construction, event loop, state transitions, command handling, frame draw coordination. |
| `src/cli/` (`mod.rs`, `config.rs`, `fonts.rs`, `doctor.rs`, `context.rs`) | Keeps process-level argument parsing and one-shot inspection/diagnostic commands outside the interactive event loop. | CLI arguments, config loaders, runtime resource checks, terminal/system diagnostics. | `cli::run()` and config/fonts/doctor/context command handlers. |
| `src/command/` (`registry.rs`, `parser.rs`, `completion.rs`) | Defines the interactive command language independently of the command effects performed by the app. | Command names/aliases, input tokens, completion context. | Command descriptors, parsed command variants, contextual completion results. `App` dispatches the parsed variants. |
| `src/config/` (`schema.rs`, `loader.rs`, `paths.rs`, `theme_loader.rs`, `animation_loader.rs`) | Owns native configuration types, default values, file locations, and resource-specific deserialization/validation. | Lua config path, native defaults, Lua/TOML resource files. | `Config` and related schema types, path resolution, main-config loading, theme entries, validated declarative animation packages. |
| `src/lua/` (`mod.rs`, `api.rs`, `builtins.rs`, `canvas.rs`, `effects.rs`, `animation_runtime.rs`, `metrics.rs`, `fonts.rs`, `serializer.rs`) | Isolates embedded Lua execution and translation between Lua values and Rust-owned runtime types. This avoids giving scripts ownership of terminal state. | Lua source, embedded/user modules, native config, current metrics, Canvas buffers. | VM setup and module lookup; public `egotop` API registration; `LuaConfigBundle`; Canvas userdata; effect/intro callback instances; Lua metric snapshots; font loading; configuration serialization. |
| `src/runtime/` (`coordinator.rs`, `pipeline.rs`, `registry.rs`, `state.rs`, `diagnostics.rs`, `watcher.rs`, `debouncer.rs`, `managers.rs`) | Owns the resource lifecycle that sits between filesystem changes and application state. The coordinator centralizes reload instead of letting each resource type update itself independently. | Resolved resource paths, filesystem events, Lua/config/theme/animation parsers. | `ConfigurationRuntime`, resource registry and generation state, diagnostics, last-known-good state, watcher/debouncer events, validated reload commits. |
| `src/system/` (`mod.rs`, `hardware.rs`, `os.rs`, `session.rs`, `uptime.rs`) | Collects host information separately from presentation so the same snapshot can feed built-in widgets and Lua panels. | Linux system interfaces and process/session environment. | `SystemSnapshot`, hardware/network/OS/session data, uptime and formatting helpers. `src/lua/metrics.rs` converts snapshots to Lua tables. |
| `src/terminal/` (`mod.rs`, `input.rs`, `renderer.rs`, `diagnostics.rs`) | Owns terminal-specific setup, restoration, event conversion, capability checks, and final output. It is the boundary between application buffers and the real terminal. | Crossterm events, ratatui buffers, terminal dimensions/capabilities. | `TerminalGuard`, normalized input events, terminal diagnostics, `TerminalRenderer` frame output. |
| `src/ui/` (`container.rs`, `layout.rs`, `widgets.rs`, `components.rs`, `theme.rs`, `borders.rs`, `fonts.rs`, `typography.rs`, `customizer.rs`) | Owns presentation models and geometry independently from the application lifecycle. | Native config, available terminal size, Canvas/component state, theme data. | Container definitions and effective styles, flat/mosaic layout geometry, widgets, border/theme resolution, component Canvas lifecycle, font/typography rendering, customizer/diagnostic view models. |
| `src/animation/` (`mod.rs`, `scene.rs`, `timeline.rs`, `transition.rs`, `backgrounds.rs`, `geometry.rs`, `easing.rs`, `particles.rs`, `matrix.rs`, `scanlines.rs`, `text_fx.rs`, `water.rs`, `none.rs`) | Implements native animation and background primitives independently of how a package or command selects them. | Validated animation definitions, elapsed/delta time, layer configuration, render targets. | Effect implementations, scene/timeline state, transitions, easing/geometry helpers, background layer rendering. |

The corresponding resource source tree is separate from Rust modules: `lua/egotop.lua` is the embedded default application file; `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/fonts/`, and `lua/panels/` contain bundled Lua resources; `assets/animations/` contains bundled TOML animation packages. User copies are resolved under the configured resource root.

## Lua runtime initialization and configuration evaluation

The main configuration path is `~/.config/egotop/egotop.lua` by default. `src/config/paths.rs` resolves the root and resource directories. `src/config/loader.rs` ensures the default Lua configuration tree exists when needed and rejects non-Lua main configuration files.

The Lua setup and config evaluation flow is:

1. The loader reads the source file.
2. `src/lua/mod.rs` classifies Lua source so incomplete input can be reported separately from syntax errors. The compile/classification stage does not execute the incomplete source.
3. A fresh Lua VM is created and configured. Its package path resolves user modules before embedded built-ins, allowing user resource modules to override built-in names.
4. `register_egotop_api` installs the public `egotop` table from `src/lua/api.rs`.
5. The source is evaluated. API calls mutate a `LuaConfigBundle`, which holds the parsed app configuration plus resolved theme, effects, startup animation, and diagnostics.
6. Native validation checks configuration constraints and the runtime uses the resulting bundle to initialize app state.

Lua is embedded through `mlua` with Lua 5.4. Users do not need to install a separate Lua interpreter to run the application.

## Configuration model and containers

The main native configuration model is defined in `src/config/schema.rs`. Lua tables are parsed in `src/lua/api.rs` into this schema and into container definitions from `src/ui/container.rs`.

There are two layout paths:

- `egotop.layout({ containers = {...} })` parses a flat list and resets the flat UI definition. It does not accept a recursive `children` tree.
- `egotop.container_registry()` enables explicit registration/activation. `register()` stores leaf definitions, `layout()` stores a mosaic tree, and `start(ids)` selects the containers that participate in the layout.

Mosaic split nodes are recursive, but containers remain leaves. A container's content/canvas is not itself a nested container.

### Global border handling

The global default is `Config.border`, populated by `egotop.config({ border = {...} })`. Each `ContainerConfig.border` is optional:

- Missing local border (`None`) inherits the global border.
- A local border table replaces the global border config for that container.
- `{ enabled = false }` explicitly disables that container's border.
- `style = "none"` also resolves to a disabled border.
- `container_styles[id].border_style` and `.border_color` are applied as later per-container style adjustments.
- If the effective border has no explicit style, the active theme's `border_type` supplies the style fallback.

`resolve_container_border` in `src/ui/container.rs` is the central resolution point. Layout resolves the effective border before calculating the container's inner geometry. Renderers consume that resolved result; they must not independently reimplement precedence. The border around the screen-sized background canvas is a separate setting and is not inherited by containers.

## Rendering pipeline

Rendering is based on ratatui buffers and independent visual surfaces. The app requests layout geometry, widgets paint containers into the frame buffer, and `TerminalRenderer` composes global layers while respecting container exclusion regions.

```mermaid
flowchart TD
    APP[App::draw] --> GEO[Layout calculation]
    GEO --> BORD[Resolve effective container border]
    BORD --> WIDGETS[Container widgets and content]
    BG[Background pipeline] --> COMPOSE[Frame composition]
    INTRO[Lua intro runtime] --> COMPOSE
    FX[Background Lua effects / native layers] --> COMPOSE
    WIDGETS --> COMPOSE
    CANVAS[Container Canvas surfaces] --> WIDGETS
    COMPOSE --> BUFFER[Ratatui frame buffer]
    BUFFER --> OUTPUT[Crossterm terminal output]
```

The background is a screen-sized surface behind containers. It is not a container and does not consume layout space. A container Canvas callback receives its own width/height and draws in local coordinates. The renderer composites these surfaces and uses the registered exclusion/region logic so global effects do not overwrite protected container content or titles.

`src/lua/canvas.rs` contains the reusable drawing primitives. `src/ui/container.rs` and `src/ui/layout.rs` own geometry and style resolution. `src/ui/widgets.rs` paints container frames and content. `src/terminal/renderer.rs` handles terminal frame composition.

## Lua drawing and callback isolation

A Canvas callback receives a userdata object representing its isolated drawing surface plus a context table. Container callbacks are dumped to bytecode and loaded into a separate Lua VM. The implementation does not preserve outer-scope upvalues. Use callback arguments/context, the documented `ctx.state.fields`, and modules available to the callback VM; do not depend on a local closure capturing values from the top-level config file.

The Canvas reports its name, description, width, height, aspect, cell aspect, and detail level. Drawing methods include cell/text/ascii/fill/clear, z-buffered writes, normalized geometry, polygon/triangle primitives, sampling, and color/math helpers. See [rendering API](api/rendering.md).

## Animation and visual effects: distinct systems

Egotop contains several related but separate systems:

1. **Lua intro runtime** (`src/lua/animation_runtime.rs`): independent Lua VM and Canvas for startup/programmed animations. It supports lifecycle/update callbacks, scheduling helpers, reveal progress, and output layers.
2. **Lua background effects** (`src/lua/effects.rs`): isolated Lua Canvas instances for ongoing background effect modules, typically loaded from `lua/effects/` or the user `effects/` directory.
3. **Container Canvas scripts** (`src/lua/effects.rs` and `src/ui/components.rs`): isolated drawing instances attached to a container; a container may use a named script or inline callbacks.
4. **Declarative TOML animation packages** (`src/config/animation_loader.rs`, `src/animation/`): manifests and tracks that describe scenes, keyframes, layers, transitions, and native effects.

These resources have separate names, type/slot validation, loading paths, and lifecycles. A Lua intro is not automatically a background effect, and a Canvas script is not a TOML scene package.

## System metrics and Lua contexts

`src/system/` collects `SystemSnapshot` values. The app publishes the latest snapshot through `src/lua/metrics.rs`, which exposes `egotop.sys()` and `egotop.metrics()`. Both functions return the same new Lua table snapshot. Fields that are unavailable may be absent/nil; arrays use Lua's one-based indexing. Canvas and animation contexts also receive snapshot data through `ctx.sys` and `ctx.metrics`.

The collector reads Linux system interfaces and desktop/session environment values. A missing metric is not guaranteed to be an error; Lua panels should handle missing values.

## Resource management and reload

`src/runtime/coordinator.rs` owns `ConfigurationRuntime`. It ties together:

- `RuntimePaths`, which names the main config and resource roots;
- `ResourceRegistry`, which tracks loaded/known resource entries;
- the parse/schema/semantic validation pipeline;
- `DiagnosticEngine`, which records structured problems;
- `LastKnownGoodState`, which holds committed runtime resources;
- `FileWatcher` and `ChangeDebouncer`.

A watcher event is queued, filtered, and debounced. When a batch settles, the coordinator runs a full reload: it rebuilds resource collections from disk, reparses `egotop.lua`, validates the complete result, and commits it as a new generation. The app applies the commit at its orchestration boundary. If parsing or validation fails, the last-known-good state is retained. Manual `:reload` uses the same full reload behavior.

The watcher uses `notify::RecommendedWatcher` where available, watches configured roots recursively, ignores editor/build/VCS noise, and can recover/rescan after watcher errors. File events do not imply fine-grained incremental reload: the normal automatic path is a debounced full rebuild.

## Error handling and diagnostics

Lua source classification distinguishes incomplete input and syntax errors. The runtime pipeline produces structured diagnostics with resource kind/path and validation information. Invalid reloads do not replace the active configuration. Diagnostics are surfaced through the `:errors` and `:messages` views and through CLI validation commands.

Lua callbacks run in isolated VMs. A callback failure is associated with its runtime instance; it does not grant the callback direct write access to other containers' buffers. The app/runtime owns recovery and presentation of diagnostics.

## Terminal lifecycle and input

`src/terminal/mod.rs` provides `TerminalGuard`, which enables raw mode, enters the alternate screen, enables mouse capture, hides the cursor, and restores terminal state on drop. A panic hook and Unix termination handlers also attempt restoration. `src/terminal/input.rs` provides the crossterm input abstraction used by the app.

The app dispatches normal keys, command-line editing, customizer navigation, diagnostic navigation, and mouse events. The command definitions live in `src/command/registry.rs`; actual behavior is handled in `src/app.rs`. The current UI does not provide generic drag-to-move or drag-to-resize container interactions.

## Build and test orientation

- `cargo check` checks the Rust crate.
- `cargo fmt -- --check` validates formatting.
- `cargo test --all-targets` runs unit and integration tests.
- `egotop config validate` and `egotop --check-config` validate a user configuration.

When changing a subsystem, update its tests and the corresponding API/architecture documentation. The root `AGENT.md` includes the module map and common source locations.
