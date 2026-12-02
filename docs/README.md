# Egotop Documentation

Welcome to the official Egotop documentation. Every function signature, parameter, default value, and metric field documented here is verified directly against the Rust source code.

[← Back to Repository README](../README.md)

## Getting Started

1. [Installation](getting-started/installation.md) — building from source on Linux and macOS, offline installs, and CLI options.
2. [First Configuration](getting-started/first-configuration.md) — writing your first `egotop.lua` step by step.
3. [Project Structure](getting-started/project-structure.md) — directory layout for `~/.config/egotop/` and shareable config packages.

## Complete Lua API Reference

- [Lua API Overview](lua-api/README.md) — global namespace, strict key validation, ownership model, and callback VM isolation.
- [Engine & Global Configuration](lua-api/engine.md) — `egotop.config`, `egotop.wait`, `egotop.intro`, `egotop.header`, `egotop.footer`, `egotop.options`, `egotop.container_styles`.
- [Containers & Layouts](lua-api/containers.md) — `egotop.container`, `egotop.layout`, `egotop.container_registry`, `egotop.mosaic`, borders.
- [Components & Nodes](lua-api/components.md) — `egotop.text`, `egotop.animation`, `egotop.telemetry`, `egotop.canvas`, `egotop.distro_logo`, `LuaCanvasNode`.
- [Canvas & Drawing Primitives](lua-api/canvas.md) — `Canvas` fields (7), drawing & surface methods (33), `egotop.math`, and callback `ctx`.
- [Process Monitoring](lua-api/processes.md) — non-blocking `egotop.processes(options)`, fields, filtering, sorting, and custom tables.
- [System Metrics & Snapshots](lua-api/metrics.md) — complete field-by-field reference for `egotop.sys()` / `egotop.metrics()` / `ctx.sys`.
- [Backgrounds & Effects](lua-api/backgrounds.md) — `egotop.background`, background effects, and isolated effect modules.
- [Animations & Intros](lua-api/animations.md) — `egotop.intro`, animation runtime helpers (`tween`, `timeline`, `parallel`, `reveal`), and built-in animations.
- [Themes](lua-api/themes.md) — `egotop.theme`, palette schema, borders, and writing custom themes.
- [Keyboard & Mouse Interactivity](lua-api/interaction.md) — focus model, `M.on_event`, interactive regions, `egotop.line_editor`, `egotop.fuzzy`, stateful pages.
- [Events, Scroll & Commands](lua-api/events.md) — decoupled input architecture, `ctx.scroll` / `ctx.set_scroll_max`, keybindings, and `:` commands.

## Practical Guides

- [Building Layouts](guides/building-layouts.md) — flat vs. Mosaic vs. Container tiling and responsive panels.
- [Working with Metrics](guides/working-with-metrics.md) — handling optional values, `MetricValue` statuses, bars, and sparklines.
- [Creating Animations](guides/creating-animations.md) — intro scripts, procedural backgrounds, and surface lighting.
- [Styling & Themes](guides/styling.md) — global border defaults, transparency, and per-container overrides.
- [Performance](guides/performance.md) — separating visual FPS from input latency and keeping Lua callbacks lightweight.

## Examples & Platform Support

- [Progressive Lua Examples (1–9)](examples/README.md) — runnable configs from Hello World to modular dashboards.
- [Linux Platform Support](platform-support/linux.md) — native `/proc`, `/sys`, `hwmon`, DRM, and `power_supply` details.
- [macOS Platform Support](platform-support/macos.md) — Mach APIs, `sysctl`, APFS, `getifaddrs`, `pmset`, and SMC/IOKit notes.
- [Cross-Platform Compatibility Matrix](platform-compatibility.md) — side-by-side feature matrix across Linux, macOS Intel, and Apple Silicon.

## Internals & Packaging

- [Architecture](architecture.md) — Rust module layout, rendering pipeline, and hot-reload lifecycle.
- [Configuration Packages](packages.md) — `manifest.toml`, `egotop --publish`, `egotop -i`, and `:config` switching.
- [Security & Sandbox](security-and-packages.md) — Lua VM sandbox, ZIP limits, and `hash.egotop` corruption/edit detection.
