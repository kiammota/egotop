# Egotop

Egotop is a programmable terminal interface built with Rust and Lua. It provides a terminal renderer, system-metric collection, container layout, drawing canvases, themes, and animation runtimes. You decide how those pieces become an interface.

Egotop is not limited to one predefined dashboard or a fixed set of layouts. A configuration can be as small as a **Hello, world!** panel, or grow into a system-information screen similar in spirit to Fastfetch. The runtime supplies the terminal and system data; Lua defines the presentation and the behavior that makes each installation different.

![Egotop screenshot](assets/screenshot.png)

## Why Egotop?

Most terminal dashboards offer a collection of fixed panels and a limited set of layout switches. Egotop takes a different approach: it exposes the building blocks of a terminal application and lets users compose them.

Rust handles the parts that benefit from predictable performance and explicit resource ownership: terminal I/O, system collection, layout calculation, rendering, file watching, and runtime coordination. Lua is the configuration and programming interface because it is small, readable, embeddable, and expressive enough to describe layouts and custom drawing behavior without requiring users to rebuild the Rust application.

You can use the built-in components, customize them, or write your own Lua canvas callbacks and animation modules. Lua controls presentation; Rust remains responsible for the terminal and the native runtime.

## Main capabilities

- Lua-based application configuration and programmable panel callbacks.
- Flat and recursive mosaic layouts with independently managed containers.
- Global border defaults with optional per-container overrides.
- Lua/TOML theme resources and configurable typography, including FIGlet fonts.
- System snapshots for CPU, memory, disks, GPUs, network, session, and uptime.
- Separate startup-intro, background-effect, and container-canvas runtimes.
- Declarative TOML animation packages alongside programmable Lua animation modules.
- Configuration diagnostics, automatic file watching, and full reloads.
- Interactive command line, help, customizer, and terminal compatibility checks.

## Install

Egotop is a Linux-focused application. Its system collector reads Linux system interfaces such as `/proc` and `/sys`; support for other operating systems is not currently claimed.

The project uses Rust 2024 edition. Install a current stable Rust toolchain, clone the repository, and install the executable from the checkout:

```sh
git clone https://github.com/kiammota/egotop.git
cd egotop
cargo install --path .
```

For local development, build and run from the repository instead:

```sh
cargo run
```

When the default configuration path is used, Egotop ensures the user configuration and resource directories exist and seeds missing built-in modules without overwriting existing files.

## Your first configuration

On Linux, the primary configuration file is:

```text
~/.config/egotop/egotop.lua
```

A minimal configuration can render ordinary text without using a predefined dashboard:

```lua
egotop.config({
    name = "Hello Egotop",
    refresh_rate_ms = 1000,
    border = { enabled = false },
})

egotop.layout({
    containers = {
        {
            id = "hello",
            title = "First panel",
            text = "Hello, world!",
        },
    },
})
```

To build a data-driven dashboard, use the telemetry constructor or write a custom Canvas callback:

```lua
egotop.config({
    name = "My system",
    refresh_rate_ms = 1000,
    border = { enabled = true, style = "rounded" },
})

egotop.layout({
    padding = 1,
    gap = 1,
    containers = {
        {
            id = "system",
            title = "System",
            content = egotop.telemetry({ "os", "host", "uptime", "cpu", "ram" }),
        },
        {
            id = "custom",
            title = "Custom panel",
            render = function(canvas, ctx)
                canvas:text(0, 0, "CPU: " .. tostring(ctx.sys.cpu.usage or "N/A"), ctx.theme.primary)
                canvas:text(0, 1, "Memory: " .. tostring(ctx.sys.memory.usage or "N/A") .. "%")
            end,
        },
    },
})
```

The telemetry constructor is a built-in Lua panel. The callback example demonstrates the lower-level drawing interface. For callback isolation rules and additional examples, read the [Lua API kickstart](docs/api/kickstart.md).

## Basic usage

Run the interface with `egotop`. Press `:` to open the interactive command line. Common commands include:

```text
:help
:colorscheme nord
:animation list
:background list
:reload
:quit
```

Press `h` or `?` for help, `g` or `F2` to open the customizer, `r` to refresh metrics, `p` to pause or resume animations, and `c` to reload configuration. See [input and commands](docs/api/input.md) for the current bindings and command registry.

Useful CLI commands:

```sh
egotop config path
egotop config show
egotop config validate
egotop fonts list
egotop doctor
```

The CLI also supports `--config PATH`, `--page 1..3`, `--startup normal|cursor`, `--no-intro`, `--check-config`, and `--print-default-config`. Run `egotop --help` for the exact options in your installed build.

## Documentation

- [Project overview](docs/project.md) — purpose, philosophy, capabilities, and limitations.
- [Architecture](docs/architecture.md) — Rust modules, Lua runtime, rendering, reload, and resource flow.
- [Lua API reference](docs/api/README.md) — API index and links to detailed references.
- [Lua API kickstart](docs/api/kickstart.md) — from Hello World to a custom dashboard.
- [Repository guide for AI agents](AGENT.md) — code map, execution flow, and development checks.

## Configuration directories

On Linux, Egotop stores user resources under `~/.config/egotop/` by default:

```text
~/.config/egotop/
├── egotop.lua
├── themes/
├── animations/
├── effects/
├── fonts/
├── layouts/
└── panels/
```

The main configuration is Lua. Theme, animation, effect, font, layout, and panel directories contain resource modules or packages with subsystem-specific formats; they are not interchangeable configuration formats. See [resource lifecycle](docs/api/runtime.md) and the [architecture guide](docs/architecture.md).

## License

See [LICENSE](LICENSE) for the project license.
