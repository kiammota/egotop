# Rendering and Canvas API

Lua drawing callbacks do not receive a terminal handle. They receive a `LuaCanvasHandle` bound to one isolated `CanvasBuffer`. Coordinates are local to that surface, and the Rust renderer composites it into the assigned container or animation layer.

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

## Drawing methods

All drawing methods clip writes to the Canvas surface. Color arguments accept `#RRGGBB`, supported named colors, or an RGB table with `r`, `g`, and `b` fields (or array positions `1`, `2`, and `3`); channel values are rounded and clamped to `0..255`. Most drawing methods use the active theme text color when the foreground is omitted or nil. `clear()` leaves an omitted foreground unset. An omitted/nil background leaves the background unset. The strings `""`, `none`, `transparent`, and `reset` are recognized as no-color/reset markers, but some primitives resolve them to a terminal reset color while others treat them as an unset color. Use `nil` when you want to leave an optional color unspecified. Background colors are optional.

| Method signature | Behavior |
| --- | --- |
| `canvas:set_cell_aspect(aspect)` | Set cell aspect if finite and in `0.2..1.0`; invalid values are ignored. |
| `canvas:uv(u, v)` | Convert normalized coordinates (`0..1`) to cell coordinates; returns `x, y`. |
| `canvas:line_uv(u1, v1, u2, v2, fg?, bg?)` | Draw a normalized line using bullet glyphs. |
| `canvas:rect_uv(u, v, w, h, fg?, bg?, fill?)` | Draw an outlined normalized rectangle; `fill = true` fills it. |
| `canvas:circle_uv(u, v, radius, fg?, bg?)` | Draw a normalized circle outline. |
| `canvas:poly_uv(points, fg?, bg?, fill?)` | Draw a polygon outline and optionally fill it. `points` is a sequence of `{u, v}` pairs. |
| `canvas:tri_uv(points, fg?, bg?, fill?)` | Draw a triangle when `points` contains exactly three `{u, v}` pairs. |
| `canvas:dot_uv(u, v, fg?)` | Add a Braille sub-cell dot at normalized coordinates. |
| `canvas:shade(x, y, luminance, fg?, bg?)` | Map luminance (`0..1`) to a glyph from an ASCII shading ramp at cell coordinates. |
| `canvas:sample(fn, time?)` | Sample a function over 2×4 sub-cell positions per terminal cell. The callback is `fn(u, v, time)`; true/positive values set dots, strings draw a glyph. |
| `canvas:clear(ch?, fg?, bg?)` | Clear the surface using an optional glyph and colors. Defaults to a space and no explicit colors. |
| `canvas:put(x, y, ch, fg?, bg?, intensity?)` | Draw a glyph at cell coordinates; default intensity is `1`. |
| `canvas:put_z(x, y, z, ch, fg?, bg?, intensity?)` | Draw with a z value for z-buffer composition. |
| `canvas:text(x, y, text, fg?, bg?, intensity?)` | Draw a string beginning at cell coordinates. |
| `canvas:ascii(x, y, art, fg?, bg?, intensity?)` | Draw a string or sequence of strings as multiline ASCII art. |
| `canvas:cell(x, y, ch, fg?, bg?)` | Draw one glyph at cell coordinates. |
| `canvas:fill(x, y, width, height, ch, fg?, bg?)` | Fill a cell-aligned rectangle with a glyph. Negative width/height produce no fill. |

The `?` marker in this reference means the Lua argument is optional. For the exact positional order, use the signature shown. Cell positions are converted to integer coordinates internally; normalized geometry values are clamped to `0..1` where applicable.

`canvas:text()` draws one string on a single row; it does not perform paragraph wrapping or split newline characters into separate rows. Use `canvas:ascii()` for explicit multiline text or ASCII art. Text drawing advances by each Unicode scalar's terminal display width, while `put()`/`cell()` normalize their glyph argument to its first Unicode scalar. A grapheme made from multiple Unicode scalars is therefore not treated as one indivisible cell glyph.

### Example

```lua
render = function(canvas, ctx)
    canvas:clear(" ")
    canvas:text(0, 0, "Canvas: " .. canvas.name, ctx.theme.primary)
    canvas:rect_uv(0.05, 0.25, 0.9, 0.5, ctx.theme.accent, nil, false)
    canvas:line_uv(0.05, 0.9, 0.95, 0.9, ctx.theme.muted)
end
```

## Container callback context

Inline container callbacks use these signatures:

```lua
init(ctx)
update(dt, elapsed, ctx)
render(canvas, ctx)
resize(ctx)
```

The callback context is built for each Canvas instance. It includes container identity/description, current dimensions and timing values, `state` (including `state.fields` when the container declared `fields`), theme data, and the current system snapshot as `sys` and `metrics`. The same metrics shape is documented in [Metrics](metrics.md).

Callbacks are serialized as bytecode and loaded in a separate VM. Outer lexical upvalues are not retained. A callback must be self-contained or use values provided through its arguments/context and modules resolved in that VM.

## Math and color helpers

`egotop.math` is a table. The same helper functions are attached directly to the Lua animation API and its `math` field where supported.

| Function | Signature | Return |
| --- | --- | --- |
| `sin` | `sin(x)` | Sine of `x` (radians). |
| `cos` | `cos(x)` | Cosine of `x` (radians). |
| `clamp` | `clamp(value, low, high)` | Value constrained between the two bounds (bounds are normalized if reversed). |
| `lerp` | `lerp(a, b, t)` | Linear interpolation; `t` is not clamped. |
| `smoothstep` | `smoothstep(edge0, edge1, x)` | Smooth interpolation from zero to one. |
| `hsv_to_rgb` | `hsv_to_rgb(h, s, v)` | Table `{ r, g, b }` with integer RGB channels. |
| `rgb_scale` | `rgb_scale(color, factor)` | Table `{ r, g, b }`; invalid color falls back to white. |
| `rgb_lerp` | `rgb_lerp(color_a, color_b, t)` | Table `{ r, g, b }`; interpolation factor is clamped. |
| `rgb_hex` | `rgb_hex(color)` | Hex color string. |
| `noise` | `noise(x, y?, z?)` | Deterministic value noise; omitted `y` and `z` default to zero. |
| `hash` | `hash(x, y, seed?)` | Deterministic hash value; seed defaults to zero. |

Canvas userdata also exposes `blend(color_a, color_b, t)`, `clamp(value, low, high)`, `lerp(a, b, t)`, `hsv_to_rgb(h, s, v)`, `rgb_scale(color, factor)`, and `noise(x, y?, z?)`.

## Theme context

`ctx.theme` exposes resolved color strings including `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, and `danger`. Canvas drawing uses the active theme's text color when a foreground is omitted. Theme configuration itself is described in [Themes](themes.md), with font and FIGlet details in [Typography](typography.md).
