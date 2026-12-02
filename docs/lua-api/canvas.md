# Canvas, Drawing Primitives & Math

[← Components & Nodes](components.md) · [Lua API Index](README.md) · [Metrics & Snapshots →](metrics.md)

Lua panel scripts, background effects, and intro animations receive a `canvas` (`LuaCanvasHandle` UserData) and a `ctx` context table in `M.render(canvas, ctx)`.

## `canvas` Read-Only Fields

| Field | Type | Description |
| :--- | :--- | :--- |
| `canvas.name` | `string` | Owner container/effect name. |
| `canvas.description` | `string` | Owner description. |
| `canvas.width` | `integer` | Current drawable width in terminal columns. |
| `canvas.height` | `integer` | Current drawable height in terminal rows. |
| `canvas.aspect` | `number` | Effective visual aspect ratio (`width / (height * cell_aspect)`). |
| `canvas.cell_aspect` | `number` | Terminal cell height-to-width ratio (default `2.0`). |
| `canvas.detail` | `number` | Normalized detail level derived from canvas dimensions. |

## `canvas` Drawing & Surface Methods

### Core Cell & Text Drawing
| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `clear` | `canvas:clear(ch?, fg?, bg?)` | `nil` | Fills the entire buffer with character `ch` (default `" "`) and optional colors. |
| `put` | `canvas:put(x, y, ch, fg?, bg?)` | `nil` | Writes a single glyph at 0-based cell `(x, y)`. |
| `put_z` | `canvas:put_z(x, y, z, ch, fg?, bg?)` | `nil` | Depth-buffered write; draws only if `z` is closer than the existing cell depth. |
| `text` | `canvas:text(x, y, str, fg?, bg?)` | `nil` | Writes UTF-8 string horizontally starting at `(x, y)` with clipping. |
| `ascii` | `canvas:ascii(x, y, multiline_str, fg?, bg?)` | `nil` | Draws a multiline ASCII/Unicode block anchored at `(x, y)`. |
| `cell` | `canvas:cell(x, y)` | `table\|nil` | Reads `{ ch, fg, bg, z }` at `(x, y)` or `nil` if out of bounds. |
| `fill` | `canvas:fill(x, y, w, h, ch, fg?, bg?)` | `nil` | Fills rectangle `(x, y, w, h)` with `ch`. |

### Normalized UV Geometry (`u, v` in `0.0..=1.0`)
| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `set_cell_aspect` | `canvas:set_cell_aspect(aspect)` | `nil` | Updates cell aspect ratio for geometric primitives. |
| `uv` | `canvas:uv(u, v)` | `(integer, integer)` | Converts normalized `(u, v)` to cell `(x, y)`. |
| `dot_uv` | `canvas:dot_uv(u, v, fg?, bg?)` | `nil` | Plots a point at normalized `(u, v)`. |
| `line_uv` | `canvas:line_uv(u1, v1, u2, v2, fg?, bg?)` | `nil` | Draws a line between normalized points. |
| `rect_uv` | `canvas:rect_uv(u, v, uw, vh, fg?, bg?, fill?)` | `nil` | Draws a rectangle outline or filled rect. |
| `circle_uv` | `canvas:circle_uv(cu, cv, r, fg?, bg?, fill?)` | `nil` | Draws an aspect-corrected circle. |
| `tri_uv` | `canvas:tri_uv(u1, v1, u2, v2, u3, v3, fg?, bg?, fill?)` | `nil` | Draws a triangle. |
| `poly_uv` | `canvas:poly_uv(points, fg?, bg?, fill?)` | `nil` | Draws a polygon from `{{u1, v1}, {u2, v2}, ...}`. |
| `shade` | `canvas:shade(intensity)` | `string` | Maps `0.0..=1.0` to a shading glyph (`" "`, `"░"`, `"▒"`, `"▓"`, `"█"`). |
| `sample` | `canvas:sample(fn)` | `nil` | Evaluates `fn(u, v, x, y)` per cell for procedural shaders. |

