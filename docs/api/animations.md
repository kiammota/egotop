# Animations

Egotop supports three distinct animation mechanisms, each with its own lifecycle:

1. **Canvas `AnimationNode` components (`egotop.animation(options)`)** render animated content inside a Container's Canvas alongside `TextNode`s using automatic tiling. See [Canvas and Nodes](canvas.md) for the full API reference.
2. **Lua startup/intro animation modules (`lua/animations/*.lua`)** run full-screen or boxed startup intros controlled by `startup_animation` and `:intro`.
3. **Built-in native transitions (`src/animation/transition.rs`)** provide lightweight startup reveal transitions (`crt_power_on`, `curtains`, `fade`, `slide`, `matrix_boot`, `cursor-expand`, `cyber_boot`, `neon_curtains`, `none`).

## 1. Canvas AnimationNode (`egotop.animation`)

Use `egotop.animation(options)` inside `egotop.container({ content = { ... } })`:

```lua
egotop.container({
    id = "activity",
    title = "Activity",
    layout = { direction = "horizontal", gap = 1 },
    content = {
        egotop.text({
            content = "Telemetry active",
            layout = { weight = 70 },
        }),
        egotop.animation({
            type = "spinner",
            style = "braille",
            fps = 12,
            layout = { weight = 30 },
        }),
    },
})
```

Supported `type` values: `"spinner"`, `"typewriter"`, `"matrix"`, `"particles"`, `"frames"`, `"ascii_object"`, and `"script"` (referencing a Lua module in `lua/effects/` such as `"delorean"`, `"christmas_tree"`, `"starfield"`, or `"water"`).

## 2. Lua startup/intro modules

Startup intro modules live in `lua/animations/` or `~/.config/egotop/animations/*.lua`. They export `setup`, `update`, and `render` callbacks and are controlled interactively via:

```text
:intro <name>
:intro replay
:intro off
```

## 3. Built-in native startup transitions

Configured via `egotop.config({ startup_animation = "crt_power_on" })` (or `"none"` to disable). Native transitions are built directly into the Rust animation engine in `src/animation/transition.rs`.

See [Canvas and Nodes](canvas.md), [Effects](effects.md), [Input and commands](input.md), and [Runtime](runtime.md) for related controls.


---

## High-Density Volumetric ASCII Scene Engine

Egotop's Rust animation engine provides high-level, Z-buffered, truecolor ASCII scene primitives on `CanvasHandle` so Lua configurations can compose richly shaded, organic animated landscapes without manually coding per-pixel math or lighting loops.

### Core Concepts

- **3D Directional Lighting & Occlusion (`canvas:set_light`)**: Evaluates diffuse 3D surface normals, ambient light, indirect sky bounce, and inter-cluster ambient occlusion to shade every ASCII character and select its density glyph.
- **Continuous Wind Field (`canvas:set_wind`)**: Drives coherent horizontal/vertical sway across tree trunks, branches, blossom canopy clusters, and drifting particles simultaneously.
- **Purposeful ASCII Density Ramps**: Uses conventional ASCII characters mapped by depth, luminance, and structure (`. , : ; - ~ = + * # % @` for foliage and sky, `/ \ | _ ( ) : ; = # % M H` for bark and ridges).
- **Z-Buffer Occlusion & Layer Composition**: Every primitive accepts explicit `z` depth values so distant mountains sit behind the tree, boughs peek through foliage clusters, and drifting petals pass both behind and in front of the canopy.
- **Static Backdrop Cache**: `canvas:ascii_sky` caches the computed sky gradient grid per terminal size and quantized lighting phase, avoiding redundant per-frame recomputation.

### Lua API Reference

- `canvas:set_light({ dir = {x, y, z}, ambient = 0.26, intensity = 1.0, color = "#FFE8D8", indirect = "#9A5286" })`
- `canvas:set_wind({ speed = 0.95, strength = 0.014, gust = 0.48, direction = -1.0 })`
- `canvas:ascii_sky({ time = t, top = "#0D0B1F", mid = "#2A1844", horizon = "#7E3C66", glow = "#C97E96", moon = { u = 0.16, v = 0.18, radius = 0.044, halo = 0.22 }, stars = 54, mist = true })`
- `canvas:ascii_mountain({ seed = 1, base_y = 0.72, peak_u = 0.42, peak_height = 0.26, peak_width = 5.5, snow_line = 0.56, z = 0.40, color = "#281B3F", ridge_color = "#5A4078", snow_color = "#EAE0F0", density = 0.72 })`
- `canvas:ascii_ground({ base_y = 0.87, right_rise = 0.09, z = 0.90, color = "#162925", highlight = "#395D4C", grass_density = 0.70 })`
- `canvas:ascii_sakura_tree({ time = t, root_u = 0.85, root_v = 0.98, scale = 1.0, sway = 1.0, z_base = 2.0, bark_dark = "#1F111A", bark_mid = "#4E2D3A", bark_lit = "#8C5B6C", blossom_shadow = "#421B46", blossom_mid = "#B24A80", blossom_pink = "#EC8CB6", blossom_lit = "#FFE6F2" })`
- `canvas:ascii_particles({ time = t, count = 72, seed = 108, palette = { "#FFE6F2", "#F7A8C6", "#E078A6" }, glyphs = { ".", ",", "'", "*", "+", "~" }, z_min = 0.55, z_max = 4.60 })`

### Complete Example (`effects/sakura_landscape.lua`)

```lua
local M = {}

function M.render(canvas, ctx)
    local t = ctx.time
    canvas:set_light({ dir = { -0.72, -0.58, 0.44 }, ambient = 0.26, intensity = 1.0 })
    canvas:set_wind({ speed = 0.95, strength = 0.014, gust = 0.48, direction = -1.0 })
    canvas:ascii_sky({ time = t, stars = 54, mist = true })
    canvas:ascii_mountain({ seed = 1, base_y = 0.72, peak_u = 0.42, peak_height = 0.26, snow_line = 0.56, z = 0.40 })
    canvas:ascii_ground({ base_y = 0.87, right_rise = 0.09, z = 0.90 })
    canvas:ascii_sakura_tree({ time = t, root_u = 0.85, root_v = 0.98, z_base = 2.0 })
    canvas:ascii_particles({ time = t, count = 72, seed = 108, z_min = 0.55, z_max = 4.60 })
end

return M
```
