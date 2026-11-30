# Animations

Egotop has three distinct animation mechanisms. They share some rendering utilities, but they have different module types, configuration formats, and lifecycles:

1. **Lua intro modules** provide programmable startup or entry presentations.
2. **Lua Canvas modules** draw inside one container and run as that container's content.
3. **Declarative TOML animation packages** describe native scene timelines, geometry, text, particles, backgrounds, or transitions.

Choose a mechanism by the job it performs. A Lua intro is not a container Canvas, and a TOML scene is not a Lua module.

## 1. Lua intro modules

Lua intro modules are loaded into `LuaAnimationRuntime` and are used for startup/entry presentation. Bundled modules live in `lua/animations/`; user modules are placed in `~/.config/egotop/animations/`. A module must declare the expected slot type (`intro`) in its module source.

The configured `startup_animation` name is checked against both the native TOML transition catalog and the Lua intro module slot. If a valid Lua intro module with that name exists, the app runs it and stops the native transition player; otherwise, the native transition package can provide the startup reveal. The `:intro` command specifically selects, replays, or disables a Lua intro module:

```text
:intro curtains
:intro set matrix_boot
:intro replay
:intro off
```

An intro is a finite or self-terminating presentation. It is not a persistent background effect or a container's main content.

### Module structure

A Lua animation module returns a table with a `setup(api)` function, or a table with `render` and/or `update` functions directly. `setup(api)` may return a state table containing:

- `render` and/or `update` callback functions;
- optional `layer` (`background`, `boxed`, or `overlay`), `title`, and `description`;
- optional `fps` (limited to `1..60` by this runtime);
- optional `duration` in seconds or `duration_ms` in milliseconds.

The animation runtime owns the Canvas and calls the module lifecycle. It creates a separate Lua VM for an animation instance.

### Animation API passed to `setup(api)`

| Member | Signature / type | Behavior |
| --- | --- | --- |
| `name`, `description` | string | Animation identity and description. |
| `canvas` | Canvas userdata | Isolated drawing surface owned by the runtime. |
| `sys()`, `metrics()` | functions | Return a current system metrics snapshot. |
| `elapsed_ms()` | function | Elapsed animation time in milliseconds. |
| `dt()` | function | Current frame delta in seconds. |
| `finish()` | function | Mark the animation as finished and complete the reveal. |
| `figlet(text, font_name?)` | function | Return FIGlet lines; the font defaults to `Standard`. |
| `lerp_color(a, b, t)` | function | Interpolate two color strings and return a hex color. |
| `every(interval_ms, callback)` | function | Schedule a repeated callback; the interval is clamped to at least 16 ms. |
| `after(delay_ms, callback)` | function | Schedule a one-shot callback; the delay is clamped to at least zero. |
| `tween(spec)` | function | Schedule numeric interpolation. `from` defaults to `0`, `to` to `1`, and `duration_ms` to `500` (minimum `1`). Supports `easing`, `on_update`, and `on_complete`. |
| `sequence(steps, on_done?)` | function | Schedule sequential steps. Each step supports `duration_ms` (default `200`, minimum `1`), `easing`, `on_start`, and `on_update`. |
| `parallel(functions)` | function | Calls each function in the supplied sequence immediately. It is not a concurrent task scheduler. |
| `reveal(progress)` | function | Set reveal progress, clamped to `0..1`. Also exposed as `api.ui.reveal(progress)`. |
| `ui.reveal` | function | Alias of `reveal`. |
| `layer(name)` | function | Select `background`, `boxed`, or `overlay` composition layer. |
| `box_title(title?)` | function | Set or clear the boxed layer title. |
| `math` | table | Math and color helpers described in [Rendering](rendering.md). |

Unknown easing names used by the Lua animation scheduler fall back to linear. The runtime's effective update rate is constrained by configured animation FPS and the Lua intro limit of `1..60` FPS.

### Animation callback context

Lifecycle callbacks receive a context table with Canvas identity/dimensions, `cell_aspect`, `aspect`, `lod`, `dt`, `t`, `time`, `elapsed`, `fps`, `state`, theme, metrics (`sys` and `metrics`), `reveal(progress)`, `finish()`, and math helpers. This callback context is not the same table as the `api` object passed to `setup`.

## 2. Lua Canvas modules for containers

A Canvas module is a per-container drawing resource, not an intro. Assign one with `:canvas <container-id> <script-name>` or declare it through `content = egotop.canvas("name")`. Its module must declare the `canvas` slot type.

Bundled Canvas examples live in `lua/effects/` (including `delorean` and `christmas_tree`). User Canvas modules can be stored in the supported user `animations/` or `effects/` resource directories, but the module must explicitly declare `type = "canvas"`. Slot validation prevents an intro-only module from being assigned as a container Canvas.

