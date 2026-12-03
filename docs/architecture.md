# Egotop Architecture

Egotop is a Rust terminal application configured exclusively through **Lua**. Rust owns process lifetime, terminal I/O, system metrics collection, Container layout geometry, the native node-based Canvas composition and tiling engine, the **Render Core v2** deterministic CPU graphics and simulation engine (`src/render/`), animation runtimes, file watching, validation, and centralized terminal rendering. Lua declares configuration, themes, animations, compiled `Kernel` expression graphs, and typed Canvas nodes.

## High-level pipeline

```text
Lua Configuration (egotop.lua)
       |
       v
Lua API (egotop.text / egotop.animation / egotop.container / egotop.kernel / ...)
       |
       v
Typed Node Construction (LuaCanvasNode -> CanvasNode)
       |
       v
Container (ContainerConfig + ResourceTracker + optional backdrop)
       |
       v
Container-Owned Canvas (src/ui/canvas.rs)
       |
       +------ TextNode
       |
       +------ AnimationNode
       |
       +------ Render Core v2 (Surface / CellLayer / Kernel / Field / Points / Scene3D / Post -> Encoder)
       |
       v
Automatic Tiling Layout (compute_canvas_layout)
       |
       v
Node-Specific Rendering (isolated clipped buffers) + Container Backdrop (dim/blur/tint)
       |
       v
Centralized Terminal Composition (src/terminal/renderer.rs)
       |
       v
Terminal Output
```

## Ownership hierarchy

```text
Container (owns ResourceTracker, 64 MiB native cap)
└── Canvas
    ├── TextNode
    ├── AnimationNode
    └── Render Core v2 Resources (Surface, Field, Points, Kernel, Mesh, Scene3D, CellLayer, Encoder)
```

The ownership invariants are enforced directly by Rust types and module privacy in `src/ui/canvas.rs`, `src/ui/container.rs`, and `src/render/budget.rs`:

1. **Container**: Every `ContainerConfig` owns exactly one `Canvas` (`canvas: Canvas`) and a container-scoped `ResourceTracker` (`MAX_NATIVE_BYTES_PER_CONTAINER = 64 MiB`). Containers are leaf visual units and cannot contain other Containers (`children` and nested containers inside `content` are rejected).
2. **Canvas**: Every `Canvas` records its owning Container ID (`owner_id`) and cannot render without a valid parent Container. A Canvas is **not** another Container—it does not draw borders, does not own global terminal coordinates, and does not manage outer region placement.
3. **Nodes**: Every `CanvasNode` (`CanvasNode::Text(TextNode)` or `CanvasNode::Animation(AnimationNode)`) is owned exclusively by its parent `Canvas`. Node rendering methods (`render_in_allocation`) are module-private inside `src/ui/canvas.rs`, so ownerless nodes cannot render independently, cannot bypass their Canvas, and cannot write directly to the terminal.
4. **Render Core v2 Resources**: Every `Surface`, `Field`, `Points`, `Mesh`, and `Scene3D` allocation registers its byte footprint with the owning container/slot `ResourceTracker` (`TrackedAllocation`) and is reclaimed automatically on container reload, stop, or package switch.

## Render Core v2 (`src/render/`)

Render Core v2 replaces legacy scene-specific native primitives with a generic, deterministic, CPU-parallel graphics and compute engine governed by the **Test of the Noun**: no public Rust API symbol carries a scene noun (`rain`, `wind`, `wave`, `hill`, `moon`, `star`, `petal`, `tree`, `fluid`, `fire`, `cloud`, `car`); all scene logic is authored in Lua.

### Subsystems

