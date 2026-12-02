# Runtime, resource paths, CLI, and reload

## Default configuration root

Egotop resolves the configuration root from the platform configuration directory, falling back to `~/.config` and then `.egotop` when no home/config directory can be resolved. On a typical Linux installation this is:

```text
~/.config/egotop/
├── egotop.lua
├── themes/       # Lua theme modules (*.lua)
├── animations/   # Lua intro and animation modules (*.lua)
├── effects/      # Lua background effect modules
├── fonts/        # Lua font modules and custom FIGlet .flf files
├── layouts/      # Lua layout modules (*.lua)
└── panels/       # user Lua panel modules/packages
```

The default main file is `egotop.lua`. A custom file path can be supplied with `--config PATH`, and the configuration loader strictly requires a `.lua` extension. Lua is the only configuration and resource scripting format (alongside `.flf` FIGlet font files).

## Resource formats

| Resource | Built-in location | User location / format |
| --- | --- | --- |
| Main app config | `lua/egotop.lua` embedded default | `egotop.lua`, Lua. |
| Themes | `lua/themes/*.lua` | `themes/*.lua`. |
| Lua intro modules | `lua/animations/*.lua` | `animations/*.lua`; module declares `type = "intro"`. |
| Lua background effects | `lua/effects/*.lua` | `effects/*.lua`; module declares `type = "background"`. |
| Lua container Canvas scripts | Bundled Lua modules with `type = "canvas"` | Lua scripts under supported animation/effect resource roots; module declares `type = "canvas"`. |
| Layout presets | `lua/egotop.lua` | `layouts/*.lua`. |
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
- `egotop --check-config` for CLI validation;
- `egotop -d` (`--doctor`) for broader environment/configuration checks.

Lua source classification distinguishes incomplete source from syntax errors before evaluation. Invalid new state is not committed over the last known good configuration.

## CLI reference

The CLI is implemented in `src/cli/` (`parser.rs`, `target.rs`, `ui.rs`, `mod.rs`).

```text
egotop [OPTIONS] [TARGET]...
```

Egotop follows Unix CLI conventions: at most one operation may be selected per invocation (`ArgGroup`), targets are positional arguments (`egotop -i ./a.zip b`), short flags can be clustered (`-dc sakura`), `--` terminates option parsing, and automatic long-option abbreviation is disabled. Running `egotop` with no operation launches the interactive dashboard (which requires a TTY on both `stdin` and `stdout`, exiting with code `1` on stderr before entering raw mode if either is missing).

### Operations

| Operation | Targets | Description |
| --- | --- | --- |
| *(none)* | `0` | Launch interactive TUI dashboard (requires TTY stdin & stdout). |
| `-i`, `--install` | `>= 1` | Install package(s) from `.zip`/dir path, published archive, Git/GitHub URL, or remote URL. |
| `-u`, `--update` | `>= 0` | Update installed remote/Git configuration(s) (all when TARGET omitted). |
| `-r`, `--remove` | `>= 1` | Remove installed configuration(s). |
| `-l`, `--list` | `0` | List installed configurations. |
| `-d`, `--doctor` | `0` | Diagnose Egotop and active (or `-c`) configuration. Exits `0` on warnings only (`[EDITED]` is not a failure), `1` on failures. |
| `--publish` | `1` (`NAME`) | Package and publish active (or `-c`) configuration as `NAME`. |
| `--activate` | `1` (`NAME`) | Persist activation of installed configuration `NAME` (or `original`). |
| `--list-fonts` | `0` | List Lua and built-in FIGlet fonts. |
| `--list-contexts` | `0` | List declared runtime contexts (currently prints that runtime contexts are not implemented). |
| `--show-config` | `0` | Print loaded configuration serialized as Lua. |
| `--config-path` | `0` | Print resolved configuration file path. |
| `--check-config` | `0` | Validate configuration schema and semantics and exit. |
| `--print-default-config` | `0` | Print embedded default Lua configuration and exit. |

### Modifiers & Operation × Modifier Matrix