For inline container callback signatures and Canvas methods, see [Containers](containers.md) and [Rendering](rendering.md). For background effect modules, see [Effects](effects.md).

## 3. Declarative TOML animation packages

TOML packages describe native transitions or complete scenes. They are parsed into `AnimationDefinition` values, validated by the native loader, and evaluated by the animation timeline/scene system. The built-in package manifests are embedded from `assets/animations/`; user packages are loaded from `~/.config/egotop/animations/`.

The catalog contains two broad groups:

- **Transition definitions** are used by the native startup transition player and are not exposed as independent entries in the user scene picker. They can provide a startup reveal when a same-named Lua intro module is not selected.
- **Scene and composite definitions** can be selected through `:animation play <name>`.

This native TOML path is declarative; it does not execute arbitrary Lua or shell code. Use Lua modules when the desired behavior requires callbacks or custom computation.

### Package installation formats

A user package can be installed in either of these forms:

**Directory package** (required when the manifest references external assets):

```text
~/.config/egotop/animations/my-scene/
├── animation.toml
└── assets/
    ├── emblem.txt
    └── frame.txt
```

**Standalone manifest** (must not reference external files):

```text
~/.config/egotop/animations/my-scene.toml
```

For a directory package, the manifest must be named `animation.toml`. Paths in `asset` fields are relative to that package directory. A standalone `.toml` file cannot load external assets; manifests that reference `asset` files are rejected in that form.

### Schema version 1: transition steps

Version 1 is the legacy `[[steps]]` sequence. It is still accepted and converted to the native track/timeline representation. The fields on each step are:

| Field | Type | Default / allowed values |
| --- | --- | --- |
| `effect` | string | `fade`; `crt_line`, `curtains`, `slide`, `matrix_scramble`, `flash`, `cursor_expand`, `pause` are also recognized. |
| `duration_ms` | integer | `400` milliseconds. |
| `easing` | string | `ease_in_out`; `linear`, `ease_in`, `ease_out`, `ease_in_out`. |
| `target` | string | `window`; `screen`, `content`, `overlay`, `background`. |
| `direction` | string | `center`; `left`, `right`, `top`, `bottom`. |
| `color` | string | Optional color. |
| `chars` | string | Optional character set for scramble effects. |
| `intensity` | number | `1.0`. |

Example:

```toml
schema_version = 1
name = "my-boot"
display_name = "My Boot"

[[steps]]
effect = "crt_line"
duration_ms = 300
easing = "ease_out"
target = "window"
color = "#39FF88"

[[steps]]
effect = "fade"
duration_ms = 450
target = "content"
```

A version 1 manifest must contain at least one `[[steps]]` entry. The parser also accepts version metadata at the root or in `[animation]`; the documented form above keeps it simple.

### Schema version 2: scenes and timelines

Version 2 adds layers, multiple tracks, keyframes, geometry morphing, animated text, ASCII sprites, particles, and composable background layers. The metadata can be written in `[animation]` (recommended) or in compatible root-level fields.

The following is a compact scene manifest using actual parser field names and enum values:

```toml
[animation]
name = "hello-scene"
display_name = "Hello Scene"
author = "you"
description = "A shape and a line of animated text."
schema_version = 2
duration_ms = 2400
fps = 30
speed = 1.0
mode = "scene"
target = "screen"

[animation.loop]
mode = "ping_pong"
count = 0
interval_ms = 0

[[layers]]
id = "main"
z_index = 10
visible = true
opacity = 1.0

[[backgrounds]]
effect = "starfield"
z_index = 0
density = 0.5
speed = 0.8
opacity = 0.65
color = "#39FF88"
secondary_color = "#00D9FF"

[[tracks]]
id = "orbit"
type = "shape"
layer = "main"
primitive = "polygon"
sides = 6
renderer = "braille"
position = ["center", "42%"]
size = [24, 12]
stroke = true
fill = false
color = "#39FF88"
rotation = 0.0

[[tracks.keyframes]]
at_ms = 0
rotation = 0.0
scale = 0.8

[[tracks.keyframes]]
at_ms = 2400
rotation = 360.0
scale = 1.1
easing = "ease_in_out"

[[tracks]]
id = "caption"
type = "text"
layer = "main"
text = "HELLO FROM EGOTOP"
text_effect = "wave"
direction = "center"
position = ["center", "72%"]
palette = ["#39FF88", "#00D9FF"]

[[tracks.keyframes]]
at_ms = 0
opacity = 0.2

[[tracks.keyframes]]
at_ms = 2400
opacity = 1.0
```

#### Animation metadata and loop settings

