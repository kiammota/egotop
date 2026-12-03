# Render Core v2 API Reference

Normative reference for Egotop's deterministic CPU graphics, shader kernel, simulation, 3D, volumetric, post-processing, and cell-encoding APIs (`src/render/`, `src/lua/render_*.rs`).

See also: [Architecture](../architecture.md) · [Containers API](containers.md) · [Rendering & Canvas](rendering.md) · [Migration Guide (v1 → v2)](../guides/migration-v2.md)

---

## 1. Versioning, Quality & Safety (`egotop.*`)

| Symbol | Signature / Type | Description |
| --- | --- | --- |
| `egotop.api_version` | `integer` (`2`) | Read-only render API version exposed in both config and isolated canvas VMs. |
| `egotop.quality()` | `-> { mode, scale, iter_scale }` | Returns current quality mode (`"low"\|"medium"\|"high"\|"auto"`), internal `scale` (`0.25..=2.0`), and iteration scale. |
| `egotop.set_quality(mode)` | `mode: "low"\|"medium"\|"high"\|"auto"` | Sets quality mode and updates the `AutoQualityController`. |
| `egotop.record_frame_ms(ms, target_ms?)` | `ms: number, target_ms?: number` | Feeds a measured frame time into the auto-quality hysteresis controller (`target_ms` defaults to `16.67`). |
| `egotop.reduce_motion()` | `-> boolean` | Returns whether reduced-motion mode is active (disables flashes, flicker, and camera shake). |
| `egotop.set_reduce_motion(enabled)` | `enabled: boolean` | Enables or disables reduced-motion mode. |
| `egotop.photosensitive_stats()` | `-> { reduce_motion, suppressed_frames, max_flashes_per_sec }` | Returns `PhotosensitiveGuard` telemetry (enforces `<= 3` rapid high-delta flashes per trailing `1.0s` window). |

### Hard Structural Caps (`RenderCaps`) & `WorkBudget`

Every native allocation registers with the owning container's `ResourceTracker` (`64 MiB` max native bytes per container) and every native dispatch charges `WorkUnits` against `WorkBudget` (`24,000,000` base units/frame, scaled by `quality`).

| Cap | Limit | Applies To |
| --- | --- | --- |
| `max_surface_dim` | `2048` | Max `Surface` width or height in pixels |
| `max_surface_pixels` | `2,097,152` | Max `Surface` pixel count (`w * h`) |
| `max_aux_channels` | `4` | Max custom auxiliary channels per `Surface` |
| `max_field_2d_cells` | `1,048,576` | Max 2D `Field` cell count |
| `max_field_3d_cells` | `2,097,152` | Max 3D `Field` voxel count |
| `max_points` | `100,000` | Max `Points` capacity |
| `max_kernel_nodes` | `4096` | Max SSA DAG nodes in a compiled `Kernel` |
| `max_loop_iters` | `128` | Max iterations per `K.loop` / `K.fold` (max nesting depth `4`) |
| `max_vertices` | `200,000` | Max `Mesh` vertices |
| `max_triangles` | `200,000` | Max `Mesh` triangles |
| `max_lights` | `16` | Max lights per `Scene3D` |
| `max_blur_radius` | `32` | Max separable blur radius |
| `max_native_bytes_per_container` | `64 MiB` | Max native Render Core v2 memory per container |

---

## 2. Deterministic Math, RNG & Noise (`egotop.math`)

All scalar transcendental math routes through pure-Rust `libm` so identical `(seed, time, size)` inputs produce bit-identical results across Linux and macOS.

