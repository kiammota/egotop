# Configuration Core, Package Management & Runtime Profiles

Egotop operates as a modular, shareable, and versionable configuration core. Users can author complete Lua-based environments (including `egotop.lua`, themes, animations, effects, and fonts), package them into self-contained ZIP archives with `hash.egotop` integrity verification, publish them locally, install packages from other authors, switch profiles in runtime, and return to their original configuration at any time.

## Directory layout

```text
~/.config/egotop/
├── egotop.lua                          # Original user configuration (never overwritten)
├── manifest.toml                       # Reusable user publisher metadata
├── registry.toml                       # Reconstructible TOML registry (active_package + package_hash baselines)
├── packages/
│   ├── matrix-<package-hash>/          # Isolated installed configuration package
│   │   ├── egotop.lua
│   │   ├── manifest.toml
│   │   ├── hash.egotop
│   │   ├── themes/
│   │   ├── animations/
│   │   ├── effects/
│   │   └── fonts/
│   └── bamboo-<package-hash>/
└── ...

~/.config/egotop-publishes/
├── matrix-1.0.0.zip
└── bamboo-2.0.0.zip
```

Installed external configurations live strictly inside `~/.config/egotop/packages/<name>-<package-hash>/`. Egotop never copies external resources into official directories or modifies the user's original `egotop.lua`.

## Package Integrity (`hash.egotop`)

Every published `.zip` archive includes a root `hash.egotop` file generated exclusively by `egotop --publish <name>` (not tracked in Git under `packages/<name>/`, listed in `.gitignore`):

```text
sha256:<64-lowercase-hex-chars>\n
```

- **Purpose**: Detects corrupted archives, incomplete transfers/extractions, and local modifications (`[EDITED]`) after installation.
- **Explicit non-goal (no authenticity guarantee)**: Because `hash.egotop` travels inside the same ZIP archive as the package files, anyone re-packaging a ZIP can recompute `hash.egotop`. Authenticity/provenance would require cryptographic signatures and is explicitly outside the scope of `hash.egotop`. Security enforcement relies strictly on quarantine extraction, resource limits, static Lua auditing, and the Lua 5.4 VM sandbox (see [Security & Sandbox](security-and-packages.md)).

## Package Manifest (`manifest.toml`)

Every published and installed configuration contains its own validated `manifest.toml` with only metadata and official dependency declarations (`deny_unknown_fields`):

```toml
[package]
name = "matrix"
version = "1.0.0"
authors = ["Kiam"]
description = "A Matrix-inspired Egotop configuration."
license = "MIT"

[egotop]
min_version = "0.1.0"
api = 2

[dependencies]
official = ["effects.matrix"]
```

User publishing defaults live separately in `~/.config/egotop/manifest.toml`. Running `egotop --publish <name>` interactively prompts on stderr only for missing fields (unless `--non-interactive` is passed) and saves them for future publishes. Installed configurations store origin metadata in hidden `.egotop-origin.toml` (mirrored into `registry.toml`) so remote packages remain updatable across independent origins even when package names match.

## Packaging & Security Boundaries

- **Dependency discovery** (`src/packages/discovery.rs`): Analyzes `egotop.lua` and transitive `require(...)` calls to include only referenced local themes, animations, effects, and fonts, while declaring unmodified built-in assets under `[dependencies].official` instead of duplicating them. Caches, logs, temporary files, and `.DS_Store` are excluded.
- **ZIP Slip, quarantine & atomic staging** (`src/packages/archive.rs`): Rejects path traversal (`..`), absolute paths, backslashes, non-ASCII paths, symlinks, forbidden extensions, and any `.egotop` file other than root `hash.egotop`. Publish computes `hash.egotop`, extracts the archive to verify the hash, and commits atomically; install extracts in quarantine, verifies `hash.egotop` before static auditing or Lua evaluation, and commits atomically to `packages/<name>-<package-hash>/`.
- **Trust note**: Lua configurations are executable third-party code. Static analysis and sandbox execution mitigate unsafe capabilities, while `hash.egotop` verifies structural integrity and local edit status (`EDITED`).

