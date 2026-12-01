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

---

## Domain-Agnostic Surface, Lighting, Field & Particle Primitives

Egotop's Rust animation engine is strictly **domain-agnostic**. It knows how to compute 3D lighting, evaluate vector fields, rasterize gradients, shade geometric primitives, and composite Z-buffered ASCII cells — it has **zero built-in knowledge** of trees, mountains, skies, wind, oceans, or any specific artistic subject.

All artistic interpretation and scene composition belong entirely to Lua.

### Generic Canvas Primitives (`CanvasHandle`)

| Method | Computational Purpose |
| :--- | :--- |
| `canvas:set_light({ direction = {x,y,z}, ambient, intensity, color, indirect })` | Configures the active 3D directional + ambient + indirect lighting model. |
| `canvas:set_field({ speed, amplitude, frequency, turbulence, bias_x, bias_y })` | Configures a continuous 2D spatio-temporal harmonic vector field. |
| `canvas:sample_field(u, v, t)` | Returns `(dx, dy)` displacement from the active vector field at `(u, v, t)`. |
| `canvas:gradient_fill({ axis, phase, z, cache_tag, stops = { {t, color}, ... } })` | Rasterizes a cached multi-stop truecolor gradient across the canvas. |
| `canvas:radial_field({ u, v, radius, halo_radius, aspect, inner_color, outer_color, halo_color, halo_strength, noise_scale, z, ramp })` | Renders a 2D radial intensity/falloff field with optional ASCII density ramp. |
| `canvas:scatter_points({ time, count, seed, u_min, u_max, v_min, v_max, pulse_speed, threshold, z, color, glyphs })` | Deterministic seeded point distribution with phase-modulated intensity. |
| `canvas:heightfield({ seed, base_y, z, color, edge_color, density, ramp, edge_glyphs, peaks, harmonics, accent_band })` | Filled 1D contour surface with slope-aware edge glyphs and textured body. |
| `canvas:tapered_segment({ u0, v0, u1, v1, r0, r1, z, color_dark, color_mid, color_lit, bg_blend, noise_scale, ramp })` | 3D cylindrical-normal-shaded tapered capsule segment using active `LightModel`. |
| `canvas:shaded_ellipsoid({ u, v, rx, ry, z, occlusion, density, noise_seed, noise_phase, palette, ramp, bg_blend })` | 3D normal-shaded volumetric ellipsoid with noise boundary and ambient occlusion. |
| `canvas:wave_band({ time, u_min, u_max, top_v, bottom_v, z, wave_speed, color_dark, color_mid, highlight, highlight_u })` | Tapered horizontal wave-modulated surface with specular highlight column. |
| `canvas:particle_field({ time, count, seed, vx, vy, osc_ax, osc_ay, osc_fx, osc_fy, z_min, z_max, palette, glyphs, far_glyphs })` | Deterministic multi-depth parallax particle distribution with Z-occlusion. |

### Examples (Composing Concepts Purely in Lua)

#### 1. Building a Branching Structure from Tapered Segments
```lua
local segs = {
    { u0 = 0.80, v0 = 0.96, u1 = 0.78, v1 = 0.62, r0 = 0.025, r1 = 0.015, z = 2.2 },
    { u0 = 0.78, v0 = 0.62, u1 = 0.64, v1 = 0.45, r0 = 0.012, r1 = 0.005, z = 2.4 },
}
for _, s in ipairs(segs) do
    canvas:tapered_segment({
        u0 = s.u0, v0 = s.v0, u1 = s.u1, v1 = s.v1,
        r0 = s.r0, r1 = s.r1, z = s.z,
        color_dark = "#1F111A", color_mid = "#4E2D3A", color_lit = "#8C5B6C",
        ramp = "M%#H=;:|",
    })
end
```

#### 2. Creating a Moving Vector Field and Applying It Selectively
```lua
canvas:set_field({ speed = 1.0, amplitude = 0.015, frequency = 3.5, turbulence = 0.4, bias_x = -0.3 })
local dx, dy = canvas:sample_field(0.75, 0.40, ctx.time)
canvas:shaded_ellipsoid({ u = 0.75 + dx, v = 0.40 + dy * 0.5, rx = 0.12, ry = 0.08, z = 2.8 })
```

#### 3. Constructing a Layered Backdrop from Gradients, Heightfields & Wave Bands
```lua
canvas:gradient_fill({
    axis = "vertical", z = 0.0, cache_tag = 1,
    stops = { { t = 0.0, color = "#0D0B1F" }, { t = 0.6, color = "#6C3460" }, { t = 1.0, color = "#C87E96" } },
})
canvas:heightfield({
    seed = 1, base_y = 0.74, z = 0.4, color = "#281B3F", edge_color = "#5A4078",
    peaks = { { u = 0.42, height = 0.24, width = 5.5, indent = 0.01 } },
})
canvas:wave_band({ time = ctx.time, u_min = 0.22, u_max = 0.62, top_v = 0.76, bottom_v = 0.86, z = 0.75 })
```

#### 4. Creating Multi-Depth Particles with Custom Motion
```lua
canvas:particle_field({
    time = ctx.time, count = 64, seed = 42,
    vx = -0.07, vy = 0.04, osc_ax = 0.018, osc_ay = 0.008,
    z_min = 0.5, z_max = 4.5,
    palette = { "#FFE6F2", "#F7A8C6", "#D974A2" },
    glyphs = { ".", ",", "'", "*", "+" },
})
```

#### 5. Volumetric ASCII Shading with Generic Directional Lighting
```lua
canvas:set_light({
    direction = { x = -0.7, y = -0.55, z = 0.45 },
    ambient = 0.25, intensity = 1.05, color = "#FFE8D8",
})
canvas:shaded_ellipsoid({
    u = 0.5, v = 0.45, rx = 0.15, ry = 0.10, z = 2.0,
    occlusion = 0.9, density = 0.92,
    palette = { "#3B1B40", "#9E4278", "#E684B0", "#FFE6F2" },
    ramp = ".,:;-~=+*#%@",
})
```

#### 6. Composing an Independent Sci-Fi Nebula & Orbital Scene (Zero Domain Bias)
```lua
local M = {}
function M.render(canvas, ctx)
    local t = ctx.time
    canvas:set_light({ direction = { x = 0.6, y = -0.5, z = 0.6 }, ambient = 0.20, intensity = 1.1 })
    canvas:gradient_fill({
        axis = "vertical", z = 0.0, cache_tag = 77,
        stops = { { t = 0.0, color = "#050714" }, { t = 1.0, color = "#101830" } },
    })
    canvas:scatter_points({ time = t, count = 90, seed = 9, color = "#D8E8FF", glyphs = { ".", "+", "*" } })
    canvas:radial_field({
        u = 0.32, v = 0.35, radius = 0.08, halo_radius = 0.28,
        inner_color = "#70F0FF", outer_color = "#2458A8", halo_color = "#4080FF", z = 1.0,
    })
    canvas:shaded_ellipsoid({
        u = 0.68, v = 0.52, rx = 0.18, ry = 0.11, z = 1.5,
        palette = { "#1A1038", "#482480", "#8A46C8", "#D8A8FF" },
        noise_phase = t * 0.3,
    })
    canvas:particle_field({
        time = t, count = 50, seed = 3, vx = 0.14, vy = -0.02,
        palette = { "#70F0FF", "#B8D8FF" }, glyphs = { ".", "-", "=" },
    })
end
return M
```
