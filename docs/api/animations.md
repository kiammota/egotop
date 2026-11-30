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
