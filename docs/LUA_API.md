# Egotop Lua API

This document describes the Lua interface implemented by the current Egotop runtime. The main configuration file is `~/.config/egotop/egotop.lua`. Lua is used to describe the dashboard, select animations and themes, and decide how collected data is presented. Rust owns terminal I/O, system collection, layout calculation, scheduling, and the isolated drawing surfaces.

The important distinction is that a Lua declaration is not necessarily a renderer. Registering a container stores its definition; activating it makes it eligible for layout. A `Canvas` declaration becomes visible only when it has an inline callback or a resolvable canvas script. The built-in telemetry panel follows this model and is implemented in Lua.

## 1. Introduction and design philosophy

Egotop treats the dashboard as a composition of independent visual units. The background is a separate surface behind the dashboard. Containers occupy layout regions. Each Canvas callback receives a private drawing surface rather than a global terminal buffer. Startup animations, background effects, and panel animations are separate runtime slots because they have different lifetimes and rendering responsibilities.

Rust collects system data and exposes snapshots. Lua decides which fields matter, how they should be formatted, and where they should be drawn. This keeps platform-specific collection out of presentation code while allowing panels to be replaced or customized without changing the collector.

The API is declarative during configuration. Calls such as `egotop.config`, `egotop.theme`, and `egotop.background` update the configuration bundle while `egotop.lua` is being evaluated. The runtime then builds the terminal UI from that bundle. They are not an interactive Lua console and do not provide a general-purpose live scripting session.

### Global container borders

`egotop.config({ border = { ... } })` defines the default border for every container. This setting belongs to the application configuration because border visibility and style are shared presentation policy, not mandatory data each container must repeat. A container without a `border` key inherits this global table.

```lua
egotop.config({
    border = {
        enabled = true,
        style = "rounded",
        color = "#39FF88",
    },
})
```

The global table accepts `enabled`, `style`, `color`, and `title`. When a border table is supplied, `enabled` defaults to `true`. Supported styles are `rounded`, `plain` (also `solid`), `double`, `thick`, `ascii`, and `none`. If `style` is omitted, the active theme's border style is used. The global configuration defaults to disabled when no `border` table is supplied, preserving the no-border behavior of configurations that do not opt in.

A container may provide a complete local replacement. It does not mutate the global table or affect other containers:

```lua
registry:register("featured", {
    title = "Featured",
    border = { style = "double", color = "#FFC857" },
})

registry:register("quiet", {
    title = "Quiet",
    border = { enabled = false },
})
```

Precedence is: an explicit per-container `border` table replaces the global border table; otherwise the container inherits the global table. `enabled = false` is an explicit disable and is distinct from omitting `border`. A local table with no `enabled` field defaults to enabled. The optional `container_styles` border fields are applied after this choice: `border_style` and `border_color` are runtime style overrides for that container.

## 2. Lua API architecture

The standard configuration entrypoint is `~/.config/egotop/egotop.lua`. Lua modules are resolved from Egotop's bundled `lua/` directory and the user's configuration directory. The conventional user directories are:

```text
~/.config/egotop/
├── egotop.lua
├── themes/
├── effects/
├── animations/
└── fonts/
```

Themes are ordinary Lua modules that return a table or expose `setup()`. Background effects live in `effects/`. Startup and scene animations live in `animations/`. Font modules live under `fonts/` and are consumed by Egotop's typography facilities; they are not Canvas renderers.

The API has four layers:

1. `egotop.*` functions configure application state or construct declarations.
2. The container registry stores definitions, builds an optional mosaic tree, and activates IDs.
3. Rust computes the final rectangles and creates isolated Canvas instances for the active units that need them.
4. Lua callbacks draw into those canvases using `canvas` and read the callback's `ctx`.

A registry's `register()` method does not activate a container. A registry's `layout()` method describes spatial relationships but does not activate containers either. `start()` is the activation step. The older flat `egotop.layout()` path remains available for simple dashboards and does not support a nested `children` tree.

### A complete minimal configuration

This is a complete `~/.config/egotop/egotop.lua` file. It creates a one-line Header, a telemetry Canvas, and a one-line Footer without requiring a separate registry or animation module:

```lua
egotop.config({
    name = "egotop",
    refresh_rate_ms = 1000,
    animation_fps = 30,
    border = { enabled = true, style = "rounded" },
})

egotop.header({
    enabled = true,
    format = "{name}  |  {time}  |  CPU {cpu}%  |  RAM {mem}%",
})

egotop.footer({
    enabled = true,
    text = "System telemetry",
    icon = "dots",
})

egotop.layout({
    padding = 1,
    gap = 1,
    containers = {
        { id = "header", kind = "header", region = "top", height = 1, transparent = true, border = { enabled = false } },
        {
            id = "system",
            title = "System",
            content = egotop.telemetry({ "os", "host", "uptime", "cpu", "ram" }),
        },
        { id = "footer", kind = "spinner", region = "bottom", height = 1, transparent = true, border = { enabled = false } },
    },
})
```

The configuration functions set presentation and refresh settings; `egotop.layout()` supplies the actual component instances. `egotop.header()` and `egotop.footer()` do not create those instances themselves.

Canvas callback functions declared inline are serialized as Lua bytecode and loaded in a separate Lua VM. Do not rely on captured local variables or local helper functions declared outside the callback: those upvalues are not copied into that VM. Define helpers inside the callback, use globals/modules available in that VM, or pass data through the container declaration's `fields` property, which is copied to `ctx.state.fields`.

## 3. Background

The background is not a container. It owns a screen-sized Canvas surface rendered behind containers and does not participate in the container registry or mosaic geometry. This separation prevents background effects from consuming layout space or inheriting panel clipping.

### Base surface

`egotop.background({ ... })` configures the background. Its `base` table accepts:

| Property | Meaning |
| --- | --- |
| `type` | `"theme"`, `"transparent"`, `"solid"`, or `"gradient"`. |
| `color` | Solid base color. Supplying a non-transparent color without `type` selects `solid`. `"transparent"` selects transparency. |
| `opacity` | Base opacity, clamped to `0..1`. |
| `gradient` | Gradient definition with `direction` (`"horizontal"` or `"vertical"`) and either `colors = { ... }` or `from` plus `to`. At least two colors are required. |

When `type` is omitted, a supplied `color` chooses the solid mode, and a valid `gradient` chooses the gradient mode when no color is supplied. An explicit `type` takes precedence. Selecting `type = "theme"` clears a previous transparent/solid mode and returns the base to the active theme background.

Top-level `speed` is clamped to `0.1..10`; `density` is clamped to `0.05..1`; `enabled` toggles the background pipeline; `preset` selects or clears the current preset; and `border` configures only the background surface (container defaults are configured by `egotop.config`). Omitting a property leaves its existing value unchanged. Supplying a new `effects` table replaces the configured Lua-effect list, including clearing the prior list when the supplied list is empty.

### Lua effect modules

The `effects` property is a sequence of effect specifications. Each item has a `name`, optional `fps`, and optional `options` table:

A real effect specification looks like this:

```lua
egotop.background({
    effects = {
        {
            name = "matrix",
            fps = 30,
            options = {
                density = 0.6,
                speed = 1.2,
                color = "#39FF88",
                head_color = "#D8FFE8",
                charset = "01アカ",
                spacing = 1,
                char = "*",
                count = 80,
            },
        },
    },
})
```

`options` supports `density`, `speed`, `color`, `head_color`, `charset`, `spacing`, `char`, and `count`. Missing values use the effect defaults. The effect name is resolved as a Lua effect module. The effect pipeline is replaced by the supplied list; multiple entries can be used to layer effects.

### Native background layers

`layers` is a separate list of Rust-defined background layer descriptors. It does not use the `effects` module format. A layer accepts `effect`, `visible`, `opacity`, `speed`, `density`, `intensity`, `z_index`, `color`, `secondary_color`, `chars`, `direction`, `asset`, `sprite`, and `region`. Numeric values are clamped by the parser: opacity `0..1`, speed `0.05..10`, density `0.05..1`, and intensity `0..2`.

`region` accepts `x`, `y`, `width`, `height`, and `unit`. The unit is `"cells"`/`"cell"` for terminal-cell coordinates; otherwise it defaults to `"percent"`. Missing region coordinates default to `(0, 0, 100, 100)`. The `effect` string must be one of the names understood by `BackgroundLayerKind::parse`; unknown names are ignored rather than creating an arbitrary new effect. Layers are ordered by `z_index`, from lower to higher values.

The renderer consumes only the properties meaningful to a particular effect. Matrix Rain uses `speed`, `density`, `color`, `secondary_color`, and `region`; Particles uses `speed`, `density`, `color`, `chars`, and `region`; Waves uses `speed`, `density`, `intensity`, both colors, and `region`; Scanlines uses `speed`, `intensity`, `color`, and `region`. Starfield uses `density`, `speed`, both colors, `direction`, and `region`. Noise and Gradient use `intensity`, both colors, and `region`. Floating Characters uses `density`, `speed`, both colors, `chars`, and `region`. Custom ASCII uses `asset` (looked up in the scene asset map) or, when no asset is resolved, the inline `sprite`; `direction`, `speed`, `color`, and `region` control its motion and appearance. Properties not listed for a given effect are accepted by the common descriptor but do not change that effect.

`visible = false` suppresses a layer. `opacity` is combined with the global background opacity and applied by legacy, Lua-backed, and procedural layers. `z_index` determines composition order; layers with the same value retain their configured relative order. Supplying a non-empty `effects` list selects the Lua-effect pipeline in preference to native `layers`; when no Lua effects are configured, native layers take precedence over the preset. The `effects` module list and `layers` native list are different configuration paths. Use Lua effect modules when custom Lua drawing behavior is needed. Use native layers for the built-in Rust effect kinds and their parameter set.

## 4. Containers and registry

A container is a rectangular dashboard unit. Rust owns the rectangle calculation; a container's Lua callback sees coordinates local to its own Canvas. Containers may have a title, border, background, gradient, opacity, dimensions, alignment, static text, or a Canvas renderer.

### Registry lifecycle

```lua
local registry = egotop.container_registry()

registry:register("system", {
    title = "System",
    kind = "canvas",
    render = function(canvas, ctx)
        canvas:text(0, 0, "System panel", ctx.theme.primary)
    end,
})

registry:layout({
    split = "horizontal",
    default_ratio = 0.5,
    children = { "system", "clock" },
})

registry:start({ "system" })
```

`egotop.container_registry()` returns a registry object with three colon methods:

- `registry:register(id, definition)` parses and stores a container definition. IDs must be non-empty and unique. It returns the ID. Registration does not make the container visible.
- `registry:layout(tree)` parses a mosaic tree, checks that every referenced ID is registered, rejects duplicate IDs, and stores the tree. Optional `gap`, `padding`, and `cell_aspect` on the root update the UI layout settings. `default_ratio` defaults to `0.5` and is clamped to `0.05..0.95`; `split` or `direction` supplies the default split direction.
- `registry:start(ids)` activates the supplied sequence of registered IDs. Duplicate or unknown IDs are errors. It returns no value.

Calling `egotop.container_registry()` opts the configuration into explicit activation. Until `start()` is called, the active list is empty. Definitions remain stored even when they are not active.

### Container definition properties

`register()` and `egotop.layout()` use the same container parser. The meaningful properties are:

| Property | Behavior |
| --- | --- |
| `id`, `name` | Container identifier. `register(id, ...)` sets `id` from its first argument. Flat layout generates `container_1`, `container_2`, etc. when neither is supplied. |
| `description` | Text exposed as `canvas.description` and `ctx.description`. |
| `visible` | Whether the definition participates in layout; defaults to the schema default. |
| `region` | `top`/`header`, `left`, `main`/`center`/`flow`/`body`, `right`, or `bottom`/`footer`. |
| `order`, `row` | Ordering/row hints consumed by the layout engine. |
| `width`, `height` | Number for fixed cells, or `"auto"`, `"fill"`, `"fill(n)"`, or a percentage such as `"35%"`. `fill(n)` is a relative fill weight. Invalid strings fall back to `auto`. |
| `min_width`, `max_width`, `min_height`, `max_height` | Optional cell bounds. |
| `padding` | Inner padding in cells. |
| `transparent` | Whether the panel background reveals what is behind it. |
| `align` | `left`, `center`, or `right` for supported text content. |
| `border` | Optional complete override of `egotop.config({ border = ... })`. When omitted, the container inherits the global border. When the table exists, `enabled` defaults to `true`; set `enabled = false` to disable this container even when the global border is enabled. Styles are `rounded`, `plain`, `double`, `thick`, `ascii`, or `none`. `title` defaults to the content title if omitted. |
| `color` | Foreground color for rendered content. |
| `background` | Solid background color, or `"transparent"` to reveal the layer behind it. |
| `gradient` | `{ direction, colors }` or `{ direction, from, to }`; direction is horizontal by default or vertical. At least two colors are required. |
| `opacity` | Panel opacity, clamped to `0..1`. |
| `font` | Typography font name used by text rendering. |
| `graph_style` | `bar` or `sparkline`; other strings fall back to sparkline. |
| `effects` | `allow`, `isolated`, or `exclude`. `allow` permits background effects to show through. `isolated` and `exclude` currently use the same exclusion-mask behavior. |
| `category` | `static`, `animated`, or `dynamic`. When omitted, the category is derived from `kind`. |
| `kind` or `type` | Component kind. `canvas`/`lua`/`shader` create Canvas content; `header` selects the Header renderer; `text` and `separator` have Rust static render paths. Legacy dynamic names such as `system`, `cpu`, `memory`, `network`, and `telemetry` do not have built-in Rust panel renderers; use a Canvas callback or `egotop.telemetry()`. An unrecognized kind falls back to `text`. |
| `title`, `text`, `preset`, `script`, `metric`, `separator_char`, `frames`, `fields` | Content-specific values. `fields` is also copied to an inline Canvas callback's `ctx.state.fields`. |
| `content` | A single content declaration (`{ kind = ..., text = ..., script = ..., fields = ... }`), a constructor such as `egotop.canvas()`/`egotop.telemetry()`, or a sequence of static text blocks. Sequences compose text only; they cannot combine Canvas/telemetry blocks. |
| `animation` | A script/style string, or a table with `fps`, `style`, `speed`, `density`, `loop_anim`, and `script`. A string sets both the content script and style. |
| `init`, `update`, `render`/`on_render`, `resize` | Optional inline Canvas callbacks. Defining any of them makes the container a Canvas component. `resize(ctx)` runs after Canvas dimensions change. |

`refresh_ms` is not currently parsed by the Lua container parser and has no supported effect. A `children` property on a container definition is rejected: containers are peers, and nesting belongs in the mosaic tree.

### Flat layouts and constructors

`egotop.layout({ ... })` remains a simpler alternative to the registry. It replaces the UI container list and resets the mosaic/active list. Its properties are `padding` (default `1`), `gap` (default `1`), `min_container_width` (default `22`), and `cell_aspect` (default `0.5`). Containers may be supplied under `containers = { ... }` or directly as a sequence on the table. A `children` tree is rejected; use `container_registry():layout()` or `egotop.mosaic()` for a mosaic.

`egotop.container(tbl)` returns the same table after rejecting a `children` key. It is a lightweight declaration helper, not an object factory or renderer. `egotop.canvas(script)` returns `{ kind = "canvas", script = script }`. `egotop.telemetry(fields)` returns a Canvas declaration with the built-in telemetry panel's callbacks and field selection. `egotop.distro_logo()` returns a static text declaration containing a small two-line ASCII logo. `egotop.options(items)` returns a static text declaration with each `{ label, cmd }` pair formatted as a left-aligned 12-character label followed by its command.

### Per-container style overrides

`egotop.container_styles({ [id] = style, ... })` stores style overrides by container ID. A style accepts `background` (`inherit`, `transparent`/`reset`, or a solid color), `foreground`, `border_color`, `border_style`, `gradient`, `opacity`, `effects`, and `animation`. These values are applied after global inheritance or a local border table; unspecified fields retain the resolved container presentation. Calling the function for an existing ID replaces that ID's override table rather than merging individual properties.

## 5. Canvas ownership and rendering

Each Canvas has one owner and one private `CanvasBuffer`. A container Canvas is clipped to that container's inner rectangle. A background Canvas covers the background surface. An animation Canvas belongs to that animation instance. Resizing the terminal resizes the relevant buffers and updates their reported dimensions. A callback cannot draw into another container or address global screen coordinates.

Coordinates passed to ordinary drawing methods are local cell coordinates. The origin is `(0, 0)` at the top-left. Valid cells satisfy `0 <= x < canvas.width` and `0 <= y < canvas.height`. Values are floored when a method accepts fractional coordinates. Drawing outside the buffer is clipped rather than allowed to affect a neighbor.

The normalized geometry methods use `u` and `v` in the range `0..1`. Values are clamped to that range and mapped to the Canvas dimensions. `canvas.aspect` accounts for the configured cell aspect ratio; `canvas.cell_aspect` reports that ratio. `canvas:set_cell_aspect(value)` accepts finite values from `0.2` to `1.0`; invalid values are ignored. `canvas:uv(u, v)` returns the mapped local coordinates. `canvas.detail` is a size-derived detail hint between zero and one, intended for renderers that need to reduce complexity on small panels.

A Canvas exposes read-only fields `name`, `description`, `width`, `height`, `aspect`, `cell_aspect`, and `detail`. Every method returns `nil` unless specifically described as returning a value below.

### Drawing methods

