# Egotop Global Border Configuration — Test Report

## Automated test coverage added

The following Rust tests were added or updated. They are present in the patch but could not be executed in this environment because the Rust toolchain is unavailable.

| Area | Coverage |
|---|---|
| Global inheritance | Enabled global border is inherited when a container omits its local table. |
| Disabled default | Missing global configuration retains the disabled Rust default; an explicitly disabled global border is inherited. |
| Theme fallback | An omitted style remains unset for the active theme to supply its preset/glyphs. |
| Local precedence | A local style replaces the global style without mutating the global configuration. |
| Explicit disable | `border = { enabled = false }` disables one container while the global border is enabled. |
| Isolation | Multiple containers can use different styles, disable independently, or inherit without affecting the global table or siblings. |
| Invalid configuration | Invalid global/local styles and colors, plus invalid `container_styles.border_style`, are rejected. |
| Reload lifecycle | Reload changes the global default, changes a local override, removes a previous explicit-disable override, and verifies the new effective borders. |
| Interactive commands | Global style changes preserve local overrides and do not modify the independent background border; newly added containers inherit the global default. |

## Execution results

| Check | Result | Details |
|---|---|---|
| `cargo test --all-targets` | **Not executed** | Attempted, but the shell returned `cargo: command not found` (exit code 127). |
| Rust formatting (`rustfmt`) | **Not executed** | `rustfmt` is not installed in the environment. |
| Lua syntax/runtime checks | **Not executed** | `lua`, `luajit`, and `luac` are not installed. |
| `git diff --check` | **Passed** | No whitespace errors were reported. |
| Border ownership static audit | **Passed** | No direct `container.border.enabled/style/color/title` accesses or non-optional `ContainerConfig.border: ContainerBorderConfig` declarations remain in Rust source/tests. Global `Config::border` and independent `background.border` accesses are intentional. |
| `git apply --check` on clean snapshot | **Passed** | The generated standalone patch applies cleanly against an untouched copy of the extracted baseline. |

The automated Rust test suite must still be run in an environment with the project's Rust toolchain before treating runtime behavior as fully verified. No claim is made that the unexecuted Rust tests passed.
