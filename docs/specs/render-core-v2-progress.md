# Render Core v2 — Implementation Progress Tracker

**Current Active Milestone**: `M6 (Post-Process, Container Backdrop blur/dim/tint, Auto-Quality & Photosensitive Guard)`  
**Last Green Milestone**: `M5 (Completed)`

---

## Completed Milestones

### M0 — Viability, Inventory, Baseline, Spec & Issue (DONE)
- Inventoried all legacy canvas primitives (`src/lua/canvas.rs`), scene helpers (`src/animation/surface.rs`), legacy native background effects (`MatrixEffect`, `WaterEffect`, `ParticlesEffect`, `ScanlinesEffect` in `src/animation/`), Lua callers (`lua/*`), docs (`docs/api/*`, `docs/lua-api/*`), and external official packages (`../egotop-official-packages/packages/{cyber-rain,focus,sakura}/`).
- Confirmed Animation Core v1-rc (light buffer, native work budget, auto-quality, determinism) was **not** previously applied in `src/` (only `terminal/input.rs` FPS interval timer exists).
- Fixed test path resolution in 6 integration test files that pointed to `packages/{focus,sakura}` moved to `../egotop-official-packages/packages/`.
- Built `tests/render_v2_bench.rs` and recorded `--release` baselines & viability prototypes on Ryzen 7 8700F (16 threads).
- Authored normative spec [`docs/specs/render-core-v2.md`](render-core-v2.md) and governing Issue [`docs/specs/ISSUE-render-core-v2.md`](ISSUE-render-core-v2.md).

### M1 — Base Math, OKLab Colors, Deterministic RNG/Noise, Budgets & API Gate (DONE)
- Added `libm = "0.2"` (offline-resolved `v0.2.16`) for deterministic software floating point math across Linux/macOS.
- Created [`src/render/`](../../src/render/mod.rs):
  - `math.rs`: `Vec2`, `Vec3`, `Vec4`, `Mat3`, `Mat4` (perspective, ortho, look_at, rotation/translation/scale), `Quat` (slerp, axis-angle, `to_mat4`), deterministic scalar trig/exp/log/pow/smoothstep via `libm`.
  - `color.rs`: `Rgba` linear floats, `Oklab`, `Oklch`, HSV/sRGB conversions, luminance, WCAG contrast ratio, and multi-stop OKLab `ColorRamp`.
  - `noise.rs`: seeded `Pcg32` (`next_f32`, `range`, `int`, `fork`), integer hash, 3D value noise, gradient noise, 2D/3D simplex noise, bounded fBm (`<= 12` octaves), divergence-free `curl2`/`curl3`.
  - `budget.rs`: `RenderCaps`, container-scoped `ResourceTracker` with RAII `TrackedAllocation` (`64 MiB` cap), per-frame `WorkBudget`, `AutoQualityController`, and `PhotosensitiveGuard` (`<= 3` flashes/sec, `reduce_motion`).
- Created [`src/lua/render_api.rs`](../../src/lua/render_api.rs) exposing `egotop.api_version = 2`, `egotop.math`, and `egotop.color` across both config and isolated canvas VMs, with per-container `ResourceTracker` binding in `LuaCanvasInstance` and `LuaAnimationRuntime`.
- Added `[egotop].api` version check to `PackageManifest` (`src/packages/manifest.rs`).
- Verified green: `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace` (58 unit + all integration suites + 3 M1 tests).

