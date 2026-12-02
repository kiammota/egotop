# Backgrounds & Effects

[← Metrics & Snapshots](metrics.md) · [Lua API Index](README.md) · [Animations & Intros →](animations.md)

## `egotop.background(options)`

Configures the full-screen base background color, opacity, gradient, and procedural background effect(s).

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `color` | `string` | No | Theme background | Base hex color (`"#RRGGBB"`) or `"transparent"`. |
| `opacity` | `number` | No | `1.0` | Background opacity (`0.0..=1.0`). |
| `gradient` | `table` | No | `nil` | Optional background gradient configuration. |
| `effect` | `table\|string` | No | `nil` | Single procedural background effect: `{ name, fps, speed, density, color, ... }`. |
| `effects` | `table` | No | `nil` | Array of layered procedural background effects. |

- **Returns**: `nil`.
- **Errors**: Rejects unknown keys.

```lua
egotop.background({
    color = "#141226",
    opacity = 1.0,
    effect = {
        name = "sakura_landscape",
        fps = 24,
        speed = 1.0,
        density = 0.85,
    },
})
```

## Writing a Custom Background Effect Module

Place a Lua module in `effects/<name>.lua` returning a table with optional `init(ctx)`, `update(dt, elapsed, ctx)`, `render(canvas, ctx)`, and `resize(w, h, ctx)`. See `packages/sakura/effects/sakura_landscape.lua` for a complete procedural landscape built using `gradient_fill`, `radial_field`, `heightfield`, `tapered_segment`, `shaded_ellipsoid`, `wave_band`, and `particle_field`.
