# Containers and layouts

A container is an independent rectangular visual unit. It can render text, a built-in component, a named Canvas script, or inline Lua callbacks. Rust calculates its position and dimensions; Lua only draws inside the container's local Canvas when a Canvas renderer is used.

A container is always a leaf. The parser rejects a `children` property on a container. Recursive composition is represented by a separate mosaic tree containing container IDs.

## `egotop.layout(options)` — flat layout

**Signature:** `egotop.layout(options: table) -> nil`

Root options:

| Field | Type | Default |
| --- | --- | --- |
| `padding` | integer cells | `1` |
| `gap` | integer cells | `1` |
| `min_container_width` | integer cells | `22` |
| `cell_aspect` | number | `0.5` |
| `containers` | sequence of tables | Required in normal use; can also pass the sequence directly as the argument. |

This call replaces the current UI container list and resets the active registry/mosaic selection. The parser rejects a root `children` tree. Container names must be unique.

```lua
egotop.layout({
    padding = 1,
    gap = 1,
    containers = {
        { id = "intro", title = "Welcome", text = "Hello from Egotop" },
        { id = "system", title = "System", content = egotop.telemetry({ "cpu", "ram" }) },
    },
})
```

## `egotop.container_registry()`

**Signature:** `local registry = egotop.container_registry() -> registry table`

Calling this function opts the config into explicit activation and initializes an empty active-container list. The returned table has these colon methods:

### `registry:register(id, definition)`

- `id`: non-empty string; must be unique among registered containers.
- `definition`: container definition table, parsed by the same container parser as `egotop.layout()`.
- Returns the registered ID string.
- Registration does not activate the container.

### `registry:layout(tree)`

- `tree`: root table describing a mosaic tree.
- Root options: `gap`, `padding`, `cell_aspect`, `default_ratio` (default `0.5`, clamped to `0.05..0.95`), and `split` or `direction` (default `auto`).
- A leaf is a container ID string or `{ id = "container-id" }`.
- A split table has `children = { first, second }`, optional `direction`/`split` (`horizontal`, `vertical`, or `auto`), and optional `ratio` (clamped to `0.05..0.95`). A child list with more than two entries is folded into nested binary splits. A one-child node collapses to its child.
- Every ID must exist in the registry and appear only once in the tree.
- Returns nil.

### `registry:start(ids)`

- `ids`: sequence of registered container ID strings.
- All IDs must exist and must not be duplicated.
- The supplied list becomes the active set. Definitions not in this list remain stored but are not active.
- Returns nil.

```lua
local registry = egotop.container_registry()
registry:register("left", { title = "Left", text = "Identity" })
registry:register("right", { title = "Right", text = "Metrics" })
registry:layout({ split = "horizontal", children = { "left", "right" }, gap = 1 })
registry:start({ "left", "right" })
```

## `egotop.mosaic(options)`

**Signature:** `egotop.mosaic(options: table) -> table`

This is a convenience constructor for a mosaic declaration. It returns the supplied table with an internal marker after normalizing the `containers` shorthand, if used. Fields include:

- `containers`: non-empty sequence of IDs; one ID becomes a leaf; multiple IDs are converted into a chain of splits.
- `children`: explicit sequence of leaf IDs or split tables.
- `split` or `direction`: default split direction (`horizontal`, `vertical`, `auto`).
- `default_ratio`: default split ratio, default `0.5`, clamped to `0.05..0.95`.
- `gap`, `padding`, `cell_aspect`: layout-level settings consumed by `registry:layout()`.

Use the returned table with `registry:layout(egotop.mosaic({...}))`. The constructor does not register or activate any containers.

## `egotop.container(definition)`

**Signature:** `egotop.container(definition: table) -> same table`

Validates that the table does not contain `children`, then returns the same table. It does not register, activate, or render the definition. This constructor is useful when building tables through Lua helper functions.

## Content constructors

### `egotop.canvas(script_name)`

**Signature:** `egotop.canvas(script_name: string) -> table`

Returns a declaration table equivalent to `{ kind = "canvas", script = script_name }`. The named script must resolve to a Lua resource whose declared slot is `canvas`. This constructor does not load or start the script itself.

```lua
{ id = "visual", title = "Visual", content = egotop.canvas("delorean") }
```

### `egotop.telemetry(fields)`

**Signature:** `egotop.telemetry(fields: sequence<string>) -> table`