### Vectors, Matrices & Quaternions
- **Constructors**: `vec2(x?, y?)`, `vec3(x?, y?, z?)`, `vec4(x?, y?, z?, w?)`, `mat3(...)`, `mat4(...)`, `quat(x?, y?, z?, w?)`.
- **Operators**: `+`, `-`, `*` (scalar, componentwise, `mat*vec`, `mat*mat`, `quat*quat`, `quat*vec3`), `/`, unary `-`, `==`, `tostring`.
- **Vector methods**: `:dot(b)`, `:cross(b)` (`Vec3`), `:length()`, `:length_sq()`, `:normalize()`, `:perp()` (`Vec2`), `:lerp(b, t)`, `:reflect(n)`, `:extend(w)` (`Vec3 -> Vec4`), `:unpack()`.
- **Matrix helpers**: `mat3.identity()`, `mat4.identity()`, `mat4.translation(x, y, z)`, `mat4.scale(x, y, z)`, `mat4.rotation_x/y/z(rad)`, `mat4.rotation_axis(v3, rad)`, `mat4.perspective(fov_y_rad, aspect, near, far)`, `mat4.ortho(l, r, b, t, near, far)`, `mat4.look_at(eye, target, up)`. Methods: `:transpose()`, `:determinant()` (`Mat3`), `:transform_point(v3)`, `:transform_vector(v3)`, `:upper_mat3()`.
- **Quaternion helpers**: `quat.identity()`, `quat.from_axis_angle(v3, rad)`, `quat.slerp(a, b, t)`. Methods: `:normalize()`, `:slerp(b, t)`, `:to_mat4()`.

### Scalar & Noise Helpers
- `clamp(v, lo, hi)`, `lerp(a, b, t)`, `mix(a, b, t)`, `min(a, b)`, `max(a, b)`, `step(edge, x)`, `smoothstep(edge0, edge1, x)`, `mod(x, y)`, `pow(x, y)`, `atan2(y, x)`.
- **Seeded PRNG (`Pcg32`)**: `egotop.math.rng(seed)` returns an `Rng` userdata with `:next_f32()`, `:next_u32()`, `:range(lo, hi)`, `:int(lo, hi)`, `:vec2()`, `:vec3()`, `:fork(salt)`.
- **Deterministic Noise**: `hash(x, y?, z?, seed?)`, `value_noise(x, y?, z?)`, `gradient_noise(x, y?, z?)`, `simplex_noise(x, y?, z?)`, `fbm(x, y?, z?, opts?)` (`opts = { octaves = 4 (<= 12), lacunarity = 2.0, gain = 0.5, seed = 0 }`), `curl2(x, y, eps?)`, `curl3(x, y, z, eps?)`.

---

## 3. Colors & OKLab Ramps (`egotop.color`)

Color arguments across Render Core v2 accept `"#RRGGBB"`, `"#RRGGBBAA"`, `{ r, g, b, a? }` (with optional `linear = true`), `Vec3`, or `Vec4`.

| Function | Signature | Description |
| --- | --- | --- |
| `srgb_to_linear` | `(color) -> Vec4` | Converts sRGB `[0..1]` to linear RGBA. |
| `linear_to_srgb` | `(color) -> Vec4` | Converts linear RGBA to sRGB `[0..1]`. |
| `rgb_to_oklab` / `oklab_to_rgb` | `(color) -> Vec4` | Converts between linear RGB and perceptual OKLab. |
| `rgb_to_oklch` / `oklch_to_rgb` | `(color) -> Vec4` | Converts between linear RGB and cylindrical OKLCH. |
| `hsv_to_rgb` / `rgb_to_hsv` | `(a, b?, c?) -> Vec4` | HSV ↔ RGB conversion. |
| `mix_oklab` | `(c1, c2, t) -> Vec4` | Perceptually uniform OKLab interpolation. |
| `luminance` | `(color) -> number` | WCAG relative luminance. |
| `contrast_ratio` | `(c1, c2) -> number` | WCAG 2.x contrast ratio (`1.0..=21.0`). |
| `to_hex` | `(color) -> string` | Formats color as `#RRGGBB`. |
| `ramp` | `(stops) -> ColorRamp` | Multi-stop `{ { t, color }, ... }` interpolated in OKLab; `:sample(t) -> Vec4`, `:sample_hex(t) -> string`, `:len()`. |

