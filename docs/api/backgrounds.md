# Backgrounds

`egotop.background(options)` configures the dedicated background canvas rendered behind all containers.

## Signature

```lua
egotop.background({
    color = "#141226",        -- optional: "#RRGGBB", named color, "transparent", or "" (theme default)
    opacity = 1.0,            -- optional: 0.0..=1.0
    gradient = {              -- optional: vertical or horizontal base gradient
        direction = "vertical",
        colors = { "#100E26", "#5E3454", "#D88C9A" },
    },
    effect = {                -- optional: single animated Lua background canvas script (string or table)
        name = "sakura_landscape",
        fps = 24,
        speed = 1.0,
        density = 0.85,
    },
    effects = { ... },        -- optional: ordered list of animated Lua background canvas layers
})
```

## Layering & Ownership

- Background effects run on the dedicated background `CanvasBuffer` behind every container.
- Containers with `transparent = true` and `effects = "allow"` let the animated background shine through without allowing the background to overwrite container foreground text or borders.
- Lua background effect modules are resolved from the active configuration's isolated `effects/` directory first, falling back to built-in `lua/effects/`.
- See `packages/sakura/` for a complete example combining an animated Japanese Sakura landscape (`effects/sakura_landscape.lua`) with a 3-panel translucent telemetry dashboard.
