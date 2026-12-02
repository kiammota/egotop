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
egotop -d
```

## Installing a Bundled Configuration Package

Egotop ships with the `packages/sakura` showcase package:

```bash
egotop -i packages/sakura
egotop
```

## CLI Operations

| Command | Description |
| :--- | :--- |
| `egotop` | Launch the interactive terminal dashboard (requires TTY stdin & stdout). |
| `egotop -i <target>...` | Validate, audit, and install local, published, Git/GitHub, or remote URL configuration package(s) into `~/.config/egotop/packages/`. |
| `egotop -u [target]...` | Update installed remote/Git configuration package(s) cleanly with isolated 3-way merge. |
| `egotop --publish <name>` | Package the active or `-c` configuration into a distributable `.zip` with manifest & checksums. |
| `egotop -l` | List installed packages (human table in TTY; `NAME VERSION` lines outside TTY; `-lq` for names only). |
| `egotop --activate <name>` | Persist activation of an installed package (or `original`). |
| `egotop -r <name>...` | Remove installed configuration package(s). |
| `egotop -d` | Check configuration paths, active or `-c` Lua syntax, and runtime health. |
| `egotop --list-fonts` | List available Lua and built-in FIGlet fonts. |

See [Configuration Packages](../packages.md) for full details.
