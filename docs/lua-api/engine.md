# Engine & Global Configuration

[← Lua API Index](README.md) · [Containers & Layouts →](containers.md)

## Table of Contents
- [`egotop.config(options)`](#egotopconfigoptions)
- [`egotop.intro(options)`](#egotopintrooptions)
- [`egotop.wait(options)`](#egotopwaitoptions)
- [`egotop.header(options)`](#egotopheaderoptions)
- [`egotop.footer(options)`](#egotopfooteroptions)
- [`egotop.options(options)`](#egotopoptionsoptions)
- [`egotop.container_styles(styles)`](#egotopcontainer_stylesstyles)
- [`egotop.api_version`, `quality`, `reduce_motion`, `photosensitive_stats`](#render-core-v2-runtime-controls)

---

### `egotop.config(options)`

Configures global application identity, telemetry refresh cadence, visual FPS, typography, and default container borders.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `name` | `string` | No | `"egotop"` | Application/dashboard display name (`{name}` token in header). |
| `greeting` | `string` | No | — | Greeting text used by greeting/intro components. |
| `user_override` | `string` | No | `nil` | Overrides the detected OS username. |
| `message` | `string` | No | — | Subtitle or status message. |
| `refresh_rate_ms` / `refresh_rate` | `integer` | No | `1000` | System metric collection interval in milliseconds. |
| `fps` / `animation_fps` | `integer` | No | `30` | Visual frame rate for rendering & animations (input remains immediate and decoupled). |
| `time_format` | `string` | No | `"%H:%M:%S"` | `strftime` format string for `{time}`. |
| `date_format` | `string` | No | `"%Y-%m-%d"` | `strftime` format string for `{date}`. |
| `hide_unavailable` | `boolean` | No | `false` | Hint for hiding unavailable metric rows. |
| `default_page` | `string` | No | — | Initial view/page identifier. |
| `view_mode` | `string` | No | `"dashboard"` | Initial view mode (`"dashboard"`, etc.). |
| `startup_animation` | `string` | No | `"none"` | Legacy startup animation name (prefer `egotop.intro()` for custom Lua intros). |
| `startup_duration_ms` | `integer` | No | — | Duration in ms for `startup_animation`. |
| `font` | `string` | No | `"ANSI Shadow"` | FIGlet font name from `fonts/`. |
| `ascii_fallback` | `boolean` | No | `false` | Forces pure ASCII fallback glyphs. |
| `use_nerd_fonts` | `boolean` | No | `true` | Enables Nerd Font icon glyphs. |
| `marquee_speed` | `number` | No | — | Scroll speed for marquee text. |
| `border` | `table` | No | `{ enabled = true }` | Global border defaults: `{ enabled, style, color, title }`. |

- **Returns**: `nil`.
- **Side effects**: Mutates the active `LuaConfigBundle.config` immediately.
- **Errors**: Raises a Lua error if `options` (or `border`) contains an unknown key.

```lua
egotop.config({
    name = "Sakura",
    refresh_rate_ms = 1000,
    fps = 24,
    time_format = "%H:%M:%S",
    border = { enabled = true, style = "rounded", color = "#7B5378" },
})
```

---

### `egotop.intro(options)`

Configures a dedicated full-screen startup intro animation executed once on launch. See [Animations & Intros](animations.md) for the script contract.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | `boolean` | No | `true` | Enables or disables the intro sequence. |
| `script` | `string` | Conditional | `nil` | Lua module path (e.g., `"animations.sakura_intro"`). Required when `enabled = true`. |
| `duration_ms` | `integer` | No | `2400` | Intro duration in milliseconds. |
| `duration` | `number` | No | — | Alias for duration in seconds (converted to ms). |
| `skippable` | `boolean` | No | `true` | Allows skipping with `Esc`, `Enter`, or `Space`. |

- **Returns**: `nil`.
- **Errors**: Rejects unknown keys via `validate_allowed_keys`.

```lua
egotop.intro({
    enabled = true,
    script = "animations.sakura_intro",
    duration_ms = 2400,
    skippable = true,
})
```

---

### `egotop.wait(options)`

Configures startup wait-for-input behavior before entering the dashboard.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | `boolean` | No | `false` | Whether to pause for user input before showing the dashboard. |
| `message` | `string` | No | — | Prompt text shown while waiting. |
| `trigger` | `string` | No | — | Input trigger (`"any_key"`, `"enter"`, etc.). |
| `animation` | `string` | No | — | Optional waiting animation name. |
| `cursor` | `table` | No | — | Cursor config: `{ enabled, character, color, blink, blink_interval_ms }`. |

- **Returns**: `nil`.
- **Errors**: Rejects unknown keys in `options` and `options.cursor`.

---

### `egotop.header(options)`

Configures the built-in header renderer. Note: this configures *how* the header renders; you still register a container with `kind = "header"` to place it in the layout.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | `boolean` | No | `true` | Enables or disables header rendering. |
| `show_clock` | `boolean` | No | `true` | Shows time when using default format. |
| `show_date` | `boolean` | No | `false` | Shows date when using default format. |
| `show_indicators` | `boolean` | No | `true` | Shows runtime status indicators. |
| `show_fps` | `boolean` | No | `false` | Shows current FPS indicator. |
| `format` | `string` | No | `nil` | Custom template supporting `{name}`, `{time}`, `{date}`, `{cpu}`, `{mem}`. |
| `color` | `string` | No | Theme primary | Hex color (`"#RRGGBB"`) or named color. |
| `align` | `string` | No | `"left"` | `"left"`, `"center"`, or `"right"`. |

- **Returns**: `nil`.

```lua
egotop.header({
    enabled = true,
    format = "✿ {name}  │  {time}  │  CPU {cpu}%  │  MEM {mem}%",
    color = "#F7A8C4",
    align = "center",
})
```

---

### `egotop.footer(options)`

Configures the built-in footer renderer.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | `boolean` | No | `true` | Enables or disables footer rendering. |
| `text` | `string` | No | `""` | Footer text. |
| `icon` | `string` | No | `nil` | Leading icon glyph. |
| `color` | `string` | No | Theme muted | Foreground color. |
| `align` | `string` | No | `"left"` | `"left"`, `"center"`, or `"right"`. |
| `animation` | `string` | No | `nil` | Optional spinner/text animation. |
| `fps` | `integer` | No | `12` | Footer animation frame rate. |

- **Returns**: `nil`.

---

### `egotop.options(options)`

Helper constructor returning a plain text container content declaration from an options table (`{ kind = "text", text = ... }`).

- **Parameters**: `options` (`table`) — list or key-value pairs formatted as lines.
- **Returns**: `table` (`{ kind = "text", text = string }`).

---

### `egotop.container_styles(styles)`

Applies per-container presentation overrides keyed by container ID.

- **Parameters**: `styles` (`table<string, table>`) — map from container ID to style override table (border, color, background, opacity, `backdrop`, padding, etc.).
- **Returns**: `nil`.

---

### Render Core v2 Runtime Controls

- **`egotop.api_version`** (`integer`): Read-only `2` identifying Render Core v2.
- **`egotop.quality()`** -> `{ mode, scale, iter_scale }` and **`egotop.set_quality(mode)`** (`"low" | "medium" | "high" | "auto"`): Controls the `AutoQualityController` hysteresis loop.
- **`egotop.record_frame_ms(ms, target_ms?)`**: Feeds frame timing into `AutoQualityController` (`target_ms` defaults to `16.67`).
- **`egotop.reduce_motion()`** -> `boolean` and **`egotop.set_reduce_motion(enabled)`**: Disables flashes, flicker, and camera shake.
- **`egotop.photosensitive_stats()`** -> `{ reduce_motion, suppressed_frames, max_flashes_per_sec }`: Reports `PhotosensitiveGuard` status.
