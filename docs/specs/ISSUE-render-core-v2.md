# Feature / API Initiative: Render Core v2 — Low-Level Rendering, Simulation, and Animation Foundation

Governing checklist required by [`CONTRIBUTING.md`](../../CONTRIBUTING.md#lua-api-contribution-policy) prior to changing Egotop's public Lua surface.

## Summary of Changes

Replace Egotop's legacy high-level scene-noun canvas methods (`wave_band`, `heightfield`, `particle_field`, `radial_field`, `scatter_points`, `shaded_ellipsoid`, `tapered_segment`, `gradient_fill`, `set_field`, `set_light`) and legacy Rust background effects (`MatrixEffect`, `WaterEffect`, `ParticlesEffect`, `ScanlinesEffect`) with **Render Core v2**, a low-level, deterministic, CPU-parallel Rust graphics and compute core (`egotop.math`, `Surface`, compiled `Kernel` expression graphs, 2D/3D `Field`, SoA `Points`, 2D anti-aliased rasterizer, `Cells` z-buffered glyph layer, CPU 3D `Mesh`/`Scene3D` rasterizer, volumetric raymarching, post-processing, pluggable `Encoder`, container `backdrop`, and native work-unit budget enforcement).

- Full specification: [`docs/specs/render-core-v2.md`](render-core-v2.md)
- Progress & benchmark tracker: [`docs/specs/render-core-v2-progress.md`](render-core-v2-progress.md)

## Why This Change Is Needed

1. **Expressiveness ceiling**: Legacy primitives hardcode scene-specific math (`heightfield`, `wave_band`, `shaded_ellipsoid`) inside Rust. Expressive scenes (2D fluid simulation, volumetric clouds, path line-art with contour-oriented glyphs, real 3D meshes with lighting and planar reflections) cannot be composed cleanly without extending Rust per visual motif.
2. **Per-pixel Lua bottleneck**: Calling Lua per subpixel cannot meet 60 fps or fit inside Egotop's sandbox instruction budget (`2,000,000` load / `5,000,000` render). Measured in M0 (`--release` on Ryzen 7 8700F, 16 threads):
   - `190x50` Braille (`380x200 = 76,000` pixels) in per-pixel Lua callback: **`25.43 ms`** and **`~4,104,000` Lua instructions** (exceeds 16.67 ms 60 fps frame window and 2M limit).
   - Same shader compiled once as a Rust expression kernel across 16 threads: **`0.456 ms`** (**55.7x speedup**, ~0 per-pixel Lua instructions).
   - `300x80` Braille (`192,000` pixels): per-pixel Lua **`69.31 ms` / `~10,368,000` Lua instructions** (guaranteed abort) vs compiled kernel **`0.890 ms`** (**77.8x speedup**).
3. **Security & determinism**: Legacy `canvas:sample` and naive Lua loops bypass fine-grained native work accounting. Render Core v2 introduces per-frame native `WorkUnits`, hard buffer/node/iteration caps, photosensitive flash governor + `reduce_motion`, container-scoped cleanup, and bit-identical cross-platform determinism (`libm`, fixed reduction ordering, no `HashMap` iteration in render paths).

## Proposed Behavior and Lua API Surface

```lua
local K, M = egotop.kernel, egotop.math

local sky = K.compile(function(p)
  local glow = K.exp(-K.length(p.uv - K.uniform("sun", "vec2")) * 6.0)
  local base = K.mix(K.vec3(0.04, 0.03, 0.12), K.vec3(0.85, 0.35, 0.40), p.uv.y)
  return K.vec4(base + glow * K.vec3(1.0, 0.7, 0.4), 1.0)
end)

surface:run(sky, { sun = { 0.2, 0.3 } })
cells:put({ x = 10.5, y = 4.2, glyph = egotop.glyph.for_angle(theta), fg = "#56D8F2", z = 1.0 })
```

Manifest compatibility is gated via `[egotop].api = 2` (and exposed via `egotop.api_version == 2`). All scene-specific behaviors (rain, wind, fire, fluids, foliage L-systems, wet reflections, lightning) move into reusable pure-Lua stdlib recipes under `lua/stdlib/` and `egotop-official-packages`.

## Affected Existing Functions, Semantics & Modules

- **Breaking changes (deferred until M8 after all packages migrate)**:
  - Removed from `LuaCanvasHandle` / `src/animation/surface.rs`: `set_light`, `set_field`, `sample_field`, `gradient_fill`, `radial_field`, `scatter_points`, `heightfield`, `tapered_segment`, `shaded_ellipsoid`, `wave_band`, `particle_field`, `sample`, `shade`.
  - Removed from `src/animation/`: `MatrixEffect`, `WaterEffect`, `ParticlesEffect`, `ScanlinesEffect`, `scene.rs` high-level helpers if superseded; `egotop.background({ effect })` resolves pure-Lua modules cleanly.
  - Preserved: strict `Container -> Canvas -> Node` ownership, CLI flags/contracts, focus/page stack/interaction architecture, `egotop.processes`, `egotop.line_editor`, `egotop.fuzzy`.
- **Rust modules involved**: `src/math/` (new or under `src/render/`), `src/render/` (Surface, Kernel IR/VM, Field, Points, Raster2D, Cells, Scene3D, Volumetric, Post, Encoder, WorkBudget), `src/lua/`, `src/ui/`, `src/terminal/`, `src/packages/{manifest,security,archive}.rs`, `src/cli/doctor.rs`, `lua/`, `docs/`.

## Alternatives Considered

1. **Pure Lua per-pixel callbacks (`canvas:sample`)**: Rejected via M0 benchmarks (`25.43 ms` & `4.1M` Lua instrs at `190x50` without noise/bloom; misses 60 fps and breaks sandbox limits).
2. **Expanding legacy high-level canvas primitives (`heightfield`, `wave_band`, etc.)**: Rejected; couples domain nouns to the Rust engine and blocks composable simulations (fluids, L-systems, custom 3D lighting, arbitrary shaders).
3. **External GPU / Kitty Graphics / Sixel backend**: Out of scope for v2 CPU-only target, while keeping the pluggable `Encoder` trait boundary ready for future pixel-protocol backends.