- **Deterministic Math, Color & Noise (`math.rs`, `color.rs`, `noise.rs`)**:
  - `Vec2`, `Vec3`, `Vec4`, `Mat3`, `Mat4`, `Quat` userdata with operator overloading.
  - Linear RGBA, sRGB, HSV, **OKLab**, and **OKLCH** color spaces, WCAG luminance/contrast ratio, and multi-stop OKLab `ColorRamp`.
  - Seeded `Pcg32` RNG (`fork(salt)` for independent streams), integer hashing, value/gradient/simplex noise, bounded fBm (`<= 12` octaves), and divergence-free `curl2`/`curl3`.
  - All scalar transcendental functions (`sin`, `cos`, `exp`, `log`, `pow`, `sqrt`, `atan2`, etc.) route through pure-Rust `libm` so identical `(seed, time, size)` inputs produce bit-identical buffers across Linux and macOS regardless of thread count.
- **Compiled Expression `Kernel` VM (`kernel.rs`, `src/lua/render_kernel.rs`)**:
  - Per-pixel Lua callbacks are too slow for high-resolution subpixel grids (`25.43 ms` and `> 4M` Lua instructions at `190x50` Braille in M0 benchmarks) and exceed VM instruction limits.
  - Instead, Lua builds a symbolic expression DAG once via `egotop.kernel.compile(fn)` using overloaded operators. The compiler validates types statically, performs constant folding, dead-code elimination, and loop-invariant hoisting, enforces `MAX_KERNEL_NODES = 4096` and `MAX_LOOP_ITERS = 128`, and emits a flat SSA register bytecode executed in parallel across `rayon` slices.
  - Uniforms (`K.uniform`) update per frame without recompiling. The same compiled `Kernel` runs over `Surface` pixels, 2D/3D `Field` voxels, `Points` particle attributes, and 3D triangle fragments.
- **`Surface`, `Cells` & Pluggable `Encoder` (`surface.rs`, `cells.rs`, `encoder.rs`, `dump.rs`)**:
  - `Surface`: Linear float RGBA framebuffer with up to `4` optional auxiliary channels (`depth`, `normal`, `emissive`, `id`, `custom0..custom3`), lazy ping-pong buffer, clip stack, bilinear sampling, parallel compositing (`normal`, `alpha`, `add`, `screen`, `multiply`, `max`, `overwrite`), and 2D anti-aliased rasterizer (points, lines, polylines, tapered Bézier curves, 4x4 SSAA polygons, circles, rects, OKLab gradients).
  - `CellLayer`: Z-buffered direct glyph layer (`put` with `punch_surface` to knock out underlying pixel glyphs for crisp line-art veins/contours, aspect-adjusted DDA `line`, density `splat`, angle/density glyph selection).
  - `Encoder`: Pluggable `PixelEncoder` trait converting `Surface` + `CellLayer` to terminal cells using `half_block`, `quadrant`, `braille`, `sextant`, `octant` (opt-in), `luma`, `optimal_glyph` (4x4 closed-form least-squares bitmap atlas fit), `edge_glyph` (Sobel 3x3 contour tangent), or `hybrid` modes. Supports OKLab quantization for Truecolor, xterm-256, and ANSI-16 (`COLORTERM`/`TERM`), Bayer 4x4 / blue-noise dithering, temporal `hysteresis`, and cold/diff wire-byte telemetry.
- **2D/3D `Field` & SoA `Points` (`field.rs`, `points.rs`, `src/lua/render_sim.rs`)**:
  - `Field`: 2D (`<= 1,048,576` cells) and 3D (`<= 2,097,152` voxels) `1..=4` channel float grids with `Nearest`/`Bilinear`/`Trilinear` filtering, `Clamp`/`Wrap`/`Mirror` addressing, Gaussian `splat`, double-buffered `swap`, deterministic binary-tree `reduce`, and `Kernel` PDE execution (advection, Jacobi pressure projection, reaction-diffusion, curl wind).
  - `Points`: Struct-of-Arrays particle buffer (`<= 100,000` particles) with deterministic seeded emission, parallel Euler/Kernel integration, `Field` sampling, SDF collision & impact capture (`emit_from_impacts`), depth sorting, and strip-parallel AA `Dot`/`Disc`/`Streak`/`Line` rendering.