| Field | Type | Default / allowed values |
| --- | --- | --- |
| `name` | string | `custom`; a directory package with this default name uses its folder name. |
| `display_name`, `author`, `description` | string | Optional display metadata. |
| `schema_version` / `version` | integer | `1`; supported values are `1` and `2`. |
| `duration_ms` | integer | Inferred from track keyframes or transition durations; otherwise at least `500` ms. |
| `fps` | integer | `30`; valid range `1..=120`. |
| `speed` | number | `1.0`; clamped to `0.1..=10.0`. |
| `target` | string | `screen`; `screen`, `window`, `content`, `overlay`, `background`. |
| `mode` | string | Inferred as `transition` when all tracks are transitions and there are no backgrounds; otherwise `scene`. Explicit values: `scene`, `transition`, `composite`. |
| `[animation.loop].mode` | string | `once`; `infinite`, `repeat`, `ping_pong`. |
| `[animation.loop].count` | integer | `0`; the maximum cycle count for `repeat` or `ping_pong`; `0` means unbounded for `ping_pong`, and `repeat` also continues indefinitely when count is `0`. |
| `[animation.loop].interval_ms` | integer | `0`; delay between cycles. |

For `ping_pong`, each completed forward or reverse pass counts as a cycle in the runtime. `once` is the default and plays one pass.

#### Layers

Each `[[layers]]` entry defines a named composition layer:

| Field | Type | Default |
| --- | --- | --- |
| `id` | string | `default` |
| `z_index` | integer | `10` |
| `visible` | boolean | `true` |
| `opacity` | number | `1.0` |

Tracks can refer to a layer by its `id`. The layer's visibility and opacity affect its tracks. A track whose `layer` does not resolve uses its own `z_index` and default layer visibility/opacity.

#### Tracks

The `type` field selects what a track draws:

| Track type | Purpose | Important fields |
| --- | --- | --- |
| `shape` | A geometric contour. | `primitive`, `sides`, `renderer`, `position`, `size`, `stroke`, `fill`, `stroke_char`, `fill_char`, `path`. |
| `text` | Animated text. | `text`, `text_effect`, `direction`, `palette`, `chars`. |
| `ascii` | A static or keyframed text sprite. | `asset`, `sprite`, `frames`, `frame`. |
| `particles` | A procedural character particle field. | `count`, `chars`, `direction`, `speed`, `intensity`. |
| `transition` | A transition effect step. | `effect`, `target`, `transition_direction`, `start_ms`, `duration_ms`, `transition_easing`. |
| `background` | A track marker; background visuals are configured with `[[backgrounds]]`. | No separate drawable track is emitted for this type. |

Common track fields include `id`, `layer`, `z_index`, `visible`, `opacity`, `position`, `size`, `color`, `fill_color`, `rotation`, `scale`, `speed`, `intensity`, and `keyframes`. Most fields have serde defaults; notable defaults are `type = "shape"`, `id = "track"`, `visible = true`, `opacity = 1.0`, `position = ["center", "center"]`, `size = [20, 12]`, `rotation = 0`, `scale = 1`, `speed = 1`, and `intensity = 1`.

Shape-specific defaults are `primitive = "circle"`, `sides = 6`, `renderer = "braille"`, `fill = false`, `stroke = true`, `stroke_char = "*"`, and `fill_char = "#"`. Supported primitives are `circle`, `square`, `rectangle`, `triangle`, `polygon`, `line`, and `path`. Polygon sides are clamped to at least 3 by the geometry layer; the loader's path point limit is 128. The `path` coordinates are normalized pairs in object space. Contours are resampled to 64 points for morphing.

Supported geometry renderers are `braille` (2 × 4 subcells per terminal cell), `block` and `quadrant` (2 × 2), and `ascii` (one character cell). `rotation` is in degrees. The Braille renderer requires a terminal/font that can display Braille characters; `ascii` is the lower-detail fallback.

#### Coordinates

`position` and `size` are two-element arrays. Each element accepts a number or a string:

- A number is a terminal-cell value.
- A percentage such as `"50%"` is relative to the current scene width or height.
- `"center"` / `"middle"` anchors to the center.
- `"left"`, `"top"`, or `"start"` anchors to the start of the axis.
- `"right"`, `"bottom"`, or `"end"` anchors to the end.
- `"cursor"` uses the cursor coordinate when available and falls back to the center otherwise.

For a `size` axis, a percentage scales against the scene span. Anchor strings used for size resolve to half the scene span; use explicit numbers or percentages when a precise size is needed.

#### Keyframes and easing

A `[[tracks.keyframes]]` table can override track state at `at_ms`. The supported keyframe fields are `shape`, `sides`, `path`, `position`, `size`, `color`, `fill_color`, `rotation`, `scale`, `opacity`, `intensity`, `speed`, `visible`, `text`, `frame`, `transition`, and `easing`.

