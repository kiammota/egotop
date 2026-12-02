# Guide: Styling & Themes

[← Creating Animations](creating-animations.md) · [Themes API](../lua-api/themes.md) · [Next: Performance →](performance.md)

- **Global Border Defaults**: Set `border = { enabled = true, style = "rounded", color = "#7B5378" }` once in `egotop.config()`. Individual containers inherit it automatically unless they specify their own `border` table.
- **Transparency over Backgrounds**: Set `transparent = true, effects = "allow"` on containers to let procedural background effects render behind telemetry panels (as in `packages/sakura/egotop.lua`).
- **Per-Container Overrides**: Use `egotop.container_styles({ my_panel = { border = { color = "#9CE0F6" } } })` to override styling cleanly without duplicating container definitions.
