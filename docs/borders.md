# Borders

Egotop renders every bordered UI element—the main window, header, system panels, modals, and the command-line autocomplete popup—through a single centralized `BorderChars` structure (`src/ui/borders.rs`) stored on the active `Theme`.

## Container border ownership

Container border visibility and style use a separate global policy. Configure the default once in `egotop.config`:

```lua
egotop.config({
    border = {
        enabled = true,
        style = "rounded",
    },
})
```

Every container without a `border` property inherits this default. A local table is a complete override for that container only; it never changes the global configuration or sibling containers. Use `border = { style = "double" }` to select another style, or `border = { enabled = false }` to explicitly suppress a border while the global default remains enabled. Omitting `border` and disabling it are different states: omission inherits, while `enabled = false` disables. A local border table defaults to enabled.

The resolution order is global `egotop.config.border`, then a complete local container `border` table when present, then the matching `container_styles` `border_style`/`border_color` runtime override. When no explicit border style is present, the active theme supplies the preset.

This policy controls container borders only. The screen-sized background surface retains its own independent border configuration; it does not inherit this container default. Theme `border_type` remains the fallback when the global or local table omits `style`, and `borders` defines individual border characters used by themed UI elements.

## Border Properties

Every border consists of 11 configurable single-cell characters plus a preset `style`:

| Property | Default (`rounded`) | Purpose |
|---|---|---|
| `style` | `"rounded"` | Applies a full preset (`rounded`, `plain`, `double`, `thick`) |
| `top_left` | `"╭"` | Top-left corner |
| `top_right` | `"╮"` | Top-right corner |
| `bottom_left` | `"╰"` | Bottom-left corner |
| `bottom_right` | `"╯"` | Bottom-right corner |
| `horizontal` | `"─"` | Top and bottom horizontal edges |
| `vertical` | `"│"` | Left and right vertical edges |
| `left_separator` | `"├"` | Left junction separator |
| `right_separator` | `"┤"` | Right junction separator |
| `top_separator` | `"┬"` | Top junction separator |
| `bottom_separator` | `"┴"` | Bottom junction separator |
| `intersection` | `"┼"` | Cross intersection |

### Built-in Presets

- `rounded`: `╭ ╮ ╰ ╯ ─ │ ├ ┤ ┬ ┴ ┼`
- `plain` (also accepted as `solid`): `┌ ┐ └ ┘ ─ │ ├ ┤ ┬ ┴ ┼`
- `double`: `╔ ╗ ╚ ╝ ═ ║ ╠ ╣ ╦ ╩ ╬`
- `thick`: `┏ ┓ ┗ ┛ ━ ┃ ┣ ┫ ┳ ┻ ╋`
- `ascii`: `+ + + + - | + + + + +`
- `none`: Sem bordas (espaço em branco)

## Runtime Customization

Use `:set` in the command line (`:`) to inspect and modify borders live without restarting:

```text
:set border.style double
:set border.horizontal ━
:set border.vertical ┃
:set border.top_left ╔
:set border.bottom_right ╝
```

As soon as you press `Enter`, all panels, windows, and the autocomplete popup reflect the updated border characters immediately.

### Autocomplete Support

Typing `:set border.` triggers contextual completion listing every property (`border.style`, `border.horizontal`, `border.vertical`, `border.top_left`, etc.). Typing `:set border.style ` suggests `rounded`, `plain`, `double`, `thick`, and `ascii`. Typing `:set border.horizontal ` suggests common single-width box-drawing characters.

## Character Validation

Every individual border character is validated before updating the active border set (`validate_border_char`):
- Must contain **exactly 1 Unicode scalar character** (empty strings and multi-character strings are rejected).
- Control characters are rejected.
- Terminal display width (`unicode-width`) **must equal 1** — zero-width combining marks and double-width characters/emojis (e.g. `🔥`, `❌`) are rejected so borders never misalign panels.

If validation fails, Egotop displays an English error message in the bottom status line and preserves the previous border configuration unchanged.

## Persistent Border Configuration

Runtime `:set border.*` changes are temporary until saved. Edit `egotop.lua` or theme modules on disk; the filesystem watcher reloads those resources automatically. Set the container default in the main Lua entrypoint, and keep glyph customization in the theme:

```lua
-- ~/.config/egotop/egotop.lua
egotop.config({
    border = {
        enabled = true,
        style = "rounded",
        color = "#39FF88",
    },
})

-- A specific container can opt out without changing the global default.
local registry = egotop.container_registry()
registry:register("header", {
    kind = "header",
    border = { enabled = false },
})
```

Theme modules continue to provide `border_type` as the style fallback and may customize individual characters through `borders` (`top_left`, `top_right`, `bottom_left`, `bottom_right`, `horizontal`, and `vertical`). The global container table takes precedence over the theme fallback when it supplies an explicit `style`.