---

## 4. `Surface` & 2D Rasterizer (`egotop.surface`)

Constructor: `egotop.surface(opts?)`
- `opts`: `{ canvas?, width|w?, height|h?, mode?, scale? (0.25..=2.0), channels? ({"depth","normal","emissive","id","custom0".."custom3"}), back_buffer? }`.

### Lifecycle, Sampling & Compositing
- `surf:size() -> w, h`, `surf:memory_bytes() -> integer`
- `surf:clear(rgba?)`, `surf:resize(w, h)`, `surf:resize_for(canvas, mode?, scale?)`
- `surf:swap(other?)`, `surf:ping_pong()`
- `surf:sample_bilinear(u, v) -> Vec4`, `surf:get_pixel(x, y) -> Vec4`
- `surf:composite(src, { blend?, opacity?, x?, y?, w?, h? })` — `blend`: `"normal" | "alpha" | "add" | "screen" | "multiply" | "max" | "overwrite"`.
- `surf:run(kernel, uniforms?)` — executes a compiled `Kernel` in parallel over all pixels.
- `surf:present(canvas, { cells?, encoder? })` — encodes the surface (plus optional `CellLayer`) into `canvas`.

### 2D Anti-Aliased Rasterizer
- `surf:push_clip(x, y, w, h)` / `surf:pop_clip()`
- `surf:point(x, y, col, opts?)` (`opts = { radius?, softness?, blend? }`)
- `surf:line(x0, y0, x1, y1, col, opts?)` (`opts = { width?, blend? }`)
- `surf:polyline(pts, col, opts?)` (`opts = { width?, closed?, blend? }`)
- `surf:polygon(pts, col, opts?)` (`opts = { fill?, width|stroke_w?, blend? }`)
- `surf:bezier(p0, p1, p2, [p3], col, opts?)` (`opts = { width?, w0?, w1?, steps?, blend? }`, supports tapered widths)
- `surf:circle(cx, cy, r, col, opts?)` (`opts = { fill?, width|stroke_w?, blend? }`)
- `surf:rect(x, y, w, h, col, opts?)` (`opts = { fill?, width|stroke_w?, blend? }`)
- `surf:gradient(opts)` (`opts = { kind = "linear"|"radial"|"conic", stops, p0?, p1?, center?, radius?, angle?, blend?, opacity? }`)

### Post-Processing Passes on `Surface`
- `surf:blur({ radius? })` (separable Gaussian, `radius <= 32`)
- `surf:bloom({ threshold?, knee?, intensity?, radius? })`
- `surf:tone_map({ mode = "aces"|"reinhard"|"uncharted2", exposure?, white_point? })`
- `surf:color_grade({ contrast?, gamma?, saturation?, exposure?, lift?, gain?, lut? })`
- `surf:dither({ mode = "bayer"|"blue_noise", levels?, strength? })`
- `surf:sobel({ source = "color"|"luma"|"depth"|"normal", threshold?, color?, bg_keep? })`
- `surf:dog({ radius_a?, radius_b?, sensitivity?, threshold?, color?, bg_keep? })`
- `surf:vignette({ strength?, radius?, softness? })`
- `surf:chromatic_aberration({ strength?, radial? })`
- `surf:temporal_feedback({ source|surface?, blend? })`

---

## 5. `Cells` Layer, `Glyph` & `Encoder` (`egotop.cells`, `egotop.glyph`, `egotop.encoder`)

### `CellLayer` (`egotop.cells(w?, h?)` or `canvas:cells(w?, h?)`)
- `cells:clear()`, `cells:resize(w, h)`
- `cells:put({ x, y, glyph|ch, fg?, bg?, z?, alpha?, blend?, punch_surface? })` — `punch_surface = true` suppresses underlying `Surface` pixel glyphs so crisp line-art glyphs stay sharp.
- `cells:line({ x0, y0, x1, y1, z?, alpha?, fg?, bg?, blend?, glyph_mode|glyph_set?, cell_aspect?, punch_surface? })`
- `cells:splat({ x, y, radius, ramp?, fg, z?, alpha?, blend? })`
- `cells:points(pts, { coord_space|space?, blend?, velocity_glyphs?, glyph_set?, punch_surface? })`

