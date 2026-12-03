# Canvas, Drawing Primitives & Math

[← Components & Nodes](components.md) · [Lua API Index](README.md) · [Render Core v2 →](render-core.md)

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

## Render Core v2 Canvas Methods

For procedural graphics, shaders, 2D/3D rasterization, particles, and post-processing, create a `Surface` and `Encoder` (see [Render Core v2](render-core.md)) and present to `canvas`:

| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `cells` | `canvas:cells(w?, h?)` | `CellLayer` | Returns a z-buffered `CellLayer` for crisp glyph placement (`put` with `punch_surface`, `line`, `splat`, `points`). |
| `metrics` | `canvas:metrics()` | `table` | Returns `{ ms_cpu, work_units, scale, quality, bytes_cold, bytes_diff, cells_changed, mean_luma, suppressed_flashes, flash_scale }`. |

`surf:present(canvas, { cells?, encoder? })` and `enc:encode(surf, canvas, { cells?, time? })` write the encoded Render Core v2 output into `canvas`.

## Core Cell & Text Drawing

| Method | Signature | Returns | Description |
| :--- | :--- | :--- | :--- |
| `clear` | `canvas:clear(ch?, fg?, bg?)` | `nil` | Fills the entire buffer with character `ch` (default `" "`) and optional colors. |
| `put` | `canvas:put(x, y, ch, fg?, bg?)` | `nil` | Writes a single glyph at 0-based cell `(x, y)`. |
| `put_z` | `canvas:put_z(x, y, z, ch, fg?, bg?)` | `nil` | Depth-buffered write; draws only if `z` is closer than the existing cell depth. |
| `text` | `canvas:text(x, y, str, fg?, bg?)` | `nil` | Writes UTF-8 string horizontally starting at `(x, y)` with display-width clipping. |
| `ascii` | `canvas:ascii(x, y, multiline_str, fg?, bg?)` | `nil` | Draws a multiline ASCII/Unicode block anchored at `(x, y)`. |
| `cell` | `canvas:cell(x, y)` | `table\|nil` | Reads `{ ch, fg, bg, z }` at `(x, y)` or `nil` if out of bounds. |
| `fill` | `canvas:fill(x, y, w, h, ch, fg?, bg?)` | `nil` | Fills rectangle `(x, y, w, h)` with `ch`. |
| `region` / `text_region` | `canvas:region(...)` | `nil` | Registers interactive hit-testing regions (see [Interactivity](interaction.md)). |

> **Legacy v1 Scene Primitives (Deprecated, Removed in M8)**: `line_uv`, `rect_uv`, `circle_uv`, `tri_uv`, `poly_uv`, `dot_uv`, `shade`, `sample`, `set_light`, `set_field`, `sample_field`, `gradient_fill`, `radial_field`, `scatter_points`, `heightfield`, `tapered_segment`, `shaded_ellipsoid`, `wave_band`, and `particle_field` are deprecated during M7 migration and will be removed in M8. See [Migration Guide (v1 → v2)](../guides/migration-v2.md).

## `egotop.math` & `egotop.color`

`egotop.math` provides `vec2`, `vec3`, `vec4`, `mat3`, `mat4`, `quat`, `rng(seed)` (`Pcg32`), deterministic `libm` scalar helpers (`clamp`, `lerp`, `mix`, `smoothstep`, `step`, `mod`, `pow`, `atan2`), and noise (`hash`, `value_noise`, `gradient_noise`, `simplex_noise`, `fbm`, `curl2`, `curl3`). `egotop.color` provides sRGB/linear/OKLab/OKLCH/HSV conversions, `mix_oklab`, WCAG `luminance`/`contrast_ratio`, and multi-stop OKLab `ramp(stops)`. See [Render Core v2 Reference](../api/render-core.md).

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
| `ctx.set_scroll_max` | `function(max_rows)` | Reports the panel's maximum scrollable row offset. |
| `ctx.state` | `table` | Persistent per-instance Lua state table (survives across frames). |
| `ctx.theme` | `table` | Active theme hex palette: `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, `danger`. |
| `ctx.sys` / `ctx.metrics` | `table` | Latest normalized `SystemSnapshot` (see [Metrics & Snapshots](metrics.md)). |
| `ctx.math` | `table` | Math & color utility functions. |