### M2 — `Surface`, 2D Raster, `Cells` Layer, `Encoder` & Dev Dump Utility (DONE)
- Added `rayon = "1.11"` (`v1.12.0` offline) and dev-only `png = "0.17"` (`v0.17.16` offline) in `Cargo.toml`.
- Created [`src/render/surface.rs`](../../src/render/surface.rs): linear RGBA `Surface` with optional aux channels (`depth`, `normal`, `emissive`, `id`, `custom0..custom3`), lazy ping-pong buffer (`swap_ping_pong`), `clip_stack` clipping, bilinear sampling, parallel `composite` (`alpha`, `normal`, `add`, `screen`, `multiply`, `max`, `overwrite`), and 2D AA rasterizer (`draw_point`, `draw_tapered_segment`, `draw_line`, `draw_polyline`, quadratic/cubic tapered `draw_bezier`, 4x4 SSAA `draw_polygon_fill`, `draw_circle`, `draw_rect`, and parallel OKLab `fill_gradient`).
- Created [`src/render/cells.rs`](../../src/render/cells.rs): z-buffered `CellLayer` (`put` with `punch_surface`, aspect-adjusted DDA `line`, density `splat`, `glyph_for_angle`, `glyph_for_density`).
- Created [`src/render/encoder.rs`](../../src/render/encoder.rs): `PixelEncoder` + stateful `Encoder` supporting `half_block`, `quadrant`, `braille`, `sextant` (`U+1FB00..U+1FB3B`), gated `octant`, `luma`, `optimal_glyph` (4x4 closed-form least-squares bitmap atlas solver), `edge_glyph` (Sobel 3x3 contour tangent), and `hybrid`, plus OKLab xterm-256 / ANSI-16 quantization, Bayer 4x4 & interleaved gradient blue-noise dithering, temporal `hysteresis`, and cold/diff ANSI wire-byte telemetry.
- Created [`src/render/dump.rs`](../../src/render/dump.rs) and [`src/lua/render_surface.rs`](../../src/lua/render_surface.rs): headless P6 PPM, replayable ANSI, and software glyph RGB8 rasterizer (used with dev `png` in [`tests/render_v2_m2.rs`](../../tests/render_v2_m2.rs)), plus Lua `egotop.surface`, `egotop.cells`, `egotop.encoder`, `egotop.glyph`, `canvas:cells()`, `canvas:present()`, `canvas:metrics()`, and per-frame `WorkBudget` sync in `effects.rs` & `animation_runtime.rs`.
- Verified green: `cargo fmt --all -- --check`, `cargo check --workspace --offline`, `cargo clippy --workspace --all-targets --all-features --offline -- -D warnings`, and `cargo test --workspace --offline` (67 unit tests + all integration suites incl. 3 M2 tests -> 0 failed).

### M3 — Compiled Expression `Kernel` Compiler & Parallel Register VM (DONE)
- Created [`src/render/kernel.rs`](../../src/render/kernel.rs): symbolic typed SSA DAG compiler (`ValType::{Scalar, Vec2, Vec3, Vec4, Mat3, Mat4}`), strict compile-time type diagnostics, algebraic constant folding + identity pruning, reachability dead-code elimination, structural loop invariant hoisting (`prelude` constants/uniforms executed once per rayon worker), bounded loop bytecode (`<= MAX_LOOP_ITERS = 128`, max nesting 4), node cap (`<= MAX_KERNEL_NODES = 4096`), multi-output surfaces (`color`, `depth`, `normal`, `emissive`, `id`, `custom0`), `SurfaceSnapshot` read-only sampling (`:sample`, `:offset`), and `libm` + `rayon` parallel VM evaluation.
- Created [`src/lua/render_kernel.rs`](../../src/lua/render_kernel.rs): `egotop.kernel` / `egotop.K` expression DSL (`K.compile`, `K.uniform`, `K.vec2/3/4`, overloaded operators + left-hand scalar coercions, `.xy`/`.rgb` swizzles, `K.sin..K.smoothstep`, `K.noise/simplex/fbm/curl2/curl3`, `K.select`, `K.loop`/`K.fold`/`K["repeat"]`, `K.sdf2.*`, `K.sdf3.*`) plus `surface:run(kernel, uniforms?)`.
- **M3 `--release` Throughput Measurement** (`380x200` = `190x50` Braille, Ryzen 7 8700F): compiled `Kernel` VM `mean = 2.141 ms` (`467 fps`, vs M0 P1 per-pixel Lua `25.43 ms` -> **11.9x** speedup, well inside 60 fps budget).
- **Lua keyword adaptation**: Because `repeat` is a reserved keyword in Lua (`repeat ... until`), the bounded loop primitive is exposed cleanly as `K.loop` / `K.fold` (with bracket alias `K["repeat"]`) and SDF domain repetition as `K.sdf2.op_repeat` / `K.sdf3.op_repeat`.

### M4 — 2D/3D `Field` Grids & High-Throughput SoA `Points` (DONE)
- Created [`src/render/field.rs`](../../src/render/field.rs): 2D & 3D `1..=4` channel `Field` grids with `Nearest | Bilinear | Trilinear` filtering, `Clamp | Wrap | Mirror` addressing, Gaussian `splat`, deterministic row-order parallel `reduce` (`sum`, `min`, `max`, `absmax`), double-buffer `swap`, `FieldSnapshot` immutable views, and container-scoped `ResourceTracker` memory checks (`max_field_2d_cells = 1_048_576`, `max_field_3d_cells = 2_097_152`).
- Extended [`src/render/kernel.rs`](../../src/render/kernel.rs): added `p.field(name):sample(pos)` & `:offset(dx, dy, dz?)` bindings, multi-type outputs (`Scalar..Vec4`), and `CompiledKernel::run_on_field` parallel PDE dispatch across 2D/3D voxels.
- Created [`src/render/points.rs`](../../src/render/points.rs): Struct-of-Arrays `Points` particle system (`capacity <= MAX_POINTS = 100_000`), native deterministic seeded emitter, parallel Euler `step` with wind `Field` sampling + SDF surface collision bounce/kill + impact capture (`last_impacts`, `emit_from_impacts`), parallel `Kernel` `update_with_kernel`, deterministic `sort_by_depth`, strip-parallel AA `Dot | Disc | Streak | Line` rendering onto `Surface`, and `CellLayer` overlay rendering.
- Created [`src/lua/render_sim.rs`](../../src/lua/render_sim.rs) & [`tests/render_v2_m4.rs`](../../tests/render_v2_m4.rs): Lua bindings `egotop.field`, `egotop.points`, `surface:points`, `cells:points`, plus **Gallery Scene 4 (2D Eulerian Fluid)** and **Gallery Scene 5 (25k Streak Particles + Wind + SDF Impacts)** prototypes.
- **M4 `--release` Benchmarks** (Ryzen 7 8700F, 16T):
  - **128x128 2D Eulerian Fluid** (12 Jacobi iterations + advect/div/project + `380x200` shade): `mean = 6.117 ms` (**163.5 fps**, target `>= 30 fps`).
  - **50,000 SoA Streak Particles** (curl wind field step + strip-parallel AA streak render on `380x200`): `mean = 4.148 ms` (**241.1 fps**).

