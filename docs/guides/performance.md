# Guide: Performance, Budgets & Determinism

[← Styling & Themes](styling.md) · [Render Core v2 Reference](../lua-api/render-core.md) · [Documentation Hub](../README.md)

- **Input Is Always Immediate**: Keyboard, mouse, and scroll wheel events run independently of `egotop.config({ fps = ... })`. You can safely set panel FPS to `2–6` for telemetry and `30–60` for Render Core v2 scenes without making scrolling sluggish.
- **Compile Kernels Once, Update Uniforms Per Frame**: Never call `K.compile(...)` inside `M.render`. Compile expression graphs once at module scope; Rust folds constants, hoists loop invariants, and executes the flat SSA bytecode in parallel across `rayon` workers. Avoid per-pixel Lua loops.
- **Preallocate `Surface`, `Field`, `Points`, and `Mesh` in `M.init`**: Reuse buffers across frames via `surf:resize_for(canvas, mode)` and `field:swap(other)`. Every container is capped at `64 MiB` of native Render Core v2 allocations (`ResourceTracker`).
- **Respect `WorkBudget` & Use `quality = "auto"`**: Every native dispatch charges `WorkUnits` against the per-frame budget (`24,000,000` base units scaled by quality). Call `egotop.set_quality("auto")` and `egotop.record_frame_ms(ms)` (or inspect `canvas:metrics()`) so the `AutoQualityController` scales internal `Surface` resolution (`0.25..=2.0`) and iteration counts smoothly with hysteresis.
- **Minimize Terminal Wire Bytes**: `Encoder` exposes `bytes_cold`, `bytes_diff`, and `cells_changed` in `canvas:metrics()`. Tune `hysteresis` (`0.02..0.08`) to suppress single-pixel flicker and keep incremental ANSI diff output small.
- **Keep `M.render` Allocation-Light**: Avoid spawning subprocesses or performing filesystem I/O inside `render(canvas, ctx)`. Rust collects OS/hardware metrics on `refresh_rate_ms` and caches them in `ctx.sys`.