### `egotop.glyph`
- `egotop.glyph.for_angle(theta, set?)` — maps an angle in radians to directional line/box/braille glyphs.
- `egotop.glyph.for_density(val, ramp?)` — maps `0.0..=1.0` to a glyph in `ramp`.

### `Encoder` (`egotop.encoder(opts?)`)
- **Modes** (`mode`): `"half_block"`, `"quadrant"`, `"braille"`, `"sextant"`, `"octant"` (opt-in via `octant = true`), `"luma"`, `"optimal_glyph"` (4x4 atlas MSE solver), `"edge_glyph"` (Sobel contour tangent), `"hybrid"`.
- **Options**: `color_mode` (`"auto"|"truecolor"|"256"|"16"`), `dither` (`"none"|"bayer"|"blue_noise"`), `dither_strength`, `cell_aspect` (default `0.5`), `exposure`, `hysteresis`, `edge_threshold`, `glyph_set`, `luma_ramp`, `hybrid_edges`, `braille_threshold`.
- **Methods**: `enc:mode()`, `enc:set_mode(mode)`, `enc:reset()`, `enc:encode(surface, canvas, { cells?, time? })`.
- `canvas:metrics()` returns `{ ms_cpu, work_units, scale, quality, bytes_cold, bytes_diff, cells_changed, mean_luma, suppressed_flashes, flash_scale }`.

---

## 6. Compiled Expression `Kernel` (`egotop.kernel` / `egotop.K`)

Lua builds a typed SSA DAG once; Rust validates types, folds constants, hoists loop invariants, and executes flat register bytecode in parallel via `rayon`:

- `K.compile(function(p) ... end, opts?) -> CompiledKernel`
- `K.uniform(name, "float"|"vec2"|"vec3"|"vec4"|"mat3"|"mat4"|"int")` (or `p.uniform(name, ty)`)
- **Inputs on `p`**: `p.uv`, `p.px`, `p.aspect`, `p.time`, `p.seed`, `p.surface(name?):sample(uv)` / `:offset(dx, dy)`, `p.field(name):sample(pos)` / `:offset(dx, dy, dz?)`, plus 3D fragment attributes (`p.normal`, `p.depth`, etc.).
- **Constructors & Math**: `K.float`, `K.vec2`, `K.vec3`, `K.vec4`, overloaded `+ - * /`, `.xy`/`.rgb` swizzles, `K.clamp`, `K.lerp`, `K.mix`, `K.smoothstep`, `K.sin`..`K.atan2`, `K.length`, `K.distance`, `K.dot`, `K.cross`, `K.normalize`, `K.reflect`, `K.luma`, `K.select(cond, a, b)`.
- **Bounded Loops**: `K.loop(n, init, fn)` / `K.fold(n, init, fn)` / `K["repeat"](n, init, fn)` (`n <= 128`, max nesting `4`).
- **Noise**: `K.hash`, `K.noise`, `K.value_noise`, `K.gradient_noise`, `K.simplex`, `K.fbm`, `K.curl2`, `K.curl3`.
- **SDFs**: `K.sdf2.{ circle, box, rounded_box, rect, capsule, segment, rotate, op_repeat, smin, smax }` and `K.sdf3.{ sphere, box, cylinder, torus, twist, op_repeat, smin, smax }`.
- **Volumetrics**:
  - `K.raymarch(opts)` — sphere-traced SDF with central-tetrahedron normals, soft shadows, and 4-tap AO (returns `{ hit, dist, pos, normal, shadow, ao }`).
  - `K.volume_march(opts)` — front-to-back 3D `Field` raymarch with Beer-Lambert absorption and Henyey-Greenstein scattering.
