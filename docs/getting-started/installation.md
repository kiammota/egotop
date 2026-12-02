# Installation

[← Documentation Hub](../README.md) · [Next: First Configuration →](first-configuration.md)

## Prerequisites

- **Rust** supporting the **2024 edition** (`rustc` and `cargo`).
- **Linux**: standard C toolchain (`cc`) for compiling vendored Lua 5.4 (`mlua`).
- **macOS**: Xcode Command Line Tools (`xcode-select --install`).

## Install from Source

```bash
git clone <repository-url>
cd egotop
cargo install --path . --force --locked
```

If your dependencies are already cached in Cargo's local registry, you can install offline:

```bash
cargo install --path . --force --locked --offline
```

## Verify Installation

```bash
egotop --help
egotop doctor
```

## Installing a Bundled Configuration Package

Egotop ships with the `configs/sakura` showcase package:

```bash
egotop install configs/sakura
egotop
```

## CLI Subcommands

| Command | Description |
| :--- | :--- |
| `egotop` | Launch the interactive terminal dashboard. |
| `egotop install <path\|archive>` | Validate, audit, and install a configuration package into `~/.config/egotop/configs/`. |
| `egotop publish` | Package the active configuration into a distributable archive with manifest & checksums. |
| `egotop config [name]` | List installed packages or activate a package by name. |
| `egotop remove <name>` | Remove an installed configuration package. |
| `egotop doctor` | Check configuration paths, active Lua syntax, and runtime health. |
| `egotop fonts` | List available Lua FIGlet fonts. |

See [Configuration Packages](../packages.md) for full details.
