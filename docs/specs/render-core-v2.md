# Egotop Render Core v2 — Normative Specification & M0 Feasibility Study

Status: **M0 Complete (Specification Approved for M1–M8 Implementation)**  
Governing Issue: [`docs/specs/ISSUE-render-core-v2.md`](ISSUE-render-core-v2.md)  
Progress Tracker: [`docs/specs/render-core-v2-progress.md`](render-core-v2-progress.md)

---

## 1. Architectural Invariants & "Test of the Noun"

All existing architectural contracts remain binding:
- **Lua-only configuration**: no TOML dashboard config paths.
- **Strict `Container -> Canvas -> Node` ownership**: every Container owns one Canvas receiving local inner dimensions only (`0..w, 0..h`); every render resource (`Surface`, `Field`, `Points`, `Kernel`, `Mesh`, `Scene3D`, `Encoder`) belongs to its owning container/animation slot and is reclaimed on reload, disable, or package switch.
- **Display-width & interaction invariants**: terminal cell placement respects `unicode-width`; CLI flags, focus, capture, `egotop.processes`, `egotop.line_editor`, `egotop.fuzzy`, and page stacks remain unchanged.
- **Breaking compatibility by design**: after M7 migrates all packages and bundled scripts, M8 removes all legacy scene primitives with zero compatibility aliases or shims.
- **CPU-only**: no GPU APIs, Sixel, or Kitty graphics protocol in v2; `Encoder` isolates cell encoding behind a trait/interface ready for future pixel backends.
- **Test of the Noun**: no public Rust API symbol, option name, or native struct may carry a scene noun (`rain`, `wind`, `wave`, `hill`, `moon`, `star`, `petal`, `tree`, `fluid`, `fire`, `cloud`, `car`, `snow`, `lightning`). Every scene concept lives strictly in Lua.

---

## 2. M0 Complete Legacy Inventory

Audited across `src/lua/`, `src/animation/`, `lua/`, `docs/api/`, `docs/lua-api/`, `tests/`, and `../egotop-official-packages/packages/{cyber-rain,focus,sakura}/`.

### 2.1 Canvas Primitives (`LuaCanvasHandle` in `src/lua/canvas.rs` + `src/animation/surface.rs`)

