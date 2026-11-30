# Themes

Themes define the resolved color palette used by widgets, borders, and Canvas callbacks. Built-in themes are Lua modules in `lua/themes/`. User themes can be written as Lua modules (`themes/*.lua`) or TOML files (`themes/*.toml`); either format can add a theme or override a built-in name. Lua modules are useful when the theme table is computed by `setup()`, while TOML is suitable for static values.

## Theme module shape

A theme module may return a table directly, a function returning a table, or a table with a `setup()` function that returns the theme table. The theme table is parsed by `egotop.theme()` and the theme loader.

```lua
local M = {}

function M.setup()
    return {
        name = "My Theme",
        background = "#101820",
        panel_background = "#17232D",
        primary = "#39FF88",
        secondary = "#83B5A1",
        accent = "#E6C76A",
        text = "#D8E2E8",
        muted = "#71828A",
        border = "#39FF88",
        danger = "#FF657A",
        border_type = "rounded",
    }
end

return M
```

## Supported theme fields

| Field | Type | Purpose |
| --- | --- | --- |
| `name` | string | Display name. The module filename is used as a fallback name when this is empty. |
| `background` | color string | Main theme background. |
| `panel_background` | color string | Default container background. |
| `primary`, `secondary`, `accent` | color strings | Main accent palette. |
| `text`, `muted`, `border`, `danger` | color strings | Text, muted text, border, and alert colors. |
| `background_transparent` | boolean | Theme-level background transparency flag. |
| `border_type` | string | `rounded`, `plain`/`solid`, `double`, `thick`, `ascii`, or `none`/`off`. |
| `borders` | table | Optional Lua theme glyph overrides: `top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, `vertical`. |

`egotop.theme({ theme = module.setup, ...overrides })` resolves the base table and applies the other fields as overrides. Calling `egotop.theme()` changes the theme configuration; it does not create containers.

## TOML theme files

The runtime also accepts static TOML theme files. The file may use a `[theme]` table or put the same fields at the top level. The supported names and values match the theme fields above; `name` falls back to the file name when empty or omitted.

```toml
[theme]
name = "My TOML Theme"
background = "#101820"
panel_background = "#17232D"
primary = "#39FF88"
text = "#D8E2E8"
border_type = "rounded"
```

TOML theme resources are scanned and validated by the runtime. The Lua `egotop.theme()` function itself accepts Lua functions/tables; it is not a TOML parser.

## Border style versus border glyphs

The style controls the border preset. The Lua `egotop.theme()` parser currently accepts six glyph keys: four corners, horizontal line, and vertical line. TOML theme files use the native `BorderCharsConfig` schema and can also set `left_separator`, `right_separator`, `top_separator`, `bottom_separator`, and `intersection`. The runtime border-character model exposes these additional properties through supported `:set border.<property>` commands as well. Glyphs are different from the global border enabled/style/color settings and from a container's optional local border override. See [Containers](containers.md#global-border-inheritance-and-overrides).

### Border glyph properties and validation

The active theme owns a resolved `BorderChars` set used by bordered UI elements. The native border model has eleven glyph properties:

| Property | Purpose |
| --- | --- |
| `top_left`, `top_right`, `bottom_left`, `bottom_right` | Corner characters. |
| `horizontal`, `vertical` | Horizontal and vertical edge characters. |
| `left_separator`, `right_separator`, `top_separator`, `bottom_separator` | T-junction separators. |
| `intersection` | Cross-junction character. |

The Lua `egotop.theme()` table accepts the four corners and the two edge characters (`top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, and `vertical`). Static TOML theme files use the native schema and can additionally set the five separator/intersection properties. The runtime `:set` command can update the native border glyph properties interactively; for example:

```text
:set border.horizontal ━
:set border.vertical ┃
:set border.top_left ╔
:set border.intersection ╬
```

Each glyph must be exactly one Unicode scalar character, must not be a control character, and must occupy exactly one terminal display cell. Empty values, multi-character strings, control characters, combining-only characters, and double-width characters are rejected. A rejected update leaves the previous glyph unchanged.

Runtime `:set` changes are temporary. To persist custom glyphs, edit the main Lua configuration or a theme resource on disk; the resource watcher reloads changes, and `:reload` requests a manual full reload. The global container border default and each container's optional border override are separate from theme glyph definitions. See [Configuration](configuration.md), [Containers](containers.md), and [Input](input.md).

## Selecting themes

At runtime, use:

```text
:colorscheme
:colorscheme nord
```

The first opens the theme picker; the second applies a named theme. The command resolves built-in themes and user Lua or TOML theme resources. `:reload` rebuilds the theme catalog after a file change.

## Typography and fonts

Egotop's font modules and FIGlet catalog are described separately in [Typography](typography.md). Theme files do not define font glyph data.
