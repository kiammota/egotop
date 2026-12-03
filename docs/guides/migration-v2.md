# Migration Guide: Legacy Canvas v1 → Render Core v2

[← Creating Animations](creating-animations.md) · [Render Core v2 Reference](../api/render-core.md) · [Documentation Hub](../README.md)

Render Core v2 (`egotop.api_version == 2`) replaces high-level, scene-noun native canvas methods and hardcoded Rust background effects with composable, low-level primitives in Lua. During the M7 transition period both APIs coexist; in M8 all legacy v1 scene primitives and `src/animation/` legacy effects are removed with zero compatibility shims.

## Canvas & Effect Primitive Mapping (Before → After)

| Legacy v1 API (Removed in M8) | Render Core v2 Replacement | Notes |
| --- | --- | --- |
| `canvas:gradient_fill(opts)` | `surface:gradient({ kind = "linear", stops = ... })` or `K.compile` with `K.mix` | Interpolates in perceptual OKLab. |
| `canvas:radial_field(opts)` | `K.compile` (`K.exp(-K.length(p.uv - c) * k)`) + `surface:bloom(...)` | Runs in parallel on `Surface`. |
| `canvas:scatter_points(opts)` | `egotop.points({ capacity })` + `pts:emit(...)` + `M.rng(seed)` | Deterministic `Pcg32` seeding. |
| `canvas:heightfield(opts)` | `K.compile` (`K.fbm(...)`) or `egotop.mesh` terrain in `Scene3D` | Multi-layer silhouettes via `Kernel`. |
| `canvas:tapered_segment(opts)` | `surface:bezier(p0, p1, p2, col, { w0 = ..., w1 = ... })` + `cells:put({ punch_surface = true })` | Anti-aliased tapered paths + crisp glyphs. |
| `canvas:shaded_ellipsoid(opts)` | `K.sdf3.sphere` + `K.raymarch` or `egotop.mesh.sphere` in `egotop.scene3d` | True 3D lighting, shadows, and AO. |
| `canvas:wave_band(opts)` | `K.compile` (`K.sin` / `K.fbm`) + `surface:composite` or `Scene3D:reflection_plane` | Supports planar Fresnel reflections. |
| `canvas:particle_field(opts)` | `egotop.points` + `egotop.field` (wind) + `surface:points(pts, { shape = "streak" })` | Scales to 50,000+ particles. |
| `canvas:set_field` / `sample_field` | `egotop.field({ width, height, channels })` + `field:run(kernel)` | Supports 2D/3D PDEs (advection, Jacobi). |
| `canvas:set_light(opts)` | `scene:light({ kind, pos, dir, color, intensity })` or `Kernel` uniforms | Point, directional, and spot lights. |
| `canvas:sample(fn, t)` | `K.compile(function(p) ... end)` + `surface:run(kernel, uniforms)` | Compiled SSA VM; avoids Lua instruction limits. |
| `canvas:shade(x, y, lum)` | `Encoder({ mode = "luma", luma_ramp = ... })` or `egotop.glyph.for_density(v)` | Configurable ramps + dithering. |
| `canvas:line_uv` / `rect_uv` / `circle_uv` / `poly_uv` / `tri_uv` / `dot_uv` | `surface:line`, `rect`, `circle`, `polygon`, `polyline`, `point`, `bezier` + `Encoder` | Anti-aliased rasterizer on `Surface`. |
| `canvas:blend`, `clamp`, `lerp`, `hsv_to_rgb`, `rgb_scale`, `noise` | `egotop.color.*` and `egotop.math.*` | Unified deterministic `libm` math & OKLab colors. |
| `MatrixEffect`, `WaterEffect`, `ParticlesEffect`, `ScanlinesEffect` (`src/animation/`) | Pure-Lua `effects/*.lua` modules built on `Surface`, `Kernel`, `Points`, and `Cells` | Configured via `egotop.background({ effect = ... })`. |

## Package Manifest Update

Declare Render Core v2 compatibility in `manifest.toml`:

```toml
[egotop]
min_version = "0.1.0"
api = 2
```

## Container Legibility Over Rich Scenes

When placing text or telemetry panels over bright Render Core v2 backgrounds, configure `backdrop` on the container (or via `egotop.container_styles`):

```lua
backdrop = { dim = 0.45, blur = 2, tint = "#0c1018" }
```

Egotop applies the backdrop to underlying cells before rendering container Canvas content and text, maintaining WCAG `>= 4.5:1` text contrast even during animated flashes.
