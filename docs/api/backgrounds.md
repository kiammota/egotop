# Backgrounds

The background is a screen-sized visual surface behind containers. It is not a container, does not take part in container layout, and has an independent lifecycle and border setting.

## Public Lua base-background API

`egotop.background(options)` currently parses only `color` and `opacity`:

```lua
egotop.background({ color = "#101820", opacity = 0.9 })
```

- `color`: non-empty string selects a solid base color. An empty string returns to the active theme background. An omitted key—or `color = nil`, which Lua removes from the table—leaves the previously stored base color value unchanged.
- `opacity`: number clamped to `0..1`; omitted value keeps the previous opacity.

Calling this function resets configured background effects, presets, and layer state and selects the static base-background path. It does not parse `base`, `effects`, `layers`, `speed`, `density`, `enabled`, `preset`, or `border` fields. Older documents and examples that show those keys inside `egotop.background()` do not match the current parser.

There is a stale call in the embedded default file, `lua/egotop.lua`: it passes `base = { type = "theme", opacity = 1.0 }`. The current parser ignores that `base` table. The call still performs the reset described above, sets the base kind to solid, and leaves the existing color and opacity values unchanged because `color` and `opacity` are omitted. This is an implementation inconsistency, not an alternate supported API.

## Runtime background commands

The interactive command line provides a separate path for ongoing effects:

```text
:background list
:background set matrix
:background add starfield
:background remove matrix
:background speed 1.5
:background pause
:background resume
:background toggle off
:background stop
```

A named Lua module is resolved in the background slot; recognized native background layer kinds can also be selected. A declarative animation package can contribute background layers when it defines them. `set` replaces the current background effect/layer selection; `add` adds a layer. The speed command accepts values from `0.05` to `10.0` (the runtime clamps the stored speed to its supported range). `stop` clears current effects and disables the background pipeline.

Lua background scripts are modules in the background slot, typically under `~/.config/egotop/effects/`. The embedded modules live in `lua/effects/`. Slot validation is distinct from intro and per-container Canvas scripts; see [Effects](effects.md).

## Background layers and native effects

The Rust background pipeline has native layer descriptors used by runtime commands and declarative animation packages. A descriptor contains an effect kind and properties such as visibility, opacity, speed, density, intensity, z-index, colors, character sets, direction, asset/sprite, and a region.

The native effect kinds include Matrix Rain, Starfield, Particles, Waves, Noise, Gradient, Floating Characters, Custom ASCII, Scanlines, and None. A layer's supported subset of properties depends on its effect kind. Regions can be expressed in terminal cells or percentages by the native layer schema. These are runtime/package structures, not fields accepted by the simple `egotop.background()` function.

## Composition and isolation

The background is composed behind the container regions. Container exclusion/isolation policies determine where global effects may appear. Canvas instances have private drawing buffers; the renderer owns final composition and clipping. The background has an independent border configuration and does not inherit `egotop.config({ border = ... })`.

For animation-package background tracks and resource paths, see [Animations](animations.md) and [Runtime](runtime.md).
