# Themes

[← Animations & Intros](animations.md) · [Lua API Index](README.md) · [Events & Input →](events.md)

## `egotop.theme(options)`

Applies a built-in theme module, a custom theme setup function, or inline color overrides.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `theme` | `function\|table\|string` | No | Active theme | Theme module setup function (e.g., `require("themes.nord").setup`), theme table, or name. |
| `name` | `string` | No | — | Theme display name. |
| `background`, `panel_background` | `string` | No | — | Base and container background hex colors. |
| `primary`, `secondary`, `accent` | `string` | No | — | Primary, secondary, and accent hex colors. |
| `text`, `muted`, `border`, `danger` | `string` | No | — | Text, muted label, border, and alert hex colors. |
| `borders` | `table` | No | — | Custom border glyphs: `{ top_left, top_right, bottom_left, bottom_right, horizontal, vertical }`. |

- **Returns**: `nil`.
- **Errors**: Rejects unknown keys in the theme table and `borders`.

```lua
local sakura = require("themes.sakura")
egotop.theme({ theme = sakura.setup })
```

Inside any panel or effect callback, the resolved palette is available as `ctx.theme` (`background`, `panel_background`, `primary`, `secondary`, `accent`, `text`, `muted`, `border`, `danger`).