| Primitive / Method | Status in v2 | Current Callers Observed | Replacement in Render Core v2 |
| --- | --- | --- | --- |
| `canvas:set_cell_aspect(aspect)` | **Keep / Move** | `canvas.rs`, tests | Moved to `Encoder` (`aspect` option, default `0.5`) & `Canvas` metadata |
| `canvas:uv(u, v)` | **Keep / Replace** | `canvas.rs`, `tests/` | `math` helpers + surface coordinates |
| `canvas:line_uv`, `rect_uv`, `circle_uv`, `poly_uv`, `tri_uv` | **Remove (M8)** | `lua/effects/christmas_tree.lua`, `tests/` | `Surface` 2D anti-aliased rasterizer (`line`, `rect`, `circle`, `polygon`, `bezier`) + `Encoder` |
| `canvas:dot_uv`, `braille_dot` | **Replace** | `christmas_tree.lua`, `sakura_landscape.lua`, `tests/` | `Surface` + `Encoder(mode="braille")` or `Cells:put` |
| `canvas:shade` | **Remove (M8)** | `tests/` | `Encoder(mode="luma", ramp=...)` or `Cells:glyph_for_density` |
| `canvas:sample(fn, t?)` | **Remove (M8)** | `tests/` | `Kernel.compile(fn)` + `surface:run(kernel, uniforms)` |
| `canvas:clear`, `put`, `put_z`, `text`, `ascii`, `cell`, `fill` | **Evolve / Keep** | Panels, `cyber-rain`, `focus`, `sakura`, `lua/effects/*`, `lua/animations/*` | Panel `cells` / `Canvas` cell-layer methods (`clear`, `put`, `text`, `ascii`, `fill`, unified `cells:put`) |
| `canvas:blend`, `clamp`, `lerp`, `hsv_to_rgb`, `rgb_scale`, `noise` | **Move to `egotop.math` (M8 cleanup)** | `lua/effects/*`, `focus_intro.lua`, `cyber_rain_intro.lua`, `sakura_landscape.lua` | Unified under `egotop.math` / `egotop.color` (sRGB/linear/OKLab/OKLCH/HSV + deterministic noise) |
| `canvas:set_light` / `LightModel` | **Remove (M8)** | `sakura_landscape.lua`, `sakura_intro.lua`, `tests/` | `Scene3D:light` / uniforms in `Kernel` |
| `canvas:set_field`, `sample_field` / `VectorField` | **Remove (M8)** | `sakura_landscape.lua`, `tests/` | General `Field` (2D/3D) + `Kernel` noise/curl/sampling |
| `canvas:gradient_fill` | **Remove (M8)** | `sakura_landscape.lua`, `sakura_intro.lua`, `focus_backdrop.lua`, `focus_intro.lua`, `tests/` | `Kernel` (`mix` in OKLab) or `Surface` gradient kernel fill |
| `canvas:radial_field` | **Remove (M8)** | `cyber_rain_scene.lua`, `sakura_landscape.lua`, `sakura_intro.lua`, `tests/` | `Kernel` (`exp(-length(...) )`) + bloom |
| `canvas:scatter_points` | **Remove (M8)** | `sakura_landscape.lua`, `sakura_intro.lua`, `focus_backdrop.lua`, `tests/` | `Points` + RNG + `Kernel` / `Cells` |
| `canvas:heightfield` | **Remove (M8)** | `sakura_landscape.lua`, `tests/` | `Kernel` (`fbm` / analytical SDF) or `Mesh` terrain |
| `canvas:tapered_segment` | **Remove (M8)** | `sakura_landscape.lua`, `tests/` | `Surface:path_stroke` with variable width + `Cells` |
| `canvas:shaded_ellipsoid` | **Remove (M8)** | `sakura_landscape.lua`, `sakura_intro.lua`, `tests/` | `Kernel` (SDF sphere/ellipsoid lighting) or `Mesh.sphere` in `Scene3D` |
| `canvas:wave_band` | **Remove (M8)** | `sakura_landscape.lua`, `tests/` | `Kernel` + `Surface:composite` / `Points` |
| `canvas:particle_field` | **Remove (M8)** | `sakura_landscape.lua`, `sakura_intro.lua`, `tests/` | `Points` + `Field` + `Surface:points` |
| `canvas:plot`, `canvas:bar`, `canvas:box` | **Keep (Widget/UI Helpers)** | `cyber-rain`, `focus`, `sakura`, `tests/` | Panel telemetry/UI helpers (passes "Test of the Noun": generic widget primitives; or pure-cell helpers on UI Canvas) |
| `canvas:region`, `canvas:text_region` | **Keep** | All interactive panels (`processes`, `process_details`) | Unchanged (`src/lua/effects.rs` hit-testing) |

### 2.2 Legacy Native Animation Effects (`src/animation/` & `src/ui/components.rs`)

| Native Component | Status in v2 | Current Callers | Plan |
| --- | --- | --- | --- |
| `MatrixEffect` (`src/animation/matrix.rs`) | **Remove (M8)** | `backgrounds.rs`, `components.rs`, legacy `EffectKind` | Replaced by `lua/effects/matrix.lua` (stdlib Lua script) |
| `WaterEffect` (`src/animation/water.rs`) | **Remove (M8)** | `backgrounds.rs`, `mod.rs` | Replaced by `lua/effects/water.lua` |
| `ParticlesEffect` (`src/animation/particles.rs`) | **Remove (M8)** | `backgrounds.rs`, `components.rs`, `mod.rs` | Replaced by `lua/effects/particles.lua` |
| `ScanlinesEffect` (`src/animation/scanlines.rs`) | **Remove (M8)** | `backgrounds.rs`, `mod.rs` | Replaced by `lua/effects/scanlines.lua` |
| `LightModel`, `VectorField`, `render_*` in `src/animation/surface.rs` | **Remove (M8)** | `src/lua/canvas.rs`, `src/animation/mod.rs`, `tests/sakura_landscape.rs` | Replaced cleanly by `src/render/` |
| `SpinnerState`, `TypewriterState`, `FramesState` (`src/ui/components.rs`) | **Keep** | Built-in `egotop.animation` UI nodes (`lua/egotop.lua` footer/spinner) | UI node types passing Noun Test |
| **Animation Core v1-rc check** | **Not present in repo** | Audited `src/` — only `terminal/input.rs` `frame_budget` (FPS timer) exists | Build Render Core v2 budget & determinism cleanly from M1 |