- **CPU 3D Rasterizer & Volumetrics (`mesh.rs`, `scene3d.rs`, `volume.rs`, `src/lua/render_3d.rs`)**:
  - `Mesh` (`<= 200,000` vertices/triangles) with copy-on-write `Arc<Mesh>` sharing and procedural builders (`box`, `sphere`, `cylinder`, `cone`, `plane`, `torus`, `revolve`, ear-clipped `extrude`, `merge`, `transform`).
  - `Scene3D` with perspective/orthographic `Camera3D`, homogeneous near-plane clipping, 16px strip-binned `rayon` rasterization, 4x MSAA per-subsample depth/color resolve, `Directional`/`Point`/`Spot` lights (`<= 16`), 4-tap PCF shadow maps, Fresnel `ReflectionPlane` pass, depth fog, instancing, and custom fragment `Kernel` overrides.
  - Volumetrics inside `Kernel`: `K.raymarch` (sphere-traced SDFs with central-tetrahedron normals, soft shadows, and 4-tap AO) and `K.volume_march` (3D `Field` Beer-Lambert absorption + Henyey-Greenstein scattering).
- **Post-Processing, Budgets & Safety (`post.rs`, `budget.rs`)**:
  - `Surface` post-process passes: separable `blur`, `bloom`, `tone_map` (ACES/Reinhard/Uncharted2), `color_grade` (contrast/gamma/saturation/lift/gain/1D LUT), `dither`, `sobel`, `dog`, `vignette`, `chromatic_aberration`, and `temporal_feedback`.
  - `WorkBudget` charges `WorkUnits` per native dispatch against `RenderCaps` (`24,000,000` base units/frame scaled by `quality`), degrading or aborting overflow passes cleanly.
  - `AutoQualityController` (`low|medium|high|auto`) dynamically adjusts internal `scale` (`0.25..=2.0`) and iteration scale with hysteresis.
  - `PhotosensitiveGuard` caps rapid high-delta luminance transitions at `<= 3` flashes per trailing `1.0s` window and honors `reduce_motion`.

## Subsystem responsibilities

### Container (`src/ui/container.rs`, `src/ui/layout.rs`, `src/ui/widgets.rs`)

- Represents a positioned panel in a flat layout (`egotop.layout`) or mosaic tree (`container_registry:layout` / `egotop.mosaic`).
- Owns outer geometry (`outer_rect`), border inheritance (`Config.border` -> local `border` -> `container_styles`), background/gradient/opacity painting, **`backdrop = { dim, blur, tint }`** (`apply_cell_backdrop` in `src/ui/widgets.rs` applied over underlying cells before container Canvas/text rendering to preserve `>= 4.5:1` WCAG text contrast), and padding.
- Computes `inner_rect` after subtracting borders and padding, and hands only those abstract local dimensions (`0..inner.width, 0..inner.height`) to its owned `Canvas`.
- Owns `Canvas` lifecycle: destroying, replacing, or reloading a Container automatically drops its Canvas, Nodes, `ResourceTracker` allocations, and per-node animation state.

### Canvas (`src/ui/canvas.rs`)