| Method | Behavior |
| --- | --- |
| `clear(ch, fg, bg)` | Fills the entire Canvas. Defaults to a blank cell with no explicit foreground/background. |
| `put(x, y, ch, fg, bg, intensity)` | Draws one cell. `ch` is reduced to its first Unicode scalar; coordinates are floored; intensity defaults to `1` and values `<= 0` do not draw. |
| `put_z(x, y, z, ch, fg, bg, intensity)` | Same as `put`, with a depth value. Higher or equal depth wins against an existing cell. |
| `text(x, y, string, fg, bg, intensity)` | Draws a single line at the given origin. It advances by terminal display width and does not wrap. Newlines are not paragraph layout. |
| `ascii(x, y, string_or_lines, fg, bg, intensity)` | Draws multiple lines. Pass a newline-separated string or a sequence of strings. |
| `cell(x, y, ch, fg, bg)` | Alias-like one-cell draw with no intensity parameter. |
| `fill(x, y, w, h, ch, fg, bg)` | Fills a rectangle; negative width/height are treated as zero. |
| `blend(c1, c2, t)` | Returns the interpolated color as a hexadecimal string. `t` is clamped to `0..1`. |
| `line_uv(u1, v1, u2, v2, fg, bg)` | Draws a normalized line using bullet glyphs. |
| `rect_uv(u, v, w, h, fg, bg, fill)` | Draws a normalized rectangle. `fill` defaults to false; an outline uses `#`, a filled rectangle uses `█`. |
| `circle_uv(u, v, r, fg, bg)` | Draws a normalized circle, compensating for terminal cell aspect ratio. |
| `poly_uv(points, fg, bg, fill)` | Draws a closed normalized polygon. Each point is `{u, v}`; `fill` defaults to false. |
| `tri_uv(points, fg, bg, fill)` | Triangle variant of `poly_uv`; draws only when exactly three points are supplied. |
| `dot_uv(u, v, fg)` | Adds one subpixel to a Braille cell, using a 2-by-4 dot grid. |
| `shade(x, y, luminance, fg, bg)` | Chooses an ASCII ramp glyph from luminance `0..1` and draws it at cell coordinates. |
| `sample(fn, time)` | Evaluates `fn(u, v, time)` at eight subpixel samples per terminal cell. Boolean `true`, a positive integer, or a number at least `0.5` sets that subpixel in the Braille mask; a string supplies a glyph for the containing cell. `time` defaults to zero. This costs eight Lua calls per cell and can be expensive. |

For `put`, `put_z`, `text`, `ascii`, `cell`, `fill`, and the normalized geometry methods, omitted foreground uses the active theme text color. Omitted/transparent background leaves the existing background visible. Colors may be hexadecimal strings, terminal color names supported by the parser, or RGB tables of the form `{ r = 255, g = 128, b = 0 }` / `{ 255, 128, 0 }`. The strings `none`, `transparent`, and `reset` are interpreted as no color where the method supports transparent values.

`uv(u, v)` returns the mapped local `(x, y)` coordinates. `blend(c1, c2, t)` returns an interpolated hexadecimal color and clamps `t` to `0..1`. `clamp(value, low, high)` normalizes reversed bounds before clamping; `lerp(a, b, t)` performs an unclamped linear interpolation, so `t` outside `0..1` extrapolates. `hsv_to_rgb(h, s, v)` wraps hue and clamps saturation/value to `0..1`, returning a table with both `r`/`g`/`b` keys and 1-based numeric entries. `rgb_scale(color, factor)` returns the scaled RGB table, with intensity clamped to `0..2`. `noise(x, y, z)` returns deterministic 3D value noise; omitted `y` and `z` are zero.

### Callback context

Inline Canvas callbacks use the following signatures:

```lua
init(ctx)
update(dt, elapsed, ctx)
render(canvas, ctx)
resize(ctx)
```

`init` runs once for a Canvas instance. `update` receives frame delta seconds and elapsed seconds. `render` draws the current frame. `resize` runs after the Canvas changes dimensions. The context includes `name`, `description`, `width`, `height`, `cell_aspect`, `aspect`, `dt`, `t`, `time`, `elapsed`, `fps`, `lod`, `state`, `theme`, `sys`, `metrics`, and `math`. `ctx.sys` and `ctx.metrics` are aliases for the same snapshot table for that callback. The same metrics are available from `egotop.sys()` and `egotop.metrics()` in an isolated Canvas VM.

