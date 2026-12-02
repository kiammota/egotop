use crate::harness::LuaTestEnv;
use egotop::ui::canvas::{Canvas, CanvasNode, TextNode};

#[test]
fn nested_containers_and_children_property_are_strictly_forbidden() {
    LuaTestEnv::assert_err_contains(
        r##"
        egotop.container({
            id = "parent",
            children = {
                egotop.container({ id = "child" }),
            },
        })
        "##,
        "container",
    );

    LuaTestEnv::assert_err_contains(
        r##"
        local inner = egotop.container({ id = "inner" })
        egotop.container({
            id = "outer",
            content = { inner },
        })
        "##,
        "container",
    );
}

#[test]
fn canvas_ownership_invariants_reject_unowned_canvas_and_isolate_nodes() {
    let mut unowned = Canvas::new_for_container("");
    assert!(
        unowned
            .add_node(CanvasNode::Text(TextNode::new("Orphan")))
            .is_err(),
        "unowned Canvas must reject node insertion"
    );

    let mut owned_a = Canvas::new_for_container("panel_a");
    let mut owned_b = Canvas::new_for_container("panel_b");
    owned_a
        .add_node(CanvasNode::Text(TextNode::new("A1")))
        .unwrap();
    owned_b
        .add_node(CanvasNode::Text(TextNode::new("B1")))
        .unwrap();

    assert_eq!(owned_a.owner_id(), "panel_a");
    assert_eq!(owned_b.owner_id(), "panel_b");
    assert_eq!(owned_a.len(), 1);
    assert_eq!(owned_b.len(), 1);

    // Clearing owned_a never affects owned_b
    owned_a.clear_nodes();
    assert!(owned_a.is_empty());
    assert_eq!(owned_b.len(), 1);
}

#[test]
fn creating_and_destroying_thousands_of_nodes_preserves_invariants() {
    let mut canvas = Canvas::new_for_container("churn_panel");
    for round in 0..20 {
        for i in 0..100 {
            canvas
                .add_node(CanvasNode::Text(TextNode::new(format!("r{round}-n{i}"))))
                .unwrap();
        }
        assert_eq!(canvas.len(), 100);
        canvas.clear_nodes();
        assert!(canvas.is_empty());
    }
}

#[test]
fn duplicate_node_reference_in_lua_produces_independent_rust_clones_per_canvas() {
    let bundle = LuaTestEnv::assert_ok(
        r##"
        local shared = egotop.text({ content = "Shared text" })
        local reg = egotop.container_registry()
        reg:register("p1", egotop.container({ content = { shared, shared } }))
        reg:start({ "p1" })
        "##,
    );
    let p1 = bundle
        .config
        .ui
        .containers
        .iter()
        .find(|c| c.name == "p1")
        .expect("p1");
    assert_eq!(p1.canvas.len(), 2);
    assert_eq!(p1.canvas.owner_id(), "p1");
}