Loads the bundled `panels.telemetry` module and returns a Canvas declaration containing its `init`, `update`, and `render` callbacks plus the selected `fields`. Pass a sequence to select rows; the bundled module also defines its own default field list for direct module setup. Supported field names are `os`, `host`, `kernel`, `uptime`, `cpu`, `cpu_usage` (or `cpu-usage`), `ram` (or `memory`), `wm`, `protocol`, `display`, `terminal`, `shell`, `load`, and `processes`. Parameterized fields are `storage:<mount>` (for example, `storage:/`) and `network:<interface>` (for example, `network:eth0`). The helper returns a declaration; the owning container still needs to be included in a layout/registry.

### `egotop.distro_logo()`

**Signature:** `egotop.distro_logo() -> table`

Returns a static text declaration (`kind = "text"`) containing the built-in two-line ASCII distribution-style logo. It takes no arguments and does not inspect the current Linux distribution.

### `egotop.options(items)`

**Signature:** `egotop.options(items: sequence<table>) -> table`

Each item may contain `label` and `cmd` string fields. Missing fields are treated as empty strings. The helper returns a static text declaration with one row per item; labels are left-aligned to a width of 12 characters before the command text. It does not register interactive actions or make the rows selectable.

## Container definition fields

`registry:register()` and `egotop.layout()` share the following parser. Values not listed here are not interpreted as container options.

| Field | Type | Behavior |
| --- | --- | --- |
| `id`, `name` | string | Identifier; `id` takes precedence. Flat layout generates `container_1`, etc. when omitted. |
| `description` | string | Optional description exposed in Canvas/context metadata. |
| `visible` | boolean | Visibility flag; defaults to native `ContainerConfig` default. |
| `region` | string | `top`/`header`, `left`, `main`/`center`/`flow`/`body`, `right`, or `bottom`/`footer`. |
| `order` | integer | Ordering hint. |
| `row` | integer | Optional row hint. |
| `width`, `height` | number or string | Number means fixed cells. Strings: `auto`, `fill`, `fill(n)`, or percentage such as `35%`. `fill(n)` is a positive relative weight. Invalid strings become `auto`. |
| `min_width`, `max_width`, `min_height`, `max_height` | integer or nil | Optional cell bounds. |
| `padding` | integer | Inner padding in cells; parser default `0`. |
| `transparent` | boolean | Transparent panel background flag. |
| `align` | string | `left`, `center`, or `right`; unrecognized values become `left`. |
| `border` | table or nil | Optional local border replacement; see border inheritance below. |
| `color` | string | Content foreground color. |
| `background` | string | Solid background; `transparent` sets transparent mode. |
| `gradient` | table | `direction` (`horizontal` default or `vertical`) and either `colors = {...}` or `from` plus `to`; at least two colors are required. |
| `opacity` | number | Clamped to `0..1`. |
| `font` | string | Optional font name. |
| `graph_style` | string | `bar` selects bars; other values select sparkline. |
| `effects` | string | `allow`, `isolated`, or default behavior (`exclude` for other strings). |
| `category` | string | `static`, `animated`, or `dynamic`; defaults to `static` unless a `kind`/`type` is supplied, in which case the component kind supplies its expected category. |
| `kind`, `type` | string | Component kind. `kind` takes precedence. |
| `title`, `text`, `preset`, `script`, `metric`, `separator_char` | string | Content-specific values. |
| `frames` | sequence of strings | Static frame data for component types that consume it. |
| `fields` | sequence of strings | Fields copied to inline callback state. |
| `content` | table | Single content declaration or a sequence of static text blocks; see below. |
| `animation` | string or table | A string selects a script. A table accepts `fps` (integer), `style` (string or nil), `speed` (number), `density` (number), `loop_anim` (boolean), and `script` (string, used only when no script is already set). |
| `init`, `update`, `render`, `on_render`, `resize` | function | Optional inline Canvas callbacks. |

Component `kind`/`type` names recognized by the parser: `text`, `ascii_logo`, `separator`, `greeting`, `cpu`, `memory`, `temperature`, `processes`, `network`, `uptime`, `graph`, `system`, `hardware`, `environment`, `terminal`, `storage`, `activity`, `session`, `header`, `telemetry`, `spinner`, `typewriter`, `matrix`, `particles`, `frames`, `ascii_object`, and `canvas`. The `lua`, `shader`, and `christmas_tree` aliases map to Canvas. Unknown values fall back to text.

A `content` table can specify `kind`/`type`, `text`, `script`, or `fields`. A sequence of `content` tables is currently restricted to static text blocks; Canvas and telemetry blocks cannot be combined in that sequence. Use one `content = egotop.telemetry(...)` or `content = egotop.canvas(...)` value instead.

