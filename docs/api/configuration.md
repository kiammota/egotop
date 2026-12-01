# Configuration API

On Linux, the default main file is `~/.config/egotop/egotop.lua`. It is evaluated by the embedded Lua 5.4 runtime. Each function below is registered on the global `egotop` table by `src/lua/api.rs`.

## `egotop.config(options)`

**Purpose:** Set general application options, selected typography options, and the global container border default.

**Signature:** `egotop.config(options: table) -> nil`

| Field | Lua type | Default / behavior |
| --- | --- | --- |
| `name` | string | `"egotop"`; application name. |
| `greeting` | string | `"HELLO, {user}!"`; greeting text. |
| `user_override` | string | `nil`; optional displayed username override. Omitted values preserve the current value. In a Lua table, assigning `nil` removes the key, so it is treated as omitted rather than as a clearing instruction. |
| `message` | string | `"Welcome back to your Linux environment."`. |
| `refresh_rate_ms` | integer | `1000`; system refresh interval in milliseconds. |
| `refresh_rate` | integer | Alias used only when `refresh_rate_ms` is absent. |
| `animation_fps` | integer | `30`; target application animation FPS setting. |
| `fps` | integer | Alias used only when `animation_fps` is absent. |
| `time_format` | string | `"%H:%M:%S"`; chrono-style time format. |
| `date_format` | string | `"%m/%d/%Y"`; chrono-style date format. |
| `hide_unavailable` | boolean | `false`. |
| `view_mode` | string | `"dashboard"`; accepts `"dashboard"`, `"compact"`, or `"minimal"`; unrecognized values map to dashboard. |
| `default_page` | integer | `1`; clamped to `1..3`. |
| `startup_animation` | string | `"none"`; startup transition name. |
| `startup_duration_ms` | integer | `1100`; startup animation duration field. |
| `font` | string | `"ANSI Shadow"`; primary typography font. |
| `ascii_fallback` | boolean | `false`. |
| `use_nerd_fonts` | boolean | `true`. |
| `marquee_speed` | number | Schema default `12`; text marquee speed. |
| `border` | table | Global default border; see below. Omitted or nil-valued keys do not replace the current setting. In a fresh configuration, the native default is disabled. |

Omitted fields preserve their current values in the configuration bundle. The function returns no value.

### Global border table

`border` accepts:

| Field | Type | Behavior |
| --- | --- | --- |
| `enabled` | boolean | Defaults to `true` when a border table is supplied. |
| `style` | string | Optional: `rounded`, `plain`, `solid` (alias of plain), `double`, `thick`, `ascii`, `none`, or `off` (alias of none). |
| `color` | string | Optional; `#RRGGBB`, named color, or `reset`. |
| `title` | string or nil | Optional border title. |