### Domain-Agnostic Surface, Lighting & Procedural Primitives
| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `set_light` | `canvas:set_light(opts)` | `nil` | Sets directional/ambient lighting (`dir`, `color`, `ambient`, `intensity`). |
| `set_field` | `canvas:set_field(opts)` | `nil` | Configures a reusable 2D/3D procedural noise/flow field. |
| `sample_field` | `canvas:sample_field(u, v, t)` | `number` | Samples the configured field at `(u, v, t)`. |
| `gradient_fill` | `canvas:gradient_fill(opts)` | `nil` | Renders a multi-stop vertical/horizontal gradient background. |
| `radial_field` | `canvas:radial_field(opts)` | `nil` | Renders a radial glow/falloff field. |
| `scatter_points` | `canvas:scatter_points(opts)` | `nil` | Deterministic seeded point scattering (stars, dust, speckles). |
| `heightfield` | `canvas:heightfield(opts)` | `nil` | Renders layered terrain/ridge silhouettes using procedural height curves. |
| `tapered_segment` | `canvas:tapered_segment(opts)` | `nil` | Draws a tapered organic segment (branches, beams, ribbons). |
| `shaded_ellipsoid` | `canvas:shaded_ellipsoid(opts)` | `nil` | Draws a lit, z-buffered 2.5D ellipsoid cluster. |
| `wave_band` | `canvas:wave_band(opts)` | `nil` | Draws an animated wave/reflection band. |
| `particle_field` | `canvas:particle_field(opts)` | `nil` | Draws drifting/falling procedural particles driven by time `t`. |

### Inline Math & Color Helpers on `canvas` and `egotop.math`
Available both as `canvas:<fn>(...)` and `egotop.math.<fn>(...)`:
- `clamp(v, lo, hi)` -> `number`
- `lerp(a, b, t)` -> `number`
- `blend(c1, c2, t)` -> `string` (hex `#RRGGBB`)
- `hsv_to_rgb(h, s, v)` -> `{ r, g, b }`
- `rgb_scale(color, factor)` -> `string` (hex `#RRGGBB`)
- `noise(x, y?, z?)` -> `number` (3D value noise)
- Additional on `egotop.math`: `sin(x)`, `cos(x)`, `smoothstep(edge0, edge1, x)`, `hex(color)`, `hash(x, y, seed?)`.

## Callback Context (`ctx`)

Passed to `M.init(ctx)`, `M.update(dt, elapsed, ctx)`, `M.render(canvas, ctx)`, and `M.resize(w, h, ctx)`:

| Field | Type | Description |
| :--- | :--- | :--- |
| `ctx.name` / `ctx.description` | `string` | Container or effect identity. |
| `ctx.width` / `ctx.height` | `integer` | Current canvas dimensions in cells. |
| `ctx.cell_aspect` | `number` | Cell aspect ratio. |
| `ctx.dt` | `number` | Delta seconds since previous update. |
| `ctx.t` / `ctx.time` / `ctx.elapsed` | `number` | Total elapsed seconds. |
| `ctx.fps` | `integer` | Configured visual FPS for this canvas. |
| `ctx.scroll` | `integer` | Current 0-based vertical scroll offset (updated immediately on wheel/key events). |
| `ctx.set_scroll_max` | `function(max_rows)` | Reports the panel's maximum scrollable row offset so scrolling up from the bottom is always immediate. |
| `ctx.state` | `table` | Persistent per-instance Lua state table (survives across frames). |
| `ctx.theme` | `table` | Active theme hex palette: `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, `danger`. |
| `ctx.sys` / `ctx.metrics` | `table` | Latest normalized `SystemSnapshot` (see [Metrics & Snapshots](metrics.md)). |
| `ctx.math` | `table` | Math & color utility functions. |