---

## 3. M0 Empirical Baseline & Viability Prototypes

Measured on **AMD Ryzen 7 8700F 8-Core Processor** (`16` threads), compiled with `cargo test --release --test render_v2_bench -- --ignored --nocapture`.

### 3.1 Baseline: Current `cyber-rain` (`egotop-official-packages` commit `20cdff4`)

| Resolution | Background (`cyber_rain_city`) mean (min / p95) | Dashboard (`draw_frame_with_lua`) mean | Intro (`cyber_rain_intro`) mean | Buffer Diff (mean / cold) |
| --- | --- | --- | --- | --- |
| `80x24` | `0.908 ms` (`0.875 / 1.119`) | `0.381 ms` | `0.625 ms` | `5,192 B` / `27,024 B` |
| `190x50` | `2.736 ms` (`2.611 / 3.180`) | `1.145 ms` | `1.652 ms` | `15,310 B` / `87,084 B` |
| `300x80` | `5.963 ms` (`5.806 / 6.420`) | `2.560 ms` | `3.205 ms` | `26,939 B` / `179,196 B` |

*(Baseline note: current `cyber-rain` uses sparse cell fills only — zero bloom, blur, SDF raymarching, fluids, 20k+ particles, or 3D shading — and already consumes `5.963 ms` on `300x80` for background alone.)*

### 3.2 Viability Prototypes (P1 vs P2 vs P3)

Test shader: linear sky gradient + radial `exp(-length(uv - center)*6)` glow + dual sinusoidal modulation over Braille subpixel grid (`2x4` per cell).

| Terminal Size | Subpixel Grid | **P1: Lua Callback / Pixel** | **P2: Compiled Kernel (1T)** | **P2: Compiled Kernel (16T)** | Speedup (16T vs P1) | **P3: Hybrid (Lua Uniforms + 16T Kernel + Half-Block)** |
| --- | --- | --- | --- | --- | --- | --- |
| `80x24` | `160x96` (`15,360 px`) | `5.23 ms` (~`830k` Lua instr) | `0.577 ms` | `0.195 ms` | **26.9x** | `0.186 ms` (~`71,616 B` cold) |
| `190x50` | `380x200` (`76,000 px`) | **`25.43 ms`** (**`4,104k`** Lua instr) | `2.837 ms` | **`0.456 ms`** | **55.7x** | **`0.334 ms`** (~`293,703 B` cold) |
| `300x80` | `600x320` (`192,000 px`) | **`69.31 ms`** (**`10,368k`** Lua instr) | `6.989 ms` | **`0.890 ms`** | **77.8x** | **`0.596 ms`** (~`625,445 B` cold) |

### 3.3 M0 Decision & Proof
- **Decision**: Per-pixel Lua execution (P1) fails **both** the 60 fps (`16.67 ms`) budget (`25.43 ms` at `190x50`, `69.31 ms` at `300x80`) **and** Egotop's Lua VM instruction guard (`2,000,000` load / `5,000,000` render).
- **Architecture Selected**: **Compiled Expression Kernel IR + Parallel Chunked Rust Execution + Linear RGBA Surface + Multi-mode Cell Encoder + Direct Cell Layer (P2/P3)**.
- **Bandwidth insight**: Uncompressed cold half-block frames emit `~293 KB` at `190x50` and `~625 KB` at `300x80`; therefore **temporal cell hysteresis & ratatui incremental frame diffing** are first-class features of `Encoder`.

