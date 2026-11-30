# Unified Live Configuration Runtime

Egotop's live configuration architecture ([`src/runtime/`](../src/runtime/mod.rs)) watches configuration resources on disk, debounces bursts and atomic editor writes, validates updates through a three-stage pipeline, records structured diagnostics, preserves the **Last Known Good** active state on failure, and applies validated changes cleanly to runtime subsystems without restarting or blocking the TUI loop.

---

## Architecture Flow

```text
Filesystem (~/.config/egotop/)
  │
  ▼
FileWatcher (notify::RecommendedWatcher, background thread -> mpsc channel)
  │
  ▼
ChangeDebouncer (120 ms window, collapses rapid & atomic editor events)
  │
  ▼
ConfigurationRuntime (generation-ordered coordinator + ResourceRegistry)
  │
  ├──► Stage 1: parse_resource        (syntax / deserialization -> E1001 / E1003)
  ├──► Stage 2: validate_schema       (unknown keys, types, ranges -> E1002 / E1005)
  ├──► Stage 3: validate_semantics    (colors, missing deps, cycles, keyframes -> E1004 / E1006..E1009)
  │
  ├──[On Failure]──► Discard candidate snapshot, preserve LastKnownGood, publish Diagnostics + Log
  │
  └──[On Success]──► Atomic LastKnownGoodState commit ──► RuntimeResourceManager ──► App State ──► Renderer
```

---

## Subsystems & Contracts

### 1. `ConfigurationRuntime` (`src/runtime/coordinator.rs`)
The central single source of truth coordinating monitored paths, debouncing, validation, dependency propagation, generation ordering, diagnostics, and atomic state commits. It does **not** know how themes render or how animations draw — it delegates application to `RuntimeResourceManager`.

Key methods:
- `ConfigurationRuntime::start(paths, initial_config, initial_window, enable_os_watcher)` — initializes watchers, builds `LastKnownGoodState`, and performs the initial resource scan.
- `poll(&mut self) -> Option<RuntimeCommit>` — non-blocking per-frame poll called by `App::run`. Drains watcher events, debounces, handles error recovery, validates ready changes, and commits only if valid and monotonically newer (`candidate_gen > active_gen`).
- `reload_all(&mut self) -> RuntimeCommit` — shared entry point for `:reload` and `Rescan` recovery (no duplicate parsing logic).
- `process_raw_candidate(...)` — validates an explicit candidate buffer with an explicit generation number, rejecting stale/out-of-order commits.

### 2. `FileWatcher` (`src/runtime/watcher.rs`)
Uses `notify::RecommendedWatcher` on a background thread forwarding normalized `FileWatchEvent { path, kind }` events over a `std::sync::mpsc` channel.
- Deduplicates watched root paths under `~/.config/egotop/` (`egotop.lua`, `window configuration (Lua)`, `themes/`, `animations/`, `layouts/`, `fonts/`), registering new subdirectories dynamically.
- Normalizes `Created`, `Modified`, `Removed`, `Renamed`, and `Rescan`, ignoring pure read/access events and editor swap/probe artifacts (`*.swp`, `*~`, `.#*`, `4913`).
- Automatically invokes `recover(&roots)` on watcher errors and triggers a safe rescan.

### 3. `ChangeDebouncer` (`src/runtime/debouncer.rs`)
Coalesces bursts from editors such as Neovim (e.g. write-temp -> unlink -> rename atomic save cycles) using a configurable window (default `120 ms`). `Removed` followed quickly by `Created`/`Modified` collapses cleanly into `Modified` so active configurations never flicker during atomic saves.

### 4. `ResourceRegistry` (`src/runtime/registry.rs`)
Tracks every registered resource with a strongly typed `ResourceId { kind: ResourceKind, key }`, `source_path`, monotonic `version`, `LoadStatus::{Unloaded, Loaded, Failed}`, `ValidationStatus::{Pending, Valid, Invalid}`, and `dependencies: Vec<ResourceId>`.

Implemented `ResourceKind` variants:
- `ApplicationConfig` (`egotop.lua`)
- `WindowConfig` (`window configuration (Lua)`)
- `Theme` (`themes/*.lua`)
- `Animation` (`animations/*.lua` & `animations/<pkg>/animation.toml`)
- `Background` (runtime background pipeline managed via `BackgroundManager`)
- `Layout` (`layouts/*.lua`)
- `Font` (`fonts/*.flf`)

Supports reverse dependency traversal (`dependents_of`) and cycle detection (`detect_cycle`).

### 5. Three-Stage Parsing & Validation Pipeline (`src/runtime/pipeline.rs`)
Each stage emits structured `Diagnostic` values independently:
1. **`parse_resource`**: For Lua application config (`egotop.lua`) a two-phase check is used. First a compile-only classification (`classify_lua_source`) distinguishes **incomplete** source (while typing: unclosed functions, tables, strings, blocks) from definite **syntax** errors. Incomplete source is never executed and produces diagnostic `E1010`; the last known-good configuration stays active. Complete source is then fully evaluated with the egotop Lua API; runtime errors become `E1003`. Theme / animation / layout / font resources use the appropriate parser (Lua, TOML, or FLF) and map offsets to exact 1-based `(line, column)` where available.
2. **`validate_schema`**: Checks allowed fields (catching unknown keys as `E1002`), value ranges, and schema versions (`E1005`).
3. **`validate_semantics`**: Cross-checks color specs (`E1004`), border characters, theme/animation/font references (`E1006`), keyframe bounds (`E1007`), safe relative animation assets (`E1008`), and circular dependencies (`E1009`).