`transition` supports `morph`, `snap`, and `fade`. `easing` accepts `linear`, `ease_in`, `ease_out`, `ease_in_out`, or a cubic Bézier string such as `"cubic_bezier(0.25, 0.1, 0.25, 1.0)"`. It also accepts a table such as `{ type = "cubic_bezier", points = [0.25, 0.1, 0.25, 1.0] }`. The two x control points are clamped to `0..1`; y control points are not clamped.

#### Animated text

`text_effect` supports `none`, `typewriter`, `fade`, `reveal`, `wave`, `glitch`, `color_cycle`, `char_by_char`, `scroll`, and `pulse`. `direction` supports `left`, `right`, `up`, `down`, and `center`. `palette` is an array of color strings; `chars` supplies a character pool for effects that need one. `speed`, `intensity`, and `opacity` control playback and appearance.

#### Background layers

Each `[[backgrounds]]` table is a separate composable background layer. Supported `effect` values are:

- `matrix_rain` (`matrix` alias)
- `starfield` (`stars` alias)
- `particles` (`particle` alias)
- `waves` (`wave` and `water` aliases)
- `noise` (`plasma` alias)
- `gradient` (`aurora` alias)
- `floating_chars` (`floating` and `chars` aliases)
- `custom_ascii` (`ascii` alias)
- `scanlines` (`crt` alias)
- `none` (`off` alias)

Other fields are `z_index`, `visible`, `opacity`, `speed`, `density`, `intensity`, `color`, `secondary_color`, `chars`, `direction`, `asset`, `sprite`, and `region`. Defaults are `z_index = 0`, `visible = true`, `opacity = 1.0`, `speed = 1.0`, `density = 0.6`, and `intensity = 0.75`. A `region` accepts `x`, `y`, `width`, `height`, and `unit` (`percent` by default or `cells`).

#### ASCII and particle tracks

An `ascii` track can use inline `sprite` text, a list of `frames`, or an `asset` path. Keyframes can change the selected `frame`. A `particles` track uses `count` (default `36`, maximum `500`), `chars`, `direction`, `speed`, `intensity`, `color`, and `fill_color` to generate a procedural field.

### Easing reference

| Easing | Behavior |
| --- | --- |
| `linear` | Constant interpolation rate. |
| `ease_in` | Starts slowly and accelerates. |
| `ease_out` | Starts quickly and decelerates. |
| `ease_in_out` | Slow at both ends, faster in the middle. |
| `cubic_bezier(x1, y1, x2, y2)` | Uses a cubic Bézier timing curve. |

A cubic Bézier curve can be supplied as a string or the `{ type = "cubic_bezier", points = [...] }` table form.

### Loader limits and asset safety

The native loader validates package metadata and assets before catalog registration. Current limits are:

| Resource | Limit |
| --- | ---: |
| Schema versions | `1..=2` |
| FPS | `1..=120` |
| Declared duration | At most `300,000 ms` (five minutes) |
| Layers | At most `16` |
| Tracks | At most `32` |
| Background layers | At most `8` |
| Keyframes per track | At most `64` |
| Particle count per track | At most `500` |
| Path points per track or keyframe | At most `128` |
| Individual asset file | At most `65,536` bytes |
| `animation.toml` package manifest | At most `131,072` bytes |

Asset references must be relative. They cannot contain parent-directory traversal, a URL scheme, backslashes, absolute paths, or a path longer than 128 characters. Directory packages are canonicalized; resolved files must remain inside the package root, including when symlinks are involved. Assets must be regular UTF-8 text files. Standalone TOML files are rejected when they refer to external assets.

These are loader safety limits, not recommended performance targets. A large number of animated tracks or high update rates can still be expensive to render in a terminal.

## Runtime commands

- `:animation list` lists scene/composite packages; transition-mode packages are filtered out.
- `:animation play <name>` selects a scene/composite package and starts its native timeline. The app also attempts to load a same-named Lua intro module, if one exists, so a package may have a companion Lua presentation.
- `:animation pause` and `resume` pause/resume the active native timeline and any active Lua animation instance. `stop` stops both.
- `:animation restart` restarts the native timeline. `:animation speed <value>` changes its playback speed (clamped to `0.1..=10.0`).
- `:intro <name>` validates and runs a Lua module in the `intro` slot; `:intro replay` replays the configured Lua intro; `:intro off` disables it. This command does not select a TOML scene package.
- `:canvas <container-id> <name|off|pause|resume>` controls a container Canvas module.

Built-in TOML transition entries and scene entries are embedded in `src/animation/transition.rs`. Lua intro modules and container Canvas modules are loaded through their own Lua resource slots. See [Input and commands](input.md), [Runtime](runtime.md), and [Effects](effects.md) for the related controls and resource paths.
