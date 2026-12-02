# Guide: Creating Animations & Procedural Backgrounds

[← Working with Metrics](working-with-metrics.md) · [Animations API](../lua-api/animations.md) · [Backgrounds API](../lua-api/backgrounds.md)

1. **Startup Intros**: Register a script in `egotop.intro({ enabled = true, script = "animations.my_intro", duration_ms = 2400, skippable = true })`. Use `ctx.progress` (`0.0..1.0`) and `ctx.reveal(p)` to transition smoothly into the dashboard.
2. **Procedural Backgrounds**: Register an effect in `egotop.background({ color = "#141226", opacity = 1.0, effect = { name = "my_scene", fps = 24 } })`. Combine `canvas:gradient_fill`, `canvas:heightfield`, `canvas:shaded_ellipsoid`, `canvas:wave_band`, and `canvas:particle_field`—see `packages/sakura/effects/sakura_landscape.lua`.
3. **Inline Node Animations**: Use `egotop.animation({ type = "spinner", style = "braille", fps = 12, text = "Monitoring" })` inside any container's `content`.