If no global `border` table is supplied, the native base configuration starts with borders disabled. The shipped `lua/egotop.lua` template explicitly enables the global border, so a fresh default user configuration normally shows borders. If a table is supplied without `enabled`, its enabled default is `true`. A container without a local override inherits this global configuration. A local container border table replaces it rather than merging each field; `{ enabled = false }` explicitly disables one container. See [containers and border precedence](containers.md#global-border-inheritance-and-overrides).

### Example

```lua
egotop.config({
    name = "Egotop",
    refresh_rate_ms = 1000,
    animation_fps = 60,
    time_format = "%H:%M:%S",
    date_format = "%Y-%m-%d",
    view_mode = "dashboard",
    default_page = 1,
    border = { enabled = true, style = "rounded", color = "#39FF88" },
})
```

## `egotop.wait(options)`

**Purpose:** Configure the optional startup wait-for-input screen and its cursor.

**Signature:** `egotop.wait(options: table) -> nil`

| Field | Type | Default when `egotop.wait` is called |
| --- | --- | --- |
| `enabled` | boolean | `true`. |
| `message` | string | Existing init message (`"Press any key to start"` in base defaults). |
| `trigger` | string | Existing startup trigger; accepts `mouse`, `key`/`keyboard`, or any other value for `any`. |
| `animation` | string | Existing startup animation unless supplied; sets the wait animation name. |
| `cursor` | table | Optional cursor configuration; if supplied, `enabled` defaults to `true`. |

Cursor table fields: `enabled` boolean, `character` string, `color` string, `blink` boolean, and `blink_interval_ms` integer. Cursor blink interval is clamped to a minimum of 50 ms. Omitted fields preserve their current values. Return value is nil.

```lua
egotop.wait({
    enabled = true,
    message = "Click or press a key to continue",
    trigger = "any",
    animation = "cursor_expand",
    cursor = { enabled = true, character = "▌", color = "#39FF88", blink = true },
})
```

## `egotop.theme(options)`

**Purpose:** Apply a theme module/table and then apply explicit overrides.

**Signature:** `egotop.theme(options: table) -> nil`

The optional `theme` field may be a function returning a theme table, a table with a `setup()` function, or a theme table directly. Other fields in `options` override fields from the resolved base theme.

Supported fields: `name`, `background_transparent` (boolean), `background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, `danger`, `border_type`, and `borders`.

`borders` can define `top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, and `vertical` glyph strings. `border_type` accepts the same style names as the global border config. An invalid `border_type` is ignored by this theme parser; border table parsing in `egotop.config` reports invalid styles.

```lua
local nord = require("themes.nord")
egotop.theme({ theme = nord.setup, accent = "#88C0D0" })
```

## `egotop.background(options)`

**Purpose:** Set the static background base color and opacity.

**Signature:** `egotop.background(options: table) -> nil`

Only two fields are parsed:

| Field | Type | Behavior |
| --- | --- | --- |
| `color` | string | Non-empty string selects a solid color. An empty string resets the base to the theme background. If omitted or assigned `nil` in a table literal, the previous base color value is retained. |
| `opacity` | number | Clamped to `0..1`; the current opacity is retained when omitted. |

Important: calling this function resets legacy effect/preset/layer/Lua-effect state and selects the static base-background path. It does not configure background effect modules or native layers. See [backgrounds](backgrounds.md).

```lua
egotop.background({ color = "#101820", opacity = 0.95 })
-- Return to the active theme's background color:
egotop.background({ color = "" })
```

## `egotop.header(options)`

**Purpose:** Configure header rendering settings. It does not create or register a header container.

**Signature:** `egotop.header(options: table) -> nil`

Fields: `enabled`, `show_clock`, `show_date`, `show_indicators`, `show_fps` (booleans); `format` (optional string); `color` (optional string); and `align` (`left`, `center`, or `right`; unrecognized values become `left`). Existing values are preserved when a field is omitted. Base defaults: enabled, clock/date/indicators on, FPS off, no explicit format/color, left alignment. Lua table literals omit keys whose values are `nil`; this API therefore does not use a nil-valued field as a clearing operation.

The format string supports these literal placeholders:

| Placeholder | Value |
| --- | --- |
| `{name}` | Configured application name. |
| `{time}` | Local time using `time_format`, or an empty string when `show_clock` is false. |
| `{date}` | Local date using `date_format`, or an empty string when `show_date` is false. |
| `{cpu}` | Rounded CPU usage percentage, or `--` when unavailable. |
| `{mem}` | Rounded memory usage percentage, or `--` when unavailable. |
| `{fps}` | Current rounded frame rate when enabled; otherwise an empty string. |
| `{view}` | Lowercase view-mode label when indicators are enabled; otherwise empty. |
| `{indicators}` | View label and a `paused` suffix when applicable; empty when indicators are disabled. |
| `{status}` | `running` or `paused`. |

The header widget deliberately renders one line and truncates it to the available width. The layout still needs a container with `kind = "header"` (usually `region = "top"`). The format string is consumed by the native header widget; it is not an arbitrary Lua callback.

## `egotop.footer(options)`

**Purpose:** Configure footer rendering settings. It does not create or register a footer container.

**Signature:** `egotop.footer(options: table) -> nil`

Fields: `enabled` boolean, `text` string, `icon` string or nil, `color` string or nil, `align` (`left`, `center`, `right`), `animation` string or nil, and `fps` integer clamped to `1..60`. Base defaults: enabled, text `"Monitoring system telemetry"`, icon `"spinner"`, left alignment, animation `"spinner"`, FPS `12`.

A corresponding footer/spinner container must be declared in the layout, typically in `region = "bottom"`.

## Compatibility restore functions

These functions are registered for configuration persistence and compatibility. They are not intended as the normal way to write `egotop.lua`.

### `egotop.restore_config(config)`

**Signature:** `egotop.restore_config(config: table) -> nil`

Deserializes a Lua table into the native `Config` structure, validates it, then replaces the current configuration bundle's config, theme, startup wait animation, and background Lua-effect references. Invalid saved data raises a Lua runtime error instead of being applied.

### `egotop.restore_config_json(json)`

**Signature:** `egotop.restore_config_json(json: string) -> nil`

Performs the same validated restore from a JSON string. This form is retained because Lua tables cannot represent keys whose values are `nil`; the JSON path preserves explicit serialized `null` values for optional fields. Invalid JSON or an invalid restored configuration raises a Lua runtime error.


---

## `egotop.intro({ ... })` & Strict API Field Validation

### Startup Intro (`egotop.intro`)
Defines a one-shot startup animation with a predefined duration that runs before revealing the dashboard:

```lua
egotop.config({
    name = "sakura",
    fps = 24, -- controls terminal animation tick rate; keyboard/mouse input always redraws immediately
})

egotop.intro({
    enabled = true,
    script = "animations.sakura_intro",
    duration_ms = 2400, -- or `duration = 2.4` (seconds)
    skippable = true,   -- Esc / Enter / Space skips immediately when true
})
```

### Strict Key Validation
Every `egotop.*` configuration table (`config`, `intro`, `wait`, `theme`, `background`, `header`, `footer`, `layout`, `mosaic`, `container`, `text`, `animation`, and nested `border`/`layout` tables) validates all keys against its explicit schema. Unknown or misspelled fields fail immediately with an explicit `Unknown field(s) ... Valid fields: ...` error.
