# Canvas and Nodes API

Egotop uses a native Rust node-based Canvas architecture with strict ownership:

```text
Container
└── Canvas
    ├── TextNode      (constructed via egotop.text)
    ├── AnimationNode (constructed via egotop.animation)
    └── ...
```

Every Container owns exactly one Canvas. The Container provides the inner content area (after applying borders and padding), and its Canvas automatically tiles and renders its owned Nodes strictly within their calculated allocations.

---

## `egotop.text(options)`

Constructs and returns a native Rust `TextNode` (`LuaCanvasNode` userdata) representing styled, display-width-accurate text.

### Purpose

Declare textual content to be composed inside a Container's Canvas. `egotop.text()` does not return a plain string, does not render immediately, and does not create a Container or standalone Canvas.

### Parameters

`options` (`table`, required):

| Field | Accepted Type | Default | Description |
| --- | --- | --- | --- |
| `content` | `string` | `""` | Text to render. Supports static strings, multiline strings, explicit `\n` breaks, empty lines, consecutive/trailing newlines, Unicode, double-width characters, and combining marks. |
| `alignment` | `"left" \| "center" \| "right" \| "justify"` | `"left"` | Horizontal alignment within the TextNode's allocated Canvas region. (`align` is accepted as an alias.) |
| `wrap` | `boolean` | `true` | Enables display-width-aware word wrapping within the allocated width. When `false`, lines are clipped at the allocation boundary. |
| `foreground` | `table \| string` | `{ color = theme.text, opacity = 1.0 }` | Foreground style table `{ color = "#RRGGBB" \| named, opacity = 0.0..=1.0 }` or shorthand color string. |
| `background` | `table \| string \| nil` | `nil` | Optional background style `{ color = "#RRGGBB" \| named, opacity = 0.0..=1.0 }` or shorthand color string. When omitted (`nil`), the owning Container's background is preserved untouched. |
| `layout` | `table \| nil` | `{ weight = 1.0 }` | Per-node tiling preferences: `{ weight = number > 0, min_size = integer >= 0, max_size = integer >= min_size, align = "left"\|"center"\|"right"\|"justify" }`. |

### Return type

Opaque native Rust `LuaCanvasNode` userdata (`node:type()` returns `"text"`).

### Restrictions and lifecycle

- Cannot declare Container properties (`children`, `containers`, `border`, `region`).
- Cannot render independently or bypass a Container's Canvas.
- Owned by the Container's Canvas once inserted into `egotop.container({ content = ... })`, and cleaned up automatically when the Container is destroyed, replaced, or reloaded.
- Opacity is composited in Rust against the underlying Container or cell background using the existing color-blending pipeline (not fake ANSI alpha codes).

---

## `egotop.animation(options)`

Constructs and returns a native Rust `AnimationNode` (`LuaCanvasNode` userdata) integrated with Egotop's existing animation engine.

### Purpose

Declare animated visual content that participates in Canvas automatic tiling alongside `TextNode` and other `AnimationNode` instances.

### Parameters

`options` (`table`, required):

| Field | Accepted Type | Default | Description |
| --- | --- | --- | --- |
| `type` | `"spinner" \| "typewriter" \| "matrix" \| "particles" \| "frames" \| "ascii_object" \| "script"` | Required (defaults to `"script"` if `script` is set) | Selects the native animation engine mode. (`kind` is accepted as an alias.) |
| `style` | `string \| nil` | `nil` | Engine-specific style preset (e.g., spinner: `"braille"`, `"dots"`, `"line"`, `"pulse"`, `"activity"`; ascii_object: `"circle"`, `"square"`, `"triangle"`, `"polygon"`). |
| `script` | `string \| nil` | `nil` | Lua animation/effect script name when `type = "script"` (e.g., `"delorean"`, `"christmas_tree"`, `"starfield"`). |
| `text` | `string \| nil` | `nil` | Text for `"typewriter"` or label displayed beside `"spinner"`. |
| `frames` | `string[]` | `{}` | Custom frame strings when `type = "frames"`. |
| `fps` | `integer (1..=120) \| nil` | Engine default | Target frames per second for the animation state. |
| `speed` | `number (0.0 < speed <= 20.0)` | `1.0` | Playback speed multiplier. |
| `density` | `number (0.0..=1.0) \| nil` | `nil` | Particle or matrix density override. |
| `loop` | `boolean` | `true` | Whether finite animations (`typewriter`, `frames`) loop. (`loop_anim` is accepted as an alias.) |
| `color` | `string \| nil` | `theme.primary` | Foreground color specification (`#RRGGBB`, named color, or `"reset"`). |
| `alignment` | `"left" \| "center" \| "right" \| "justify"` | `"center"` | Alignment within the allocated Canvas region. |
| `layout` | `table \| nil` | `{ weight = 1.0 }` | Per-node tiling preferences (`weight`, `min_size`, `max_size`, `align`). |

### Return type

Opaque native Rust `LuaCanvasNode` userdata (`node:type()` returns `"animation"`).

### Restrictions and lifecycle

