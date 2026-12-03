# Containers & Layouts

[← Engine & Config](engine.md) · [Lua API Index](README.md) · [Components & Nodes →](components.md)

Egotop separates **spatial layout** (`egotop.mosaic` / `egotop.layout`) from **leaf containers** (`egotop.container`), and each container owns exactly one **Canvas** that tiles its child **Nodes**.

## `egotop.container(options)`

Validates and constructs a non-nested Container declaration.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `id` | `string` | No* | Set by `registry:register(id, ...)` | Unique container identifier (*required in flat `egotop.layout()`). |
| `name` | `string` | No | `id` | Human-readable container name (passed to `ctx.name`). |
| `description` | `string` | No | `""` | Description passed to `ctx.description`. |
| `visible` | `boolean` | No | `true` | Toggles visibility. |
| `region` | `string` | No | `"body"` | Dock region: `"top"`, `"bottom"`, `"left"`, `"right"`, or `"body"`. |
| `order` / `row` | `integer` | No | `0` | Ordering hint for flat layouts. |
| `width` / `height` | `integer\|string` | No | Auto | Fixed cell size or percentage string (e.g. `1`, `"30%"`). |
| `min_width`, `max_width`, `min_height`, `max_height` | `integer` | No | `nil` | Clamping bounds in terminal cells. |
| `padding` | `integer` | No | `0` | Inner cell padding around the Canvas. |
| `transparent` | `boolean` | No | `false` | Lets the background canvas/effect show through. |
| `align` | `string` | No | `"left"` | Content alignment (`"left"`, `"center"`, `"right"`). |
| `border` | `table` | No | Inherits `egotop.config().border` | `{ enabled, style, color, title }`. `style`: `"rounded"`, `"plain"`, `"double"`, `"thick"`, `"none"`. |
| `color` | `string` | No | Theme text | Default foreground color. |
| `background` | `string` | No | Theme panel bg | Container background color. |
| `gradient` | `table` | No | `nil` | Optional container background gradient. |
| `opacity` | `number` | No | `1.0` | Container background opacity (`0.0..=1.0`). |
| `backdrop` | `table` | No | `nil` | `{ dim = 0.0..=1.0, blur = 0..=8, tint = "#RRGGBB" }` applied before Canvas/text render to preserve `>= 4.5:1` contrast over animated scenes. |
| `font` | `string` | No | Inherited | FIGlet font override. |
| `graph_style` | `string` | No | — | Graph rendering style hint. |
| `effects` | `string\|boolean` | No | `"allow"` | `"allow"` or `"block"` background effects behind this container. |
| `category` | `string` | No | — | Semantic category tag. |
| `kind` / `type` | `string` | No | Inferred | Built-in container kind (`"header"`, `"footer"`, `"canvas"`, `"text"`, etc.). |
| `title` | `string` | No | `nil` | Title drawn on the container's top border. |
| `text` | `string` | No | `nil` | Shorthand text content. |
| `preset` / `script` | `string` | No | `nil` | Named canvas script or preset. |
| `metric` / `separator_char` / `frames` / `fields` | various | No | `nil` | Specialized content parameters. |
| `layout` | `table` | No | `{ direction = "vertical", gap = 0 }` | Canvas tiling layout: `{ direction = "horizontal"\|"vertical", gap = integer }`. |
| `content` | `table\|LuaCanvasNode` | No | `nil` | Array of `egotop.text()`/`egotop.animation()` nodes, or a declaration from `egotop.telemetry()`/`egotop.canvas()`. |
| `animation` | `table` | No | `nil` | Shorthand animation configuration. |
| `init`, `update`, `render`, `on_render`, `resize` | `function` | No | `nil` | Inline Lua Canvas lifecycle callbacks. |

- **Returns**: `table` (marked with `__egotop_container = true`).
- **Errors**: Rejects unknown keys, rejects `children`, and rejects nested containers inside `content`.

---

## `egotop.container_registry()`

Creates a container registry used to define containers, set a recursive Mosaic layout, and explicitly start active containers.

- **Parameters**: none.
- **Returns**: `table` with three methods:

### `registry:register(id, container_def)`
Registers a container definition under `id` (sets `container_def.id = id`).
- **Parameters**: `id` (`string`, required), `container_def` (`table` from `egotop.container()`, required).
- **Returns**: `nil`.

### `registry:layout(mosaic_tree)`
Attaches a declarative Mosaic tree created by `egotop.mosaic()` as the spatial layout.
- **Parameters**: `mosaic_tree` (`table`, required).
- **Returns**: `nil`.

### `registry:start(ids)`
Activates the listed container IDs as live render participants. Containers registered but omitted from `start()` are not rendered.
- **Parameters**: `ids` (`table` — 1-based array of container ID strings, required).
- **Returns**: `nil`.

---

## `egotop.mosaic(options)`

Builds a recursive Hyprland-style spatial split tree for `registry:layout(...)`.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `id` | `string` | No | `nil` | Leaf container ID (when representing a single pane). |
| `direction` | `string` | No | `"horizontal"` | Split axis: `"horizontal"` (left/right) or `"vertical"` (top/bottom). |
| `split` | `string` | No | `nil` | `"auto"` for automatic orientation switching based on aspect ratio. |
| `ratio` / `default_ratio` | `number` | No | `0.5` | Fraction (`0.0..1.0`) allocated to the first child. |
| `children` | `table` | Conditional | — | Array of container ID strings or nested mosaic split tables. |
| `padding` | `integer` | No | `0` | Outer margin around the mosaic in terminal cells. |
| `gap` | `integer` | No | `0` | Cell gap between sibling containers. |
| `min_container_width` | `integer` | No | `nil` | Minimum width threshold before collapsing/reflowing. |
| `cell_aspect` | `number` | No | `2.0` | Terminal cell height/width aspect ratio hint. |

- **Returns**: `table` (marked with `__egotop_mosaic = true`).

```lua
registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.45,
    children = {
        {
            direction = "vertical",
            ratio = 0.40,
            children = { "logo", "system_info" },
        },
        "live_telemetry",
    },
}))
```

---

## `egotop.layout(options)`

Declares a flat container list (alternative to `container_registry` + `mosaic`).

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `padding` | `integer` | No | `0` | Outer screen padding. |
| `gap` | `integer` | No | `0` | Gap between containers. |
| `min_container_width` | `integer` | No | `nil` | Minimum container width in cells. |
| `cell_aspect` | `number` | No | `2.0` | Terminal cell aspect ratio. |
| `containers` | `table` | Yes | — | 1-based array of `egotop.container()` declarations. |

- **Returns**: `nil`.
