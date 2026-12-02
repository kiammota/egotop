use crate::harness::{ControlledProvider, LuaTestEnv};
use egotop::lua::metrics::snapshot_to_lua;
use egotop::ui::canvas::{Canvas, CanvasLayoutConfig, CanvasNode, LayoutDirection, TextNode};
use mlua::Lua;
use ratatui::layout::Rect;

#[test]
fn large_canvas_with_64_nodes_tiles_within_bounds() {
    let mut canvas = Canvas::new_for_container("large_canvas");
    canvas.set_layout(CanvasLayoutConfig {
        direction: LayoutDirection::Vertical,
        gap: 0,
    });
    for i in 0..64 {
        canvas
            .add_node(CanvasNode::Text(TextNode::new(format!("Row {i}"))))
            .unwrap();
    }
    let area = Rect::new(0, 0, 120, 64);
    let allocs = canvas.resolve_layout(area);
    assert_eq!(allocs.len(), 64);
    for a in allocs {
        assert!(a.rect.x + a.rect.width <= area.width);
        assert!(a.rect.y + a.rect.height <= area.height);
    }
}

#[test]
#[ignore = "Heavy stress benchmark: run with `cargo test --test lua_api_suite -- --ignored`"]
fn stress_200_sequential_vm_reloads_and_500_metric_conversions() {
    let code = r##"
        local reg = egotop.container_registry()
        egotop.config({ name = "Stress", fps = 30 })
        for i = 1, 10 do
            reg:register("p" .. i, egotop.container({
                title = "Panel " .. i,
                content = { egotop.text({ content = "Payload " .. i }) },
            }))
        end
        reg:start({ "p1", "p2", "p3", "p4", "p5" })
    "##;
    for _ in 0..200 {
        let bundle = LuaTestEnv::assert_ok(code);
        assert_eq!(bundle.config.ui.containers.len(), 5);
    }

    let lua = Lua::new();
    let snap = ControlledProvider::linux_full().collect_once();
    for _ in 0..500 {
        let tbl = snapshot_to_lua(&lua, &snap).unwrap();
        assert!(tbl.contains_key("cpu").unwrap());
    }
}
