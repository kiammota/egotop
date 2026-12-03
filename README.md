# egotop

[![Rust Edition](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)
[![Lua](https://img.shields.io/badge/Lua-5.4%20Embedded-blue.svg)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platform-Linux%20%7C%20macOS-lightgrey.svg)](docs/platform-compatibility.md)
[![License: GPL-2.0](https://img.shields.io/badge/License-GPL--2.0-blue.svg)](LICENSE)

**Terminal dashboard engine with Lua configuration and Render Core v2.**

# Demonstrations: 

## Sakura
![Egotop Sakura Configuration](assets/sakura.png)

## Focus
![Egotop Focus Configuration](assets/focus.png)


## Cyber-Rain (Animation demonstration)
https://github.com/user-attachments/assets/d714eb83-9146-404a-a188-355f55f4f29d


egotop is a system telemetry and generative terminal dashboard engine written in Rust with an embedded Lua 5.4 runtime. It provides deterministic CPU rendering, layout, input handling, and system monitoring infrastructure so that dashboards, 2D/3D scenes, and shaders can be defined entirely in Lua without recompiling the engine.

## Overview

egotop separates the native Rust engine from the dashboards and visual scenes it renders. Layouts, panels, themes, shaders, simulations, and visual behavior are defined in Lua. The engine supplies:

- Native cross-platform system telemetry
- Lua 5.4 runtime and Render Core v2 API (`egotop.api_version == 2`)
- Node-based rendering and container-owned Canvas/Surface ownership
- Deterministic, multi-threaded CPU Render Core (`Surface`, compiled `Kernel` SSA VM, `Field`, SoA `Points`, `Mesh` & `Scene3D`, volumetrics, post-processing, `Cells`, pluggable `Encoder`)
- Automatic tiling via Mosaic layouts
- Independent keyboard, mouse, and scroll handling
- Live configuration reloading
- Package manager for sharing configurations

## Features

### Programmable Dashboards

Dashboards are written in Lua using a composable API.

- Layouts, themes, panels, backgrounds, and animations defined without recompiling
- Independent containers with isolated content, rendering surfaces, and `backdrop = { dim, blur, tint }` legibility controls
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

- Each container owns its canvas; each canvas owns its nodes and native render resources
- Cell-accurate clipping and layout
- Input (keyboard, mouse, scroll) processed independently of visual FPS
- Lua panels can respond to input
- Automatic container positioning and sizing

### Render Core v2 (Visual & Simulation Layer)

egotop's Render Core v2 (`src/render/`) replaces high-level scene-specific native effects with a low-level, deterministic CPU graphics and simulation foundation driven from Lua:

- **`egotop.math` & `egotop.color`**: `Vec2/3/4`, `Mat3/4`, `Quat`, OKLab/OKLCH/HSV/sRGB conversions, multi-stop OKLab `ColorRamp`, seeded `Pcg32` RNG, value/gradient/simplex noise, bounded fBm, and curl noise via pure-Rust `libm`.
- **`Surface` & 2D Rasterizer**: Linear RGBA framebuffers with optional auxiliary channels (`depth`, `normal`, `emissive`, `id`, `custom0..custom3`), ping-pong buffers, blend modes, clipping, and anti-aliased points, lines, polylines, polygons, and tapered Bézier paths.
- **Compiled `Kernel` (`egotop.kernel` / `egotop.K`)**: Expression graphs built in Lua, type-checked and compiled once into a flat SSA register VM executed in parallel across `rayon` chunks over surfaces, fields, particles, and 3D fragments.
- **`Field` & SoA `Points`**: 2D/3D multi-channel grids (`Nearest`/`Bilinear`/`Trilinear`, `Clamp`/`Wrap`/`Mirror`, stencil ops, deterministic reductions) and high-throughput Struct-of-Arrays particle systems (`50,000+` particles with wind-field sampling and SDF collisions).
- **CPU 3D & Volumetrics**: `egotop.mesh` and `egotop.scene3d` (perspective/ortho camera, 4x MSAA, PCF shadow maps, planar reflections, fog, instancing) plus `K.raymarch` (SDFs with AO/soft shadows) and `K.volume_march` (3D density absorption/scattering).
- **Post-Processing, `Cells` & `Encoder`**: Separable blur, bloom, tone mapping, color grading/LUTs, Bayer/blue-noise dithering, Sobel/DoG edges, vignette, chromatic aberration, temporal feedback, z-buffered `Cells` glyph overlays, and pluggable terminal encoders (`half_block`, `quadrant`, `braille`, `sextant`, `octant`, `luma`, `optimal_glyph`, `edge_glyph`, `hybrid`) with OKLab 256/16 fallback and temporal hysteresis.
- **Safety & Budgets**: Per-container native memory caps (`64 MiB`), per-frame `WorkBudget`, `AutoQualityController` (`low|medium|high|auto`), and `PhotosensitiveGuard` (`<= 3` flashes/sec, `reduce_motion`).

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

Rust handles the native engine and parallel Render Core; Lua 5.4 handles configuration, shaders/kernels, and scene orchestration.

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
   Native APIs     Canvas / Nodes   Mouse
                   Render Core v2   Scroll
                   (Surface/Kernel/
                    Field/3D/Encoder)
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
| Render Core v2  | Deterministic `libm`/`rayon` math, `Surface`, `Kernel` VM, `Field`, `Points`, `Scene3D`, `Post`, `Encoder`, `WorkBudget` |
| Lua Runtime     | Dashboard configuration, kernel graphs, and scene orchestration |
| SystemProvider  | Native OS telemetry                                 |
| Container       | Owns and manages a Canvas, backdrop, and render allocations |
| Canvas          | Owns and renders Nodes / `CellLayer`                |
| Typed Nodes     | Renderable content and animations                   |
| Input Runtime   | Keyboard, mouse, and scroll (independent of FPS)    |
| Compositor      | Final terminal output                               |

Ownership hierarchy: `Container → Canvas → Node` (with container-scoped Render Core v2 resources reclaimed on reload or stop).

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

See the [Lua API Reference](docs/lua-api/README.md) and [Render Core v2 Reference](docs/lua-api/render-core.md) for the full interface.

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
- [Render Core v2](docs/lua-api/render-core.md)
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
- [Render Core v2 Migration Guide](docs/guides/migration-v2.md)

**Examples**
- [Progressive Examples (1–9)](docs/examples/README.md)

**Architecture**
- [Architecture](docs/architecture.md)
- [Render Core v2 Spec](docs/specs/render-core-v2.md)
- [Packages & Profiles](docs/packages.md)
- [Security Model](docs/security-and-packages.md)

**Platform**
- [Linux Support](docs/platform-support/linux.md)
- [macOS Support](docs/platform-support/macos.md)
- [Compatibility Matrix](docs/platform-compatibility.md)

## License

GNU General Public License v2.0. See [LICENSE](LICENSE).
