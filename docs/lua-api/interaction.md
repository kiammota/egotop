# Keyboard & Mouse Interactivity API

[← Events & Scroll](events.md) · [Lua API Index](README.md) · [Approved Specification](../specs/interaction.md)

Egotop provides a deterministic, sandboxed keyboard and mouse interactivity system owned by the Rust runtime (`src/ui/interaction.rs`). Lua containers never overlap (no Lua overlays or pop-ups; native engine modals such as `:`, customizer, help, and toasts remain an explicit engine-only exception). Multi-view panels use a **Rust-owned Page Stack per container** sharing the container's single Canvas.

## Focus & Container Options

| Container Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `focusable` | `boolean` | `true` (`false` for `header`/`footer`) | Whether the container participates in focus (`Tab`, `Alt+Arrows`, click). |
| `focus_order` | `integer` | Layout order | Explicit `Tab`/`Shift+Tab` ordering priority. |
| `on_event` | `function(ev, ctx) -> boolean?` | `nil` | Inline event handler (or export `M.on_event(ev, ctx)` / per-page `on_event`). |

Theme focus border color: set `focus_border = "#RRGGBB"` in `egotop.theme()` (fallback: `theme.primary`).

## Per-Container Page Stack (Frames)

Each entry on a container's navigation stack is called a **frame** (never "node", which refers to `CanvasNode`). Configs without `M.pages` behave identically to single-page containers.

- **Declaration (validated at load time)**: export `M.pages = { name = page_module_or_render_fn, ... }` and optional `M.initial_page = "name"`. Each page entry must be a function `render(canvas, ctx)` or a table with `render(canvas, ctx)` and optional `on_event(ev, ctx)`.
- **Navigation API (inside `on_event`)**:
  - `ctx.push(name, params?) -> boolean`: pushes a new frame (starts at scroll `0`). Cycles (`A -> B -> A`) create independent frames. Max depth is `16`.
  - `ctx.pop() -> boolean`: pops the top frame and restores the previous frame's saved scroll and `page_state`; returns `false` at depth `1`.
  - `ctx.replace(name, params?) -> boolean`: replaces the top frame in place (for sibling pages without history).
  - At most **one** navigation action is allowed per `on_event` invocation and is applied **after** the handler returns (zero reentrancy). A second call in the same invocation logs a diagnostic and is ignored. Unknown page names, depth > 16, or non-plain `params` emit a diagnostic without crashing or navigating.
- **Page Context Fields**: `ctx.page` (active page name), `ctx.params` (plain data: string, number, boolean, or tables thereof; max 8 KiB / depth 8), `ctx.depth` (`>= 1`), `ctx.page_state` (per-frame Lua table preserved while below top), and `ctx.state` (container-wide shared Lua table).
- **Per-`(container, frame)` Scroll**: `ctx.scroll`, `ctx.set_scroll(n)`, `ctx.set_scroll_max(max)`, and mouse wheel always operate on the top frame. A pushed page calling `ctx.set_scroll_max(0)` never clamps frames below it; `pop` restores the saved offset and re-clamps on the next render only if content shrank.
- **Focus, Capture, Regions & `Esc`**:
  - Switching pages **never changes focus** and always resets `capture` to `"none"`.
  - Clickable regions are **invalidated immediately** on `push`/`pop`/`replace` so queued clicks in the same input drain pass receive `region = nil` until the next render.
  - `Esc` precedence: (1) text capture via handler/`line_editor`; (2) if handler did not consume and `ctx.depth > 1`, engine performs `pop`; (3) default behavior.
- **Hot-Reload**: On a successful reload, stack names, `params`, and per-frame scroll offsets are preserved if all pages still exist (otherwise truncated to the longest valid prefix, or reset to `initial_page` if the root disappeared). Because the Lua VM is rebuilt, `ctx.page_state` and `ctx.state` are recreated (`M.init` runs again); `egotop.line_editor({ id = ... })` preserves value/cursor by `id`. Failed reloads preserve the entire last good state.

## Context-Independent Event Schemas

- **Printable keys without `ctrl`/`alt`/`super`** ALWAYS emit `{ type = "text", text = "<utf8>" }` (including shifted chars and ABNT2 `ç`, `é`, `ã`, `/`, `;`, `~`).
- **Structural keys & `ctrl`/`alt`/`super` chords** ALWAYS emit `{ type = "key", key, mods = { ctrl, alt, shift, super }, repeat }`. A single keypress never emits both.
- **Bracketed paste** emits one `{ type = "paste", text }` event (max 64 KiB).
- **Mouse** emits `{ type = "mouse", kind = "down"|"up"|"drag"|"scroll", button, x, y, mods, clicks, delta_y, region, region_data }` with `(x, y)` strictly 0-based local to `inner_rect`.
- **Focus lifecycle**: `{ type = "blur" }` is always delivered before `{ type = "focus" }`.

## Interactive Regions, Editor & Fuzzy

- **Agnostic drawing primitives**: `canvas:braille_dot(sx, sy, fg, bg?, z?)`, `canvas:plot({ x, y, w, h, values, min?, max?, mode = "braille_area"|"braille_line"|"braille_mirror"|"braille_top"|"blocks", color?, gradient?, bg?, z? })`, `canvas:bar({ x, y, w, ratio, filled_char?, empty_char?, color?, gradient?, empty_color?, bg?, z? })`, and `canvas:box({ x, y, w, h, style?, color?, bg?, title?, right_title?, footer?, z? })`.
- `canvas:region({ id, x, y, w, h, scrollable?, data? })` and `canvas:text_region(id, x, y, text, fg?, bg?, opts?)` (width via `unicode-width`).
- `egotop.input_cursor({ style = "block"|"line"|"underline", blink = true|false, blink_ms = 530 })`: sets the global default text input cursor style and blink behavior.
- `egotop.line_editor({ id?, value?, placeholder?, max_len?, cursor?, cursor_style?, cursor_blink?, cursor_blink_ms?, on_change?, on_submit?, on_cancel? })`: grapheme-cluster & display-width accurate editor with customizable cursor (`ed:cursor_style()`, `ed:cursor_blink()`, `ed:set_cursor(opts)`, `ed:cursor_glyph(t?)`, `ed:render_value(t?)`); `id` preserves value/cursor across hot-reloads.
- `egotop.fuzzy(query, items, { key?, limit? })`: native Rust fuzzy filter & ranker.

## Handler `ctx` Allowlist & Sandbox

Inside `on_event(ev, ctx)`: `ctx.name`, `ctx.focused`, `ctx.capture`, `ctx.state`, `ctx.page`, `ctx.params`, `ctx.depth`, `ctx.page_state`, `ctx.push(name, params?)`, `ctx.pop()`, `ctx.replace(name, params?)`, `ctx.scroll`, `ctx.set_scroll(n)`, `ctx.set_scroll_max(max)`, `ctx.set_capture("text"|"none")`, `ctx.focus(name)`, `ctx.request_redraw()`, and `ctx.run_command(cmd)` (**v1 allowlist strictly `:colorscheme <name>` and `:layout <mode>`**).

Per-invocation budgets: `100k` instructions (`on_event`), `5M` (`render`/`update`), `200k` (`egotop.processes` Lua `filter`), plus `100 ms` safety timeout. After 5 consecutive `on_event` errors, the circuit-breaker disables that handler and forces `capture = "none"`.
