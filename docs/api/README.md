> **Note:** The complete, up-to-date Lua API & Metrics Reference has moved to [`../lua-api/README.md`](../lua-api/README.md).

# Lua API reference

Egotop evaluates `egotop.lua` inside an embedded Lua 5.4 VM and registers the global `egotop` table. Lua is Egotop's sole configuration language: it declares configuration, themes, containers, and typed Canvas nodes (`TextNode` and `AnimationNode`), while Rust enforces ownership, calculates layout geometry, manages animation lifecycles, and composites terminal output.

## Start here

- [Canvas and Nodes](canvas.md): **`egotop.text(options)`**, **`egotop.animation(options)`**, **`egotop.container(options)`**, and automatic tiling layout.
- [Kickstart](kickstart.md): understand the model and build Hello World, a dashboard, and multi-node containers.
- [Configuration](configuration.md): `egotop.config`, `wait`, `theme`, `background`, `header`, and `footer`.
- [Containers and layouts](containers.md): flat layouts, registry lifecycle, mosaic trees, container properties, border inheritance, and styles.
- [Rendering and Canvas](rendering.md): low-level Lua Canvas drawing primitives, callback contexts, math and color helpers.
- [Metrics](metrics.md): `egotop.sys()` / `egotop.metrics()` data model.
- [Backgrounds](backgrounds.md): base-background color/opacity configuration and background effects.
- [Animations](animations.md): Lua intro modules, animation runtime helpers, and built-in native transitions.
- [Effects](effects.md): Lua effect modules and isolated Canvas lifecycles.
- [Themes](themes.md): Lua theme resources, palette fields, border styles, and glyphs.
- [Typography](typography.md): font configuration, Lua font modules, and FIGlet rendering.
- [Input and commands](input.md): keyboard controls and the interactive command registry.
- [Runtime and resources](runtime.md): paths, module resolution, watching, reloads, diagnostics, and CLI inspection.

## Public API at a glance

| API | Signature | Purpose |
| --- | --- | --- |
| `egotop.text` | `egotop.text(options)` | Construct a native `TextNode` for insertion into a Container's Canvas. |
| `egotop.animation` | `egotop.animation(options)` | Construct a native `AnimationNode` for insertion into a Container's Canvas. |
| `egotop.container` | `egotop.container(options)` | Validate and construct a non-nested Container declaration with Canvas layout and typed nodes. |
| `egotop.config` | `egotop.config(options)` | General app settings, typography, and global border default. |
| `egotop.wait` | `egotop.wait(options)` | Startup wait-for-input and cursor behavior. |
| `egotop.theme` | `egotop.theme(options)` | Apply a Lua theme module/table and optional color overrides. |
| `egotop.background` | `egotop.background(options)` | Set the static background color and opacity. |
| `egotop.header` | `egotop.header(options)` | Configure header behavior; does not create its container. |
| `egotop.footer` | `egotop.footer(options)` | Configure footer behavior; does not create its container. |
| `egotop.layout` | `egotop.layout(options)` | Declare a flat container list. |
| `egotop.container_registry` | `egotop.container_registry()` | Create registry with `register`, `layout`, and `start` methods. |
| `egotop.mosaic` | `egotop.mosaic(options)` | Build a declarative mosaic tree value. |
| `egotop.container_styles` | `egotop.container_styles(styles)` | Apply per-container presentation overrides. |
| `egotop.canvas` | `egotop.canvas(script_name)` | Create a named Lua Canvas script declaration. |
| `egotop.telemetry` | `egotop.telemetry(fields)` | Create the built-in telemetry panel declaration. |
| `egotop.sys` | `egotop.sys()` | Return the latest system metrics snapshot. |
| `egotop.metrics` | `egotop.metrics()` | Alias of `egotop.sys()`. |
| `egotop.math` | `egotop.math.*(...)` | Math and color utility functions. |

Two internal persistence functions, `egotop.restore_config(table)` and `egotop.restore_config_json(json)`, restore a serialized configuration written by `:write`.

## Important architectural rules

- **Strict ownership**: `Container -> Canvas -> CanvasNode (TextNode | AnimationNode)`. Nodes constructed by `egotop.text()` or `egotop.animation()` cannot render independently; they must be inserted into a Container's `content`.
- **No nested Containers**: A Container is a leaf visual unit. Both `children` and placing a Container inside another Container's `content` are rejected with a Lua runtime error.
- **Flat vs. Mosaic layouts**: `egotop.layout()` is flat; recursive spatial layouts belong to `container_registry:layout()` and `egotop.mosaic()`.
- **Explicit activation**: Registry definitions become render participants only through `registry:start(ids)`.
- **Callback isolation**: Custom Lua callbacks run in isolated Lua VMs; dumped bytecode does not preserve outer-scope upvalues.
