# Lua effects and Canvas scripts

Egotop uses isolated Lua Canvas instances for visual effects. A Canvas instance owns a private Lua VM and drawing buffer, updates on its configured frame schedule, and is composited by the Rust renderer. This prevents a script from writing directly into another container's Canvas or the terminal's global buffer.

There are two important uses:

- **Background effect:** an ongoing effect on the screen-sized background surface.
- **Container Canvas:** a script or inline callback attached to one container.

The runtime validates resource slot types. A Lua module marked `background` is not automatically assignable to a container Canvas, and an `intro` module is not a background effect. Built-in background effects and the current container Canvas examples live in `lua/effects/`; Lua intro modules live separately in `lua/animations/`. User scripts are resolved from the configured `animations/` and `effects/` roots. A module's explicit `type` declaration determines its slot.

## Module contract

A Lua Canvas/effect module returns a table with a `setup(options)` function or a table implementing the expected callbacks. The setup function returns the module state table. The instance invokes the available lifecycle callbacks:

- `init(ctx)` once after the instance is created;
- `update(dt, elapsed, ctx)` for updates;
- `render(canvas, ctx)` to draw into its private surface;
- `on_resize(width, height, ctx)` or the supported `resize(ctx)` callback when the dimensions change.

The context includes owner identity, dimensions, aspect/cell-aspect/detail hints, timing values, state, resolved theme information, and the current `sys`/`metrics` snapshot. Canvas methods are documented in [Rendering](rendering.md).

## Configured fields and state

Container definitions can pass a `fields` sequence. Those strings are copied into `ctx.state.fields` for an inline callback instance. This is the supported way to pass small declarative values into a serialized inline callback; lexical upvalues from the original config VM are not retained.

## Background effect selection

Use the interactive commands to inspect and select runtime effects:

```text
:background list
:background set matrix
:background add starfield
:background pause
:background resume
:background remove starfield
:background stop
```

The background command can resolve named Lua Canvas modules, native background effect kinds, and packages with background tracks/layers. It is separate from `egotop.background({ color = ..., opacity = ... })`, which only sets the static background base and clears configured effect/layer state.

## Error behavior and isolation

Each effect/Canvas instance retains its own runtime error information. A failing script does not receive another Canvas handle. The Rust component/runtime manager owns instance creation, resize, update, clear, and render lifecycle. The renderer clips and composites its buffer into the owner's surface.

For programmable startup animation modules, which have additional scheduling helpers and output-layer controls, see [Animations](animations.md).
