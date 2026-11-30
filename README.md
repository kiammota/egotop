# Egotop

Egotop is a programmable terminal interface built with Rust and Lua. Rust owns terminal I/O, system-metric collection, Container layout geometry, the native node-based Canvas engine, animation runtimes, file watching, and centralized terminal composition. Lua is the sole configuration and composition language.

![Egotop screenshot](assets/screenshot.png)

## Why Egotop?

Most terminal dashboards offer fixed panels and a small set of static toggles. Egotop gives you composable native building blocks:

- **Containers** own terminal regions, borders, backgrounds, padding, and exactly one **Canvas**.
- **Canvas** owns typed visual **Nodes** (`TextNode` and `AnimationNode`), automatically tiles them horizontally or vertically (with equal or weighted distribution, gaps, and min/max constraints), and clips each node strictly to its allocated region.
- **Lua** configures everything cleanly—application settings, themes, layouts, containers, typed nodes, and custom visual modules—without rebuilding Rust.

## Main capabilities

- **Lua-only configuration**: `egotop.lua` and Lua resource modules (`themes/`, `animations/`, `effects/`, `fonts/`, `layouts/`, `panels/`).
- **Native node-based Canvas architecture**: `egotop.container()`, `egotop.text()`, and `egotop.animation()` construct typed Rust components with strict `Container -> Canvas -> Node` ownership.
- **Automatic tiling layout**: Hyprland-inspired horizontal and vertical tiling with equal or weighted distribution, configurable gaps, min/max constraints, and deterministic terminal-cell rounding.
- **Display-width-accurate text rendering**: Unicode, multiline strings, double-width characters, combining marks, wrapping, alignment (`left`, `center`, `right`, `justify`), and composited foreground/background opacity.
- **Integrated animation nodes**: spinners, typewriters, frame sequences, matrix, particles, ASCII geometry, and Lua animation scripts running inside Canvas allocations via the native animation engine.
- **Global border defaults** with optional per-container overrides and container style rules.
- **Live system telemetry** for CPU, memory, disks, GPUs, network, session, and uptime.
- **Shareable configuration packages & runtime profiles**: `egotop publish`, `egotop install`, `egotop config`, `egotop doctor`, `egotop remove`, plus `:config` and `:configs off` hot switching with SHA-256 identity & integrity verification.
- **Automatic file watching, validation diagnostics, and last-known-good hot reload**.

## Install

Egotop uses Rust 2024 edition. Build and install from the repository:

```sh
cargo install --path .
```

Or run directly during development:

```sh
cargo run
```

## Your first configuration

The primary configuration file is `~/.config/egotop/egotop.lua`.

A minimal configuration with a single Container owning a Canvas with one `TextNode`:

```lua
egotop.config({
    name = "Hello Egotop",
    refresh_rate_ms = 1000,
    border = { enabled = true, style = "rounded" },
})

egotop.layout({
    containers = {
        egotop.container({
            id = "hello",
            title = "Welcome",
            content = {
                egotop.text({
                    content = "Hello, world!",
                    alignment = "center",
                    foreground = { color = "#FFFFFF", opacity = 1.0 },
                    background = { color = "#202020", opacity = 0.8 },
                }),
            },
        }),
    },
})
```

A Container composing heterogeneous nodes (`TextNode` + `AnimationNode`) with weighted horizontal tiling:

```lua
egotop.layout({
    padding = 1,
    gap = 1,
    containers = {
        egotop.container({
            id = "status",
            title = "System Status",
            layout = {
                direction = "horizontal",
                gap = 1,
            },
            content = {
                egotop.text({
                    content = "System information\nAll services nominal",
                    alignment = "left",
                    layout = { weight = 70, min_size = 20 },
                }),
                egotop.animation({
                    type = "spinner",
                    style = "braille",
                    fps = 12,
                    text = "Active",
                    layout = { weight = 30 },
                }),
            },
        }),
    },
})
```

## Basic usage

Run `egotop` and press `:` for the interactive command line:

```text
:help
:colorscheme nord
:animation list
:background list
:reload
:quit
```

Useful CLI commands:

```sh
egotop publish
egotop install matrix
egotop config
egotop config matrix
egotop doctor
egotop remove matrix
```

## Documentation

- [Project overview](docs/project.md) — purpose, philosophy, capabilities, and scope.
- [Architecture](docs/architecture.md) — Rust modules, Container–Canvas–Node ownership, layout engine, rendering pipeline, and reload lifecycle.
- [Configuration Packages & Runtime Profiles](docs/packages.md) — manifests, SHA-256 identity/integrity, ZIP packaging, CLI, and `:config` / `:configs off`.
- [Canvas and Nodes API](docs/api/canvas.md) — complete reference for `egotop.text()`, `egotop.animation()`, `egotop.container()`, and Canvas layout.
- [Lua API reference](docs/api/README.md) — index of all public Lua APIs.
- [Lua API kickstart](docs/api/kickstart.md) — getting started with working examples.
- [Repository guide for AI agents](AGENT.md) — code map, invariants, and validation commands.

## Configuration directories

```text
~/.config/egotop/
├── egotop.lua
├── themes/       # Lua theme modules (*.lua)
├── animations/   # Lua animation modules (*.lua)
├── effects/      # Lua effect modules (*.lua)
├── fonts/        # Lua font modules (*.lua) and FIGlet fonts (*.flf)
├── layouts/      # Lua layout modules (*.lua)
└── panels/       # Lua panel modules (*.lua)
```

## License

See [LICENSE](LICENSE) for the project license.