- Owned by a single Container; never inspects global terminal dimensions.
- Owns an ordered list of typed `CanvasNode` values and a `CanvasLayoutConfig` (`direction`: `horizontal` | `vertical`, `gap`: `u16`).
- Computes deterministic node allocations via `compute_canvas_layout` (weighted distribution + `min_size`/`max_size` constraint solver using Hamilton's largest-remainder method).
- Coordinates rendering by invoking each node inside an isolated `blit_isolated_canvas` scratch buffer sized strictly to that node's `NodeAllocation.rect`, preventing any node from drawing outside its bounds.

### Nodes (`CanvasNode`)

- **`TextNode`** (`egotop.text(options)`): Unicode display-width-aware (`unicode-width`) text rendering, wrapping, alignment (`left`, `center`, `right`, `justify`), and theme color blending without overwriting omitted container backgrounds.
- **`AnimationNode`** (`egotop.animation(options)`): Reuses `ComponentAnimationStore` (`src/ui/components.rs`) under deterministic keys (`<container>::node::<index>`) for spinners, typewriters, frame sequences, and isolated Lua canvas scripts.

## Module map

| Module | Responsibility |
| --- | --- |
| `src/render/` | Render Core v2 engine (`math`, `color`, `noise`, `budget`, `surface`, `cells`, `encoder`, `kernel`, `field`, `points`, `mesh`, `scene3d`, `volume`, `post`, `dump`). |
| `src/config/` | Native `Config` schema, Lua-only config loader (`egotop.lua`), isolated active resource root context (`paths.rs`), theme/animation data structures. |
| `src/packages/` | Shareable configuration package manager: `hash.egotop` canonical SHA-256 integrity (`compute_package_hash`), `manifest.toml` (`[egotop].api`), `registry.toml`, dependency discovery, atomic ZIP publish/install, doctor diagnostics, and runtime profile switching with rollback. |
| `src/lua/` | Lua 5.4 VM, `egotop.*` public API (`api.rs`), Render Core v2 bindings (`render_api.rs`, `render_surface.rs`, `render_kernel.rs`, `render_sim.rs`, `render_3d.rs`), embedded builtins (`builtins.rs`), `CanvasBuffer`, effects, intro animation runtime, metrics, fonts, serializer. |
| `src/ui/` | Native `Canvas` & `CanvasNode` (`canvas.rs`), `ContainerConfig` & `ContainerBackdrop` (`container.rs`), flat/mosaic layout solvers (`layout.rs`), `ComponentAnimationStore` (`components.rs`), outer painting & backdrop (`widgets.rs`), focus/page-stack interaction (`interaction.rs`). |
| `src/runtime/` | Resource registry, Lua-only parse/validation pipeline (`pipeline.rs`), diagnostics, last-known-good state, file watcher, debouncer, and full-reload coordinator (`coordinator.rs`). |
| `src/terminal/` | Crossterm terminal management, input handling, and centralized frame composition (`renderer.rs`). |
| `src/animation/` | Timelines, easing, transitions, and legacy background modules (retained during M7 migration; legacy scene effects scheduled for M8 removal). |
| `src/system/` | Cross-platform system snapshot collector (`linux.rs` and `macos.rs` providers). |

## Configuration and reload lifecycle

1. **Lua-only loading**: `src/config/loader.rs` and `src/runtime/pipeline.rs` accept only `.lua` configuration/theme/layout files (plus `.flf` FIGlet fonts). Non-Lua configuration files are rejected with diagnostic `E1001`.
2. **Watch and debounce**: `src/runtime/watcher.rs` and `src/runtime/debouncer.rs` watch `~/.config/egotop/` and trigger full reloads through `ConfigurationRuntime`.
3. **Last-known-good protection**: On syntax, schema, or semantic validation errors, the runtime records structured diagnostics and keeps the previous valid configuration active.
4. **State cleanup**: When a Container is removed, hidden, replaced, or reloaded, `ComponentAnimationStore::update_all` prunes all inactive container and `<container>::node::<index>` animation states and drops their `ResourceTracker` allocations so no stale rendering state remains.

## Interactivity & Focus Architecture

Focus, text capture, pointer capture, per-container page stacks (`PageStack`/`PageFrame` with per-`(container, frame)` scroll and zero Lua overlays), and handler circuit-breakers are owned in Rust (`src/ui/interaction.rs`), while Lua panels implement `M.on_event(ev, ctx)` and register local-coordinate regions via `canvas:region` / `canvas:text_region`. See [docs/specs/interaction.md](specs/interaction.md) and [docs/lua-api/interaction.md](lua-api/interaction.md).