### 6. `DiagnosticEngine` & Structured Logging (`src/runtime/diagnostics.rs`)
Maintains active diagnostics per `ResourceId`, chronological diagnostic history (`:messages`), active warnings/errors (`:errors`), and internal `[Config]` log records (`logs()`). Diagnostics are completely UI-agnostic and carry `severity`, `code`, `file`, `line`, `column`, `field_path`, `expected`, `actual`, and `suggestion`:

```text
ERROR E1004
File: themes/bamboo.toml
Line: 12
Column: 10
Field: theme.border
Invalid color value: "invalid-color"
Expected: #RRGGBB
Actual: "invalid-color"
Hint: Use 6-digit hex like #39FF88, a standard color name, or 'reset'
```

### 7. `LastKnownGoodState` (`src/runtime/state.rs`)
Holds the latest committed generation and complete validated snapshots (`Config`, `WindowConfig`, themes, animations, layouts, fonts). Any parse, schema, semantic, or generation ordering failure discards the candidate batch atomically so active visuals are never half-applied or corrupted.

### 8. `RuntimeResourceManager` (`src/runtime/managers.rs`)
Applies only the dirty subsystems reported in `RuntimeCommit` via focused managers (`AppConfigManager`, `WindowConfigManager`, `ThemeManager`, `AnimationManager`, `BackgroundManager`, `LayoutManager`, `FontManager`) into `ManagedAppTarget`.

---

## TUI Integration & Commands
- **Header Indicator**: When `config_error_count > 0`, the top status bar persistently shows `[N err • :errors]` in `theme.danger` even after transient toasts fade.
- **Interactive Overlay (`DiagnosticsOverlayState`)**: Rendered via `render_diagnostics_overlay` (`src/ui/customizer.rs`) honoring active theme colors, border characters, z-order, scrollback, and `Tab` switching between active **Errors** and chronological **Messages & Logs**.
- **Commands**:
  - `:reload` (`:r`) — runs `ConfigurationRuntime::reload_all` and applies valid changes atomically.
  - `:errors` (`:err`) — opens active configuration errors with file, line, column, expected/actual values, and hints.
  - `:messages` (`:msg`) — opens structured `[Config]` logs and chronological diagnostic history.

---

## Extending the Runtime Architecture

### Adding a New Resource Type
1. Add the variant to `ResourceKind` in [`src/runtime/registry.rs`](../src/runtime/registry.rs).
2. Add its file path classification in `ConfigurationRuntime::classify_path` (`src/runtime/coordinator.rs`) and add a `ParsedPayload` variant in `src/runtime/pipeline.rs`.
3. Register its field/semantic rules in `validate_schema` / `validate_semantics` and wire candidate staging in `apply_parsed_to_candidate`.

### Integrating a New Resource Manager
1. Add the updated flag to `RuntimeCommit` (`src/runtime/state.rs`) and field reference to `ManagedAppTarget` (`src/runtime/managers.rs`).
2. Create a dedicated manager struct (e.g. `MyResourceManager::apply(lkg, target)`) and invoke it conditionally inside `RuntimeResourceManager::apply_commit`.

### Registering New Validators
1. Add structural checks inside `validate_schema` (`check_unknown_fields` / range checks) for new TOML keys or limits, returning `E1002`/`E1005`.
2. Add cross-resource or domain checks inside `validate_semantics` using `ValidationContext` (`themes`, `animations`, `fonts`, `registry`), emitting structured `Diagnostic` entries with exact `with_location`, `with_field`, and `with_expected_actual`.

---

## Live Lua configuration preview

Egotop watches `egotop.lua` (and related Lua resources) continuously. Edits are debounced (default 120 ms) so rapid keystrokes and atomic editor saves (write-temp → rename) collapse into a single candidate evaluation.

### How incomplete code is handled

While a function, table, conditional, or string is still being typed, the Lua source is **incomplete**. The runtime performs a compile-only check via `mlua`/`lua_load` and never executes the chunk. Diagnostic `E1010` is recorded; the previously validated visual state (containers, background, canvas, mosaic, animations) remains unchanged. Once the construct is closed and the source compiles, a full transactional evaluation runs.

### Transactional apply

1. Build a candidate `Config` from the Lua API calls.
2. Run schema and semantic validation.
3. On success, commit a new generation of `LastKnownGoodState` and apply only the dirty subsystems (theme, layout, background, animation definitions, etc.).
4. On any failure (incomplete, syntax, runtime, schema, semantic), discard the candidate; the active terminal interface is left untouched.

Animations and unrelated runtime state are preserved across successful partial updates whenever the corresponding definitions did not change.

### Enabling / disabling

Live preview is active whenever the OS file watcher is enabled (the default for a normal interactive session). It can be forced with a full `:reload` or by restarting Egotop. There is no separate per-file toggle; the same pipeline serves both live edits and explicit reloads.

### Limitations

- True incremental AST patching is not performed; each candidate is a full re-evaluation of the entrypoint. Debouncing and the incomplete-source short-circuit keep this responsive for normal editing.
- Errors reported while the buffer is incomplete are intentionally non-blocking; they disappear once the source becomes complete and valid.
- Very large configuration files or heavy Lua modules loaded from the entrypoint still pay the full evaluation cost on every successful change.


## Automatic filesystem reload

After debounced filesystem events on watched configuration roots (`egotop.lua`, `themes/`, `animations/`, `layouts/`, `effects/`, `fonts/`, `panels/`), the runtime invokes the same full `reload_all()` path used by `:reload`. Editor swap files, `.git/`, and `target/` are ignored. Failed automatic reloads preserve LastKnownGood and keep the watcher active.
