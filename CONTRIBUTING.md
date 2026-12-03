# Contributing to Egotop

This guide is for people who want to change Egotop itself: its Rust engine, Lua API surface, interactive commands, documentation, or tests. It describes how the codebase is organized, how the pieces fit together at runtime, where different kinds of work belong, and how public Lua API changes are proposed and reviewed.

It is not a second README. The [README](README.md) introduces the product. This document explains how to work on the engineering system behind it.

---

## Table of contents

1. [Before you start](#before-you-start)
2. [Architecture overview](#architecture-overview)
3. [Module reference](#module-reference)
4. [How modules cooperate](#how-modules-cooperate)
5. [Where to start contributing](#where-to-start-contributing)
6. [Lua API contribution policy](#lua-api-contribution-policy)
7. [Compatibility philosophy](#compatibility-philosophy)
8. [Contribution workflow](#contribution-workflow)
9. [Engineering standards](#engineering-standards)
10. [Testing](#testing)
11. [Documentation](#documentation)

---

## Before you start

1. Read the [README](README.md) and the [architecture overview](docs/architecture.md).
2. Skim the [Lua API index](docs/api/README.md) and the relevant API page if your work touches configuration, containers, themes, animations, or canvases.
3. Build and run the test suite once so you know the baseline is green:

```bash
cargo fmt --check
cargo check
cargo test --all-targets
```

4. Identify the **module that owns** the behavior you care about before opening a large diff. Prefer fixing ownership and APIs over sprinkling special cases across module boundaries.

The CI matrix checks builds on **Linux and macOS**. The system collector is Linux-oriented, so macOS builds do not imply feature parity for every system metric. Windows is not part of the current CI matrix.

---

## Architecture overview

Egotop is a **Lua-first terminal UI**. The application configuration, container composition, callbacks, and programmable visual modules are declared in Lua. Themes, animations, effects, layouts, and panels are authored in Lua (with FIGlet `.flf` files supported for custom fonts). Rust owns process lifetime, terminal I/O, layout geometry, metrics collection, the Lua VM, validation, reload, and frame composition.

| Layer | Responsibility |
|-------|----------------|
| **Lua configuration & scripts** | Declarative dashboard definition and procedural canvas/animation code under `~/.config/egotop/` and built-in `lua/` modules |
| **`src/render/`** | Render Core v2 deterministic CPU engine (`math`, `color`, `noise`, `budget`, `surface`, `cells`, `encoder`, `kernel`, `field`, `points`, `mesh`, `scene3d`, `volume`, `post`, `dump`) |
| **`src/lua/`** | VM setup, `egotop.*` API registration, Render Core v2 bindings (`render_*.rs`), loading entrypoints, canvas and metrics bridges |
| **`src/config/`** | Paths, schema types, validation, file load helpers |
| **`src/runtime/`** | Configuration lifecycle, filesystem watch, debounced reload, transactional state commits |
| **`src/app.rs`** | Interactive session: event loop, command dispatch, applying runtime commits to UI state |
| **`src/ui/`** | Containers, mosaic layout, theme application, widgets, compositing inputs to the terminal |
| **`src/terminal/`** | Alternate screen, raw mode, frame draw, capability diagnostics |
| **`src/system/`** | OS metrics snapshots consumed by Lua and UI |
| **`src/animation/`** | Native transition/timeline helpers and the permanent background pipeline |
| **`src/command/`** | Interactive `:` command parse, registry, completion |
| **`src/cli/`** | Process entry (`egotop`, `egotop -l`, `egotop -d`, …) |

State ownership is deliberately uneven:

- **Lua** defines what the dashboard *is*.
- **Runtime** owns the last-known-good configuration snapshot and resource catalogs derived from disk.
- **App** owns the live interactive session (terminal, open popups, current theme instance, animation players).
- **UI** owns pure layout/render structures derived from config; it does not open files or run Lua by itself.

```mermaid
flowchart TB
  subgraph entry [Process entry]
    main["src/main.rs"]
    cli["src/cli/"]
  end

  subgraph interactive [Interactive session]
    app["src/app.rs"]
    command["src/command/"]
    runtime["src/runtime/"]
    lua["src/lua/"]
    render["src/render/"]
    config["src/config/"]
    ui["src/ui/"]
    term["src/terminal/"]
    system["src/system/"]
    anim["src/animation/"]
  end

  main --> cli
  cli -->|dashboard mode| app
  cli -->|admin operations| config
  app --> command
  app --> runtime
  app --> ui
  app --> term
  app --> system
  app --> anim
  runtime --> config
  runtime --> lua
  runtime -->|RuntimeCommit| app
  lua --> config
  lua --> render
  ui --> term
  anim --> ui
```

---

## Module reference

Paths are relative to the repository root. “Depends on” means typical compile-time / call-time coupling in the current tree, not a formal package boundary.

### `src/main.rs`

**Responsibility.** Thin executable entry. Calls `egotop::cli::run()` and maps the exit code.

**Does not own.** Configuration, UI, or Lua.

**Contributions.** Almost never needs changes except process-level exit policy.

---

### `src/lib.rs`

**Responsibility.** Crate root: declares and re-exports the public module tree (`animation`, `app`, `cli`, `command`, `config`, `lua`, `packages`, `render`, `runtime`, `system`, `terminal`, `ui`).

**Contributions.** New top-level modules must be registered here. Prefer extending an existing module over adding a new root module without discussion.

---

### `src/cli/`

| File | Role |
|------|------|
| `mod.rs` | Top-level dispatch (`run`) and TTY dashboard launch guard |
| `parser.rs` | Flat `clap` CLI parser, `ArgGroup` operation exclusivity, modifier matrix |
| `target.rs` | Lexical target classification (`-c`, `-i`) without filesystem fallback |
| `ui.rs` | `--color` / `NO_COLOR` / `TERM=dumb` / TTY policy, stderr progress, EPIPE-safe I/O |
| `config.rs` | `-l`, `--activate`, `--show-config`, `--config-path`, `--check-config` |
| `install.rs` | `-i` package installation from `.zip`, package dir, or published cache |
| `publish.rs` | `--publish` package creation & manifest wizard |
| `remove.rs` | `-r` safe configuration removal |
| `doctor.rs` | `-d` environment and configuration diagnostics |
| `fonts.rs` | `--list-fonts` font catalog listing |
| `context.rs` | `--list-contexts` placeholder |

**Owns.** Non-interactive CLI operations and process bootstrap that does not enter the full TUI loop.

**Does not own.** Interactive `:` commands (those live in `src/command/` and are handled inside `src/app.rs`).

**Depends on.** `config`, `lua` (for validate/load), `packages`, parts of `src/terminal/` diagnostics.

**Depended on by.** `main.rs`.

**Lifecycle.** Runs once per process invocation. Dashboard mode checks TTY on stdin/stdout and hands off to `src/app.rs`.

**Good contributions.** Better doctor checks, clearer `--check-config` output, stricter parser/target tests.

**Before changing.** Distinguish “shell CLI” from “in-app command line”. Do not implement TUI keybindings here.

---

### `src/command/`

| File | Role |
|------|------|
| `parser.rs` | Tokenize and parse `:reload`, `:colorscheme`, `:border`, … |
| `registry.rs` | Command descriptors, aliases, usage, completion providers |
| `completion.rs` | Fuzzy completion against themes, layouts, containers, scripts |
| `mod.rs` | Public exports |

**Owns.** Grammar and metadata of the interactive command language.

**Does not own.** Side effects of commands (reload, theme apply, layout change)—those execute in `src/app.rs` after parse.

**Depends on.** Animation catalog types for some completions; theme/layout/container name lists supplied by the app.

**Depended on by.** `src/app.rs` (parse + complete on each keystroke / submit).

**Good contributions.** New commands, better completion contexts, clearer parse errors.

**Before changing.** Add registry metadata and tests in `tests/integration_tests.rs` command coverage. If a command mutates configuration semantics shared with Lua, see the [Lua API policy](#lua-api-contribution-policy).

---

### `src/config/`

| File | Role |
|------|------|
| `paths.rs` | `~/.config/egotop` and resource directory resolution |
| `schema.rs` | `Config` and nested types (`BackgroundConfig`, theme, containers, …) |
| `loader.rs` | Read/write helpers, atomic write, default Lua bootstrap |
| `theme_loader.rs` | Built-in and Lua theme loading helpers |
| `animation_loader.rs` | Animation package loading |
| `mod.rs` | Module exports |

**Owns.** On-disk paths, serde schema, validation rules, serialization helpers.

**Does not own.** Evaluating Lua entrypoints (that is `src/lua/`), watching files (that is `src/runtime/`), or painting pixels.

**Depends on.** `src/ui/` types for some container/border structures; `src/animation/` layer specs where still referenced by schema.

**Depended on by.** `src/lua/`, `src/runtime/`, `src/app.rs`, `src/cli/`.

**Lua-only configuration.** Egotop is strictly **Lua-only** (`egotop.lua` and Lua modules under the config root). Schema types remain native Rust structs populated by the Lua API. Do not introduce any alternative declarative configuration format.

**Good contributions.** Validation improvements, path edge cases, safer atomic writes.

**Before changing.** Any field that is settable from Lua is part of the public configuration contract—coordinate with `src/lua/api.rs` and docs.

---

### `src/lua/`

| File | Role |
|------|------|
| `mod.rs` | Load entrypoints, classification of incomplete/syntax errors, theme helpers |
| `api.rs` | Registration of `egotop.config`, `egotop.theme`, `egotop.background`, registry, layout, … |
| `render_api.rs`, `render_surface.rs`, `render_kernel.rs`, `render_sim.rs`, `render_3d.rs` | Render Core v2 Lua bindings (`math`, `color`, `surface`, `cells`, `encoder`, `kernel`, `field`, `points`, `mesh`, `scene3d`) |
| `canvas.rs` | Canvas userdata, `cells()`, `metrics()`, and core cell primitives |
| `metrics.rs` | Metrics snapshot exposed into Lua |
| `effects.rs` / `animation_runtime.rs` | Isolated effect/animation execution |
| `fonts.rs` | Lua font modules |
| `builtins.rs` | Embedded default scripts shipped with the binary |
| `serializer.rs` | Config snapshot serialization helpers |
| `mod.rs` | Orchestration |

**Owns.** The Lua 5.4 integration boundary: what user scripts may call, how bytecode/chunks are loaded, how canvas and metrics bridges work.

**Does not own.** Terminal frame scheduling (`src/app.rs`), mosaic geometry math (`src/ui/layout.rs`), or OS metric sampling (`src/system/`).

**Depends on.** `src/config/` schema, `src/ui/` container/theme types, and `src/system/` snapshots for the metrics API.

**Depended on by.** `src/runtime/` (reload/load), `src/app.rs` (animation players, apply paths), and `src/cli/` (validate).

**Lifecycle.** A configuration load creates a VM (or isolated VMs for canvases), registers `egotop.*`, executes the entrypoint and required modules, and produces a `LuaConfigBundle` (config + theme + effect specs, etc.). Reload rebuilds this environment transactionally via `src/runtime/`.

**Good contributions.** Clearer API helpers, canvas primitives, metrics shape stability, load error messages.

**Critical.** Changes to functions, parameters, or semantics visible to user Lua are **public API changes**. Follow [Lua API contribution policy](#lua-api-contribution-policy) before large implementation.

---

### `src/runtime/`

| File | Role |
|------|------|
| `coordinator.rs` | `ConfigurationRuntime`: `reload_all`, `poll`, path classification |
| `state.rs` | `RuntimeState`, `RuntimeCommit`, generation counters |
| `watcher.rs` | `notify`-based recursive watches, ignore rules |
| `debouncer.rs` | Event aggregation window |
| `pipeline.rs` | Resource parse helpers |
| `managers.rs` | Apply commits into managed app targets |
| `diagnostics.rs` | Config/runtime diagnostic log |
| `registry.rs` | Runtime resource registry helpers |

**Owns.** Configuration lifecycle after files exist on disk: watch, debounce, full reload, last-known-good preservation, commit flags.

**Does not own.** Drawing or interactive input.

**Depends on.** `config`, `lua`, filesystem APIs.

**Depended on by.** `src/app.rs` (poll each frame / on `:reload`).

**Lifecycle.**

1. App constructs `ConfigurationRuntime` with paths and an initial config.
2. Watcher observes config root and resource directories (`themes/`, `animations/`, `layouts/`, `effects/`, `fonts/`, `panels/`, …).
3. Debounced events or `:reload` call `reload_all()`.
4. Successful validation produces a `RuntimeCommit`; failures leave the previous state active and keep watching.
5. App applies commits (themes, containers, background pipeline, animation catalog, …).

**Good contributions.** Safer reload edge cases, clearer diagnostics, watch-scope fixes.

**Before changing.** Preserve transactional behavior: a failed reload must not destroy the last known-good session.

---

### `src/system/`

| File | Role |
|------|------|
| `mod.rs` | `SystemCollector` and aggregate snapshots |
| `hardware.rs` | CPU, memory, disk, GPU |
| `os.rs` | OS / distro / display |
| `session.rs` | Session metadata |
| `uptime.rs` | Uptime / activity helpers |

**Owns.** Reading host facts and rates for the metrics snapshot.

**Does not own.** How panels present metrics (Lua/UI).

**Depends on.** Platform APIs / crates such as `procfs` on Linux.

**Depended on by.** `src/app.rs` (periodic refresh), `lua` metrics bridge.

**Good contributions.** More accurate collectors, portability fixes for macOS, careful handling of missing permissions.

---

### `src/terminal/`

| File | Role |
|------|------|
| `mod.rs` | `TerminalGuard` (raw mode, alternate screen, teardown) |
| `renderer.rs` | Frame composition helpers, surface isolation |
| `input.rs` | Input-related helpers |
| `diagnostics.rs` | Capability detection (`doctor` / `:check`) |

**Owns.** Terminal mode transitions, safe teardown, capability probing, low-level buffer composition helpers.

**Does not own.** Widget layout or Lua.

**Depends on.** `crossterm`, `ratatui`.

**Depended on by.** `src/app.rs`, `cli` doctor, some UI tests.

**Good contributions.** Better teardown on signals, capability detection, composition bugs that are truly terminal-surface issues.

---

### `src/ui/`

| File | Role |
|------|------|
| `container.rs` | Container model, mosaic node types, optional local border override and shared border resolver |
| `layout.rs` | Mosaic / region geometry, exclusion masks |
| `theme.rs` | Runtime `Theme` colors, parse helpers |
| `widgets.rs` | Painting containers, ASCII blocks, headers |
| `components.rs` | Component animation store |
| `typography.rs` | Figlet / marquee helpers |
| `borders.rs` | Border character sets |
| `customizer.rs` | In-app customizer UI |
| `fonts.rs` | Font listing helpers for UI |

**Owns.** Visual structure derived from config: layout rectangles, theme application, widget drawing into ratatui buffers.

**Does not own.** File watch or Lua evaluation.

**Depends on.** `config` / container schema types, `src/terminal/` buffers, theme colors.

**Depended on by.** `src/app.rs` each frame; tests under `tests/rendering_regression.rs`.

**Good contributions.** Layout edge cases, inheritance of theme colors, ASCII alignment, customizer UX.

**Before changing.** Prefer regression tests that assert buffer properties (width, symmetry, color inheritance) over screenshot-only reasoning.

---

### `src/animation/`

| File | Role |
|------|------|
| `backgrounds.rs` | `BackgroundPipeline` (permanent fill; optional residual layer machinery) |
| `transition.rs` / `timeline.rs` | Startup / package transitions |
| `matrix.rs`, `water.rs`, `particles.rs`, `scanlines.rs`, `none.rs` | Legacy native effect implementations |
| `geometry.rs`, `easing.rs`, `scene.rs`, `text_fx.rs` | Shared motion and scene helpers |

**Owns.** Native animation/transition helpers and the background fill pipeline used by the app.

**Does not own.** User Lua animation scripts (those execute through `src/lua/animation_runtime.rs` and effects modules).

**Public background API.** User configuration is **color + opacity only** (`egotop.background`). The pipeline always participates in rendering; opacity controls visibility. Do not reintroduce preset/layer public API without a Lua API initiative.

**Good contributions.** Transition quality, fill correctness, performance of frame updates.

---

### `src/app.rs`

**Responsibility.** Interactive application object: construct terminal guard, load config via runtime/Lua, run the event loop, dispatch parsed commands, poll filesystem reload, refresh system metrics, drive UI layout and animation players, apply `RuntimeCommit`s.

**Owns.** Session-level state (current theme instance, open UI modes, toast messages, live animation handles).

**Does not own.** Pure schema definitions or command grammar.

**Depends on.** Nearly every other module.

**Contributions.** High impact and easy to destabilize. Prefer small, tested changes. Cross-cutting features often belong partially in `src/runtime/` or `src/lua/` rather than growing `src/app.rs` indefinitely.

---

## How modules cooperate

### Startup (dashboard mode)

1. `main` → `cli::run` selects dashboard vs admin command.
2. `src/app.rs` enters `TerminalGuard`, resolves config path via `src/config/paths.rs`.
3. `src/runtime/` + `src/lua/` load `egotop.lua` (and required modules), validate against `src/config/schema.rs`, and produce initial state.
4. `src/system/` starts collecting metrics; `src/ui/` computes layout; `src/animation/` builds the background pipeline; first frames render through `src/terminal/` and ratatui.

### Configuration change on disk

1. `runtime::watcher` receives events; ignores editor/VCS noise.
2. `debouncer` coalesces bursts (atomic saves, multi-file edits).
3. `poll` invokes the same **full** `reload_all` path as `:reload`.
4. On success, `RuntimeCommit` updates catalogs; `app::apply_runtime_commit` swaps theme, containers, background, animations as flagged.
5. On failure, diagnostics record the error; previous generation remains active; watcher continues.

### Interactive command

1. User types `:…`; `command` parses and completes.
2. `src/app.rs` executes the command (reload, colorscheme, border, layout, …).
3. Durable layout/theme intent for users is **files under `~/.config/egotop/`**; the product path is edit-on-disk with auto-reload (the old `:write` snapshot command was removed).

### Frame

1. `src/system/` snapshot may refresh on interval.
2. Animation/background pipeline updates.
3. `src/ui/` layout + widgets draw into buffers; `src/terminal/` presents the frame.
4. Lua canvas callbacks run in isolation for containers that define them.

### Ownership summary

| Concern | Primary owner |
|---------|----------------|
| User-facing Lua functions | `src/lua/api.rs` + docs |
| Schema defaults / validation | `src/config/schema.rs` |
| Reload transaction | `src/runtime/` |
| Session event loop | `src/app.rs` |
| Geometry | `src/ui/layout.rs` |
| Metrics sampling | `src/system/` |
| Terminal modes | `src/terminal/` |

---

## Where to start contributing

| Kind of work | Likely modules | Notes |
|--------------|----------------|-------|
| Docs, examples, typography in guides | `docs/`, `README.md` | No code path required |
| CLI admin UX | `src/cli/` | Keep distinct from `src/command/` |
| Interactive commands / completion | `src/command/`, tests | |
| Rendering / layout bugs | `src/ui/`, `tests/rendering_regression.rs` | |
| Metrics accuracy | `src/system/` | |
| Reload / watch bugs | `src/runtime/`, `tests/reload_lifecycle.rs`, `tests/auto_reload_watcher.rs` | |
| Canvas primitives | `src/lua/canvas.rs` | May be public API |
| Themes / background fill behavior | `src/lua/api.rs`, `src/animation/backgrounds.rs`, `src/ui/theme.rs` | Background public API is color/opacity |
| Lua API shape | **Issue first** | See below |

### Recommended investigation sequence

1. Reproduce with a minimal `egotop.lua` when possible.
2. Locate the owning module using this guide and `docs/architecture.md`.
3. Trace one path across boundaries (Lua → schema → runtime commit → app apply → UI draw).
4. Add or extend a test next to the existing suite style (`tests/*.rs` or module `#[cfg(test)]`).
5. Implement the smallest fix that preserves ownership.
6. Run `cargo fmt`, `cargo test --all-targets`.
7. Read the full diff; drop drive-by edits.

Changing one module often forces documentation and tests elsewhere; that is expected. Changing **unrelated** modules in the same PR is not.

---

## Lua API contribution policy

The Lua API is part of the **execution model**, not a thin config veneer. User dashboards, themes, and canvases depend on it. Changes can affect configuration semantics, resource lifetime, reload, rendering, and every existing `egotop.lua` in the wild.

### Required GitHub Issue before implementation

For any change that alters **public** Lua surface area—new or removed `egotop.*` functions, changed parameters, changed default semantics, changed module load rules, or renamed configuration keys exposed to scripts—open a **GitHub Issue** before substantial implementation.

The issue should state:

- What changes.
- Why it is needed and what problem it solves.
- Proposed behavior and examples.
- Affected existing functions or semantics.
- Likely Rust modules involved (`src/lua/`, `src/config/`, `src/runtime/`, `src/ui/`, …).
- Whether the change is breaking.
- Alternatives considered.

Do not treat a large private experiment as approved work until the initiative is discussed.

### Review expectations

Proposals should be reviewed for:

- Consistency with the existing API.
- Semantic clarity for authors of dashboards.
- Architectural fit (ownership, reload, isolation).
- Resource lifecycle implications.
- Complexity and maintainability cost.
- Documentation and test plan.

Egotop may use a **Lua API contributor review group** (maintainers and active contributors focused on the scripting surface) to evaluate these points. If that group is not yet a formal GitHub team, treat “maintainer review on the Issue” as the required gate: **agreement on the Issue precedes landing the PR**.

Internal refactors that do not change observable Lua behavior do **not** require this Issue process.

---

## Compatibility philosophy

**Egotop does not guarantee long-term backward compatibility of the Lua API.**

The project prefers a coherent API and a reliable runtime over freezing historical decisions. Consequently:

- Public Lua changes may be breaking.
- Users may need to migrate dashboards.
- Weak abstractions may be removed deliberately.
- “It would break my config” is not by itself a veto on a well-motivated design fix.

That is **not** permission for casual breakage:

- Breaking changes must be intentional, discussed (Issue), documented, and reflected in examples.
- Release notes / PR description must call out migration impact.
- Tests and the relevant page under `docs/api/` must match the new semantics.

| Change type | Compatibility expectation | Process |
|-------------|---------------------------|---------|
| Internal refactor, same Lua behavior | Should not break users | Normal PR + tests |
| Public Lua API | May break; must be deliberate | Issue → review → PR + docs + tests |
| Runtime bugfix preserving API | Should fix behavior without silent API drift | PR + regression tests |
| Docs only | N/A | PR |

---

## Contribution workflow

1. **Issue** (bugs, features, required for Lua API initiatives).
2. **Fork / branch** from the default branch. Use any clear branch name; the repository does not mandate a unique naming scheme beyond ordinary clarity.
3. **Implement** with tests and docs as required below.
4. **Open a Pull Request** against the default branch.
5. **Address review.** Prefer follow-up commits or a clean history per maintainer preference stated on the PR.

### Useful Issue contents

- **Bug:** observed behavior, expected behavior, minimal Lua snippet, OS/terminal, egotop version or commit.
- **Feature:** user-visible outcome, non-goals, API sketch if relevant.
- **Lua API initiative:** the checklist in [Lua API contribution policy](#lua-api-contribution-policy).

### Useful PR description

- Intent and non-goals.
- Modules touched and why.
- Test commands run.
- Doc paths updated.
- Breaking changes and migration notes (if any).
- Link to the governing Issue for API work.

---

## Engineering standards

- **Respect module ownership.** Put file I/O in config/runtime, grammar in command, geometry in ui, metrics in system.
- **Prefer explicit data flow.** Runtime commits and schema structs beat hidden global state.
- **Errors.** Prefer structured validation (`ConfigError`, diagnostics) over silent defaults for invalid user input.
- **Lifecycle.** Constructors and reload paths should not leak watchers, Lua VMs, or terminal modes; failed reload must keep last-known-good.
- **Avoid duplicate policy.** If opacity is clamped in schema validation, do not invent a second incompatible clamp in the renderer without consolidating.
- **Abstractions only when needed.** Do not add trait hierarchies for single call sites.
- **Diff discipline.** No unrelated reformatting or drive-by renames in the same PR as a behavior change.
- **Rust style.** Idiomatic Rust; run `cargo fmt` before sending the PR.

---

## Testing

Primary commands:

```bash
cargo fmt --check
cargo check
cargo test --all-targets
```

Notable suites under `tests/`:

| Suite | Focus |
|-------|--------|
| `integration_tests.rs` | Broad end-to-end behavior |
| `rendering_regression.rs` | ASCII alignment, theme border inheritance |
| `reload_lifecycle.rs` | Full reload / LKG |
| `auto_reload_watcher.rs` | Debounce, ignore rules, command removal checks |
| `background_simple.rs` | Background color/opacity API |
| `container_registry.rs` | Registry / mosaic |
| `write_roundtrip.rs` | Serializer edge cases |

Module-local `#[cfg(test)]` units live beside the code (for example under `src/lua/api.rs`).

Expectations:

- Behavior changes need regression tests when feasible.
- Rendering bugs should assert buffer properties.
- Reload/watch bugs should use temporary directories and the offline/synthetic watcher injectors where available.
- Public Lua API changes need API-level tests **and** documentation updates.

Do not claim tests passed if they were not run. Do not skip failing tests to greenwash a PR.

---

## Documentation

Documentation is part of the change, not a follow-up hope.

| When you change… | Update… |
|------------------|---------|
| `egotop.*` functions or semantics | `docs/api/README.md` and the relevant page under `docs/api/`, examples under `lua/` if needed |
| Interactive commands | `docs/api/input.md` |
| CLI options & flags | `docs/api/runtime.md`, README CLI section |
| Architecture / ownership | `docs/architecture.md`, `AGENT.md` if repository orientation changes |
| Background fill API | `docs/api/backgrounds.md` and `docs/architecture.md` |

Docs must describe **current** behavior. Remove instructions for deleted commands or APIs (for example, do not document `:write` or background `preset` / `layers` as supported public surface).

---

## License

Contributions are submitted under the same license as the project; see [LICENSE](LICENSE).
