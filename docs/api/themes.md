# Themes

Themes define the resolved color palette and border defaults used by containers, Canvas nodes, and borders. Built-in themes are Lua modules in `lua/themes/`. User themes are authored as Lua modules under `~/.config/egotop/themes/*.lua` and can add new themes or override built-in names.

## Applying a theme in `egotop.lua`

Use `egotop.theme(options)` with a theme module's `setup` function, a table, or a theme name string, plus optional color overrides:

```lua
local matrix = require("themes.matrix")

egotop.theme({
    theme = matrix.setup,
    accent = "#FFC857",
})
```

## Theme fields

| Field | Type | Purpose |
| --- | --- | --- |
| `name` | `string` | Theme identifier (falls back to filename when omitted). |
| `background` | `string` | Base application background (`#RRGGBB`, named color, or `"transparent"` / `"reset"`). |
| `panel_background` | `string` | Default container panel background. |
| `primary` | `string` | Primary highlight color. |
| `secondary` | `string` | Secondary accent color. |
| `accent` | `string` | Emphasis color. |
| `text` | `string` | Default body text foreground. |
| `muted` | `string` | Dimmed/secondary text color. |
| `border` | `string` | Default border color. |
| `danger` | `string` | Error and alert color. |
| `border_type` | `string` | Border style preset (`"rounded"`, `"plain"`, `"double"`, `"thick"`, `"ascii"`, `"none"`). |
| `borders` | `table` | Custom border glyph overrides (`top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, `vertical`). |

## Custom Lua theme module

Create `~/.config/egotop/themes/my_theme.lua`:

```lua
local M = {}

function M.setup()
    return {
        name = "my_theme",
        background = "#0A0E14",
        panel_background = "#10161F",
        primary = "#39FF88",
        secondary = "#00D9FF",
        accent = "#FFC857",
        text = "#E5E5E5",
        muted = "#5F7D6B",
        border = "#1F7A4C",
        danger = "#FF5555",
        border_type = "rounded",
    }
end

return M
```

## Runtime theme switching

```text
:colorscheme
:colorscheme nord
:reload
```

`:colorscheme` opens the theme picker or applies a named theme from the built-in or user Lua theme catalog. `:reload` rebuilds the catalog after editing theme files.