### M5 — CPU 3D Rasterizer, Volumetrics & Gallery Scenes 2, 3, 6 (DONE)
- Created [`src/render/mesh.rs`](../../src/render/mesh.rs): `Vertex` & `Mesh` with primitive builders (`from_raw`, `box_mesh`, `sphere`, `cylinder`, `cone`, `plane`, `torus`, `revolve`, ear-clipped `extrude`), `transform`, `merge`, smooth `compute_normals`, pre-allocation `[SECURITY]` vertex/triangle quotas (`max_vertices = 100_000`, `max_triangles = 200_000`), and `ResourceTracker` accounting.
- Created [`src/render/scene3d.rs`](../../src/render/scene3d.rs): `Scene3D`, `Camera3D` (perspective/ortho + `look_at`), homogeneous near-plane clipping (`z + w >= 0`), `Light3D` (`Directional` with 256–1024 4-tap PCF shadow map, `Point`, `Spot`, max 16 lights cap), `ReflectionPlane` Fresnel mirror pass, `FogSpec`, instanced batches, custom fragment `CompiledKernel` override, and 16px strip-binned `rayon` rasterizer with per-subsample 4x MSAA depth/color resolve.
- Created [`src/render/volume.rs`](../../src/render/volume.rs) & extended [`src/render/kernel.rs`](../../src/render/kernel.rs) / [`src/lua/render_kernel.rs`](../../src/lua/render_kernel.rs): `raymarch_sdf` / `K.raymarch` (sphere trace + central-tetrahedron normals + soft shadows + 4-tap AO with isolated subkernel `KernelVmScratch` & uniform/field slot inheritance, nesting depth capped at 1) and `volume_march_3d` / `K.volume_march` (Beer-Lambert absorption + Henyey-Greenstein anisotropic scattering + light self-shadowing + powder term over 3D `FieldSnapshot`).
- Created [`src/lua/render_3d.rs`](../../src/lua/render_3d.rs) & [`tests/render_v2_m5.rs`](../../tests/render_v2_m5.rs): Lua bindings `egotop.mesh` (with copy-on-write `Arc<Mesh>`) and `egotop.scene3d`, security & determinism checks, PNG/PPM renders, and **Gallery Scenes 2 (lit wireframe cube + 4x MSAA), 3 (extruded car + torus wheels + PCF shadow + planar reflection), and 6 (3D volumetric cloud + raymarched SDF metaballs)**.
- **M5 `--release` Benchmarks** (Ryzen 7 8700F, 16T):
  - **Scene 2 Cube (`380x100`, 4x MSAA)**: `mean = 0.990 ms` (**1009.7 fps**, target `>= 30 fps`).
  - **Scene 3 Car + PCF Shadow + Planar Reflection (`380x100`, 4x MSAA)**: `mean = 3.290 ms` (**304.0 fps**, target `>= 30 fps`).
  - **Scene 6 Volumetric Clouds + Raymarched SDF Metaballs (`240x80`)**: `mean = 3.551 ms` (**281.6 fps**, target `>= 24 fps`).
- **M5 API Gap Resolved**: `LightKind::Directional.dir` follows the GLSL to-light vector convention (`light_pos = target + dir * 14`); added clear documentation note for M8 API docs. Also resolved shared-triangle diagonal cracks via per-subsample 4x MSAA depth/color resolve + `1e-5` edge tolerance.

---

