# Configuration Core, Package Management & Runtime Profiles

Egotop operates as a modular, shareable, and versionable configuration core. Users can author complete Lua-based environments (including `egotop.lua`, themes, animations, effects, and fonts), package them into self-contained ZIP archives with SHA-256 identity and integrity verification, publish them locally, install packages from other authors, switch profiles in runtime, and return to their original configuration at any time.

## Directory layout

```text
~/.config/egotop/
├── egotop.lua                          # Original user configuration (never overwritten)
├── manifest.toml                       # Reusable user publisher metadata
├── registry.toml                       # Reconstructible TOML registry of installed configs
├── configs/
│   ├── matrix-<identity-hash>/         # Isolated installed configuration package
│   │   ├── egotop.lua
│   │   ├── manifest.toml
│   │   ├── themes/
│   │   ├── animations/
│   │   ├── effects/
│   │   └── fonts/
│   └── bamboo-<identity-hash>/
└── ...

~/.config/egotop-publishes/
├── matrix-1.0.0.zip
└── bamboo-2.0.0.zip
```

Installed external configurations live strictly inside `~/.config/egotop/configs/<name>-<identity-hash>/`. Egotop never copies external resources into official directories or modifies the user's original `egotop.lua`.

## Deterministic Identity vs. Package Integrity

Egotop enforces two distinct SHA-256 mechanisms:

1. **Identity Hash (`[identity].hash`)**: Deterministically identifies the logical configuration version from normalized `(package_name, package_version, package_author, egotop.lua)` using canonical length-prefixed UTF-8 framing and `\n` line endings—with no timestamps, random salts, or machine paths. Two authors or two versions with the same package name coexist without collision.
2. **Package Integrity Hash (`[integrity].hash` & `[integrity.files]`)**: Computes individual SHA-256 digests for every file included in the package (`egotop.lua`, themes, animations, effects, fonts) plus an aggregate integrity digest. Modifying any theme, animation, or font resource immediately fails integrity verification even if `egotop.lua` is unchanged.

## Package Manifest (`manifest.toml`)

Every published and installed configuration contains its own validated `manifest.toml`:

```toml
[package]
name = "matrix"
version = "1.0.0"
author = "Kiam"
description = "A Matrix-inspired Egotop configuration."
license = "MIT"

[egotop]
min_version = "0.1.0"

[identity]
algorithm = "sha256"
hash = "a91f82c..."

[integrity]
algorithm = "sha256"
hash = "7f42c1d..."

[integrity.files]
"egotop.lua" = "..."
"themes/matrix.lua" = "..."

[dependencies]
official = ["effects.delorean"]
```

User publishing defaults live separately in `~/.config/egotop/manifest.toml`. Running `egotop --publish <name>` interactively prompts on stderr only for missing fields (unless `--non-interactive` is passed) and saves them for future publishes.

## Packaging, Publishing & Security

- **Dependency discovery** (`src/packages/discovery.rs`): Analyzes `egotop.lua` and transitive `require(...)` calls to include only referenced local themes, animations, effects, and fonts, while declaring unmodified built-in assets under `[dependencies].official` instead of duplicating them. Caches, logs, temporary files, and unrelated personal files are excluded.
- **ZIP Slip & atomic staging** (`src/packages/archive.rs`): Rejects path traversal (`..`), absolute paths, backslashes, and unexpected files outside `[integrity.files]`. Publish extracts and re-verifies every archive before atomic rename; install extracts into a temporary staging directory, validates hashes, identity, compatibility, dependencies, and Lua loading, and commits atomically.
- **Trust note**: Lua configurations are executable third-party code. Manifest, identity, and integrity checks guarantee archive authenticity and structural health, not sandboxing against malicious Lua logic.

## CLI commands

| Command | Purpose |
| --- | --- |
| `egotop -l` / `-lq` | List installed configurations (TTY table with status/`[EDITED]`, or `NAME VERSION` outside TTY; `-q` prints `NAME` only). |
| `egotop --activate <name\|name@version\|hash\|original>` | Validate and activate an installed configuration (or `original` to restore user config). |
| `egotop --show-config` / `--config-path` / `--check-config` | Inspect, locate, or validate the active or `-c` Lua configuration. |
| `egotop --publish <name>` | Discover dependencies, verify integrity, and publish `<name>-<version>.zip` to `~/.config/egotop-publishes/` (uses active or `-c` source). |
| `egotop -i <target>...` | Atomically install `.zip` path(s), package dir(s), or published package name(s); accepts `-f` (`--force`) and `--no-activate`. |
| `egotop -d [-c <name\|path>]` | Diagnose Egotop installation, registry consistency, manifest, identity, integrity, resources, and Lua loading. |
| `egotop -r <name>...` | Safely remove installed configuration(s) (restoring `original` first if active; never touches original config or published ZIPs). |

See [Runtime & CLI Reference](api/runtime.md) for the complete target resolution rule and modifier compatibility matrix.

## Runtime Profile Switching

Inside the running TUI:

- `:config` — displays installed configurations and the active profile.
- `:config <name|name@version|hash>` — cleanly suspends and clears previous animations/callbacks, switches the isolated resource root, reloads `egotop.lua`, rebuilds Containers/Canvases/Nodes, and automatically rolls back to the previous profile if loading fails.
- `:configs off` — tears down the external profile, restores the original user configuration and resource paths, and preserves all installed packages.
