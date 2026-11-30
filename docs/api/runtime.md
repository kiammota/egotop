# Runtime, resource paths, CLI, and reload

## Default configuration root

Egotop resolves the configuration root from the platform configuration directory, falling back to `~/.config` and then `.egotop` when no home/config directory can be resolved. On a typical Linux installation this is:

```text
~/.config/egotop/
├── egotop.lua
├── themes/       # Lua or TOML theme resources
├── animations/   # Lua intro/canvas scripts and TOML animation packages
├── effects/      # Lua background effect modules
├── fonts/        # Lua font modules and custom FIGlet .flf files
├── layouts/      # TOML layout presets
└── panels/       # user Lua panel modules/packages
```

The default main file is `egotop.lua`. A custom file path can be supplied with `--config PATH`, but the application configuration loader requires a `.lua` extension. TOML is used only for specific resource/package formats such as declarative animation packages and layout presets; TOML is not supported as the main application configuration.

## Resource formats

| Resource | Built-in location | User location / format |
| --- | --- | --- |
| Main app config | `lua/egotop.lua` embedded default | `egotop.lua`, Lua. |
| Themes | `lua/themes/*.lua` | `themes/*.lua` or `themes/*.toml`. |
| Lua intro modules | `lua/animations/*.lua` | `animations/*.lua`; module declares `type = "intro"`. |
| Lua background effects | `lua/effects/*.lua` | `effects/*.lua`; module declares `type = "background"`. |
| Lua container Canvas scripts | Bundled Lua modules with `type = "canvas"` | Lua scripts under supported animation/effect resource roots; module declares `type = "canvas"`. |
| Declarative animation packages | `assets/animations/` | Animation resource directory; TOML package manifest. |
| Layout presets | No separate embedded Lua layout catalog is required for the default UI | `layouts/*.toml`; schema is parsed into a flat layout preset. |
| Fonts | `lua/fonts/*.lua` and native built-ins | `fonts/*.lua` modules and `fonts/*.flf` FIGlet files. |
| Panels | `lua/panels/*.lua` | `panels/` is watched and included in Lua package lookup where configured. |

The Lua package path is configured by `src/lua/mod.rs`. User modules are searched before embedded built-ins, so a user module with a matching name can override a bundled module. A resource's slot/type validation still applies.

## First-run initialization

Whenever the default config path is selected, `load_or_create()` calls `ensure_lua_config_tree()`. It creates the standard resource directories as needed and writes missing embedded Lua modules without overwriting existing files. If `egotop.lua` itself is missing, the loader creates it from the embedded default configuration. A custom `--config` path does not trigger initialization of the standard user resource tree.

## Reload lifecycle

Manual `:reload` and automatic watched-file changes use the full reload pipeline:

1. The watcher sends filesystem events to the runtime coordinator.
2. The debouncer coalesces changes; the default debounce window is 120 ms.
3. The coordinator reloads the complete resource environment from disk, not just the last changed file.
4. The Lua application config is re-evaluated against fresh resource/module state.
5. Parsing, schema checks, and semantic validation run before the new state is committed.
6. The runtime records a new generation and the app applies the commit.

If the new config/resources contain errors, the active last-known-good state remains in use. The watcher remains active so a later save can recover the application. A full reload rebuilds resource maps from disk, so removed files and removed container overrides do not survive as stale runtime resources.

The watcher uses `notify::RecommendedWatcher` with recursive roots. It filters common editor artifacts and ignores `.git`, `target`, `node_modules`, temporary/backup/log files, and `Cargo.lock`. If the watcher reports an event requiring a rescan or fails and recovers, the coordinator can request a full rescan/reload.

## Diagnostics

The runtime pipeline stores structured diagnostic messages for syntax, schema, semantic, and resource-load problems. The interface exposes:

- `:errors` for active validation/load errors;
- `:messages` for configuration history, logs, and diagnostic messages;
- `egotop config validate` for CLI validation;
- `egotop doctor` for broader environment/configuration checks.

Lua source classification distinguishes incomplete source from syntax errors before evaluation. Invalid new state is not committed over the last known good configuration.

## CLI reference

The CLI is implemented in `src/cli/mod.rs`.

```text
egotop [OPTIONS] [COMMAND]
```

Global options:

| Option | Meaning |
| --- | --- |
| `-c`, `--config PATH` | Use this `.lua` configuration file instead of the default path. |
| `-p`, `--page 1..=3` | Select the initial page. |
| `--startup normal\|cursor` | Override configured startup mode. |
| `--no-intro` | Skip the configured startup intro for this session. |
| `--check-config` | Validate the config and exit. |
| `--print-default-config` | Print the embedded default Lua configuration and exit. |
| `-h`, `--help` | Show CLI help. |
| `-V`, `--version` | Show version. |

Subcommands:

- `egotop config` — print a configuration summary.
- `egotop config show` — print the loaded configuration serialized as Lua.
- `egotop config path` — print the resolved config path.
- `egotop config validate` — validate schema and semantics.
- `egotop fonts list` — list Lua and built-in FIGlet fonts.
- `egotop doctor` — inspect config availability/validity, resources, system collector, and terminal capabilities.
- `egotop context list` — currently prints that runtime contexts are not implemented in this version.

## Validation and development checks

```sh
egotop config validate
```

For Rust development:

```sh
cargo fmt -- --check
cargo check
cargo test --all-targets
```