- **Inspection**: `kernel:instruction_count()`, `kernel:cost()`, `kernel:uniforms()`, `kernel:ty()`.

---

## 7. `Field` & `Points` (`egotop.field`, `egotop.points`)

### `Field` (`egotop.field({ width|w, height|h, depth|d?, channels = 1..4, filter?, address? })`)
- `filter`: `"nearest" | "bilinear" | "trilinear"`; `address`: `"clamp" | "wrap" | "mirror"`.
- Methods: `:size()`, `:memory_bytes()`, `:clear(val?)`, `:fill(kernel, inputs?)`, `:run(kernel, inputs?)`, `:swap(other)`, `:splat(pos, val, { radius?, additive? })`, `:sample(u, v, w?)`, `:reduce("sum"|"min"|"max"|"absmax")`.

### `Points` (`egotop.points({ capacity })`)
- Struct-of-Arrays particle buffer (`capacity <= 100,000`).
- `:emit(spec)` (batch random emitter with `count`, `pos_min/max`, `vel_min/max`, `color`/`color_a`/`color_b`, `size`/`size_max`, `life`/`life_max`, `glyph`, `seed` — or single particle `{ pos, vel, color, size, life, seed, custom0, glyph }`).
- `:count()`, `:clear()`, `:memory_bytes()`, `:impacts_count()`, `:emit_from_impacts(opts)`.
- `:step(dt, { gravity?, drag?, bounds?, field?, field_strength?, age_life?, restitution?, kill_on_hit?, sdf?, sdf_uniforms? })`
- `:update(kernel, inputs?)`, `:sort_by_depth(eye?)`
- `surface:points(pts, { shape = "dot"|"disc"|"streak"|"line", coord_space|space?, blend?, opacity?, streak_scale?, size_scale?, max_streak_px?, fade_with_life? })`

---

## 8. CPU 3D Rasterizer (`egotop.mesh`, `egotop.scene3d`)

### `egotop.mesh`
- Constructors: `mesh.new({ vertices, indices, compute_normals?, one_based? })`, `mesh.box(w, h, d)`, `mesh.sphere(r, segs?, rings?)`, `mesh.cylinder(r_bot, r_top, h, segs?)`, `mesh.cone(r, h, segs?)`, `mesh.plane(w, d, sx?, sz?)`, `mesh.torus(major_r, minor_r, maj_segs?, min_segs?)`, `mesh.revolve(profile, segs?)`, `mesh.extrude(poly2d, depth)`.
- Methods: `:vertex_count()`, `:triangle_count()`, `:memory_bytes()`, `:compute_normals()`, `:transform(mat4)`, `:merge(other, { transform?, tint? })`, `:clone()`.

### `egotop.scene3d(opts?)`
- `opts`: `{ camera?, msaa?, shadow_size?, clear_color?, ambient_sky?, ambient_ground? }`.
- Methods:
  - `:clear()`, `:clear_draws()`, `:clear_lights()`
  - `:set_camera({ eye?, target?, up?, fov_y_deg|fov_y|fov?, near?, far?, ortho_half_height|ortho? })`
  - `:set_clear(color?)`, `:set_ambient(sky, ground?)`, `:set_msaa(1|4)`, `:set_shadow_size(px)`
  - `:light({ kind|type = "directional"|"point"|"spot", color?, intensity?, dir|direction?, pos|position?, range?, cast_shadow|shadow?, inner_angle?, outer_angle? })` *(Note: `directional` `dir` follows the GLSL to-light vector convention.)*
  - `:reflection_plane({ point?, normal?, reflectivity? })` (or `false` to disable)
  - `:fog({ color?, density?, start?, end_dist|end?, exp? })` (or `false` to disable)
  - `:draw(mesh, { model|transform?, material = { albedo|color?, emissive?, roughness?, metallic?, specular?, cull_backfaces|cull?, unlit? }, kernel?, uniforms?, fields?, instances? })`
  - `:render(surface)`