## CLI commands

| Command | Purpose |
| --- | --- |
| `egotop -l` / `-lq` | List installed configurations (TTY table with status/`[EDITED]`, or `NAME VERSION` outside TTY; `-q` prints `NAME` only). |
| `egotop --activate <name\|name@version\|hash\|original>` | Validate and activate an installed configuration (or `original` to restore user config). |
| `egotop --show-config` / `--config-path` / `--check-config` | Inspect, locate, or validate the active or `-c` Lua configuration. |
| `egotop --publish <name>` | Discover dependencies, generate `hash.egotop`, verify integrity, and publish `<name>-<version>.zip` to `~/.config/egotop-publishes/` (uses active or `-c` source). |
| `egotop -i <target>...` | Atomically install `.zip` path(s), package/repo dir(s), published package name(s), Git/GitHub URLs (`@ref`, `/tree/<ref>/<subpath>`, `/releases/tag/<tag>`, `/releases/latest`), or direct remote `.zip`/hosted URLs; opens a multi-select prompt when a repository contains multiple packages. Accepts `--rev <REF>`, `-f` (`--force`), `--no-activate`, and `--non-interactive`. |
| `egotop -u [target]...` | Update all (or named) remote/Git installed packages, respecting branch/tag/commit pins and showing upstream diffs (`+ added`, `~ modified`, `-> renamed`, `- removed`). When locally modified (`[EDITED]`) packages have incoming updates, warns once and prompts interactively to **Fork modified packages** (`forked-<package-hash>`), **Replace all**, or **Abort** (never discarding silently under `--non-interactive` or `--quiet`). Accepts `--rev <REF>`, `-f`, and `--non-interactive`. |
| `egotop -d [-c <name\|path>]` | Diagnose Egotop installation, registry consistency, manifest, compatibility, integrity (`EDITED`), security audit, and Lua loading. |
| `egotop -r <name>...` | Safely remove installed configuration(s) (restoring `original` first if active; never touches original config or published ZIPs). |

See [Runtime & CLI Reference](api/runtime.md) for the complete target resolution rule and modifier compatibility matrix.

## Runtime Profile Switching

Inside the running TUI:

- `:config` — displays installed configurations and the active profile.
- `:config <name|name@version|hash|forked-<hash>>` — cleanly suspends and clears previous animations/callbacks, switches the isolated resource root, reloads `egotop.lua`, rebuilds Containers/Canvases/Nodes, and automatically rolls back to the previous profile if loading fails.
- `:configs off` — tears down the external profile, restores the original user configuration and resource paths, and preserves all installed packages.

## Local Forks & Modification Protection

When `egotop -u` detects incoming updates for any locally modified (`[EDITED]`) package:

1. Egotop displays a single consolidated warning listing affected packages, locally modified files, and incoming upstream changes, with three options:
   - **Fork modified packages**: transactionally creates an independent snapshot `packages/forked-<package-hash>/` with its own `hash.egotop` integrity baseline and parent origin/revision tracking inside `.egotop-origin.toml`, then cleanly updates the original package.
   - **Replace all**: explicitly discards local modifications and applies upstream updates cleanly.
   - **Abort**: cancels the update without changing any files on disk.
2. **Independence & lifecycle**: Forks (`forked-<package-hash>`) are never auto-updated by `egotop -u`, remain valid if the parent original is updated or removed, and can be activated (`--activate forked-<prefix>` or `:config forked-<prefix>`) or removed (`egotop -r forked-<prefix>`) independently.
3. **Publishing restriction**: `publish_configuration()` and `egotop --publish` reject local forks directly so forks cannot masquerade as original/official packages. To share custom modifications, create a standalone configuration directory with its own `[package].name` and `authors`.
