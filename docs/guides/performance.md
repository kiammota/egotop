# Guide: Performance & Responsiveness

[← Styling & Themes](styling.md) · [Events & Input](../lua-api/events.md) · [Documentation Hub](../README.md)

- **Input Is Always Immediate**: Keyboard, mouse, and scroll wheel events run independently of `egotop.config({ fps = ... })`. You can safely set panel FPS to `2–6` for telemetry and `20–24` for backgrounds without making scrolling sluggish.
- **Keep `M.render` Allocation-Light**: Avoid spawning subprocesses or performing filesystem I/O inside `render(canvas, ctx)`. Rust collects OS/hardware metrics on `refresh_rate_ms` and caches them in `ctx.sys`.
- **Use `ctx.state` for Precomputed Tables**: Precompute static lookup tables or geometry once in `M.init(ctx)` or `M.resize(w, h, ctx)` rather than rebuilding them every frame.
