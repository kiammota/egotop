# Guide: Creating Animations & Render Core v2 Scenes

[← Working with Metrics](working-with-metrics.md) · [Render Core v2 Reference](../lua-api/render-core.md) · [Migration Guide (v1 → v2) →](migration-v2.md)

1. **Startup Intros**: Register a script in `egotop.intro({ enabled = true, script = "animations.my_intro", duration_ms = 2400, skippable = true })`. Use `ctx.progress` (`0.0..1.0`) and `ctx.reveal(p)` to transition smoothly into the dashboard.
2. **Procedural Backgrounds & Shaders (`Surface` + `Kernel` + `Encoder`)**: Register an effect in `egotop.background({ color = "#141226", opacity = 1.0, effect = { name = "my_scene", fps = 30 } })`.
   - Allocate a `Surface` and `Encoder` once in `M.init(ctx)` and compile your shader graph once via `egotop.kernel.compile(fn)` at module load time.
   - Update only lightweight uniforms (`{ time = ctx.t, ... }`) in `M.render(canvas, ctx)`, apply post-processing (`surf:bloom`, `surf:tone_map`), optionally overlay crisp vector/line-art glyphs via `canvas:cells()` (`punch_surface = true`), and encode via `enc:encode(surf, canvas, { cells = cells, time = ctx.t })`.
3. **2D Simulations & Particles (`Field` + `Points`)**: Use `egotop.field` for Eulerian grids (advection, Jacobi pressure, curl wind) and `egotop.points` (`<= 100,000` SoA particles) for rain, sparks, or petals with `surface:points(pts, { shape = "streak" })`.
4. **3D & Volumetrics (`Mesh` + `Scene3D` + `K.raymarch` / `K.volume_march`)**: Build procedural meshes with `egotop.mesh` and render lit, shadowed, or planar-reflected scenes with `egotop.scene3d`, or raymarch SDFs and 3D density fields inside a `Kernel`.
5. **Inline Node Animations**: Use `egotop.animation({ type = "spinner", style = "braille", fps = 12, text = "Monitoring" })` inside any container's `content`.
6. **Legibility Over Rich Scenes**: Configure `backdrop = { dim = 0.45, blur = 2, tint = "#0c1018" }` on foreground containers so panel text maintains `>= 4.5:1` contrast over bright backgrounds or flashes.