### Static text and paragraph behavior

Static `text` content is rendered by the native Rust text path, not by a Lua Canvas. It supports container alignment and terminal display-width handling. A sequence of static `content` blocks is joined with newline separators; it is not a rich-text or per-span styling system. The current parser does not provide a paragraph constructor, rich text runs, or automatic word wrapping for Canvas callbacks. `canvas:text()` draws one row and does not wrap; use `canvas:ascii()` for explicit rows or wrap text yourself before drawing. See [Rendering](rendering.md) for Canvas text behavior and Unicode limitations.

## Global border inheritance and overrides

The global default belongs in `egotop.config({ border = {...} })`:

```lua
egotop.config({ border = { enabled = true, style = "rounded" } })
```

A container with no `border` field inherits the global border. A local border table replaces the entire global border configuration for that container. It does not partially merge with the global table.

```lua
egotop.config({ border = { enabled = true, style = "rounded", color = "#39FF88" } })

egotop.layout({
    containers = {
        { id = "inherit", title = "Inherited", text = "Uses the global border" },
        { id = "double", title = "Local style", text = "Uses double border", border = { enabled = true, style = "double" } },
        { id = "plain", title = "Disabled", text = "No border", border = { enabled = false } },
    },
})
```

Precedence for each container:

1. Start with the global `Config.border` value.
2. If the container declares a `border` table, replace the global value with that parsed local configuration.
3. Apply a `container_styles[id].border_style` and/or `border_color` adjustment, if present.
4. If the resolved style is still unspecified, use the active theme's `border_type` fallback.

`border.enabled` defaults to true inside a supplied border table. `style = "none"` or `style = "off"` disables the border. Supported style names are `rounded`, `plain`/`solid`, `double`, `thick`, `ascii`, and `none`/`off`. Border color accepts a valid color specification such as `#RRGGBB`, a named color, or `reset`.

A missing local `border` and an explicit `{ enabled = false }` are different states: the first inherits; the second disables the border. One container's local table does not mutate global configuration or another container. Resolution is centralized in Rust before geometry calculation.

## `egotop.container_styles(styles)`

**Signature:** `egotop.container_styles(styles: map<string, table>) -> nil`

Each key is a container ID. Supported style fields:

| Field | Type | Behavior |
| --- | --- | --- |
| `background` | string | `inherit`, `transparent`/`reset`, or a solid color. |
| `foreground` | string or nil | Content foreground override. |
| `border_color` | string or nil | Border color override; validated. |
| `border_style` | string or nil | Border style override; validated with border parser. |
| `gradient` | table | Same gradient shape as a container definition. |
| `opacity` | number | Clamped to `0..1`. |
| `backdrop` | table or nil | `{ dim = 0.0..=1.0, blur = 0..=8, tint = "#RRGGBB" }` applied over underlying cells before container Canvas/text render. |
| `effects` | string | `allow`, `isolated`, or `exclude` (default for unknown values). |
| `animation` | string or nil | Optional named animation setting. |

The style table for a supplied ID replaces that ID's stored `ContainerStyle` entry. It is applied after the global/local border resolution for the border style/color fields; it does not provide a separate `enabled` property. This function does not clear style entries for IDs omitted from a later call.

## Inline callbacks

Callbacks may be declared on the container table or inside the single `content` table:

```lua
{
    id = "clock",
    title = "Clock",
    fields = { "time" },
    init = function(ctx) end,
    update = function(dt, elapsed, ctx) end,
    render = function(canvas, ctx)
        canvas:text(0, 0, ctx.sys.time, ctx.theme.primary)
    end,
    resize = function(ctx) end,
}
```

| Callback | Signature | Lifecycle |
| --- | --- | --- |
| `init` | `init(ctx)` | Called when the isolated Canvas callback instance initializes. |
| `update` | `update(dt, elapsed, ctx)` | Called during updates. `dt` is delta time; `elapsed` is elapsed time. |
| `render` / `on_render` | `render(canvas, ctx)` | Draw the container's isolated Canvas. |
| `resize` | `resize(ctx)` | Called when the Canvas dimensions change. |

Declaring any callback turns the container into an animated Canvas component. Callback functions are dumped to bytecode and loaded into a separate VM. Outer-scope upvalues are not serialized. Values in `fields` are copied into `ctx.state.fields`.

## Related references

- [Configuration API](configuration.md) for global settings and global borders.
- [Rendering API](rendering.md) for Canvas methods and context fields.
- [Runtime](runtime.md) for script lookup, reload, and isolated resource lifecycle.
