# Egotop

[![Rust Edition](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)
[![Lua](https://img.shields.io/badge/Lua-5.4%20Embedded-blue.svg)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platform-Linux%20%7C%20macOS-lightgrey.svg)](docs/platform-compatibility.md)
[![License: GPL-2.0](https://img.shields.io/badge/License-GPL--2.0-blue.svg)](LICENSE)

**Egotop** is a programmable terminal dashboard and system telemetry engine built with **Rust** and **Lua 5.4**. Rust handles terminal I/O, decoupled real-time input, native cross-platform metric collection, automatic tiling layout, and compositing; **Lua** is the single language for defining layouts, themes, panels, procedural backgrounds, and startup animations—without recompiling Rust.

![Egotop dashboard screenshot](assets/screenshot.png)

---

## Why Egotop?

Traditional terminal monitors (`btop`, `htop`, `fastfetch`) ship fixed layouts and a small set of toggle switches. Egotop treats your terminal as a **programmable canvas** backed by a native Rust telemetry engine:

| Aspect | Traditional Monitors (`btop` / `fastfetch`) | Egotop |
| :--- | :--- | :--- |
| **Layout & Panels** | Fixed built-in panels | Arbitrary Mosaic trees & tiled Containers declared in Lua |
| **Telemetry Consumption** | Hardcoded widgets | Structured live snapshot (`egotop.sys()` / `ctx.sys`) usable in any Lua panel |
| **Visuals & Backgrounds** | Static colors or ASCII logo | Procedural Lua backgrounds, surface lighting/fields, and intro animations |
| **Input Responsiveness** | Coupled to refresh loop | Dedicated input thread decoupled from visual FPS (immediate scroll, keys & mouse) |
| **Sharing Configs** | Copy dotfiles manually | Built-in package manager (`egotop --publish` / `egotop -i`) with `hash.egotop` integrity check |

---

## Architecture at a Glance

```text
                    egotop.lua & Lua modules
                (themes, panels, effects, intros)
                               │
                     Embedded Lua 5.4 VM
                               │
  ┌────────────────────────────┼────────────────────────────┐
  ▼                            ▼                            ▼
SystemProvider          Container -> Canvas          Decoupled Input
(Linux / macOS)          -> Typed Nodes               (Keyboard/Mouse)
  │                            │                            │
  ├─ Linux: /proc, /sys,       ├─ TextNode                  └─ Immediate scroll
  │  hwmon, statvfs,           ├─ AnimationNode                & interaction
  │  getifaddrs                └─ Lua Canvas (33 methods)      independent of FPS
  └─ macOS: Mach, sysctl,
     statvfs, getifaddrs,
     sw_vers, pmset
```

---

## Core Capabilities

- **Single Cross-Platform Telemetry Engine**: Native `LinuxProvider` and `MacOsProvider` behind a unified `SystemProvider` contract with explicit availability states (`available`, `unsupported`, `permission_required`, `temporarily_unavailable`)—never fake zeros.
- **Native Node-Based Canvas**: `egotop.container()`, `egotop.text()`, and `egotop.animation()` enforce strict `Container -> Canvas -> Node` ownership with automatic horizontal/vertical tiling, weights, gaps, and cell-accurate clipping.
- **Immediate Input & Scrolling**: Keyboard, mouse, and scroll events are processed independently of the configured Lua visual FPS.
- **Procedural Backgrounds & Intros**: Dedicated `egotop.background({ effect = ... })` and `egotop.intro({ script = ... })` pipelines with 33 Canvas drawing, lighting, heightfield, and particle methods.
- **Live Hot-Reload & Diagnostics**: Automatic file watching with syntax/runtime validation and last-known-good fallback.
- **Shareable Configuration Packages**: `egotop --publish`, `egotop -i` (local `.zip`/dir, GitHub/Git URLs, or direct remote URLs with interactive multi-package discovery), `egotop -u` (smart Git 3-way merge updates), `egotop -l` / `--activate`, `egotop -d`, `egotop -r`, and in-app `:config` switching (see `packages/sakura/` and `packages/focus/`).

---

## Supported Platforms

- **Linux** (`x86_64`, `aarch64`) — full support via `/proc`, `/sys`, `hwmon`, `power_supply`, `statvfs`, and `getifaddrs`.
- **macOS** (Apple Silicon `aarch64-apple-darwin` & Intel `x86_64-apple-darwin`) — native Mach kernel APIs, BSD `sysctl`, APFS `statvfs`, `getifaddrs`, `sw_vers`, and cached `pmset`.

See [Linux Support](docs/platform-support/linux.md), [macOS Support](docs/platform-support/macos.md), and the [Platform Compatibility Matrix](docs/platform-compatibility.md).

---

## Installation & Quick Start

### Prerequisites
- Rust toolchain supporting **Rust 2024 edition** (`rustc` / `cargo`).
- On macOS: Xcode Command Line Tools (`xcode-select --install`).

### Build & Install

```bash
cargo install --path . --force --locked
egotop
```

Try the official **Sakura** showcase configuration included in this repository:

```bash
egotop -i packages/sakura
egotop
```

### Interactive Commands

Press `:` inside Egotop to open the command bar:

```text
:help                Show keybindings and commands
:colorscheme nord    Switch theme live
:config sakura       Activate an installed package
:configs off         Return to base configuration
:reload              Reload egotop.lua immediately
:quit                Exit Egotop
```

---

## Your First Configuration

Create `~/.config/egotop/egotop.lua`:

```lua
local registry = egotop.container_registry()

egotop.config({
    name = "My Dashboard",
    refresh_rate_ms = 1000,
    fps = 30,
    border = { enabled = true, style = "rounded" },
})

egotop.background({ color = "#10121C", opacity = 1.0 })

registry:register("welcome", egotop.container({
    title = "Welcome",
    padding = 1,
    content = {
        egotop.text({
            content = "Hello from Egotop!\nPress : for commands or q to quit.",
            alignment = "center",
            foreground = { color = "#8AD8C4", opacity = 1.0 },
        }),
    },
}))

registry:register("telemetry", egotop.container({
    title = "System Telemetry",
    padding = 1,
    content = egotop.telemetry({
        "os", "kernel", "uptime", "cpu", "topology",
        "cpu_usage", "ram", "swap", "gpu", "disk_io", "network", "storage:/",
    }),
}))

registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.40,
    children = { "welcome", "telemetry" },
}))

registry:start({ "welcome", "telemetry" })
```

---

## Documentation

Start at the **[Documentation Hub](docs/README.md)** or jump directly to a section:

- **Getting Started**: [Installation](docs/getting-started/installation.md) · [First Configuration](docs/getting-started/first-configuration.md) · [Project Structure](docs/getting-started/project-structure.md)
- **Lua API Reference**: [API Index](docs/lua-api/README.md) · [Engine & Config](docs/lua-api/engine.md) · [Containers & Mosaic](docs/lua-api/containers.md) · [Components & Nodes](docs/lua-api/components.md) · [Canvas & Drawing](docs/lua-api/canvas.md) · [Metrics & Snapshots](docs/lua-api/metrics.md) · [Process Monitoring](docs/lua-api/processes.md) · [Backgrounds](docs/lua-api/backgrounds.md) · [Animations](docs/lua-api/animations.md) · [Themes](docs/lua-api/themes.md) · [Interactivity](docs/lua-api/interaction.md) · [Events & Input](docs/lua-api/events.md)
- **Guides**: [Building Layouts](docs/guides/building-layouts.md) · [Working with Metrics](docs/guides/working-with-metrics.md) · [Creating Animations](docs/guides/creating-animations.md) · [Styling & Themes](docs/guides/styling.md) · [Performance](docs/guides/performance.md)
- **Examples**: [Progressive Examples (1–9)](docs/examples/README.md)
- **Platform Support**: [Linux](docs/platform-support/linux.md) · [macOS](docs/platform-support/macos.md) · [Compatibility Matrix](docs/platform-compatibility.md)
- **Architecture & Packaging**: [Architecture](docs/architecture.md) · [Packages & Profiles](docs/packages.md) · [Security Model](docs/security-and-packages.md)
