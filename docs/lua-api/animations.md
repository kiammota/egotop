# Animations & Intros

[← Backgrounds & Effects](backgrounds.md) · [Lua API Index](README.md) · [Themes →](themes.md)

## Startup Intro Modules (`egotop.intro`)

An intro script (e.g., `packages/sakura/animations/sakura_intro.lua`) runs once at startup inside a dedicated `LuaAnimationRuntime` VM.

### Intro Context (`ctx`) Extras
In addition to standard Canvas `ctx` fields, intro callbacks receive:
- `ctx.duration` (`number`): total duration in seconds.
- `ctx.duration_ms` (`integer`): total duration in milliseconds.
- `ctx.progress` (`number`): normalized progress `0.0..=1.0`.
- `ctx.reveal(p)` (`function(number)`): sets dashboard reveal blend `0.0..=1.0`.
- `ctx.finish()` (`function()`): ends the intro immediately.

### Animation Runtime Helpers (on `egotop` inside intro VMs)
| Function | Signature | Description |
| :--- | :--- | :--- |
| `egotop.elapsed_ms()` | `() -> number` | Elapsed milliseconds since intro start. |
| `egotop.dt()` | `() -> number` | Current step delta seconds. |
| `egotop.screen()` | `() -> { width, height }` | Current terminal dimensions. |
| `egotop.ascii(text, font?)` | `(string, string?) -> string` | Renders FIGlet banner text using a Lua font. |
| `egotop.blend(c1, c2, t)` | `(string, string, number) -> string` | Blends two hex colors. |
| `egotop.every(interval_ms, cb)` | `(number, function) -> nil` | Schedules a repeating callback. |
| `egotop.after(delay_ms, cb)` | `(number, function) -> nil` | Schedules a one-shot delayed callback. |
| `egotop.tween(spec)` | `(table) -> nil` | Interpolates a numeric value with easing (`from`, `to`, `duration`, `easing`, `on_update`). |
| `egotop.timeline(steps)` | `(table) -> nil` | Runs animation tasks sequentially. |
| `egotop.parallel(tasks)` | `(table) -> nil` | Runs animation tasks concurrently. |
| `egotop.ui.reveal(p)` / `egotop.reveal(p)` | `(number) -> nil` | Controls dashboard reveal progress (`0.0..=1.0`). |
| `egotop.set_layer(layer)` | `(string) -> nil` | Sets intro layer (`"overlay"`, `"background"`, `"boxed"`). |
| `egotop.set_title(title?)` | `(string?) -> nil` | Sets optional boxed intro title. |
