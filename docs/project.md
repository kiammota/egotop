# Egotop project overview

## Purpose

Egotop is a programmable terminal interface for Linux system information and custom terminal experiences. It combines a Rust runtime with a Lua application interface. Instead of forcing every user into one dashboard, it exposes reusable building blocks—containers, layouts, themes, metrics, drawing canvases, and animation systems—that can be composed into a personal interface.

A configuration may be a single text panel, a compact welcome screen, a telemetry dashboard, a Fastfetch-like system summary, or an animated screen made from custom panels. Egotop provides the runtime and drawing primitives; the user's Lua configuration decides what appears.

## Philosophy and design principles

### A runtime, not a fixed dashboard

The default dashboard is an example application built with the same Lua API available to users. It is not the only supported arrangement. Users can replace the default configuration, register different containers, select their active set, or create a flat layout directly.

### Keep data collection separate from presentation

Rust collects system information and publishes snapshots. Lua reads those snapshots and controls how values are presented. This avoids coupling Linux data collection to one panel design and lets users change presentation without rewriting native collectors.

### Put terminal ownership in Rust

Rust owns the terminal session, event loop, layout geometry, render buffers, scheduling, file watching, and reload transaction. Lua does not directly manage the terminal, move the terminal cursor, or write arbitrary output around the renderer. Canvas callbacks draw into isolated drawing surfaces that Rust composites into the frame.

### Make extension practical

The public Lua API supports configuration, theme selection, containers, Canvas drawing, data access, and math/color helpers. Resource files can extend themes (Lua modules), fonts (Lua modules or FIGlet `.flf` files), effects, and animations through their respective directories. These extension points have distinct schemas and execution models; they are not one universal plugin interface.

### Keep reloads predictable

Configuration and resource changes are validated before replacing the active runtime. A failed full reload preserves the last-known-good state instead of leaving a partially updated interface. Automatic filesystem events are debounced and use the same full reload path as the manual reload command.

## Main capabilities

- **Lua-only programmable configuration:** `egotop.lua` and all theme/animation/effect/layout modules are executable Lua.
- **Container composition:** flat layouts and recursive mosaic trees arrange independent rectangular containers.
- **Global and local borders:** a global default is inherited by containers unless a local border override is supplied.
- **Themes:** built-in and user Lua theme modules provide the UI color palette and border style/glyph defaults.
- **Metrics:** Lua can read snapshots containing OS, CPU, memory, disks, GPUs, network, session, and activity data.
- **Canvas rendering:** callbacks can draw text, cells, ASCII blocks, normalized geometry, and sampled shapes into private surfaces.
- **Animation:** Native `AnimationNode` components (`egotop.animation()`), Lua intro modules, Lua background effects, and built-in native transitions cover different visual use cases.
- **Resource management:** theme, animation, layout, font, and effect resources are validated and reloaded through the runtime coordinator.
- **Diagnostics and controls:** the app provides CLI validation, terminal diagnostics, command completion, a customizer, and error/message views.

## Rust and Lua responsibilities

| Rust runtime | Lua configuration and modules |
| --- | --- |
| Opens and restores the terminal session. | Declares app settings and the active UI composition. |
| Collects system metrics and publishes snapshots. | Chooses which metrics to show and how to format them. |
| Calculates container and mosaic geometry. | Declares container sizes, regions, ordering, and split trees. |
| Owns drawing buffers and composites surfaces. | Draws inside a Canvas through the provided drawing API. |
| Schedules updates, input, animation frames, and reloads. | Supplies callbacks and animation/effect module behavior. |
| Validates resource schemas and commits runtime state. | Supplies Lua configuration and resource modules in their supported locations. |

Lua modules do not gain unrestricted native access. Callback VMs receive their documented context and drawing surface; this is an extension API within the Egotop runtime, not a replacement for Rust's terminal and application loop.

## Intended users

Egotop is for people who want a customizable terminal welcome screen or system-information interface and are comfortable editing Lua. Beginners can start with ordinary text containers and the built-in telemetry helper. Developers can write callbacks, theme modules, effects, or animations. Rust developers can extend collectors, runtime behavior, rendering, and native components.

## What Egotop is not

- It is not a general-purpose terminal emulator or shell.
- It is not a window manager or a terminal multiplexer.
- It is not a fixed system monitor with only a predetermined set of panels.
- It does not delegate terminal I/O or arbitrary screen positioning to Lua callbacks.
- It does not currently expose every Rust subsystem as a Lua binding. When a behavior requires native scheduling, system access, or a new rendering primitive, it may require Rust API work.

## Important design decisions

### Lua as the application interface

A static configuration file can describe values, but custom terminal experiences also need callbacks, conditionals, loops, local state, and reusable modules. Lua provides those capabilities while remaining embeddable in a Rust process. The API deliberately exposes higher-level declarations and Canvas primitives rather than exposing ratatui or crossterm internals.

### Independent visual surfaces

The background occupies the screen behind containers. Each container owns its own content rectangle and, when needed, its own Canvas. Lua animations/effects operate on isolated surfaces. This makes clipping, resize behavior, effect exclusion, and composition easier to reason about than allowing every script to paint directly into one shared terminal buffer.

### Separate animation paths

Startup transitions, ongoing background effects, container-level Canvas scripts, and declarative scene packages have different lifetimes and configuration. Keeping them separate prevents an intro animation from being treated as a persistent background effect or a panel-local animation.

### Global border defaults

Border appearance is a shared presentation default, so it belongs to application configuration. Containers inherit the global border unless they explicitly replace or disable it. The renderer consumes a resolved border configuration rather than implementing its own precedence rules.

## Extension points

Users can add or replace Lua themes, Lua animation modules, Lua background-effect/Canvas modules, Lua fonts, FIGlet `.flf` files, and Lua panel/layout modules. Some extension paths are more mature than others and are documented individually. The current `egotop.background()` Lua function is intentionally narrow: it accepts only `color` and `opacity`; it is not the interface for declaring effect layers.

## Current limitations verified in source

- System collection is Linux-oriented and reads Linux interfaces. The project does not claim general cross-platform metric parity.
- `egotop.layout()` is a flat container queue. Recursive split layouts belong to the container registry's mosaic tree API.
- Containers cannot contain child containers.
- An inline container callback is serialized into Lua bytecode and run in an isolated VM; outer-scope upvalues are not preserved.
- A `content` list currently composes static text blocks only. A telemetry declaration or a Canvas declaration must be the single `content` value.
- `egotop.background()` accepts only `color` and `opacity`. Lua effects and native background layers are separate runtime/resource paths.
- The CLI `--list-contexts` operation is present but its current handler reports that listing contexts is not implemented.

For exact signatures and examples, use the [Lua API reference](api/README.md). For subsystem responsibilities and execution flow, use the [architecture guide](architecture.md).