---

## 4. Candidate Dependencies & Justification

1. **`libm` (runtime dependency)**: Pure Rust software `libm` (`sinf`, `cosf`, `tanf`, `atan2f`, `expf`, `logf`, `powf`, `sqrtf`, `floorf`, `ceilf`, etc.) eliminating platform libc libm divergence so identical seed + time + size produces **bit-identical** pixel and terminal cell buffers on both Linux and macOS across all thread counts.
2. **`rayon` (runtime dependency)**: Data-parallel `par_chunks_mut` / indexed parallel iterators for `Surface:run`, `Field:run`, `Points:update`, `Scene3D` tiling/shading, and `Encoder` cell fitting. Deterministic because each chunk writes disjoint output slices indexed strictly by `(y, x)` or particle index, and `Field:reduce` uses fixed binary tree reduction.
3. **`png` (dev-dependency only, NOT compiled into release binary)**: Used exclusively by the dev visual inspection / golden rendering tool to export PNGs alongside PPM/ANSI dumps (`ppm` needs zero dependencies).

---

## 5. Normative Render Core v2 API Specification

### 5.1 Manifest & Versioning
- `manifest.toml` `[egotop]` adds optional `api = 2` (and `min_version`).
- Global read-only integer in Lua: `egotop.api_version` (set to `2`).
- **API Gate (ASSUMPTION)**: When `[egotop].api` is declared and `!= 2` (e.g., `api = 1` once M8 completes, or `api > 2`), package loading fails with an explicit structured error showing required API vs engine `api = 2`. During M1–M7 transition, packages omitting `api` continue loading cleanly; once M8 ships, legacy v1 packages or `api != 2` are cleanly gated according to Section 8 rules.

### 5.2 `egotop.math` & `egotop.color` (M1)
- **Vector & matrix userdata (`Vec2`, `Vec3`, `Vec4`, `Mat3`, `Mat4`, `Quat`)**:
  - Constructors: `M.vec2(x?, y?)`, `M.vec3(x?, y?, z?)`, `M.vec4(x?, y?, z?, w?)`, `M.mat3(...)`, `M.mat4(...)`, `M.quat(x?, y?, z?, w?)`.
  - Operators: `+`, `-`, `*` (scalar or componentwise or `mat*vec`/`mat*mat`/`quat*quat`/`quat*vec3`), `/`, unary `-`, `==`, `tostring`.
  - Methods/functions: `dot`, `cross`, `length`, `length_sq`, `normalize`, `lerp`, `mix`, `clamp`, `swizzle` (`.xy`, `.xyz`, `.rgb`, etc.), `mat4.identity()`, `translation(x,y,z)`, `scale(x,y,z)`, `rotation_x/y/z(rad)`, `rotation_axis(v3, rad)`, `perspective(fov_y, aspect, near, far)`, `ortho(l, r, b, t, near, far)`, `look_at(eye, target, up)`, `quat.from_axis_angle`, `slerp`, `to_mat4`.
- **Colors (`egotop.color` + `M.*` aliases)**:
  - Input coercion: `#RRGGBB`, `#RRGGBBAA`, `{r, g, b, a?}`, `Vec3`, `Vec4` (linear RGBA `[0..inf)` for HDR).
  - Conversions: `srgb_to_linear`, `linear_to_srgb`, `rgb_to_oklab`, `oklab_to_rgb`, `rgb_to_oklch`, `oklch_to_rgb`, `hsv_to_rgb`, `rgb_to_hsv`, `mix_oklab(c1, c2, t)`, `luminance(c)`, `contrast_ratio(c1, c2)`.
  - `egotop.color.ramp(stops)`: multi-stop `{ {t, color}, ... }` interpolated in **OKLab**; `ramp:sample(t)` returns `Vec4`.
