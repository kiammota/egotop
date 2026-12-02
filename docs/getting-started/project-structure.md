# Project Structure

[← First Configuration](first-configuration.md) · [Documentation Hub](../README.md) · [Lua API Reference →](../lua-api/README.md)

## User Configuration Directory (`~/.config/egotop/`)

On first run, Egotop initializes `~/.config/egotop/` with built-in Lua modules:

```text
~/.config/egotop/
├── egotop.lua          # Active base configuration entrypoint
├── themes/             # Lua theme modules (require("themes.nord"), ...)
├── animations/         # Startup intro & animation scripts
├── effects/            # Procedural background & canvas effect scripts
├── panels/             # Custom Lua telemetry / UI panel modules
├── fonts/              # Lua bitmap / FIGlet font modules
└── packages/            # Installed configuration packages (managed by CLI)
```

## Configuration Package Layout (e.g., `packages/sakura/`)

A self-contained, shareable Egotop package bundles its own `manifest.toml`, `egotop.lua`, and local modules:

```text
packages/sakura/
├── manifest.toml                 # Package metadata & entrypoint
├── egotop.lua                    # Dashboard entrypoint
├── themes/
│   └── sakura.lua                # Custom palette & borders
├── animations/
│   └── sakura_intro.lua          # Startup intro animation
├── effects/
│   └── sakura_landscape.lua      # Procedural background canvas
└── panels/
    ├── arch_identity.lua         # ASCII logo panel
    ├── system_info.lua           # Fastfetch-style system summary
    └── live_telemetry.lua        # Full live hardware telemetry panel
```

Modules inside a package are resolved relative to the package root first, then fall back to built-in modules. See [Configuration Packages](../packages.md) and [Security & Sandbox](../security-and-packages.md) for manifest and security rules.