| Modifier | Allowed with | Notes |
| --- | --- | --- |
| `-c`, `--config <NAME\|PATH>` | Dashboard, `-d`, `--publish`, `--show-config`, `--config-path`, `--check-config` | Select configuration for this invocation. |
| `-p`, `--page <1..=3>` | Dashboard only | Select initial page. |
| `--startup <normal\|cursor>` | Dashboard only | Override configured startup mode. |
| `--no-intro` | Dashboard only | Skip configured startup intro. |
| `-f`, `--force` | `-i`, `-u` | Overwrite existing locally `[EDITED]` package when updating/reinstalling. |
| `--rev <REF>` | `-i`, `-u` | Pin or switch Git branch, tag, or commit reference. |
| `--no-activate` | `-i` (`--install`) only | Install package(s) without activating them. |
| `--non-interactive` | `--publish`, `-i`, `-u` | Fail instead of prompting interactively when input or conflict resolution is needed. |
| `-q`, `--quiet` | `-l`, `-i`, `-r`, `-d`, `--publish`, `--activate`, `--check-config`, `--list-fonts` | Names only for `-l`; suppress progress/info elsewhere. Never suppresses errors. |
| `--color <auto\|always\|never>` | Any | Precedence: `--color` > non-empty `NO_COLOR` > `TERM=dumb` > stdout TTY. |

Incompatible modifier/operation pairs or invalid target counts fail with standard `clap` usage diagnostics on `stderr` and exit code `2`.

### Lexical Target Resolution (`-c` and `-i`)

Target classification is strictly lexical (no filesystem lookups and no fallback between names and paths):

- Contains `'/'` **or** ends with the type extension (`.lua` for `-c`, `.zip` for `-i`) → **filesystem path**.
- Otherwise → **name** (installed configuration name for `-c`; published package in `~/.config/egotop-publishes/` for `-i`).

Because classification is lexical, a package/config name ending in `.lua` (for `-c`) or `.zip` (for `-i`) is always treated as a path, and a simple name like `-c sakura` never matches a `./sakura` file in the current working directory. Missing named configs fail on `stderr` with `egotop: configuração '<name>' não encontrada (veja: egotop -l)` (exit `1`).

### Output Streams, `-l` Formatting, Colors & Exit Codes

- **Streams**: `stdout` receives only primary results (`-l`, config output, `--version`, requested help); errors (`egotop: ...`), warnings, `[SECURITY]`, and progress go to `stderr`. `BrokenPipe` (`EPIPE`, e.g., `egotop -l | head -1`) exits cleanly with status `0` and no panic or message.
- **`-l` format**: In a TTY without `-q`, prints the human-readable table including `original`, active indicator, and `[EDITED]` badges. Outside a TTY without `-q`, prints one line per installed external configuration in `NAME VERSION` format (space-separated, omitting `original`, active markers, and `[EDITED]`, similar to `pacman -Q`). With `-q` (TTY or non-TTY), prints only `NAME` per line.
- **Colors & icons**: Enabled only when stdout is a TTY (or `--color=always`), following precedence `--color` > non-empty `NO_COLOR` ([no-color.org](https://no-color.org)) > `TERM=dumb` > TTY detection.
- **Exit codes**: `0` success (including `-d` with warnings only), `1` runtime error, `2` CLI usage error (`clap` standard output, no backtrace).

### Desvios de convenção

1. `-d, --doctor`: short flag chosen explicitly for diagnostics, without a standard Unix precedent.
2. `-d` exit code `0` on warnings only: locally `[EDITED]` packages emit warnings without failing exit status (`0`).
3. Long-only operation flags `--publish`, `--activate`, `--list-fonts`, `--list-contexts`, `--show-config`, `--config-path` preserve the prior subcommand capabilities without consuming scarce single-letter flags.
4. `--publish NAME` and `--activate NAME` treat `NAME` as a positional target rather than a `--flag=value` option parameter for uniformity with `-i`/`-r` target syntax; preserved `--no-activate` (on `-i`) and `--non-interactive` (on `--publish`) retain prior options alongside `--activate original` replacing the previous `off` action.

## Validation and development checks

```sh
egotop --check-config
```

For Rust development:

```sh
cargo fmt -- --check
cargo check
cargo test --all-targets
```
