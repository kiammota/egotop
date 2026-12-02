# Documentation-first orientation for AI agents

This document is the starting point for AI agents inspecting Egotop. Together with the root [`AGENT.md`](../AGENT.md) and linked design documents, it explains the system's Lua-only configuration model, Container–Canvas–Node ownership architecture, layout engine, and rendering pipeline without requiring a full source audit first.

Always verify exact signatures and runtime behavior against the source code before modifying a subsystem.

## Read by purpose

- [Repository guide](../AGENT.md): directory map, architectural constraints, and validation commands.
- [Project overview](project.md): purpose, philosophy, capabilities, and platform scope.
- [Architecture](architecture.md): Rust modules, Container–Canvas–Node ownership, automatic tiling engine, rendering pipeline, and reload lifecycle.
- [Configuration Packages & Runtime Profiles](packages.md): TOML package manifests/registry, `hash.egotop` integrity vs. EDITED detection, ZIP packaging, CLI commands, and runtime profile switching.
- [Canvas and Nodes API](api/canvas.md): exact Lua signatures for `egotop.text(options)`, `egotop.animation(options)`, `egotop.container(options)`, and Canvas tiling layout.
- [Lua API index](api/README.md): full list of public `egotop.*` namespaces.
- [Lua API kickstart](api/kickstart.md): step-by-step working Lua configuration examples.

## Core invariants to keep in mind

1. **Lua is the sole configuration language.** There is no TOML configuration system, parser, or compatibility layer.
2. **Strict ownership hierarchy:** `Container -> Canvas -> CanvasNode (TextNode | AnimationNode)`. Every Container owns exactly one Canvas; every Node belongs to one Canvas and cannot render independently or write directly to the terminal.
3. **Canvas is not a Container.** Container owns outer geometry, borders, background, and padding; Canvas receives the Container's inner content area, tiles its owned Nodes deterministically, and coordinates isolated per-node rendering.
4. **Reuse existing engines.** `AnimationNode` integrates with `ComponentAnimationStore` and the existing animation primitives; `TextNode` composites foreground/background opacity through the existing theme color helpers.
5. **Implementation is authoritative.** Check `src/ui/canvas.rs` for Canvas/Node/layout behavior, `src/lua/api.rs` for Lua bindings, and `src/ui/components.rs` for animation state lifecycles.

## Primary source entry points

- Native Canvas, `CanvasNode`, `TextNode`, `AnimationNode`, and tiling layout: `src/ui/canvas.rs`.
- Container ownership, borders, and outer/inner layout: `src/ui/container.rs`, `src/ui/layout.rs`, `src/ui/widgets.rs`.
- Lua API registration and typed node constructors: `src/lua/api.rs`.
- Animation state store and per-node updates/rendering: `src/ui/components.rs`, `src/animation/`.
- Lua VM, embedded builtins, and config loading: `src/lua/mod.rs`, `src/lua/builtins.rs`, `src/config/loader.rs`.
- Runtime reload, validation, and file watching: `src/runtime/coordinator.rs`, `src/runtime/pipeline.rs`, `src/runtime/watcher.rs`.
- Centralized terminal frame rendering: `src/terminal/renderer.rs`, `src/app.rs`.
- Default Lua configuration and resources: `lua/egotop.lua`, `lua/themes/`, `lua/animations/`, `lua/effects/`, `lua/panels/`.
