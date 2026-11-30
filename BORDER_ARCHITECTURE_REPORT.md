# Egotop Global Border Configuration — Architecture Report

## Summary

Container borders are now configured through one application-wide default with optional, isolated per-container replacements. The Lua API, Rust configuration model, layout pipeline, renderer, interactive commands, examples, and regression tests have been updated to use that ownership model.

## Previous architecture

`ContainerConfig` owned a complete `ContainerBorderConfig` value. The layout pass modified container borders using the theme preset, while the widget renderer separately merged `container_styles` border fields. Global border commands then iterated over containers and rewrote their local border values, which made the global setting behave like a bulk mutation instead of a true shared default. Newly created containers also received a local titled-border value, preventing them from inheriting a later global change.

## New architecture

- `Config::border` owns the global default. Its Rust default is disabled, preserving the behavior of configurations that do not opt into borders. In Lua, supplying a `border` table defaults `enabled` to `true`; an omitted `style` leaves the active theme as the style/glyph fallback.
- `ContainerConfig::border` is now `Option<ContainerBorderConfig>`. `None` means inherit the global default. `Some(...)` means the container supplied a complete replacement table. A local table defaults to enabled, and `enabled = false` is an explicit local disable.
- A local table replaces the global table rather than partially merging it. The per-container `container_styles` border fields are applied afterward as runtime style overlays.
- `resolve_container_border` in `src/ui/container.rs` is the single precedence implementation. `compute_dashboard_layout` invokes it once per container before calculating geometry. The renderer consumes the resolved border and does not reimplement inheritance or precedence.
- Theme `border_type` remains the fallback when the resolved table has no explicit style. Leaving the style unset also preserves theme-defined border glyph customization.
- The background canvas keeps its independent `background.border` configuration and is not affected by the container default.
- The global border command updates `Config::border` and the active theme without rewriting local overrides. Targeted commands remain local style overlays. Newly created containers no longer pin a local border.
- Lua parsing now distinguishes an omitted border from a supplied table and reports malformed border tables, unknown styles, and invalid border colors rather than silently dropping them.
- Reload builds a fresh configuration from the current Lua source. Removed local overrides therefore return to `None` and inherit the latest global default; the new reload regression test covers changing both levels and removing a previous explicit disable.

## Precedence

1. Start with `Config::border`.
2. Replace it with the container's complete `border` table when that table is present.
3. Apply matching `container_styles.border_style` and `container_styles.border_color` overrides.
4. When no explicit style remains, use the active theme's `border_type` fallback and its configured glyph set.

An explicit `enabled = false` in the selected border table disables that container. The special `none` style and a theme fallback of `none` also suppress the border. Omitting a local table does not disable anything; it selects inheritance.

## Modified files

- `src/config/schema.rs` — global border field, default, and color validation.
- `src/lua/api.rs` — global/local Lua parsing, presence semantics, and stricter border validation.
- `src/ui/container.rs` — optional local override model and shared resolver.
- `src/ui/layout.rs` — one-time per-container border resolution before geometry.
- `src/ui/widgets.rs` — renderer consumes resolved border without duplicate precedence logic.
- `src/ui/components.rs` — optional-border-aware component sizing.
- `src/runtime/pipeline.rs` — validation for global and optional local border colors.
- `src/app.rs` — global and targeted border commands; new containers inherit by default; command regression coverage.
- `lua/egotop.lua` — builtin global default and removal of redundant local declarations except intentional opt-outs.
- `docs/LUA_API.md`, `docs/borders.md`, `docs/themes.md` — ownership, precedence, examples, and independent background behavior.
- `CONTRIBUTING.md` — updated source responsibility map.
- `tests/global_border_configuration.rs` — inheritance, explicit disable, independent overrides, style fallback, and invalid configuration coverage.
- `tests/reload_lifecycle.rs` — reload change/removal coverage.
- `tests/container_registry.rs`, `tests/integration_tests.rs`, `tests/rendering_regression.rs`, `tests/title_casing.rs` — adapt existing fixtures/assertions to optional local borders and global defaults.

## Repository baseline note

The uploaded archive did not contain usable Git object history. The work was committed against a local Git snapshot of the extracted source tree so that the patch has a clean, reproducible baseline. This is not a continuation of the repository's original commit history.
