# Lua API reference

Egotop evaluates `egotop.lua` inside an embedded Lua 5.4 VM and registers a global `egotop` table. The public API is intentionally higher-level than the Rust renderer: Lua describes configuration, containers, visual modules, and Canvas drawing; Rust owns terminal I/O, metrics collection, layout geometry, scheduling, and composition.

## Start here

- [Kickstart](kickstart.md): understand the model and build Hello World, a dashboard, and a custom panel.
- [Configuration](configuration.md): `egotop.config`, `wait`, `theme`, `background`, `header`, and `footer`.
- [Containers and layouts](containers.md): flat layouts, registry lifecycle, mosaic trees, container properties, border inheritance, styles, and callbacks.
- [Rendering and Canvas](rendering.md): Canvas fields and drawing methods, callback contexts, math and color helpers.
- [Metrics](metrics.md): `egotop.sys()` / `egotop.metrics()` data model.
- [Backgrounds](backgrounds.md): the narrow public base-background setter and the separate background-effect system.
- [Animations](animations.md): Lua intro modules, animation runtime helpers, and declarative TOML packages.
- [Effects](effects.md): Lua effect modules and isolated Canvas lifecycles.
- [Themes](themes.md): Lua and TOML theme resources, palette fields, border styles, and glyphs.
- [Typography](typography.md): font configuration, Lua font modules, and FIGlet rendering.
- [Input and commands](input.md): keyboard controls and the interactive command registry.
- [Runtime and resources](runtime.md): paths, module resolution, watching, reloads, diagnostics, and CLI inspection.

## Public API at a glance

| API | Signature | Purpose |
| --- | --- | --- |
| `egotop.config` | `egotop.config(options)` | General app settings, typography, and global border default. |
| `egotop.wait` | `egotop.wait(options)` | Startup wait-for-input and cursor behavior. |
| `egotop.theme` | `egotop.theme(options)` | Apply a theme module/table and optional color overrides. |
| `egotop.background` | `egotop.background(options)` | Set the static background color and opacity. |
| `egotop.header` | `egotop.header(options)` | Configure header behavior; does not create its container. |
| `egotop.footer` | `egotop.footer(options)` | Configure footer behavior; does not create its container. |
| `egotop.layout` | `egotop.layout(options)` | Declare a flat container list. |
| `egotop.container_registry` | `egotop.container_registry()` | Create registry with `register`, `layout`, and `start` methods. |
| `egotop.mosaic` | `egotop.mosaic(options)` | Build a declarative mosaic tree value. |
| `egotop.container` | `egotop.container(definition)` | Validate and return a non-nested container definition. |
| `egotop.container_styles` | `egotop.container_styles(styles)` | Apply per-container presentation overrides. |
| `egotop.canvas` | `egotop.canvas(script_name)` | Create a named container Canvas declaration. |
| `egotop.telemetry` | `egotop.telemetry(fields)` | Create the built-in telemetry Canvas declaration. |
| `egotop.distro_logo` | `egotop.distro_logo()` | Return a small static text logo declaration. |
| `egotop.options` | `egotop.options(items)` | Turn label/command rows into static text. |
| `egotop.sys` | `egotop.sys()` | Return the latest system metrics snapshot. |
| `egotop.metrics` | `egotop.metrics()` | Alias of `egotop.sys()`. |
| `egotop.math` | `egotop.math.*(...)` | Math and color utility functions. |

Two compatibility functions, `egotop.restore_config(table)` and `egotop.restore_config_json(json)`, restore a serialized configuration. They are used by persistence/compatibility flows and are not the recommended way to author a normal config file.

## Important distinctions

- `egotop.layout()` is flat. Recursive layout trees belong to `container_registry:layout()` and `egotop.mosaic()`.
- A registry definition becomes active only through `registry:start(ids)`.
- `egotop.header()` and `egotop.footer()` configure behavior; the corresponding containers must still exist in the UI declaration.
- `egotop.background()` accepts only `color` and `opacity`. Do not use it to declare Lua effect modules or native background layers.
- Container callbacks run in isolated Lua VMs. Their dumped bytecode does not preserve outer-scope upvalues.
- A container is a leaf. Its `children` property is rejected.
