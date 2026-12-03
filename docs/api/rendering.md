# Rendering and Canvas API

Lua drawing callbacks do not receive a terminal handle. They receive a `LuaCanvasHandle` bound to one isolated `CanvasBuffer`. Coordinates are local to that surface, and the Rust renderer composites it into the assigned container or animation layer.

In **Render Core v2** (`egotop.api_version == 2`), rich procedural visuals use `egotop.surface`, `egotop.kernel`, `egotop.field`, `egotop.points`, `egotop.scene3d`, `egotop.cells`, and `egotop.encoder`—all bounded by the container's `ResourceTracker` (`64 MiB`) and per-frame `WorkBudget`. See [Render Core v2 Reference](render-core.md) for full signatures.

## Canvas properties

The following userdata fields are readable:

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | Owning container or animation name. |
| `description` | string | Owning unit description. |
| `width` | integer | Canvas width in terminal cells. |
| `height` | integer | Canvas height in terminal rows. |
| `aspect` | number | `width * cell_aspect / height` (or `1` for zero height). |
| `cell_aspect` | number | Horizontal cell aspect used by normalized geometry. |
| `detail` | number | Resolution/detail hint derived from Canvas dimensions, clamped to `0..1`. |

## Render Core v2 Canvas Integration

| Method signature | Behavior |
| --- | --- |
| `canvas:cells(w?, h?)` | Returns a z-buffered `CellLayer` sized to the canvas (or explicit `(w, h)`) for direct crisp glyph placement (`put`, `line`, `splat`, `points`). |
| `surf:present(canvas, opts?)` | Encodes a `Surface` (and optional `cells` / `encoder`) directly into `canvas`. |
| `enc:encode(surf, canvas, opts?)` | Runs the configured `Encoder` (`half_block`, `quadrant`, `braille`, `sextant`, `octant`, `luma`, `optimal_glyph`, `edge_glyph`, `hybrid`) onto `canvas`. |
| `canvas:metrics()` | Returns `{ ms_cpu, work_units, scale, quality, bytes_cold, bytes_diff, cells_changed, mean_luma, suppressed_flashes, flash_scale }`. |

## Core Cell & Text Methods

All drawing methods clip writes to the Canvas surface. Color arguments accept `#RRGGBB`, supported named colors, or an RGB table (`{ r, g, b }`).

| Method signature | Behavior |
| --- | --- |
| `canvas:clear(ch?, fg?, bg?)` | Clear the surface using an optional glyph and colors. Defaults to a space and no explicit colors. |
| `canvas:put(x, y, ch, fg?, bg?, intensity?)` | Draw a glyph at cell coordinates; default intensity is `1`. |
| `canvas:put_z(x, y, z, ch, fg?, bg?, intensity?)` | Draw with a z value for z-buffer composition. |
| `canvas:text(x, y, text, fg?, bg?, intensity?)` | Draw a single-row string beginning at cell coordinates (advances by terminal display width). |
| `canvas:ascii(x, y, art, fg?, bg?, intensity?)` | Draw a string or sequence of strings as multiline ASCII art. |
| `canvas:cell(x, y)` / `canvas:cell(x, y, ch, fg?, bg?)` | Read or write one glyph at cell coordinates. |
| `canvas:fill(x, y, width, height, ch, fg?, bg?)` | Fill a cell-aligned rectangle with a glyph. |
| `canvas:region(...)` / `canvas:text_region(...)` | Register local-coordinate interactive hit-testing regions (see [Input & Interactivity](../lua-api/interaction.md)). |

> **Legacy v1 Primitives (Deprecated, Removed in M8)**: Legacy scene/geometry methods (`line_uv`, `rect_uv`, `circle_uv`, `poly_uv`, `tri_uv`, `dot_uv`, `shade`, `sample`, `set_light`, `set_field`, `sample_field`, `gradient_fill`, `radial_field`, `scatter_points`, `heightfield`, `tapered_segment`, `shaded_ellipsoid`, `wave_band`, `particle_field`) remain available only during the M7 package migration window and are scheduled for removal in M8. New scripts must use Render Core v2 (`Surface`, `Kernel`, `Field`, `Points`, `Scene3D`, `Cells`, `Encoder`). See [Migration Guide (v1 → v2)](../guides/migration-v2.md).

## Container callback context

Inline container callbacks use these signatures:

```lua
init(ctx)
update(dt, elapsed, ctx)
render(canvas, ctx)
resize(ctx)
```

The callback context includes container identity/description, current dimensions and timing values, `state` (including `state.fields` when declared), `theme` data, and `sys` / `metrics`. Callbacks are serialized as bytecode and loaded in an isolated VM without outer lexical upvalues.

## Math and Color (`egotop.math`, `egotop.color`)

Render Core v2 exposes full vector/matrix/quaternion math (`vec2/3/4`, `mat3/4`, `quat`), seeded `Pcg32` RNG (`rng(seed)`), deterministic `libm` transcendental/noise helpers (`value_noise`, `gradient_noise`, `simplex_noise`, `fbm`, `curl2`, `curl3`), and perceptual OKLab/OKLCH color conversions & multi-stop `ColorRamp`s. See [Render Core v2 Reference](render-core.md).
