# Specification: Lua Keyboard & Mouse Interactivity System

**Status:** Approved by author (with revisions)  
**Target:** Egotop Rust Engine & Lua 5.4 Public API  
**Governance:** Per [CONTRIBUTING.md](../../CONTRIBUTING.md), this specification defines the approved public Lua API contract for Phase 2 implementation.

---

## Table of Contents

1. [Current State: How Input Works Today](#1-current-state-how-input-works-today)
2. [Goals & Non-Negotiable Constraints](#2-goals--non-negotiable-constraints)
3. [Unified Handler Model & Coordinate Space](#3-unified-handler-model--coordinate-space)
4. [Focus Model & State Machine](#4-focus-model--state-machine)
5. [Complete Event Routing & Precedence Table](#5-complete-event-routing--precedence-table)
6. [Text Capture Mode vs. Command Mode (`:`)](#6-text-capture-mode-vs-command-mode-)
7. [Context-Independent Keyboard, Text & Paste Events](#7-context-independent-keyboard-text--paste-events)
8. [Mouse Events, Pointer Capture & Scroll Wheel](#8-mouse-events-pointer-capture--scroll-wheel)
9. [Interactive Regions & Hit-Testing](#9-interactive-regions--hit-testing)
10. [Text Input (`egotop.line_editor`) & Fuzzy Filtering (`egotop.fuzzy`)](#10-text-input-egotopline_editor--fuzzy-filtering-egotopfuzzy)
11. [Pages Inside a Container (No Overlays)](#11-pages-inside-a-container-no-overlays)
12. [Handler Context & Action Allowlist](#12-handler-context--action-allowlist)
13. [Non-Interruption Invariant](#13-non-interruption-invariant)
14. [Event Loop, Dirty Redraw & Performance](#14-event-loop-dirty-redraw--performance)
15. [Sandbox, Per-Invocation Limits & Circuit-Breaker](#15-sandbox-per-invocation-limits--circuit-breaker)
16. [Hot-Reload & State Preservation Semantics](#16-hot-reload--state-preservation-semantics)
17. [Terminal Capability Reporting (`egotop doctor` & `:check`)](#17-terminal-capability-reporting-egotop-doctor--check)
18. [Sakura Process Panel Showcase Specification](#18-sakura-process-panel-showcase-specification)
19. [Minimal Examples](#19-minimal-examples)
20. [Deferred Items & Explicit Non-Goals](#20-deferred-items--explicit-non-goals)

---

## 1. Current State: How Input Works Today

- **Terminal setup & teardown (`src/terminal/mod.rs`)**: `TerminalGuard::enter()` installs a panic hook and Unix `SIGHUP`/`SIGTERM`/`SIGINT` handlers (`TERMINATION_REQUESTED`), enables raw mode, enters the alternate screen, enables `EnableMouseCapture` (SGR mouse), and hides the cursor. `restore_terminal()` reverses all of these idempotently on `Drop` or panic. `EnableBracketedPaste` and Kitty keyboard enhancement are not yet enabled.
- **Event polling (`src/terminal/input.rs`)**: `InputEvent` has `Key(KeyEvent)`, `Mouse(MouseEvent)`, and `Resize(u16, u16)`. `read_single_filtered_event()` accepts only `KeyEventKind::Press` (ignoring `Repeat`, `Release`, `Paste`, and `FocusLost`). `poll_and_drain_events()` uses OS `poll(2)` (zero busy-wait) and drains up to `MAX_DRAIN_PER_PASS = 256` events FIFO.
- **Decoupled scheduler (`src/terminal/input.rs`, `src/app.rs`)**: `InputRenderScheduler` separates immediate UI redraws (`dirty_ui`) from visual animation stepping (`target_fps`).
- **Per-Canvas isolated scroll (`src/lua/effects.rs`, `src/app.rs`)**: `ScrollRegistry` stores `HashMap<String, CanvasScrollState>` keyed by container `owner_name` plus `active: Option<String>`. `ctx.scroll` reads `canvas_scroll(owner_name)` and `ctx.set_scroll_max(max)` immediately clamps `owner_name`'s offset to `0..=max`.
- **Lua sandbox (`src/lua/mod.rs`, `src/packages/limits.rs`)**: Strips `io`, `debug`, `dofile`, `loadfile`, `load`, `loadstring`, `package.loadlib`, restricts `os` to `{time, date, clock, difftime}`, enforces 32 MiB VM memory cap, and applies `2,000,000` instruction / `1500 ms` limits during config load.

---

## 2. Goals & Non-Negotiable Constraints

1. **100% Lua configuration** (no TOML config).
2. **Intact `Container -> Canvas -> Node` hierarchy**: Containers never contain containers; nodes never write directly to the terminal.
3. **Local-only Canvas coordinates**: Mouse `(x, y)` delivered to Lua is strictly 0-based relative to the container's `inner_rect` (after border and padding).
4. **Display-width accuracy**: Cursor movement, text clicks, truncation, and region widths use `unicode-width` and grapheme clusters, never raw UTF-8 byte offsets.
5. **Preserved sandbox**: No `io`, `os.execute`, `load`, `debug`, filesystem, or process execution. Per-invocation instruction budgets + wall-clock safety net on `on_event`, `render`, `update`, and `egotop.processes` Lua `filter`.
6. **Safe hot-reload & package auditing**: Validation failure preserves last-known-good state; `src/packages/security.rs` and `tests/package_security.rs` cover all new APIs.
7. **Full backwards compatibility**: Existing configs without `on_event` or `overlay` behave identically to today.

---

## 3. Unified Handler Model & Coordinate Space

- **Single handler model**: Consistent with existing panel modules (`M.init(ctx)`, `M.update(dt, elapsed, ctx)`, `M.render(canvas, ctx)`), interactive panels export **`M.on_event(ev, ctx) -> boolean?`**. When a container declares inline callbacks directly on `egotop.container({ render = ..., on_event = ... })`, Rust maps `on_event` to the exact same single per-container handler slot.
- **Exactly one `on_event` per container**: A container has at most one active `on_event` handler. If a container holds multiple `CanvasNode`s, the container's own `on_event` (if declared) or the **first** script `AnimationNode` whose module exports `M.on_event` receives events for that container. **ASSUMPTION:** Rejecting multiple `M.on_event` scripts in the same container is unnecessary when first-registered wins deterministically, and preserves compatibility with composite panels (e.g., spinner + script).
- **Unified local coordinate space**: Both `mouse` events (`ev.x`, `ev.y`) and `canvas:region({ id, x, y, w, h })` operate in the **container's `inner_rect` local cell space** (`0..inner_rect.width`, `0..inner_rect.height`), already discounted for border and padding. Exact translation:
  ```text
  local_x = terminal_col as i32 - inner_rect.x as i32
  local_y = terminal_row as i32 - inner_rect.y as i32
  ```
  When a `CanvasNode` occupies a sub-allocation within the container's Canvas, `canvas:region` coordinates are offset by that node's allocation `(alloc.x, alloc.y)` relative to `inner_rect` so hit-testing always matches the container's `inner_rect` local mouse coordinates.

---

## 4. Focus Model & State Machine

- **Single owner in Rust**: `InteractionState` owned by `App` holds `focused: Option<String>`, `capture: CaptureMode` (`None | Text`), `pointer_owner: Option<String>`, and per-container circuit-breaker counters.
- **Single focus invariant**: At most one container is focused at any time, or `None`.
- **`focusable`**: Defaults to `true` for body containers, and **`false`** for `kind = "header"` and `kind = "footer"`.
- **Focus order**: Active focusable containers ordered by `(focus_order.unwrap_or(i32::MAX), layout_order_index)`.
- **Visual indicator**: `theme.focus_border` (fallback: `theme.primary`). Focused bordered containers paint their border in `focus_border`; borderless focused containers highlight their title in `focus_border` (**ASSUMPTION:** when no title is set, no extra cells are overwritten).
- **Focus transitions**:
  1. Left/right/middle mouse `down` on a focusable container (clicking empty space outside all containers sets `focused = None`).
  2. `Tab` / `Shift+Tab` (when `capture == "none"`).
  3. **`Alt+Arrow`** (`Alt+Left`, `Alt+Right`, `Alt+Up`, `Alt+Down`) directional navigation (no `Alt+hjkl`).
  4. Programmatic `ctx.focus(id)`.
- **Lifecycle order**: Always delivers `{ type = "blur" }` to old focus before `{ type = "focus" }` to new focus, and resets `capture = "none"` on blur (while preserving editor value, selection, and scroll). Re-entrant focus transitions per event are capped at depth 4.

---

## 5. Complete Event Routing & Precedence Table

Every event traverses this **fixed, exhaustive** precedence table (first consumer stops propagation):

| Priority | Event / Condition | Target & Behavior |
| :---: | :--- | :--- |
| **1** | **Reserved Global Chords** (`Ctrl+C`, `Ctrl+L`) | Always handled by Rust: `Ctrl+C` quits, `Ctrl+L` forces full terminal redraw. Never interceptable by Lua, or `capture = "text"`. |
| **2** | **Built-in Modals** (`:`, `F2`/`g` customizer, `?` help) | Consumes all keyboard & mouse events until dismissed (`Esc`/`Enter`). |
| **3** | **Mouse `move`** | Dropped in Rust in v1 (hover is deferred to future work; zero Lua cost). |
| **4** | **Active Pointer Capture** (`mouse.kind` in `drag`, `up` while `pointer_owner` is `Some(P)`) | Routed strictly to `P` with coordinates local to `P`'s `inner_rect` (may be `< 0` or `>= w/h`). `up` clears `pointer_owner`. |
| **5** | **Orphan `mouse.kind == "up"`** (`pointer_owner` is `None`) | Dropped silently (no target). |
| **6** | **Mouse `scroll` (wheel)** | Hit-test container `H` under `(col, row)`. Does **NOT** change focus. Delivered to `H`'s `on_event` (if defined); if unconsumed (`false`/`nil`), falls back to `H`'s per-Canvas default scroll (`adjust_canvas_scroll(H, ±1)`). |
| **8** | **Mouse `down` on Empty Space (No Container)** | Blurs current focus (`focused = None`, `capture = "none"`), does not set `pointer_owner`. |
| **9** | **Mouse `down` on Container `C`** | If `C` is focusable and `focused != Some(C)`: blur old focus, focus `C`. Set `pointer_owner = Some(C)`. Deliver `down` (with `region` hit-test) to `C`'s `on_event`. |
| **10** | **`capture == "text"` on Focused Container** (`key`, `text`, `paste`) | Delivered exclusively to focused container's `on_event` (never reaches `:`, `q`, `Tab`, etc.). **`Esc` layer**: delivered to `on_event` first; if unconsumed (`false`/`nil`), Rust exits capture (`capture = "none"`). |
| **11** | **Focused Container `on_event`** (`key`, `text`, `paste`, `focus`, `blur`) | Invoked under per-invocation sandbox limits. Returning `true` consumes the event; returning `false`/`nil` propagates to Priority 12. |
| **12** | **Container Default Behaviors** | `Up`/`Down`/`j`/`k`/`PageUp`/`PageDown`/`Home` scroll focused container's isolated Canvas. |
| **13** | **Global App Navigation & Commands** (`capture == "none"`) | `Tab`/`Shift+Tab` (cycle focus), `Alt+Left/Right/Up/Down` (directional focus), `:` (command bar), `?` (help), `q` (quit), `r` (metrics refresh), `p` (pause animations), `g`/`F2` (customizer). |

---

## 6. Text Capture Mode vs. Command Mode (`:`)

- Containers enter text capture explicitly via `ctx.set_capture("text")` and exit via `ctx.set_capture("none")`.
- `ctx.capture` (`"none" | "text"`) is exposed to Lua and visually surfaced on the focused container border (e.g., `[TEXT]` indicator) so capture state is always explicit.
- When `capture == "text"`, `:` and `q` arrive as `{ type = "text", text = ":" }` / `{ type = "text", text = "q" }` and never open the command bar or quit.
- `Ctrl+C` always quits; `Esc` exits capture if not consumed by the handler (and circuit-breaker trip forces `capture = "none"`).

---

## 7. Context-Independent Keyboard, Text & Paste Events

**Strict, context-independent rule (zero ambiguity):**
- **Every printable key without `ctrl`, `alt`, or `super`** ALWAYS produces `{ type = "text", text = "<utf8>" }` — **whether `capture` is `"text"` or `"none"`**.
  - `Shift` on printable keys produces the shifted character inside `{ type = "text" }` (e.g. `Shift+a` -> `"A"`, `Shift+/` -> `"?"`, `Shift+ç` -> `"Ç"`, ABNT2 `;`, `/`, `~`, dead-key composed `é`, `ã`).
- **`{ type = "key", key, mods, repeat }`** is produced **ONLY** for:
  1. Non-printable / structural keys: `"enter"`, `"esc"`, `"tab"`, `"backtab"`, `"backspace"`, `"delete"`, `"insert"`, `"up"`, `"down"`, `"left"`, `"right"`, `"home"`, `"end"`, `"pageup"`, `"pagedown"`, `"f1"`..`"f12"`.
  2. Shortcuts with `ctrl`, `alt`, or `super` modifiers: lowercase letters `"a"`..`"z"`, digits `"0"`..`"9"`, punctuation (`"/"`, `";"`, `"-"`, `"="`, `"["`, `"]"`, `"\\"`, `"'"`, `","`, `"."`, ``"`"``), `"space"`, or any structural key above.
  - `Shift` on structural/modified keys sets `mods.shift = true` (`Shift+Tab` produces `key = "backtab", mods.shift = true`).
- **Mutual exclusion invariant**: A single terminal keypress **never** emits both `text` and `key`.
- **Bracketed paste**: `TerminalGuard` enables `EnableBracketedPaste` (restored on teardown/panic/signals). Pasting emits one `{ type = "paste", text = "..." }` event (**ASSUMPTION:** capped at 64 KiB).
- **Kitty keyboard protocol**: Probed at startup; when supported, enables `DISAMBIGUATE_ESCAPE_CODES | REPORT_EVENT_TYPES` and restores on teardown; falls back cleanly to legacy mode.

---

## 8. Mouse Events, Pointer Capture & Scroll Wheel

- **Schema** (all coordinates local to `inner_rect`):
  ```lua
  {
      type = "mouse",
      kind = "down",          -- "down" | "up" | "drag" | "scroll"
      button = "left",        -- "left" | "right" | "middle" | "none"
      x = 12,                 -- 0-based local column
      y = 3,                  -- 0-based local row
      mods = { ctrl = false, alt = false, shift = false, super = false },
      clicks = 1,             -- 1..=3 (400 ms window, Chebyshev distance <= 1 cell)
      delta_y = 0,            -- -1 (up) / +1 (down) for "scroll"
      region = "col_cpu",     -- matched region id or nil
      region_data = ...,      -- optional payload from canvas:region
  }
  ```
- **Pointer capture**: `down` on container `C` sets `pointer_owner = Some(C)`; subsequent `drag`/`up` go to `C` even outside its bounds until `up` (or terminal `FocusLost`) clears `pointer_owner`.
- **Wheel**: Routed to container under pointer without changing focus (Priority 6).

---

## 9. Interactive Regions & Hit-Testing

Inside `M.render(canvas, ctx)`, panels register clickable areas in local Canvas coordinates:
```lua
canvas:region({ id = "col_cpu", x = 24, y = 0, w = 6, h = 1, data = "cpu", scrollable = false })
canvas:text_region("col_cpu", 24, 0, "CPU ▼", "#F7A8C4", nil, { data = "cpu" })
```
- Regions are cleared automatically at the start of every `render` pass on that Canvas.
- `text_region` computes `w` using `unicode_width::UnicodeWidthStr::width(text)`.
- Hit-testing checks regions in reverse registration order (last-drawn wins). If `scrollable = true`, hit-testing compares against `local_y + ctx.scroll`.

---

## 10. Text Input (`egotop.line_editor`) & Fuzzy Filtering (`egotop.fuzzy`)

### `egotop.line_editor(opts?)`
```lua
local ed = egotop.line_editor({
    id = "proc_search",          -- optional key for surviving hot-reload per container
    value = "",
    placeholder = "Filter...",
    max_len = 256,
    on_change = function(val) end,
    on_submit = function(val) end,
    on_cancel = function() end,
})
```
- **Methods**: `ed:handle(ev) -> boolean`, `ed:value() -> string`, `ed:cursor() -> integer` (grapheme index), `ed:cursor_col() -> integer` (display-cell column via `unicode-width`), `ed:set(str)`, `ed:clear()`.
- **Supported editing keys**: `text`, `paste`, `left`, `right`, `home`/`ctrl+a`, `end`/`ctrl+e`, `backspace`, `delete`, `ctrl+w` (delete previous word), `ctrl+u` (clear to start), `enter` (`on_submit`), `esc` (`on_cancel`).
- **Grapheme & display-width correctness**: Custom zero-dependency grapheme cluster splitter (combining marks, variation selectors, skin-tone modifiers, ZWJ sequences, regional flags) + `unicode-width` display columns.

### `egotop.fuzzy(query, items, opts?)`
- Reuses `src/command/completion.rs::fuzzy_score` (zero new crates).
- `egotop.fuzzy(query, items, { key = "name", limit = 200 }) -> table[]` returns matched items sorted by descending fuzzy score.
- Included with a 2,000-item benchmark test in `tests/interaction_system.rs` measuring wall-clock latency.

---

## 11. Pages Inside a Container (No Overlays)

Egotop **does not have overlays or pop-ups**: containers never overlap. Multi-view interactions inside a panel are implemented as **stateful pages inside the same container**:

- Each container owns **exactly one Canvas**, shared by all pages (`ctx.state.view = "list" | "details"`).
- Switching pages **never changes focus**.
- **No new engine API in v1**: `M.render(canvas, ctx)` and `M.on_event(ev, ctx)` dispatch based on `ctx.state.view`; each page can live in its own Lua module loaded via `require(...)`.
- **Per-page scroll**: Panels save/restore scroll offsets per page using `ctx.scroll` and `ctx.set_scroll(n)` (e.g., `ctx.state.page_scroll.list = ctx.scroll` before entering `"details"`, then restoring it on return).
- **Preserved state**: Returning to the list page preserves selection (`selected_pid`) and filter (`line_editor:value()`).
- **Capture reset**: Switching pages resets `ctx.set_capture("none")`.
- **`Esc` precedence**: (1) active `line_editor` / `capture == "text"`, (2) return from sub-page (`"details" -> "list"`), (3) container/app default.
- **Regions & animations**: `canvas:region` clears automatically on every render pass, so regions from the previous page never leak. If a future panel uses per-page `AnimationNode`s, animation state keys are scoped by container + page.

---

## 12. Handler Context & Action Allowlist

Inside `on_event(ev, ctx)` (and `render(canvas, ctx)`), `ctx` exposes:
- `ctx.name` (container ID — duplicate `ctx.id` removed), `ctx.focused` (`boolean`), `ctx.capture` (`"none" | "text"`), `ctx.state` (`table`).
- `ctx.scroll`, `ctx.set_scroll(n)`, `ctx.set_scroll_max(max)`.
- `ctx.set_capture(mode)`, `ctx.focus(name)`, `ctx.request_redraw()`.
- **`ctx.run_command(cmd)`** — v1 allowlist strictly limited to **`:colorscheme <name>`** and **`:layout <mode>`**. Any other command (including `:config`, `:configs off`, `:reload`, `:quit`) is rejected with a Lua error.

---

## 13. Non-Interruption Invariant

Losing focus (`blur`) ONLY changes where input is routed and removes the focus border highlight:
- Animations, Lua `update(dt, elapsed, ctx)`, background effects, `SystemCollector`, and `ProcessMonitor` continue running uninterrupted.
- Unfocused container's `ctx.state`, `line_editor` value, selection, and per-Canvas scroll offset are preserved.

---

## 14. Event Loop, Dirty Redraw & Performance

- Input wakes `poll_and_drain_events` immediately (independent of visual `target_fps`).
- `ComponentAnimationStore` tracks per-container dirty flags (`mark_dirty(name)` / `refresh_dirty_canvases()`): an event on container `A` re-renders only `A` immediately in the same event-loop iteration, leaving sibling containers untouched until their FPS tick.

---

## 15. Sandbox, Per-Invocation Limits & Circuit-Breaker

| Callback | Instruction Budget (Primary) | Wall-Clock Safety Net |
| :--- | :---: | :---: |
| `on_event` / editor callbacks | **100,000** instructions | **100 ms** |
| `render` / `update` | **500,000** instructions (**ASSUMPTION:** generous ceiling calibrated so `sakura_landscape.lua` & `delorean.lua` never trip) | **100 ms** |
| `egotop.processes` Lua `filter` | **200,000** instructions per `:get()` | **100 ms** |

- **Circuit-breaker**: After **5 consecutive errors** (runtime error, instruction exhaustion, or timeout) in a container's `on_event`, Rust disables that container's `on_event`, forces **`capture = "none"`**, records a `DiagnosticSeverity::Error` in `runtime/diagnostics`, and displays a toast. `Ctrl+C` (quit) remain guaranteed functional. A successful reload resets the counter.

---

## 16. Hot-Reload & State Preservation Semantics

- **`ctx.state`**: Because a reload recreates the container's isolated Lua VM, `ctx.state` is **reinitialized fresh** via `M.init(ctx)` on successful reload.
- **`ctx` lifetime**: The `ctx` table passed to `M.init(ctx)` is **ephemeral** (valid only for the duration of that call) and MUST NOT be stored and invoked inside later callbacks; every `M.on_event(ev, ctx)` and `M.render(canvas, ctx)` receives a fresh `ctx`.
- **`egotop.line_editor({ id = "..." })`**: Rust stores persisted `(value, cursor)` in an `EditorStateStore` keyed by `(container_name, editor_id)`. On reload, a new `line_editor` with the same `id` automatically restores its prior value & cursor if the container still exists.
- **Focus, scroll**: Focused container ID and per-Canvas scroll offsets survive a successful reload if those container IDs still exist; if removed, focus falls back to the first focusable active container (or `None`). Failed reloads preserve the entire last-known-good state untouched.

---

## 17. Terminal Capability Reporting (`egotop doctor` & `:check`)

`TerminalDiagnostics` and `egotop doctor` report:
- Keyboard protocol: `Kitty keyboard protocol (enhanced)` vs `Legacy VT/xterm (fallback)`.
- Bracketed paste: `Enabled (2004)`.
- Mouse capture: `SGR mouse (1006)`.

---

## 18. Sakura Process Panel Showcase Specification

Implemented in `configs/sakura/panels/processes.lua` and `configs/sakura/panels/process_details.lua` using **only public Lua APIs** (zero Sakura coupling in Rust):
- **Search bar**: `/` enters `capture = "text"` using `egotop.line_editor({ id = "sakura_proc_search" })`; `Enter` confirms and exits capture; `Esc` clears search and exits capture. Filters live on every keystroke by **process name, PID, or user**. (Native declarative `filter` supports single-field matching; because the search bar matches *any* of name OR PID OR user simultaneously, it filters in Lua over the cached `egotop.processes()` snapshot — and we also provide `egotop.fuzzy` for fast native scoring.)
- **PID-based selection**: Selection is stored strictly as `selected_pid` (never row index). If the PID disappears or is filtered out, `selected_pid` is cleared to `nil`. Clicking a row selects its PID; `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End` move selection and auto-adjust `ctx.set_scroll(...)` to keep the selected row visible. Clicking an already-selected row or pressing `Enter` switches the same container to the `details` page (`panels/process_details.lua`).
- **Column sorting**: Clicking `PID`, `PROCESS`, `CPU`, `MEMORY`, or `STATUS` header toggles ascending/descending sort (`view:set_sort(field, order)`) with `▲`/`▼` indicator; keyboard `s` cycles sort column and `S` toggles order. Hit-test accounts for header row, scroll offset, and hidden `STATUS` column on narrow terminals (`w < 46`).
- **`process_details` page (`panels/process_details.lua`)**: In-container page rendered inside `processes`'s own Canvas (no overlay, focus never changes), fetching live data for `details_pid` via `egotop.processes({ filter = { pid = pid } })`. Displays all `ProcessInfo` fields; if the process terminates, displays `"Process terminated"` (no fake zeros). `Esc`, `Backspace`, or clicking `← Back` returns to `list` preserving selection, filter, and scroll.
- **Read-only**: No `kill` or destructive actions.

---

## 19. Minimal Examples

```lua
-- panels/filterable_list.lua (correct: does NOT capture init's ctx!)
local M = {}

function M.init(ctx)
    ctx.state.editor = egotop.line_editor({
        id = "filter",
        placeholder = "Press / to filter...",
    })
end

function M.on_event(ev, ctx)
    if ctx.capture == "text" then
        if ev.type == "key" and ev.key == "enter" then
            ctx.set_capture("none")
            return true
        elseif ev.type == "key" and ev.key == "esc" then
            ctx.state.editor:clear()
            ctx.set_capture("none")
            return true
        end
        if ctx.state.editor:handle(ev) then
            ctx.request_redraw()
        end
        return true
    end

    if ev.type == "text" and ev.text == "/" then
        ctx.set_capture("text")
        return true
    end
    return false
end

return M
```

---

## 20. Deferred Items & Explicit Non-Goals

- **Deferred to future releases**:
  - `hover = true` and `hover_fg` / `hover_bg` visual feedback on `canvas:region`.
    - `ctx.run_command` for `:config`, `:configs off`, `:reload` (potential future manifest-declared capability).
- **Explicit non-goals**:
  - Process execution, `kill`/signals, filesystem I/O, or network access from Lua handlers.
  - **Overlays and pop-ups**: containers never overlap; multi-view UIs use stateful pages inside a single container.
- Nested containers or mouse drag-resizing of Mosaic splits.
