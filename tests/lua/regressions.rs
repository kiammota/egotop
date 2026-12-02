use crate::harness::LuaTestEnv;

#[test]
fn regression_valid_and_edge_case_fixtures_load_cleanly() {
    for path in [
        "tests/fixtures/valid/minimal_dashboard.lua",
        "tests/fixtures/valid/full_mosaic_dashboard.lua",
        "tests/fixtures/edge_cases/extreme_numbers.lua",
        "tests/fixtures/edge_cases/unicode_and_empty.lua",
    ] {
        let bundle = LuaTestEnv::load_file(path)
            .unwrap_or_else(|e| panic!("Fixture '{path}' failed to load: {e}"));
        assert!(bundle.config.background.opacity.is_finite());
    }
}

#[test]
fn regression_background_rejects_legacy_base_key_and_accepts_effect() {
    LuaTestEnv::assert_err_contains(
        r##"egotop.background({ base = { type = "particles" } })"##,
        "egotop.background()",
    );
    let ok = LuaTestEnv::assert_ok(
        r##"
        egotop.background({
            color = "#141226",
            opacity = 1.0,
            effect = { name = "matrix", fps = 24, speed = 1.0, density = 0.8 },
        })
        "##,
    );
    assert_eq!(ok.effect_specs.len(), 1);
}

#[test]
fn regression_empty_snapshot_contains_sensors_disk_io_and_cpu_topology_tables() {
    let lua = mlua::Lua::new();
    egotop::lua::metrics::register_sys_globals(&lua).unwrap();
    lua.load(
        r##"
        local s = egotop.sys()
        assert(type(s.cpu.topology) == "table", "cpu.topology must exist before first sample")
        assert(type(s.cpu.per_core) == "table", "cpu.per_core must exist before first sample")
        assert(type(s.sensors) == "table", "sensors must exist before first sample")
        assert(type(s.sensors.thermals) == "table")
        assert(type(s.sensors.fans) == "table")
        assert(type(s.disk_io) == "table", "disk_io must exist before first sample")
        assert(type(s.disk_io.status) == "string")
        "##,
    )
    .exec()
    .expect("empty snapshot schema regression");
}
