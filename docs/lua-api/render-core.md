# Render Core v2 (Lua API)

[← API Index](README.md) · [Canvas & Drawing](canvas.md) · [Migration Guide (v1 → v2) →](../guides/migration-v2.md)

Render Core v2 (`egotop.api_version == 2`) provides a deterministic, multi-threaded CPU graphics and simulation pipeline driven from Lua. Instead of scene-specific native effects, Lua composes **math**, **OKLab colors**, **Surfaces**, **compiled Kernels**, **Fields**, **Points**, **3D Meshes/Scenes**, **Post-processing**, **Cells**, and pluggable **Encoders**.

For the complete normative reference of every parameter, type, default, and `RenderCaps` limit, see [`docs/api/render-core.md`](../api/render-core.md).

## Quick Example: Compiled Kernel + Bloom + Encoder

```lua
local K, M = egotop.kernel, egotop.math

local sun = K.uniform("sun", "vec2")
local sky = K.compile(function(p)
    local glow = K.exp(-K.length(p.uv - sun) * 6.0)
    local base = K.mix(K.vec3(0.04, 0.03, 0.12), K.vec3(0.85, 0.35, 0.40), p.uv.y)
    return K.vec4(base + glow * K.vec3(1.0, 0.7, 0.4), 1.0)
end)

function M.init(ctx)
    ctx.state.surf = egotop.surface({ width = 160, height = 80 })
    ctx.state.enc = egotop.encoder({ mode = "braille", dither = "bayer" })
end

function M.render(canvas, ctx)
    local surf = ctx.state.surf
    surf:resize_for(canvas, "braille")
    surf:run(sky, { sun = { 0.25, 0.35 } })
    surf:bloom({ threshold = 0.75, intensity = 0.6, radius = 4 })
    surf:tone_map({ mode = "aces", exposure = 1.0 })
    ctx.state.enc:encode(surf, canvas, { time = ctx.t })
end
```

## Namespaces Overview

| Namespace | Purpose |
| --- | --- |
| `egotop.api_version` | Integer `2` identifying Render Core v2. |
| `egotop.math` | `vec2/3/4`, `mat3/4`, `quat`, `rng(seed)` (`Pcg32`), deterministic `libm` scalar math, `value_noise`, `gradient_noise`, `simplex_noise`, `fbm`, `curl2`, `curl3`. |
| `egotop.color` | `srgb_to_linear`, `linear_to_srgb`, `rgb_to_oklab`/`oklab_to_rgb`, `rgb_to_oklch`/`oklch_to_rgb`, `hsv_to_rgb`/`rgb_to_hsv`, `mix_oklab`, `luminance`, `contrast_ratio`, `to_hex`, `ramp(stops)`. |
| `egotop.surface(opts?)` | Linear RGBA framebuffer + aux channels (`depth`, `normal`, `emissive`, `id`, `custom0..3`), 2D AA rasterizer, compositing, `run(kernel)`, and post-processing (`blur`, `bloom`, `tone_map`, `color_grade`, `dither`, `sobel`, `dog`, `vignette`, `chromatic_aberration`, `temporal_feedback`). |
| `egotop.kernel` / `egotop.K` | `K.compile(fn)` SSA DAG compiler (`K.uniform`, `K.loop`/`K.fold`, `K.sdf2.*`, `K.sdf3.*`, `K.raymarch`, `K.volume_march`). |
| `egotop.field(opts)` | 2D/3D multi-channel float grid (`run`, `fill`, `splat`, `sample`, `reduce`, `swap`). |
| `egotop.points(opts)` | SoA particle buffer (`emit`, `step`, `update`, `sort_by_depth`, `emit_from_impacts`, `surface:points`, `cells:points`). |
| `egotop.mesh` & `egotop.scene3d` | Procedural 3D meshes (`box`, `sphere`, `cylinder`, `cone`, `plane`, `torus`, `revolve`, `extrude`) and CPU 3D rasterizer (4x MSAA, PCF shadows, planar reflections, fog, instancing, fragment kernels). |
| `egotop.cells` & `egotop.glyph` | Z-buffered direct cell layer (`put` with `punch_surface`, `line`, `splat`) and `for_angle` / `for_density` glyph helpers. |
| `egotop.encoder(opts?)` | Pluggable cell encoder (`half_block`, `quadrant`, `braille`, `sextant`, `octant`, `luma`, `optimal_glyph`, `edge_glyph`, `hybrid`) with OKLab 256/16 fallback and temporal hysteresis. |
| `egotop.quality` / `set_quality` | `low | medium | high | auto` quality control (`AutoQualityController`). |
| `egotop.reduce_motion` / `set_reduce_motion` / `photosensitive_stats` | Photosensitive flash guard (`<= 3` flashes/sec) and reduced-motion toggle. |

## Container Safety & Native Budgets

- **64 MiB per-container native cap**: All `Surface`, `Field`, `Points`, `Mesh`, and `Scene3D` allocations are tracked per container via `ResourceTracker` and freed automatically on reload or stop.
- **`WorkBudget`**: Native dispatches charge `WorkUnits` against a per-frame ceiling (`24,000,000` base units scaled by quality) so runaway loops or oversized shaders degrade or abort safely.
- **Cross-platform determinism**: Pure-Rust `libm` math and deterministic parallel reductions ensure identical `(seed, time, size)` outputs on Linux and macOS.