- Cannot declare Container properties (`children`, `containers`, `border`, `region`).
- Cannot render independently or create its own Container/Canvas.
- Runtime state is stored per-node in `ComponentAnimationStore` keyed by `<container>::node::<index>`, allowing independent FPS and animation progression without recreating sibling nodes.
- Automatically clipped to its Canvas allocation and cleaned up when its owning Container is removed, replaced, or reloaded.

---

## `egotop.container(options)`

Validates and returns a non-nested Container declaration that owns a single native Canvas.

### Purpose

Define a Container's outer presentation (region, size, border, background, padding) together with its owned Canvas layout and child Nodes.

### Canvas-related parameters

| Field | Accepted Type | Default | Description |
| --- | --- | --- | --- |
| `content` | `LuaCanvasNode \| LuaCanvasNode[] \| table` | `nil` | A single node (`egotop.text(...)` / `egotop.animation(...)`), an ordered array of nodes composed inside the Container's Canvas, or a built-in panel constructor such as `egotop.telemetry(...)`. |
| `layout` | `table \| nil` | `{ direction = "vertical", gap = 0 }` | Canvas automatic tiling configuration: `{ direction = "horizontal" \| "vertical", gap = integer >= 0 }`. |

See [Containers and layouts](containers.md) for outer container properties (`id`/`name`, `title`, `region`, `width`, `height`, `padding`, `border`, `background`, `transparent`, `opacity`, `gradient`).

### Restrictions

- `children` is strictly forbidden; Containers cannot contain other Containers.
- Passing a Container inside `content` or passing non-node primitives (such as raw strings or numbers) inside a `content = { ... }` array produces a clear Lua runtime error.

---

## Executable examples

### 1. Simple text component

```lua
local greeting = egotop.text({
    content = "Hello, world!",
})
```

### 2. Multiline text component

```lua
local summary = egotop.text({
    content = "Line one\nLine two\n\nLine four after an empty line",
    alignment = "left",
})
```

### 3. Styled text with foreground, background, and opacity

```lua
local title = egotop.text({
    content = "Hello, world!",
    alignment = "center",
    foreground = {
        color = "#FFFFFF",
        opacity = 1.0,
    },
    background = {
        color = "#202020",
        opacity = 0.8,
    },
})
```

### 4. Simple animation component

```lua
local loader = egotop.animation({
    type = "spinner",
    style = "braille",
    fps = 12,
    text = "Collecting metrics",
})
```

### 5. Container with multiple heterogeneous nodes (equal distribution, horizontal)

```lua
local panel = egotop.container({
    id = "status_bar",
    title = "Status",
    layout = {
        direction = "horizontal",
        gap = 1,
    },
    content = {
        egotop.text({
            content = "System information",
            alignment = "left",
        }),
        egotop.animation({
            type = "spinner",
            fps = 12,
        }),
    },
})
```

### 6. Weighted distribution (70/30) with minimum size

```lua
local weighted = egotop.container({
    id = "weighted_panel",
    title = "Weighted Split",
    layout = {
        direction = "horizontal",
        gap = 1,
    },
    content = {
        egotop.text({
            content = "System information",
            layout = {
                weight = 70,
                min_size = 20,
            },
        }),
        egotop.animation({
            type = "spinner",
            fps = 12,
            layout = {
                weight = 30,
            },
        }),
    },
})
```

### 7. Vertical layout with styled header and script animation

```lua
local showcase = egotop.container({
    id = "showcase",
    title = "Showcase",
    padding = 1,
    layout = {
        direction = "vertical",
        gap = 1,
    },
    content = {
        egotop.text({
            content = "DeLorean Telemetry",
            alignment = "center",
            foreground = { color = "#39FF88", opacity = 1.0 },
            background = { color = "#102018", opacity = 0.85 },
            layout = { weight = 20, min_size = 1, max_size = 3 },
        }),
        egotop.animation({
            type = "script",
            script = "delorean",
            fps = 30,
            layout = { weight = 80 },
        }),
    },
})
```

## Domain-Agnostic Data & Frame Primitives

- `canvas:braille_dot(sx, sy, fg?, bg?, z?)`: sets a single 2×4 Unicode Braille subpixel dot (`U+2800..U+28FF`), merging into existing Braille cells so curves and high-resolution plots compose cleanly.
- `canvas:plot(opts)`: renders any numeric sequence `values` into `{ x, y, w, h }` using `mode = "braille_area" | "braille_line" | "braille_mirror" | "braille_top" | "blocks"` with optional `min`, `max`, `color`, `gradient`, `bg`, `z`.
- `canvas:bar(opts)`: renders a segmented horizontal meter `{ x, y, w, ratio, filled_char?, empty_char?, color?, gradient?, empty_color?, bg?, z? }`.
- `canvas:box(opts)`: renders a local sub-frame `{ x, y, w, h, style = "rounded"|"single"|"double"|"heavy", color?, bg?, title?, title_color?, right_title?, right_title_color?, footer?, footer_color?, z? }` strictly inside the container's own Canvas.
