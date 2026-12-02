# egotop

[![Rust Edition](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)
[![Lua](https://img.shields.io/badge/Lua-5.4%20Embedded-blue.svg)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platform-Linux%20%7C%20macOS-lightgrey.svg)](docs/platform-compatibility.md)
[![License: GPL-2.0](https://img.shields.io/badge/License-GPL--2.0-blue.svg)](LICENSE)

**Terminal dashboard engine with Lua configuration.**

# Demonstrations: 

## Sakura
![Egotop Sakura Configuration](assets/sakura.png)

## Focus
![Egotop Focus Configuration](assets/focus.png)


## Cyber-Rain (Animation demonstration)
https://github.com/user-attachments/assets/d714eb83-9146-404a-a188-355f55f4f29d


egotop is a system telemetry and dashboard engine written in Rust with an embedded Lua 5.4 runtime. It provides rendering, layout, input handling, and system monitoring infrastructure so that dashboards can be defined entirely in Lua without recompiling the engine.

## Overview

egotop separates the engine from the dashboards it renders. Layouts, panels, themes, and visual behavior are defined in Lua. The engine supplies:

- Native cross-platform system telemetry
- Lua 5.4 runtime and dashboard API
- Node-based rendering and canvas system
- Automatic tiling via Mosaic layouts
- Independent keyboard, mouse, and scroll handling
- Procedural backgrounds, effects, and animations
- Live configuration reloading
- Package manager for sharing configurations

## Features

### Programmable Dashboards

Dashboards are written in Lua using a composable API.

- Layouts, themes, panels, backgrounds, and animations defined without recompiling
- Independent containers with isolated content and rendering surfaces
- Mosaic layout system for horizontal/vertical tiling with weights, gaps, and padding
- Typed nodes for text and animations
- Live system access via `egotop.sys()` or `ctx.sys`

### System Telemetry

A unified `SystemProvider` abstraction exposes OS metrics through native implementations.

| Provider | Implementation |
|----------|----------------|
| Linux    | `/proc`, `/sys`, `hwmon`, `statvfs`, `getifaddrs` |
| macOS    | Mach APIs, BSD `sysctl`, `statvfs`, `getifaddrs`, `sw_vers`, `pmset` |

Supported metrics:

- CPU utilization and topology
- Memory and swap
- GPU information
- Disk I/O and capacity
- Network activity
- System information and uptime

Providers report availability explicitly (`available`, `unsupported`, `permission_required`, `temporarily_unavailable`) rather than returning zero values for missing data.

### Rendering and Input

- Each container owns its canvas; each canvas owns its nodes
- Cell-accurate clipping and layout
- Input (keyboard, mouse, scroll) processed independently of visual FPS
- Lua panels can respond to input
- Automatic container positioning and sizing

### Visual Layer

- Procedural backgrounds and effects
- Configurable opacity, colors, and gradients
- Drawing, lighting, heightfield, and particle operations via the Canvas API
- Startup sequences and animations
- Reusable themes and animation modules

```lua
egotop.background({ effect = ... })
egotop.intro({ script = ... })
```

### Configuration Runtime

- File watching and live Lua hot-reloading
- Syntax and runtime diagnostics
- Fallback to last-known-good configuration
- Live theme and configuration switching

## Architecture

Rust handles the native engine; Lua 5.4 handles configuration and presentation.

```text
                    egotop.lua
               User Configuration
                       |
                Lua 5.4 Runtime
                       |
        +--------------+--------------+
        |              |              |
        v              v              v
   System Provider  Dashboard      Input Runtime
        |            Engine           |
        |              |              |
   Linux / macOS   Container        Keyboard
   Native APIs     Canvas           Mouse
                   Typed Nodes      Scroll
                       |
                       v
                Mosaic Layout
                       |
                       v
                 Compositor
                       |
                       v
                  Terminal
```

| Component       | Responsibility                                      |
|-----------------|-----------------------------------------------------|
| Rust Engine     | Terminal lifecycle, rendering, input, layout, system integration |
| Lua Runtime     | Dashboard configuration and visual behavior         |
| SystemProvider  | Native OS telemetry                                 |
| Container       | Owns and manages a Canvas                           |
| Canvas          | Owns and renders Nodes                              |
| Typed Nodes     | Renderable content and animations                   |
| Input Runtime   | Keyboard, mouse, and scroll (independent of FPS)    |
| Compositor      | Final terminal output                               |

Ownership hierarchy: `Container → Canvas → Node`

## Installation

### Requirements

- Rust toolchain (2024 Edition)
- Cargo
- macOS: Xcode Command Line Tools

### Build

```bash
git clone https://github.com/kiammota/egotop.git
cd egotop
cargo install --path . --force --locked
```

```bash
egotop
```

### Example Configuration

```bash
egotop -i packages/sakura
egotop
```

## Quick Start

Dashboards are defined in `~/.config/egotop/egotop.lua`.

```lua
local registry = egotop.container_registry()

egotop.config({
    name = "My Dashboard",
    refresh_rate_ms = 1000,
    fps = 30,
    border = {
        enabled = true,
        style = "rounded",
    },
})

egotop.background({
    color = "#10121C",
    opacity = 1.0,
})

registry:register("system", egotop.container({
    title = "System Telemetry",
    padding = 1,
    content = egotop.telemetry({
        "os",
        "kernel",
        "uptime",
        "cpu",
        "topology",
        "cpu_usage",
        "ram",
        "swap",
        "gpu",
        "disk_io",
        "network",
        "storage:/",
    }),
}))

registry:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    children = { "system" },
}))

registry:start({ "system" })
```

See the [Lua API Reference](docs/lua-api/README.md) for the full interface.

## Commands

Press `:` to open the command bar.

| Command              | Description                          |
|----------------------|--------------------------------------|
| `:help`              | Show commands and keybindings        |
| `:colorscheme nord`  | Switch theme                         |
| `:config sakura`     | Activate installed configuration     |
| `:configs off`       | Return to base configuration         |
| `:reload`            | Reload `egotop.lua`                  |
| `:quit`              | Exit                                 |

## Package Management

egotop includes a package manager for installing, publishing, updating, and removing dashboard configurations.

Supported sources:

- Local directories
- Local ZIP archives
- GitHub repositories
- Git repositories and URLs
- Direct remote package URLs

| Command                | Description                     |
|------------------------|---------------------------------|
| `egotop --publish`     | Publish a package               |
| `egotop -i <source>`   | Install a package               |
| `egotop -u`            | Update installed packages       |
| `egotop -l`            | List available configurations   |

See [Packages & Profiles](docs/packages.md) and [Security Model](docs/security-and-packages.md).

## Platform Support

| Platform | Architecture   | Support   |
|----------|----------------|-----------|
| Linux    | x86_64         | Supported |
| Linux    | aarch64        | Supported |
| macOS    | Apple Silicon  | Supported |
| macOS    | Intel          | Supported |

Metric availability depends on OS and hardware. See the [Platform Compatibility Matrix](docs/platform-compatibility.md).

## Documentation

**Getting Started**
- [Installation](docs/getting-started/installation.md)
- [First Configuration](docs/getting-started/first-configuration.md)
- [Project Structure](docs/getting-started/project-structure.md)

**Lua API**
- [API Index](docs/lua-api/README.md)
- [Engine & Configuration](docs/lua-api/engine.md)
- [Containers & Mosaic](docs/lua-api/containers.md)
- [Components & Nodes](docs/lua-api/components.md)
- [Canvas & Drawing](docs/lua-api/canvas.md)
- [Metrics & Snapshots](docs/lua-api/metrics.md)
- [Process Monitoring](docs/lua-api/processes.md)
- [Backgrounds](docs/lua-api/backgrounds.md)
- [Animations](docs/lua-api/animations.md)
- [Themes](docs/lua-api/themes.md)
- [Interactivity](docs/lua-api/interaction.md)
- [Events & Input](docs/lua-api/events.md)

**Guides**
- [Building Layouts](docs/guides/building-layouts.md)
- [Working with Metrics](docs/guides/working-with-metrics.md)
- [Creating Animations](docs/guides/creating-animations.md)
- [Styling & Themes](docs/guides/styling.md)
- [Performance](docs/guides/performance.md)

**Examples**
- [Progressive Examples (1–9)](docs/examples/README.md)

**Architecture**
- [Architecture](docs/architecture.md)
- [Packages & Profiles](docs/packages.md)
- [Security Model](docs/security-and-packages.md)

**Platform**
- [Linux Support](docs/platform-support/linux.md)
- [macOS Support](docs/platform-support/macos.md)
- [Compatibility Matrix](docs/platform-compatibility.md)

## License

GNU General Public License v2.0. See [LICENSE](LICENSE).
