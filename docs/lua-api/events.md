# Events, Immediate Input & Commands

[← Themes](themes.md) · [Lua API Index](README.md)

## Decoupled Input Architecture

Egotop processes keyboard, mouse, and scroll wheel events on a dedicated input path **completely decoupled from the visual FPS** configured in `egotop.config({ fps = ... })`. Even if a dashboard runs at 2 FPS, scrolling, typing commands, and quitting respond immediately.

## Viewport Scrolling in Lua Panels

Scroll state is strictly isolated per Canvas/Container: scrolling one container with the mouse wheel (hovering over it) or keyboard (`↑`/`↓`/`j`/`k`/`PageUp`/`PageDown`/`Home` after hovering or clicking it) never moves sibling containers, and non-scrollable containers (`max_rows == 0`) remain unaffected. Panels integrate via two per-Canvas `ctx` fields:

- **`ctx.scroll`** (`integer`): Current 0-based vertical line offset.
- **`ctx.set_scroll_max(max_rows)`** (`function(integer)`): Reports the panel's maximum valid scroll offset on each render. Always call `ctx.set_scroll_max(...)` so Rust clamps the scroll state to your real content bounds and scrolling back up from the bottom is instantaneous.

```lua
local total_rows = #entries
local needs_scroll = total_rows > h
local visible_h = needs_scroll and math.max(1, h - 1) or h
local max_scroll = math.max(0, total_rows - visible_h)
if ctx.set_scroll_max then
    ctx.set_scroll_max(needs_scroll and max_scroll or 0)
end
local scroll = needs_scroll and math.min(ctx.scroll or 0, max_scroll) or 0
```

## Default Controls & Interactive Commands

| Input | Action |
| :--- | :--- |
| `↑` / `↓`, `k` / `j`, Mouse Wheel | Scroll active panel viewport immediately. |
| `:` | Open interactive command bar (`:help`, `:colorscheme`, `:config`, `:configs off`, `:reload`, `:write`, `:quit`). |
| `?` | Toggle help overlay. |
| `Esc` / `Enter` / `Space` | Skip active `egotop.intro()` (when `skippable = true`). |
| `q` / `Ctrl+C` | Quit Egotop. |
