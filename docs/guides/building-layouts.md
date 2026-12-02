# Guide: Building Layouts

[← Documentation Hub](../README.md) · [Containers & Mosaic API](../lua-api/containers.md) · [Next: Working with Metrics →](working-with-metrics.md)

Egotop supports three complementary layout levels:

1. **Flat Layouts (`egotop.layout`)**: Best for quick single-container or simple vertical stacks.
2. **Recursive Mosaic Trees (`egotop.container_registry` + `egotop.mosaic`)**: Best for multi-pane dashboards (like `packages/sakura/egotop.lua`) with docked `region = "top"` / `"bottom"` bars plus arbitrarily split `horizontal`/`vertical` body panes.
3. **Intra-Container Canvas Tiling (`container.layout` + `node.layout`)**: Tiles multiple `egotop.text()` and `egotop.animation()` nodes inside a single container using `direction`, `gap`, `weight`, `min_size`, and `max_size`.

## Responsive Panels Across Terminal Sizes

When writing custom Lua panels (see `packages/sakura/panels/live_telemetry.lua` and `packages/sakura/panels/system_info.lua`), follow a 4-stage responsive strategy:
1. Redistribute into 2 columns or paired metric rows when height is tight and width allows.
2. Reflow to 1 column when narrow.
3. Truncate strings safely to `canvas.width` and compact bar widths.
4. Activate viewport scrolling via `ctx.set_scroll_max(max_scroll)` + `ctx.scroll` only when content still overflows `canvas.height`.