- **Deterministic PRNG & Noise (`libm` + PCG32)**:
  - `M.rng(seed)`: `next_f32()`, `range(lo, hi)`, `int(lo, hi)`, `vec2()`, `vec3()`, `fork(salt)`.
  - `M.hash(x, y?, z?, seed?)`, `M.value_noise(x, y?, z?)`, `M.gradient_noise(x, y?, z?)`, `M.simplex_noise(x, y?, z?)`, `M.fbm(x, y?, z?, opts?)` (`octaves <= 12`, `lacunarity`, `gain`), `M.curl2(x, y, eps?)`, `M.curl3(x, y, z, eps?)`.

### 5.3 Resource Ownership & `WorkBudget` (M1)
- Every render allocation registers against the owning container/slot `ResourceTracker` (`MAX_NATIVE_BYTES_PER_CONTAINER = 64 MiB`). Exceeding the cap raises a Lua error safely and frees resources cleanly on reload/stop/switch.
- Hard structural caps (`MAX_SURFACE_DIM = 2048`, `MAX_SURFACE_PIXELS = 2_097_152`, `MAX_AUX_CHANNELS = 4`, `MAX_FIELD_2D_CELLS = 1_048_576`, `MAX_FIELD_3D_CELLS = 2_097_152`, `MAX_POINTS = 100_000`, `MAX_KERNEL_NODES = 4096`, `MAX_LOOP_ITERS = 128`, `MAX_VERTICES = 200_000`, `MAX_TRIANGLES = 200_000`, `MAX_LIGHTS = 16`, `MAX_BLUR_RADIUS = 32`).
- Per-frame `WorkBudget`: every native dispatch charges `WorkUnits` (`pixels * kernel_ops`, `field_cells * ops`, `points * ops`, `triangles * shaded_px`). If frame budget (`MAX_FRAME_WORK_UNITS`, scaled by `quality`) overflows, engine degrades scale and/or skips overflow pass cleanly with structured diagnostic — never hangs or panics.
- Photosensitive guard: tracks resolved frame luminance transitions and enforces `<= 3` rapid high-delta flashes per trailing `1.0s` window; `reduce_motion = true` attenuates flashes, high-frequency flicker, and camera shake.

### 5.4 `Surface` (M2)
- Constructor: `egotop.surface(opts?)` inside animation/panel scope:
  - `width`, `height` (derived from owning `canvas` * encoder subcell multiplier * `scale` `0.25..=2.0`, OR explicit `{ w, h }` clamped cleanly).
  - `channels`: optional list from `{ "depth", "normal", "emissive", "id", "custom0".."custom3" }` (`MAX_AUX_CHANNELS = 4` custom channels).
  - `scale`: `0.25..=2.0` (dynamically adjusted by `quality = "auto"` with hysteresis).
- Operations:
  - `surf:size() -> w, h`, `surf:clear(rgba?)`, `surf:resize(w, h)`, `surf:resize_for(canvas, mode?, scale?)`, `surf:swap(other)` / `surf:ping_pong()`
  - `surf:sample_bilinear(u, v) -> Vec4`
  - `surf:composite(src, { blend = "normal"|"add"|"screen"|"multiply"|"max"|"alpha", opacity = 1.0, x?, y?, w?, h? })`
  - 2D AA Rasterizer (M2): `:point(x, y, col, radius?, opts?)`, `:line(x0, y0, x1, y1, col, width?, opts?)`, `:polyline(pts, col, widths_or_w?, opts?)`, `:polygon(pts, col, opts?)`, `:bezier(p0, p1, p2, [p3], col, width_opts?)`, `:circle(cx, cy, r, col, opts?)`, `:rect(x, y, w, h, col, opts?)`, `:push_clip(x, y, w, h)` / `:pop_clip()`
  - Commit to terminal buffer: `encoder:encode(surf, canvas, opts?)` or `surf:present(canvas, opts?)`!