## Upcoming Milestones
- [x] **M2**: `Surface` (linear RGBA + aux channels + ping-pong + composite), Raster 2D (AA points/lines/polylines/polygons/Bézier taper + clipping), `Cells` layer, pluggable `Encoder` (half-block, quadrant, Braille, sextant, octant, luma, optimal_glyph, edge_glyph, hysteresis, OKLab 256/16 fallback), bytes/frame metrics & ANSI/PPM/PNG dev dump tool.
- [x] **M3**: `Kernel` expression compiler (SSA bytecode + type checking + constant folding + uniform binding + SDF 2D/3D + `loop`/`repeat` cap), deterministic multi-threaded execution via `rayon` over `Surface`.
- [x] **M4**: `Field` (2D/3D channels, bilinear/trilinear filter, wrap/clamp/mirror, stencil ops, deterministic reduce), `Points` SoA (50k+ particle batch update/sort/render), Gallery scenes 4 (2D fluid) & 5 (20k+ rain+wind+splashes) prototypes.
- [x] **M5**: CPU 3D rasterizer (`Mesh`, `Scene3D`, perspective/ortho camera, near-clip, depth buffer, MSAA, lights/PCF shadows/planar reflection, fragment kernels) & volumetrics (`K.raymarch` SDF + `K.volume_march` 3D Field + depth fog/beams); Gallery scenes 2 (cube), 3 (turntable car), 6 (volumetric clouds/metaballs).
- [ ] **M6**: Post-process pipeline (separable blur, bloom, ACES/Reinhard tone map, color curves/LUT, Bayer/blue-noise dither, Sobel/DoG edges, vignette, CA, temporal feedback), Container `backdrop = { dim, blur, tint }` + contrast tests (>= 4.5:1), auto-quality (`low|medium|high|auto`), photosensitive guard (`<= 3 flashes/s`, `reduce_motion`), Gallery scenes 1 (OKLab gradients/dithering across encoders) & 7 (tapered Bézier line-art with contour glyphs).
- [ ] **M7**: Pure-Lua stdlib recipes (`lua/stdlib/`), Gallery scenes 8 (windmill sunset) & 9 (`cyber-rain v2` with articulated cat + `sakura` v2 + `focus` v2), internal `lua/` migration, `api = 2` security audit + `egotop -d` diagnostics report.
- [ ] **M8**: Delete all legacy canvas primitives and `src/animation/` legacy effects (`matrix`, `water`, `particles`, `scanlines`, `surface.rs`), clean docs & tests (0 mentions of removed APIs), final Before->After migration guide, cookbooks, and release benchmark report.

---

## Measured Baseline & M0 Prototypes (`--release`, Ryzen 7 8700F 16T)

### Current `cyber-rain` Baseline (`20cdff4`, sparse cell Lua)
- `80x24`: bg `0.908 ms` (p95 `1.119 ms`), dash compose `0.381 ms`, intro `0.625 ms`, diff `5,192 B` avg (`27,024 B` cold)
- `190x50`: bg `2.736 ms` (p95 `3.180 ms`), dash compose `1.145 ms`, intro `1.652 ms`, diff `15,310 B` avg (`87,084 B` cold)
- `300x80`: bg `5.963 ms` (p95 `6.420 ms`), dash compose `2.560 ms`, intro `3.205 ms`, diff `26,939 B` avg (`179,196 B` cold)

### Viability Prototypes (2x4 Subpixel Grid)
- `80x24` (`160x96 = 15,360 px`): P1 Lua/px `5.23 ms` (`~830k` instr) | P2 Kernel 1T `0.577 ms` | P2 Kernel 16T `0.195 ms` (**26.9x**) | P3 Hybrid+HalfBlock `0.186 ms` (`71,616 B` cold)
- `190x50` (`380x200 = 76,000 px`): P1 Lua/px `25.43 ms` (`~4.10M` instr, exceeds 2M limit) | P2 Kernel 1T `2.837 ms` | P2 Kernel 16T `0.456 ms` (**55.7x**) | P3 Hybrid+HalfBlock `0.334 ms` (`293,703 B` cold)
- `300x80` (`600x320 = 192,000 px`): P1 Lua/px `69.31 ms` (`~10.37M` instr, exceeds 5M cap) | P2 Kernel 1T `6.989 ms` | P2 Kernel 16T `0.890 ms` (**77.8x**) | P3 Hybrid+HalfBlock `0.596 ms` (`625,445 B` cold)

---

## ASSUMPTIONs & Baseline Deviations
- **Official Packages Path**: Official packages reside in sibling repo `../egotop-official-packages/packages/`; fixed 6 existing test files (`focus_dashboard`, `sakura_landscape`, `package_security`, `platform_compatibility`, `process_monitoring`, `interaction_system`) to resolve `packages/` or `../egotop-official-packages/packages/`.
- **Pre-existing formatting diffs**: Several untouched files in HEAD had minor `rustfmt` diffs before M0; `cargo fmt --all` will align workspace formatting cleanly when finishing M0.
- **API Gaps**: None opened yet in M0; tracked here during M4–M7 gallery & package builds.
