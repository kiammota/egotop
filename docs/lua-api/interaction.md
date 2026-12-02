# Keyboard & Mouse Interactivity API

[← Events & Scroll](events.md) · [Lua API Index](README.md) · [Approved Specification](../specs/interaction.md)

Egotop provides a deterministic, sandboxed keyboard and mouse interactivity system owned by the Rust runtime (`src/ui/interaction.rs`). Containers never overlap (no overlays or pop-ups); multi-view panels use **stateful pages** (`ctx.state.view`) sharing the container's single Canvas.

## Focus & Container Options

| Container Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `focusable` | `boolean` | `true` (`false` for `header`/`footer`) | Whether the container participates in focus (`Tab`, `Alt+Arrows`, click). |
| `focus_order` | `integer` | Layout order | Explicit `Tab`/`Shift+Tab` ordering priority. |
| `on_event` | `function(ev, ctx) -> boolean?` | `nil` | Inline event handler (or export `M.on_event(ev, ctx)` from a script module). |

Theme focus border color: set `focus_border = "#RRGGBB"` in `egotop.theme()` (fallback: `theme.primary`).

## Pages Inside a Container

- Store the active page in `ctx.state.view` (e.g. `"list"` / `"details"`), dispatch in `M.render` / `M.on_event`, and split pages into modules via `require(...)`.
- Switching pages **never changes focus** and resets `ctx.set_capture("none")`.
- Save/restore per-page scroll via `ctx.scroll` and `ctx.set_scroll(n)`.
- `canvas:region` clears automatically every render pass.
- `Esc` precedence: active text capture / `line_editor` -> return from sub-page -> container default.

## Context-Independent Event Schemas

- **Printable keys without `ctrl`/`alt`/`super`** ALWAYS emit `{ type = "text", text = "<utf8>" }` (including shifted chars and ABNT2 `ç`, `é`, `ã`, `/`, `;`, `~`).
- **Structural keys & `ctrl`/`alt`/`super` chords** ALWAYS emit `{ type = "key", key, mods = { ctrl, alt, shift, super }, repeat }`. A single keypress never emits both.
- **Bracketed paste** emits one `{ type = "paste", text }` event (max 64 KiB).
- **Mouse** emits `{ type = "mouse", kind = "down"|"up"|"drag"|"scroll", button, x, y, mods, clicks, delta_y, region, region_data }` with `(x, y)` strictly 0-based local to `inner_rect`.
- **Focus lifecycle**: `{ type = "blur" }` is always delivered before `{ type = "focus" }`.

## Interactive Regions, Editor & Fuzzy

- `canvas:region({ id, x, y, w, h, scrollable?, data? })` and `canvas:text_region(id, x, y, text, fg?, bg?, opts?)` (width via `unicode-width`).
- `egotop.line_editor({ id?, value?, placeholder?, max_len?, on_change?, on_submit?, on_cancel? })`: grapheme-cluster & display-width accurate editor; `id` preserves value/cursor across hot-reloads.
- `egotop.fuzzy(query, items, { key?, limit? })`: native Rust fuzzy filter & ranker.

## Handler `ctx` Allowlist & Sandbox

Inside `on_event(ev, ctx)`: `ctx.name`, `ctx.focused`, `ctx.capture`, `ctx.state`, `ctx.scroll`, `ctx.set_scroll(n)`, `ctx.set_scroll_max(max)`, `ctx.set_capture("text"|"none")`, `ctx.focus(name)`, `ctx.request_redraw()`, and `ctx.run_command(cmd)` (**v1 allowlist strictly `:colorscheme <name>` and `:layout <mode>`**).

Per-invocation budgets: `100k` instructions (`on_event`), `500k` (`render`/`update`), `200k` (`egotop.processes` Lua `filter`), plus `100 ms` safety timeout. After 5 consecutive `on_event` errors, the circuit-breaker disables that handler and forces `capture = "none"`.
