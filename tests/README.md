# Egotop Test Suite & Lua API Coverage

Egotop's Lua API test suite follows a Neovim-inspired philosophy: every public Lua function, constructor, property, ownership invariant, VM sandbox limit, native Render Core v2 budget, and metric contract is tested under valid, boundary, invalid, and randomized fuzz inputs.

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
│   ├── canvas_and_metrics.rs        # Canvas fields/methods & controlled Linux/macOS/error snapshots
│   ├── fuzz_and_properties.rs       # Deterministic seeded property-based & fuzz tests
│   ├── regressions.rs               # Permanent regression tests for past bugs
│   └── stress_stability.rs          # Large-canvas tiling & #[ignore] heavy stress benchmarks
├── render_v2_m1.rs                  # M1: egotop.math, OKLab color/ramps, Pcg32/noise, RenderCaps & WorkBudget
├── render_v2_m2.rs                  # M2: Surface, 2D AA rasterizer, Cells layer, Encoders, PPM/PNG/ANSI dump
├── render_v2_m3.rs                  # M3: Kernel SSA compiler, type checking, loops, SDFs, rayon determinism
├── render_v2_m4.rs                  # M4: 2D/3D Field PDEs, SoA Points (50k+), fluid & streak prototypes
├── render_v2_m5.rs                  # M5: CPU 3D Mesh/Scene3D (MSAA, PCF shadows, reflection), raymarch & volume_march
├── render_v2_m6.rs                  # M6: Post-process (bloom, tone_map, LUT, Sobel/DoG), backdrop >= 4.5:1 contrast, auto-quality, photosensitive guard
├── render_v2_bench.rs               # #[ignore] headless --release performance & byte-budget benchmarks
├── invalid-configs/                 # Intentionally broken Lua configs (8 categories)
├── fixtures/                        # Valid & edge-case Lua configuration fixtures
├── input_decoupling.rs              # Decoupled immediate input & scroll bounds tests
├── interaction_system.rs            # Focus, ABNT2 text/key/paste, regions, line_editor, fuzzy, per-container page stack, sandbox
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
| **Render Core v2 suites (M1–M6)** | `cargo test --test render_v2_m1 --test render_v2_m2 --test render_v2_m3 --test render_v2_m4 --test render_v2_m5 --test render_v2_m6` |
| **Render Core v2 headless benchmarks** | `cargo test --release --test render_v2_bench -- --ignored --nocapture` |
| **Lua API suite only** | `cargo test --test lua_api_suite` |
| **Single module** (e.g., negative tests) | `cargo test --test lua_api_suite invalid_inputs` |
| **Fuzz & property-based tests** | `cargo test --test lua_api_suite fuzz_and_properties` |
| **Regression tests** | `cargo test --test lua_api_suite regressions` |
| **Heavy stress benchmarks** | `cargo test --test lua_api_suite -- --ignored` |
| **Platform & telemetry panels** | `cargo test --test platform_compatibility` |
| **Formatting & lint** | `cargo fmt --check && cargo clippy --all-targets` |

## Adding New Tests

1. **New Lua API function**: add positive tests in `tests/lua/api_functions.rs` (or `tests/render_v2_m*.rs`), negative/type/NaN/hostile-cap tests in `tests/lua/invalid_inputs.rs`, and update the coverage matrix below.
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
| `egotop.container(options)` (incl. `backdrop`) | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `ownership_lifecycle`, `render_v2_m6`) |
| `egotop.text(options)` & `LuaCanvasNode` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `ownership_lifecycle`) |
| `egotop.animation(options)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `fixtures`) |
| `egotop.telemetry(fields)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`, `platform_compatibility`) |
| `egotop.canvas(script)` | Yes | Yes | Yes | Covered (`api_functions`, `invalid_inputs`) |
| `egotop.distro_logo()` | Yes | — | Yes | Covered (`api_functions`) |
| `egotop.options(options)` | Yes | — | Yes | Covered (`api_functions`) |
| `egotop.container_styles(styles)` | Yes | — | Yes | Covered (`api_functions`, `render_v2_m6`) |
| `egotop.sys()` / `egotop.metrics()` | Yes | Yes | Yes | Covered (`api_functions`, `canvas_and_metrics`, `regressions`) |
| `egotop.processes(options)` & `LuaProcessView` | Yes | Yes | Yes | Covered (`process_monitoring`) |
| `egotop.line_editor`, `egotop.fuzzy`, `canvas:region`, `M.on_event`, per-container page stack | Yes | Yes | Yes | Covered (`interaction_system`, `package_security`) |
| `egotop.api_version`, `egotop.math` (Vec/Mat/Quat/RNG/Noise), `egotop.color` (OKLab/OKLCH/Ramp) | Yes | Yes | Yes | Covered (`render_v2_m1`, `canvas_and_metrics`) |
| `egotop.surface`, `egotop.cells`, `egotop.glyph`, `egotop.encoder`, `Surface` Post-Process | Yes | Yes | Yes | Covered (`render_v2_m2`, `render_v2_m6`) |
| `egotop.kernel` / `egotop.K` (SSA compiler, loops, SDF2/3, raymarch, volume_march) | Yes | Yes | Yes | Covered (`render_v2_m3`, `render_v2_m5`) |
| `egotop.field`, `egotop.points` (SoA particles, wind, SDF collisions) | Yes | Yes | Yes | Covered (`render_v2_m4`) |
| `egotop.mesh`, `egotop.scene3d` (MSAA, PCF shadows, planar reflections, fog) | Yes | Yes | Yes | Covered (`render_v2_m5`) |
| `egotop.quality`, `egotop.reduce_motion`, `PhotosensitiveGuard`, `WorkBudget` | Yes | Yes | Yes | Covered (`render_v2_m1`, `render_v2_m6`) |
| `Canvas` UserData (`cells`, `metrics`, core cell methods) | Yes | Yes | Yes | Covered (`canvas_and_metrics`, `render_v2_m2`, `fuzz_and_properties`) |
| VM Sandbox (hooks, memory limit, `os`/`io`, isolation) | Yes | Yes | Yes | Covered (`runtime_isolation`, `package_security`) |
