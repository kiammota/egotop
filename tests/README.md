# Egotop Test Suite & Lua API Coverage

Egotop's Lua API test suite follows a Neovim-inspired philosophy: every public Lua function, constructor, property, ownership invariant, VM sandbox limit, and metric contract is tested under valid, boundary, invalid, and randomized fuzz inputs.

## Directory Layout

```text
tests/
├── README.md                        # This guide & API coverage matrix
├── lua_api_suite.rs                 # Main Lua API test crate entry point
├── lua/
│   ├── harness.rs                   # Reusable LuaTestEnv & ControlledProvider harness
│   ├── api_functions.rs             # Positive contract & default tests for all egotop.* APIs
│   ├── invalid_inputs.rs            # Negative tests: unknown keys, bad types, NaN/Inf, invalid fixtures
│   ├── ownership_lifecycle.rs       # Container -> Canvas -> Node invariants & churn
│   ├── runtime_isolation.rs         # VM sandbox, syntax classification, infinite loops, recursion, OOM, isolation
│   ├── canvas_and_metrics.rs        # Canvas 7 fields + 33 methods & controlled Linux/macOS/error snapshots
│   ├── fuzz_and_properties.rs       # Deterministic seeded property-based & fuzz tests
│   ├── regressions.rs               # Permanent regression tests for past bugs
│   └── stress_stability.rs          # Large-canvas tiling & #[ignore] heavy stress benchmarks
├── invalid-configs/                 # Intentionally broken Lua configs (8 categories)
├── fixtures/                        # Valid & edge-case Lua configuration fixtures
├── input_decoupling.rs              # Decoupled immediate input & scroll bounds tests
├── interaction_system.rs            # Focus, ABNT2 text/key/paste, regions, line_editor, fuzzy, per-container page stack (push/pop/replace, 120->0->120 scroll, Esc, reload, Sakura 2-level PPID), sandbox
├── process_monitoring.rs            # Non-blocking Rust process monitor + egotop.processes() Lua API tests
├── platform_compatibility.rs        # Cross-platform Linux/macOS provider & official panel render tests
├── node_canvas_architecture.rs      # Native node-based Canvas tiling & rendering tests
├── package_management.rs            # Package install, publish, switch & rollback tests
├── package_security.rs              # Static auditor, ZIP sandbox, hash.egotop integrity & VM security tests
├── remote_packages.rs               # Remote Git/HTTP install, discovery, selector, origin & 3-way update tests
├── fork_protection.rs               # Local edit protection, forked-<hash> creation, publish block & rollback tests
└── cli_interface.rs                 # Unix flat CLI, target resolution, TTY/color/EPIPE & doc-lint tests
```

## Running Tests

| Goal | Command |
| :--- | :--- |
| **Full test suite** | `cargo test --all-targets` |
| **Lua API suite only** | `cargo test --test lua_api_suite` |
| **Single module** (e.g., negative tests) | `cargo test --test lua_api_suite invalid_inputs` |
| **Fuzz & property-based tests** | `cargo test --test lua_api_suite fuzz_and_properties` |
| **Regression tests** | `cargo test --test lua_api_suite regressions` |
| **Heavy stress benchmarks** | `cargo test --test lua_api_suite -- --ignored` |
| **Platform & telemetry panels** | `cargo test --test platform_compatibility` |
| **Formatting & lint** | `cargo fmt --check && cargo clippy --all-targets` |

## Adding New Tests

1. **New Lua API function**: add positive tests in `tests/lua/api_functions.rs`, negative/type/NaN tests in `tests/lua/invalid_inputs.rs`, and update the coverage matrix below.
2. **New invalid config fixture**: add a `.lua` file under `tests/invalid-configs/` and register its path in `all_invalid_config_fixtures_are_rejected_cleanly`.
3. **Bug fix**: add a permanent regression test in `tests/lua/regressions.rs` before or alongside the fix.

## Public Lua API Coverage Matrix

| API Element | Positive | Negative | Integration | Status |
| :--- | :---: | :---: | :---: | :--- |
| `egotop.config(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `fixtures`) |
| `egotop.intro(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs` incl. NaN/neg) |
| `egotop.wait(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`) |
| `egotop.theme(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`) |
| `egotop.background(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `regressions`) |
| `egotop.header(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `fixtures`) |
| `egotop.footer(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`) |
| `egotop.layout(options)` | Yes | Yes | Yes | Covered (`invalid_inputs`, `fixtures`) |
| `egotop.container_registry()` (`register`/`layout`/`start`) | Yes | Yes | Yes | Covered (`api_functions`, `ownership_lifecycle`, `fuzz`) |
| `egotop.mosaic(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `fuzz`) |
| `egotop.container(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `ownership_lifecycle`) |
| `egotop.text(options)` & `LuaCanvasNode` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `ownership_lifecycle`) |
| `egotop.animation(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `fixtures`) |
| `egotop.telemetry(fields)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `platform_compatibility`) |
| `egotop.canvas(script)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`) |
| `egotop.distro_logo()` | Yes | — | Yes | Covered (`api_functions`) |
| `egotop.options(options)` | Yes | — | Yes | Covered (`api_functions`) |
| `egotop.container_styles(styles)` | Yes | — | Yes | Covered (`api_functions`) |
| `egotop.sys()` / `egotop.metrics()` | Yes | Yes | Yes | Covered (`api_functions`, `canvas_and_metrics`, `regressions`) |
| `egotop.processes(options)` & `LuaProcessView` | Yes | Yes | Yes | Covered (`process_monitoring`) |
| `egotop.line_editor`, `egotop.fuzzy`, `canvas:region`, `M.on_event`, per-container page stack (`M.pages`, `ctx.push`/`pop`/`replace`) | Yes | Yes | Yes | Covered (`interaction_system`, `package_security`) |
| `egotop.math.*` (11 helpers) | Yes | — | Yes | Covered (`api_functions`, `canvas_and_metrics`) |
| `Canvas` UserData (7 fields + 33 methods) | Yes | Yes | Yes | Covered (`canvas_and_metrics`, `fuzz_and_properties`) |
| VM Sandbox (hooks, memory limit, `os`/`io`, isolation) | Yes | Yes | Yes | Covered (`runtime_isolation`, `package_security`) |
