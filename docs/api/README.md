> **Note:** The complete, up-to-date Lua API & Metrics Reference has moved to [`../lua-api/README.md`](../lua-api/README.md).

# Lua API reference

Egotop evaluates `egotop.lua` inside an embedded Lua 5.4 VM and registers the global `egotop` table (`egotop.api_version == 2`). Lua is Egotop's sole configuration and scene-authoring language: it declares configuration, themes, containers, typed Canvas nodes (`TextNode` and `AnimationNode`), and **Render Core v2** pipelines (`Surface`, `Kernel`, `Field`, `Points`, `Mesh`, `Scene3D`, `Cells`, `Encoder`), while Rust enforces ownership, calculates layout geometry, enforces native memory and work-unit budgets, manages animation lifecycles, and composites terminal output.

## Start here

- [Render Core v2 Reference](render-core.md): `egotop.math`, `egotop.color`, `Surface`, compiled `Kernel` (`egotop.K`), `Field`, `Points`, `Mesh`, `Scene3D`, volumetrics, post-processing, `Cells`, `Encoder`, `WorkBudget`, and `PhotosensitiveGuard`.
- [Canvas and Nodes](canvas.md): **`egotop.text(options)`**, **`egotop.animation(options)`**, **`egotop.container(options)`**, and automatic tiling layout.
- [Kickstart](kickstart.md): understand the model and build Hello World, a dashboard, and multi-node containers.
- [Configuration](configuration.md): `egotop.config`, `wait`, `theme`, `background`, `header`, and `footer`.
- [Containers and layouts](containers.md): flat layouts, registry lifecycle, mosaic trees, container properties, border inheritance, `backdrop`, and styles.
- [Rendering and Canvas](rendering.md): `LuaCanvasHandle` cell layer, `canvas:cells()`, `canvas:metrics()`, callback contexts, and Render Core v2 integration.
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
| `egotop.api_version` | `integer` (`2`) | Read-only Render Core API version. |
| `egotop.text` | `egotop.text(options)` | Construct a native `TextNode` for insertion into a Container's Canvas. |
| `egotop.animation` | `egotop.animation(options)` | Construct a native `AnimationNode` for insertion into a Container's Canvas. |
| `egotop.container` | `egotop.container(options)` | Validate and construct a non-nested Container declaration with Canvas layout, `backdrop`, and typed nodes. |
| `egotop.config` | `egotop.config(options)` | General app settings, typography, and global border default. |
| `egotop.wait` | `egotop.wait(options)` | Startup wait-for-input and cursor behavior. |
| `egotop.theme` | `egotop.theme(options)` | Apply a Lua theme module/table and optional color overrides. |
| `egotop.background` | `egotop.background(options)` | Set the static background color and opacity or Lua background effect. |
| `egotop.header` | `egotop.header(options)` | Configure header behavior; does not create its container. |
| `egotop.footer` | `egotop.footer(options)` | Configure footer behavior; does not create its container. |
| `egotop.layout` | `egotop.layout(options)` | Declare a flat container list. |
| `egotop.container_registry` | `egotop.container_registry()` | Create registry with `register`, `layout`, and `start` methods. |
| `egotop.mosaic` | `egotop.mosaic(options)` | Build a declarative mosaic tree value. |
| `egotop.container_styles` | `egotop.container_styles(styles)` | Apply per-container presentation and `backdrop` overrides. |
| `egotop.canvas` | `egotop.canvas(script_name)` | Create a named Lua Canvas script declaration. |
| `egotop.telemetry` | `egotop.telemetry(fields)` | Create the built-in telemetry panel declaration. |
| `egotop.sys` / `egotop.metrics` | `egotop.sys()` | Return the latest system metrics snapshot. |
| `egotop.math` | `egotop.math.*` | `Vec2/3/4`, `Mat3/4`, `Quat`, `rng(seed)`, deterministic `libm` math, and noise/curl helpers. |
| `egotop.color` | `egotop.color.*` | sRGB/linear/OKLab/OKLCH/HSV conversions, WCAG contrast, and multi-stop OKLab `ramp`. |
| `egotop.surface` | `egotop.surface(opts?)` | Linear RGBA framebuffer + aux channels, 2D AA rasterizer, and post-processing. |
| `egotop.kernel` / `egotop.K` | `K.compile(fn)` | Typed SSA expression compiler & parallel register VM for surfaces, fields, points, and 3D fragments. |
| `egotop.field` | `egotop.field(opts)` | 2D/3D multi-channel float simulation grids. |
| `egotop.points` | `egotop.points(opts)` | High-throughput SoA particle buffer (`<= 100,000` particles). |
| `egotop.mesh` / `egotop.scene3d` | `mesh.*` / `scene3d(opts?)` | Procedural 3D meshes and CPU 3D rasterizer with MSAA, PCF shadows, planar reflections, and fog. |
| `egotop.cells` / `egotop.glyph` | `egotop.cells(...)` / `glyph.*` | Z-buffered direct glyph layer and angle/density glyph selection. |
| `egotop.encoder` | `egotop.encoder(opts?)` | Pluggable cell encoder (`half_block`, `quadrant`, `braille`, `sextant`, `octant`, `luma`, `optimal_glyph`, `edge_glyph`, `hybrid`). |
| `egotop.quality` / `set_quality` | `("low"\|"medium"\|"high"\|"auto")` | Auto-quality hysteresis controller. |
| `egotop.reduce_motion` / `photosensitive_stats` | `(enabled?)` | Photosensitive flash guard (`<= 3` flashes/sec) and reduced-motion control. |

Two internal persistence functions, `egotop.restore_config(table)` and `egotop.restore_config_json(json)`, restore a serialized configuration written by `:write`.

## Important architectural rules

- **Strict ownership**: `Container -> Canvas -> CanvasNode (TextNode | AnimationNode)`. Nodes constructed by `egotop.text()` or `egotop.animation()` cannot render independently; they must be inserted into a Container's `content`. Render Core v2 allocations (`Surface`, `Field`, `Points`, `Mesh`, `Scene3D`) belong to their owning container's `ResourceTracker` (`64 MiB` cap) and are reclaimed on reload or stop.
- **No nested Containers**: A Container is a leaf visual unit. Both `children` and placing a Container inside another Container's `content` are rejected with a Lua runtime error.
- **Flat vs. Mosaic layouts**: `egotop.layout()` is flat; recursive spatial layouts belong to `container_registry:layout()` and `egotop.mosaic()`.
- **Callback isolation**: Custom Lua callbacks run in isolated Lua VMs; dumped bytecode does not preserve outer-scope upvalues.