The `state` table belongs to the callback instance and is suitable for small mutable presentation state. Container `fields` are copied to `ctx.state.fields` at initialization. The `theme` table contains resolved color strings: `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, and `danger`.

Canvas does not currently implement `paragraph()`, automatic word wrapping, rich text runs, per-run alignment, or a sequential text-composition builder. Use `text()` for one line and `ascii()` for explicit lines. For paragraphs, split text into lines yourself and draw each line. Unicode width is handled when advancing ordinary text, but a cell stores one Unicode scalar, not an arbitrary grapheme cluster or a full terminal-width glyph composition. Wide/combining emoji sequences should not be treated as a reliably measured multi-scalar unit.

## 6. Text rendering and paragraphs

Static text containers use Egotop's Rust text renderer rather than the Canvas `text()` method. This renderer supports the container's configured alignment and terminal text width. A content sequence such as `content = { { text = "First" }, { text = "Second" } }` is converted to one static string separated by newlines. It is not a rich text layout and it does not permit Canvas declarations in the sequence.

For Canvas-rendered paragraphs, wrap text in Lua and draw each resulting line explicitly. This keeps line breaking under the panel's control and avoids implying a paragraph widget that the Canvas API does not provide:

```lua
registry:register("about", {
    title = "About",
    render = function(canvas, ctx)
        local function wrap_words(text, max_width)
            local lines, line = {}, ""
            for word in text:gmatch("%S+") do
                local candidate = line == "" and word or (line .. " " .. word)
                if #candidate > max_width and line ~= "" then
                    lines[#lines + 1] = line
                    line = word
                else
                    line = candidate
                end
            end
            if line ~= "" then lines[#lines + 1] = line end
            return lines
        end

        local lines = wrap_words("Egotop keeps data collection in Rust and presentation in Lua.",
            math.max(1, canvas.width))
        for row, line in ipairs(lines) do
            if row - 1 >= canvas.height then break end
            canvas:text(0, row - 1, line, ctx.theme.text)
        end
    end,
})
```

The `wrap_words` helper is declared inside the callback deliberately. Inline callbacks are bytecode-isolated; module-scope Lua locals are not captured when the runtime recreates the callback in its private VM. For non-ASCII text, byte length (`#candidate`) is not the same as terminal display width. Use conservative ASCII wrapping or a helper that is available within the callback and measures Unicode display cells.

## 7. Mosaic layouts

A mosaic is a binary split tree whose leaves refer to registered container IDs. Each split has a direction and a ratio. The ratio is clamped to `0.05..0.95`. `direction` may be `horizontal`, `vertical`, or `auto`; `auto` lets the layout engine choose using available geometry and cell aspect ratio. A split table requires `children`. The child list may contain IDs or nested split tables. A one-element child list collapses to that child. Lists longer than two are folded into a right-deep binary tree using the split direction and ratio on the parent table.

`egotop.mosaic({ containers = { ... }, split = ..., default_ratio = ... })` is a constructor for a simple sequence of container IDs. One ID becomes a leaf; multiple IDs become nested splits. The function marks the returned table as a mosaic declaration. It does not register or activate containers.

A tree may also be written directly:

```lua
registry:layout({
    gap = 1,
    padding = 1,
    cell_aspect = 0.5,
    split = "horizontal",
    ratio = 0.62,
    children = {
        "system",
        {
            direction = "vertical",
            ratio = 0.5,
            children = { "logo", "telemetry" },
        },
    },
})
```

`gap`, `padding`, and `cell_aspect` are recognized only on the root layout table. `cell_aspect` is clamped to `0.2..1.0`. `ratio` belongs to a split node; `default_ratio` establishes the default for nodes that do not specify one. The runtime rejects unknown container IDs and repeated IDs in the tree. Geometry is computed in Rust and recalculated when the terminal changes size.

## 8. Header and Footer

The Header is a one-line component rendered by the dedicated `ComponentKind::Header` renderer. `egotop.header(tbl)` configures its presentation; the call does not register or place the component. A Header appears only when a container with `kind = "header"` is present in the active layout. The default dashboard registers a top-region Header for this reason. The renderer deliberately draws only the first line even if its container is taller.

`egotop.header()` accepts `enabled`, `show_clock`, `show_date`, `show_indicators`, `show_fps`, `format`, `color`, and `align`. Alignment is `left`, `center`, or `right`. A missing `format` uses a composed default line containing the application name, enabled clock/date values, CPU and memory percentages, optional view/pause indicators, and optional FPS. A supplied format supports `{name}`, `{time}`, `{date}`, `{cpu}`, `{mem}`, `{fps}`, `{view}`, `{indicators}`, and `{status}`. CPU/memory values are percentages without a literal percent character; include `%` in the format if desired. `{status}` is `running` or `paused`. Time/date use `egotop.config`'s `time_format` and `date_format`. The color defaults to the active theme primary color unless the container provides a foreground override.

`egotop.footer(tbl)` accepts `enabled`, `text`, `icon`, `color`, `align`, `animation`, and `fps`. It affects a bottom-region container whose kind is `spinner`; it does not create or position that component. The footer text replaces the container text, alignment is applied to the line, color overrides the container foreground, and FPS is clamped to `1..60`. `icon`, when present, takes precedence over `animation`; these values select a spinner style rather than a literal glyph. Supported visual styles include `activity`, `none`, `line`/`ascii`, `dots`, `pulse`, and the default Braille spinner. The default Lua dashboard registers a bottom-region spinner for the footer.

Both configuration functions update only properties supplied in the table. Omitting `format`, `color`, `icon`, or `animation` preserves the previous setting; explicitly passing `nil` in a Lua table removes the key and is therefore treated as omission.

## 9. Startup animations

Startup animations are modules under `lua/animations/` or `~/.config/egotop/animations/`. A module must declare `type = "intro"` at its top level to be listed for the intro slot. The startup animation name is selected by `egotop.config({ startup_animation = "..." })`; the initial wait gate is configured separately with `egotop.wait()`.

A startup/scene animation uses `setup(api)` and returns a table containing lifecycle callbacks and optional metadata. The same isolated `LuaAnimationRuntime` is used for the named Lua animation slots; the intro slot is finite and is replayed with `:intro replay`. A module may set `duration` in seconds or `duration_ms`. When duration is set, the runtime finishes the animation at that limit. It may also call `api.finish()` to finish deliberately. The API's reveal progress is independent of drawing: `api.reveal(p)` or `api.ui.reveal(p)` sets a clamped `0..1` transition value.

The `api` object provides `name`, `description`, `canvas`, `sys()`/`metrics()`, `elapsed_ms()`, `dt()`, `finish()`, `figlet(text, font_name?)`, `lerp_color(c1, c2, t)`, `every(interval_ms, callback)`, `after(delay_ms, callback)`, `tween(spec)`, `sequence(steps, on_done?)`, `parallel(callbacks)`, `reveal(p)`, `ui.reveal(p)`, `layer(name)`, and `box_title(title)`. Math helpers are attached both directly and under `api.math`.

`api.layer()` accepts `background`, `boxed`, or `overlay`; the default is `overlay`. `boxed` renders the animation within a centered panel. `api.box_title()` sets or clears that panel's title. The runtime gives the animation the application's resolved theme when the instance starts; the theme is a snapshot for that instance, so restart an animation after changing the active theme to pick up the new palette. `api.every()` schedules a no-argument callback repeatedly; intervals are at least 16 ms. `api.after()` schedules a no-argument one-shot callback. `api.tween()` accepts `from` (default `0`), `to` (default `1`), `duration_ms` (default `500`), `easing`, `on_update(value)`, and `on_complete()`. `api.sequence()` accepts a list of steps with `duration_ms` (default `200`), `easing`, `on_start()`, and `on_update(progress)`, plus an optional completion callback. Completing the tween or sequence marks the animation finished. `api.parallel()` calls each supplied function immediately in sequence; it is not a concurrent task scheduler.

A minimal module shape:

```lua
local animation = { type = "intro" }

function animation.setup(api)
    return {
        name = "boot-line",
        description = "A simple startup line",
        layer = "overlay",
        fps = 30,
        duration = 1.2,
        render = function(canvas, ctx)
            local progress = math.min(1, ctx.t / 1.2)
            api.reveal(progress)
            canvas:text(2, math.floor(canvas.height / 2), "Starting Egotop", ctx.theme.primary)
        end,
    }
end

return animation
```

The module's `setup()` and returned lifecycle functions share the animation's private Lua VM, so normal Lua module state and closures remain available in that animation instance. This differs from inline container callbacks, which are serialized independently.

## 10. Canvas animations

A Canvas animation is a panel-local animation module declared with `type = "canvas"` and loaded by the `:canvas` command or a container's Canvas script reference. Its renderer receives the same private `canvas` and callback `ctx` described in the Canvas section. It cannot draw outside the owning container.

A container can use a named canvas script with `content = egotop.canvas("delorean")`, or use inline lifecycle callbacks. The runtime resolves bundled and user canvas scripts, validates the slot type, and rejects a script declared for another slot. The Canvas command is `:canvas <container_id> <name|off|pause|resume>`. `pause` freezes updates while preserving the last rendered frame; `resume` continues updates. Repeating either command is harmless and reports that the state was already in effect. `off` removes the script reference and clears any paused state.

A `canvas` script module may use `setup(api)` and return `init(ctx)`, `update(dt, elapsed, ctx)`, `render(canvas, ctx)`, and optional `on_resize(width, height, ctx)` or `resize(ctx)`. The returned configuration may include `fps`, `title`, and `description`. The animation runtime owns the canvas dimensions and refresh schedule. It does not expose the global screen or other panel surfaces.

## 11. Background animations

A background effect module is declared with `type = "background"` and placed in `lua/effects/` or the user's `effects/` directory. It is loaded through the background effect list or runtime background commands. The background owns its own Canvas surface, so its drawing is behind containers and is not clipped to a panel.

`egotop.background({ effects = { { name = "matrix", fps = 30, options = { ... } } } })` supplies `setup(opts)` with `fps` and the supported effect options. The effect's lifecycle callback context contains geometry, timing, state, theme, metrics, and math helpers. `ctx.sys` and `ctx.metrics` are both available. Unlike a panel Canvas, the background surface is screen-sized.

The runtime command is `:background` (alias `:bg`). Use `:background set <name>` to replace the active background effect, `add <name>` to add one, `remove <index|name>` to remove one, `toggle [on|off]` to toggle it, `pause`/`resume` to control updates, `speed <factor>` to set the global speed multiplier, `stop` to clear active effects, and `list` to inspect active effects and available presets. These commands operate on the live background pipeline; they do not modify container registration.

Do not confuse Lua background effect modules supplied through `effects` with native descriptors in `layers`. They are two supported but distinct effect systems.

## 12. System and hardware metrics

The public metrics API is `egotop.sys()` with the alias `egotop.metrics()`. Both return a new Lua table representing the latest published system snapshot. Isolated Canvas VMs receive the same functions. Animation modules additionally get `api.sys()` and `api.metrics()`, and lifecycle contexts expose the same data under both `ctx.sys` and `ctx.metrics`.

Rust collects and publishes the snapshot. Lua chooses how to present it. The collector updates according to the application refresh lifecycle; callbacks read the latest published snapshot for their execution cycle. Before the first collection, the same top-level and nested table structure is available, but unavailable scalar values are omitted (`nil`) and histories are empty. Hardware values that cannot be measured remain absent rather than fabricated as zero.

### Snapshot fields

| Path | Fields and meaning |
| --- | --- |
| `sys.os` | `distro`, `distro_id`, `kernel`, `arch`, `hostname`, `host_model`, `shell`, `terminal`. |
| `sys.cpu` | `model`, `cores`, `freq_ghz`, `usage`, `temp`, `per_core`. `per_core` is a 1-based sequence of per-core usage percentages. |
| `sys.memory` / `sys.mem` | Same table: `total`, `used`, `available`, `usage`, `swap_total`, `swap_used`, `total_human`, `used_human`. Byte values are numbers; unavailable values are nil. |
| `sys.disks` | 1-based sequence and mount-path lookup (for example `sys.disks["/"]`). Each entry has `mount`, `fs`, `total`, `used`, `available`, `usage`, `total_human`, `used_human`. |
| `sys.gpus` | 1-based sequence of `{ name, driver, discrete, busy, vram_used, vram_total }`. |
| `sys.session` | `desktop`, `wm`, `type`, `display`, `cols`, `rows`, `hyprland`. |
| `sys.activity` | `uptime`, `uptime_human`, `load1`, `load5`, `load15`, `processes`, `threads`. |
| `sys.network` | Aggregate `rx_bps`, `tx_bps`, `rx_bytes`, `tx_bytes`, plus `interfaces`. The `*_bps` values are collected as bytes per second by the current platform collector. |
| `sys.network.interfaces` | 1-based sequence and interface-name lookup. Each entry has `name`, `rx_bps`, `tx_bps`, `rx_bytes`, `tx_bytes`, `ipv4`. |
| `sys.cpu_history` | 1-based sequence of CPU usage samples. |
| `sys.mem_history` | 1-based sequence of memory usage samples. |
| `sys.net_rx_history`, `sys.net_tx_history` | 1-based sequences of network throughput history samples. |
| `sys.time`, `sys.date`, `sys.datetime` | Local clock strings in `HH:MM:SS`, `YYYY-MM-DD`, and `YYYY-MM-DD HH:MM:SS` formats. |

The helper functions are `sys.format_bytes(n)` and `sys.format_uptime(seconds)`. They return human-readable strings. Histories are numeric sequences intended for charts or sparklines; the metrics API does not prescribe a visual style.

Example:

```lua
registry:register("load", {
    title = "CPU and memory",
    fields = { "cpu", "ram" },
    render = function(canvas, ctx)
        local sys = ctx.sys or egotop.sys()
        local cpu = sys.cpu.usage or 0
        local ram = sys.memory.usage or 0
        canvas:text(0, 0, string.format("CPU  %5.1f%%", cpu), ctx.theme.primary)
        canvas:text(0, 1, string.format("RAM  %5.1f%%", ram), ctx.theme.secondary)
        canvas:text(0, 2, "Host: " .. (sys.os.hostname or "unknown"), ctx.theme.muted)
    end,
})
```

## 13. Events and interaction

The Lua API does not currently expose a general event subscription system or custom keybinding registration. Keyboard and mouse input are handled by the Rust application and its built-in command/keybinding layer. Use `docs/keybindings.md` for the current key map and the runtime command interface for supported controls. A Canvas callback is a renderer/update hook, not an event listener.

Animation APIs such as `every`, `after`, `tween`, and `sequence` schedule work within that animation instance. They do not subscribe to operating-system events or application key events. The `wait` configuration controls the startup input gate; it does not register a Lua callback for the key or mouse event.

## 14. Configuration and persistence

### Main configuration functions

`egotop.config(tbl)` updates general and typography settings. Supported general properties are `name`, `greeting`, `user_override`, `message`, `refresh_rate_ms` (alias `refresh_rate`), `animation_fps` (alias `fps`), `time_format`, `date_format`, `hide_unavailable`, `default_page` (clamped to `1..3`), `view_mode` (`dashboard`, `compact`, or `minimal`), `startup_animation`, and `startup_duration_ms`. Typography properties are `font`, `ascii_fallback`, `use_nerd_fonts`, and `marquee_speed`. Unknown properties are ignored. The function updates the config bundle and returns no value.

`egotop.wait(tbl)` configures the startup input gate. `enabled` defaults to true when this function is called without an `enabled` value. `message` changes the prompt. `trigger` accepts `mouse`, `key`/`keyboard`, or `any` (the fallback). `animation` selects the wait animation. An optional `cursor` table accepts `enabled`, `character`, `color`, `blink`, and `blink_interval_ms`; supplying the cursor table defaults its enabled flag to true, and the interval has a 50 ms minimum.

`egotop.theme(tbl)` accepts a theme module as `theme = module.setup`, a module table with a `setup()` function, or a literal override table. `setup()` is called with no arguments. Explicit properties in the outer table override values returned by the module. Supported fields are `name`, `background_transparent`, `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, `danger`, `border_type`, and `borders`. `borders` supports `top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, and `vertical`. Border types are `rounded`, `plain`, `double`, `thick`, `ascii`, and `none`. The function updates both the theme configuration and resolved theme; it returns no value.

`egotop.restore_config(tbl)` replaces the configuration bundle from a Lua table using Serde conversion and validates it. `egotop.restore_config_json(json)` performs the same operation from a JSON string. The JSON form is used by generated Lua saves because it preserves explicit null values that Lua tables cannot represent. Both functions restore theme state, wait animation and Lua effect specs as well as the serialized Config, and return no value. Invalid data raises a Lua runtime error.

### Persistence behavior

Egotop no longer provides `:write`. Edit `egotop.lua` and resource modules on disk; the filesystem watcher triggers a full transactional reload automatically. Use `:reload` to force a manual full reload.

The Lua configuration functions are evaluated when the configuration is loaded or reloaded. They are not exposed as a live command prompt. Runtime state can be adjusted with the documented commands; durable settings belong in the on-disk Lua configuration.

## 15. Runtime commands

Commands are entered in Egotop's command line. The current command parser provides these relevant Lua/configuration controls:

| Command | Purpose |
| --- | --- |
| `:colorscheme [name]` / `:theme` | Open the theme picker or apply a named theme. |
| `:animation [play|pause|resume|stop|restart|speed|list] [arg]` / `:anim` | Control a scene/composite animation. `play <name>` selects one; `speed <factor>` scales playback. |
| `:intro <name|replay|off>` | Play, replay, select, or disable the startup intro. Intro scripts must declare `type = "intro"`. |
| `:background <set|add|remove|toggle|stop|pause|resume|speed|list> [arg]` / `:bg` | Manage the background animation pipeline. |
| `:canvas <container_id> <name|off|pause|resume>` | Assign, clear, pause, or resume a panel-local Canvas animation. Pause preserves the last frame; resume restarts updates. |
| `:layout [load|mode] [name]` | Switch the supported layout/view mode or open the layout customizer. |
| `:container ...` | Control container visibility/selection through the runtime command handler. |
| `:border ...` / `:borders` | Change border presentation. |
| `:set <property> <value>` | Update supported theme/border properties. |
| `:reload` / `:r` | Reload configuration and Lua modules. |
| `:check` | Run the configuration check path. |
| `:messages` / `:msg` | Open runtime messages. |
| `:errors` / `:err` | Open configuration/runtime diagnostics. |
| `:help` / `:h` | Open command help. |
| `:quit` / `:q` | Exit Egotop. `:wq` writes then quits. |

Command details can evolve independently of the Lua API; use `:help` and `docs/command-line.md` for the exact argument grammar supported by the current binary. These commands manipulate runtime state; they do not create a Lua event callback interface.

## 16. Complete API reference

This section lists every public `egotop` entrypoint currently registered by the Lua binding.

### Configuration and presentation

| Function | Arguments | Return and side effect |
| --- | --- | --- |
| `egotop.config(tbl)` | General and typography settings described in section 14. | Returns `nil`; updates the configuration bundle. Omitted fields retain their current values. |
| `egotop.wait(tbl)` | Startup gate settings, trigger, animation, and cursor settings. | Returns `nil`; updates startup/init state. Calling it without `enabled` enables the gate. |
| `egotop.theme(tbl)` | Theme module/function/table plus field overrides. | Returns `nil`; updates theme configuration and resolved theme. |
| `egotop.background(tbl)` | `color`, `opacity`. | Returns `nil`; sets the permanent background fill. |
| `egotop.header(tbl)` | Header visibility, format, color, alignment. | Returns `nil`; updates HeaderConfig used by the Header renderer. It does not register a Header container. |
| `egotop.footer(tbl)` | Footer text, spinner style, color, alignment, FPS. | Returns `nil`; updates FooterConfig used by a bottom-region Spinner. It does not register the footer component. |
| `egotop.layout(tbl)` | Flat UI layout properties and a sequence of container definitions. | Returns `nil`; replaces UI config and clears any previous mosaic and explicit activation list. Rejects `children`. |
| `egotop.container_registry()` | No arguments. | Returns a registry table with `register`, `layout`, and `start`; opts into explicit activation. |
| `egotop.container_styles(tbl)` | Map of container IDs to style tables. | Returns `nil`; replaces the specified IDs' style overrides. |
| `egotop.restore_config(tbl)` | Serialized Config table. | Returns `nil`; validates and replaces the complete configuration bundle. Invalid configuration raises an error. |
| `egotop.restore_config_json(json)` | JSON string containing serialized Config. | Same effect as `restore_config`; preserves null/optional fields for generated saves. |

### Declaration constructors

| Function | Arguments | Return |
| --- | --- | --- |
| `egotop.container(tbl)` | Flat container definition. | Returns the same table; errors if `children` is present. Does not register it. |
| `egotop.mosaic(tbl)` | `containers`, `split`/`direction`, `default_ratio`, or an already nested `children` tree. | Returns the same table marked as a mosaic declaration. For `containers`, builds a chain of split nodes. Does not register/start containers. |
| `egotop.canvas(script)` | Canvas script/module name. | Returns `{ kind = "canvas", script = script }`. Does not instantiate the renderer. |
| `egotop.telemetry(fields)` | Sequence of telemetry field names. | Returns a Canvas declaration with callbacks from `panels.telemetry`; fields are copied into callback state. |
| `egotop.distro_logo()` | No arguments. | Returns a static two-line ASCII text declaration. |
| `egotop.options(items)` | Sequence of `{ label, cmd }` records. Missing label/command values become empty strings. | Returns a static text declaration with 12-character label formatting. |

### Metrics and mathematics

| Function/table | Arguments | Return |
| --- | --- | --- |
| `egotop.sys()` / `egotop.metrics()` | No arguments. | New table for the latest metrics snapshot. Available in the full config VM and isolated callback VMs. |
| `egotop.math.sin(x)`, `cos(x)` | Numeric input. | Sine/cosine. |
| `egotop.math.clamp(v, lo, hi)` | Numeric value and bounds. | Value clamped between the bounds (bounds are normalized if reversed). |
| `egotop.math.lerp(a, b, t)` | Start, end, interpolation factor. | Linear interpolation; `t` is not clamped. |
| `egotop.math.smoothstep(edge0, edge1, x)` | Range edges and input. | Smoothstep factor from zero to one. |
| `egotop.math.hsv_to_rgb(h, s, v)` | HSV values. | RGB table `{ r, g, b }` with 8-bit channels. |
| `egotop.math.rgb_scale(color, factor)` | Color and scale factor. | RGB table after intensity scaling. |
| `egotop.math.rgb_lerp(c1, c2, t)` | Two colors and factor. | Interpolated RGB table; factor is clamped. |
| `egotop.math.rgb_hex(color)` | Color. | Hexadecimal color string. |
| `egotop.math.noise(x, y?, z?)` | Coordinates; omitted `y`/`z` default to zero. | Deterministic value noise sample. |
| `egotop.math.hash(x, y, seed?)` | Integer coordinates and optional seed (default zero). | Deterministic normalized hash value. |

The same math helpers are attached directly to the animation API and are available in Canvas contexts as `ctx.math`. The standalone animation runtime's `api.canvas` and `ctx.theme` use the active resolved theme captured when the animation instance starts. Canvas userdata also has the drawing and color helpers documented in section 5.

### Registry methods

| Method | Arguments | Return and side effect |
| --- | --- | --- |
| `registry:register(id, def)` | Non-empty unique ID and a container definition. | Returns the ID; appends an inert registered definition. |
| `registry:layout(tree)` | Mosaic root table with `children`, direction/split/ratio, and optional root layout settings. | Returns `nil`; validates references and stores the mosaic. |
| `registry:start(ids)` | Sequence of registered IDs, without duplicates. | Returns `nil`; sets the explicit active list. |

### Animation API helpers

Animation modules receive the `api` table described in section 9. `every`, `after`, `tween`, `sequence`, and `parallel` return no useful task handle; they register or execute the work described there. `finish`, `reveal`, `layer`, and `box_title` mutate the current animation instance. These helpers are scoped to the animation runtime and are not global Egotop functions.

### Canvas public surface

Canvas userdata exposes the read-only fields `name`, `description`, `width`, `height`, `aspect`, `cell_aspect`, and `detail`, plus the methods `set_cell_aspect`, `uv`, `line_uv`, `rect_uv`, `circle_uv`, `poly_uv`, `tri_uv`, `dot_uv`, `shade`, `sample`, `clear`, `put`, `put_z`, `text`, `ascii`, `cell`, `fill`, `blend`, `clamp`, `lerp`, `hsv_to_rgb`, `rgb_scale`, and `noise`. Canvas callback contexts expose the full math table as `ctx.math`; the broader `egotop.math` table additionally provides `sin`, `cos`, `smoothstep`, `rgb_lerp`, `rgb_hex`, and `hash`.

### What is not part of the API

There is no global canvas registry, no cross-container drawing, no `canvas:paragraph()` method, no automatic Canvas word wrapping, no rich text-run builder, and no Lua event/keybinding subscription API. Legacy dynamic component names are parsed for configuration compatibility, but their visual output belongs in Lua Canvas renderers; only the Header has a dedicated dynamic renderer in this implementation. Documented declarations do not imply functionality beyond the renderer and runtime paths described above.
