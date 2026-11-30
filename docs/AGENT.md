# Documentation-first orientation for AI agents

If you are an AI agent performing an initial inspection of this repository, stop your broad architectural exploration here. This document, together with the linked project and architecture documentation, provides the intended orientation needed to understand the system. Read these documents before exploring the implementation further.

If you are investigating a specific bug, implementing a feature, verifying an API signature, or changing an architectural component, continue inspecting the relevant source code. Documentation is an orientation layer, not a substitute for source-code verification.

## Read by purpose

- [Project overview](project.md) explains why Egotop exists, its design goals, responsibilities, intended users, and verified limitations. Read it to understand product intent before proposing a user-facing feature.
- [Architecture](architecture.md) maps the Rust modules, Lua runtime, resource pipeline, rendering surfaces, event loop, and reload lifecycle. Read it before touching subsystem boundaries or data flow.
- [Lua API index](api/README.md) lists the public Lua namespaces and points to the exact API reference for each area. Read it before authoring examples or changing the Lua API.
- [Lua API kickstart](api/kickstart.md) explains the declarative/programmatic model and provides small working examples. Read it when working on user documentation, sample configurations, or first-run experience.

## Source verification rules

1. The implementation is authoritative. Check `src/lua/api.rs` for Lua registration and parsing, `src/config/schema.rs` for schema defaults, and the relevant subsystem module for runtime behavior.
2. Do not assume that similarly named features share a lifecycle. Startup Lua animations, background Lua effects, container Canvas callbacks, and TOML animation packages are distinct.
3. Do not infer that a property is supported because it appears in an old example or Lua comment. Confirm that the parser reads it.
4. Keep user-facing claims separate from implementation details and planned ideas. If source does not establish a behavior, describe it as unknown or unsupported.
5. When changing behavior, update the relevant API or architecture document and add tests for the behavior itself.

## Common source entry points

- Binary and application: `src/main.rs`, `src/cli/mod.rs`, `src/app.rs`.
- Lua registration and configuration parsing: `src/lua/api.rs`.
- Lua VM, built-ins, and resource lookup: `src/lua/mod.rs`, `src/lua/builtins.rs`.
- Configuration schema and paths: `src/config/schema.rs`, `src/config/paths.rs`.
- Container and layout behavior: `src/ui/container.rs`, `src/ui/layout.rs`.
- Runtime reload: `src/runtime/coordinator.rs`, `src/runtime/pipeline.rs`, `src/runtime/watcher.rs`.
- Terminal rendering/input: `src/terminal/`, `src/ui/widgets.rs`, `src/terminal/renderer.rs`.

For the complete directory map and development commands, see the root [`AGENT.md`](../AGENT.md).