### 5.5 `Cells` Layer (M2)
- `egotop.cells()` / `canvas:cells()` (owned z-buffered cell surface composable before/after `Surface` encoding):
  - `cells:put({ x, y, glyph, fg?, bg?, z?, alpha?, blend?, punch_surface? })` (`x, y` float rounded/anchored cleanly; `punch_surface = true` suppresses pixel glyphs behind crisp vector glyph!).
  - `cells:line({ x0, y0, x1, y1, z?, fg?, bg?, blend?, glyph_mode? })`
  - `cells:splat(x, y, radius, ramp, fg, opts?)`
  - `egotop.glyph.for_angle(theta, set?)` (maps orientation to `─`, `│`, `╱`, `╲`, `_`, `/`, `\`, `|`, `-`, curved box/braille/line variants).
  - `egotop.glyph.for_density(val, ramp?)`.

### 5.6 `Encoder` & Color Pipeline (M2)
- Modes: `"half_block"`, `"quadrant"`, `"braille"`, `"sextant"`, `"octant"`, `"luma"`, `"optimal_glyph"`, `"edge_glyph"`, `"hybrid"`.
- Pipeline: Linear RGBA -> Exposure / Tone map -> OKLab/sRGB quantization (`Truecolor` / `256` / `16` via `COLORTERM`/`TERM`) -> optional `Bayer` / `BlueNoise` dithering -> optional Sobel gradient edge glyphing -> optimal atlas MSE fit -> temporal `hysteresis` comparison against previous cell buffer -> `CanvasBuffer`.
- Metrics reported via `canvas:metrics()`: `ms_cpu`, `work_units`, `scale`, `quality`, `bytes_cold`, `bytes_diff`, `cells_changed`.

### 5.7 `Kernel` Compiler & VM (`egotop.kernel`) (M3)
- Graph builder `K.compile(function(p) ... end, opts?)`:
  - Traces overloaded `KExpr` DAG (`Scalar | Vec2 | Vec3 | Vec4 | Mat3 | Mat4 | FieldRef | SurfaceRef`).
  - Checks type rules strictly at compile time (clear message: `fn: expected <Type>, got <Type>`).
  - Applies algebraic folding & dead-code elimination, checks node count `<= MAX_KERNEL_NODES`, loop count `<= MAX_LOOP_ITERS`, translates to flat SSA register VM evaluated per pixel/cell/particle across parallel `rayon` slices with `libm`.
  - Uniform declarations: `K.uniform(name, "float"|"vec2"|"vec3"|"vec4"|"mat3"|"mat4"|"int")` bound at call time (`surface:run(k, uniforms)`).
  - Built-ins: arithmetic, trig/math, noise (`noise`, `simplex`, `fbm`, `curl2`, `curl3`), `select(cond, a, b)`, `repeat(n, init, fn)`, SDF 2D/3D (`K.sdf2.*`, `K.sdf3.*`, smooth booleans `smin`/`smax`, domain repetition/twist), texture/field sampling (`p.surface:sample(uv)`, `p.field:sample(uv)` / `offset(dx, dy)`), raymarch & volume march (`K.raymarch`, `K.volume_march`).

### 5.8 `Field` & `Points` (M4)
- `egotop.field({ width, height, depth?, channels = 1..4, filter = "bilinear", address = "clamp" })`:
  - `:clear`, `:fill(kernel, uniforms?)`, `:run(kernel, inputs?)`, `:swap(other)`, `:splat(pos, val, radius?)`, `:reduce("sum"|"min"|"max"|"absmax")`, `:sample(u, v, w?)`.
- `egotop.points({ capacity })`:
  - SoA f32 arrays + life + optional glyph/color/custom channels.
  - `:emit(list_or_spec)`, `:count()`, `:clear()`, `:update(kernel, inputs?)`, `:step(dt, opts?)`, `:sort_by_depth(eye?)`, `surface:points(pts, opts?)`, `cells:points(pts, opts?)`.

### 5.9 3D CPU Rasterizer & Volumetrics (M5)
- `egotop.mesh`: `new(spec)`, `box`, `sphere`, `cylinder`, `cone`, `plane`, `torus`, `revolve`, `extrude`, `merge`, `transform`.
- `egotop.scene3d(opts?)`: `set_camera(perspective|ortho)`, `clear()`, `light(spec)`, `reflection_plane(spec)`, `fog(spec)`, `draw(mesh, { transform, material, kernel?, instances? })`, `render(surface)`.
  - Homogeneous near-plane clip, backface culling, depth buffer, perspective-correct barycentric interpolation, 4-tap PCF shadow maps, planar reflection second pass, voluntary fragment kernel override.
- Volumetrics: `K.raymarch` (SDF gradient normals, soft shadows, AO) and `K.volume_march` over 3D `Field` density + emission + absorption + phase function.

### 5.10 Post-Processing, Backdrop Contrast & Auto-Quality (M6)
- `Surface` post-process passes: `:blur`, `:bloom`, `:tone_map`, `:color_grade`, `:dither`, `:sobel`, `:dog`, `:vignette`, `:chromatic_aberration`, `:temporal_feedback`.
- Container `backdrop = { dim = 0.0..=1.0, blur = 0..=8, tint = "#RRGGBB" }` in `egotop.container(...)` & `egotop.container_styles(...)` applied inside `src/ui/widgets.rs` across the container interior BEFORE container Canvas content & text render, ensuring `>= 4.5:1` WCAG text contrast over bright animated scenes or lightning flashes.
- `quality = "low"|"medium"|"high"|"auto"`: hysteresis feedback loop dynamically adjusts internal Surface `scale` and raymarch/blur/solver step counts.

### 5.11 Package Migration & Legacy Removal (M7 & M8)
- `egotop.lua` defaults, `lua/effects/*`, `lua/animations/*`, and `~/projects/egotop-official-packages/packages/{cyber-rain,focus,sakura,gallery}` authored exclusively with Render Core v2 + `lua/stdlib/` recipes.
- M8 deletes all legacy high-level canvas primitives and `src/animation/{matrix,water,particles,scanlines}.rs` + `src/animation/surface.rs` scene shaders, removes stale docs/tests, runs final benchmarks (`80x24`, `190x50`, `300x80`), and publishes Before -> After migration guide + normative API docs.

---

## 6. Explicit M0 ASSUMPTIONs
1. **Official packages location**: Located at sibling repository `/home/kimas/projects/egotop-official-packages/` (`packages/focus`, `packages/sakura`, `packages/cyber-rain`). Reusable Lua stdlib recipes live under Egotop embedded `lua/stdlib/` (resolvable automatically via `is_official_dependency_available` & `require("stdlib.<name>")`) AND mirrored/consumable cleanly by `egotop-official-packages`.
2. **Issue artifact**: Per `CONTRIBUTING.md`, the required Lua API Initiative Issue document is checked into `docs/specs/ISSUE-render-core-v2.md` in git before M1 begins (no network GitHub API write used).
3. **`[egotop].api = 2`**: Packages omitting `api` default to v1 compat during M1–M7 so existing tests stay green per milestone; in M8, engine enforces `api == 2` and rejects `api != 2` with an explicit diagnostic.
4. **Cat minimum heights (`cyber-rain v2`)**: `25%` canvas height in intro and `15%` in dashboard layout on `190x50` / `300x80`, cleanly degrading to a compact silhouette without overlaps on `80x24`.
5. **Target hardware performance baseline**: Measured locally on `AMD Ryzen 7 8700F 8-Core Processor` (`16` threads, Linux). Scene FPS acceptance targets (`>= 30 fps` scenes 2/3/7 `high` `190x50`; `>= 30 fps` scene 4 `medium` `128x128`; `>= 24 fps` scene 6 `medium`) will be benchmarked with `--release`.
