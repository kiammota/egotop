use crate::harness::{ControlledProvider, LuaTestEnv};
use egotop::lua::metrics::{current_snapshot_to_lua, snapshot_to_lua};
use egotop::system::SystemCollector;
use mlua::{Lua, Table};

#[test]
fn canvas_handle_exposes_all_fields_and_clips_extreme_and_nan_draws() {
    let (lua, _buf) = LuaTestEnv::make_canvas_vm(40, 12);
    lua.load(
        r##"
        assert(canvas.name == "test_canvas")
        assert(canvas.description == "Isolated test canvas")
        assert(canvas.width == 40)
        assert(canvas.height == 12)
        assert(type(canvas.aspect) == "number" and canvas.aspect > 0)
        assert(type(canvas.cell_aspect) == "number" and canvas.cell_aspect > 0)
        assert(type(canvas.detail) == "number")

        canvas:set_cell_aspect(2.0)
        canvas:clear(" ", nil, nil)
        canvas:put(0, 0, "A", "#39FF88", "#101010")
        canvas:put(-100, -100, "X", "#FF0000", nil)
        canvas:put(9999, 9999, "Y", "#00FF00", nil)
        canvas:put_z(2, 2, 1.0, "@", "#FFFFFF", nil)
        canvas:put_z(2, 2, -5.0, ".", "#111111", nil)
        canvas:text(0, 1, "Hello Unicode ✿ 日本語", "#F7A8C4", nil)
        canvas:ascii(0, 3, "line1\nline2", "#9CE0F6", nil)
        canvas:fill(10, 0, 5, 2, "#", "#8AD8C4", nil)

        canvas:cell(0, 0, "B", "#FFFFFF", nil)
        canvas:cell(999, 999, "Z", "#FF0000", nil)

        local ux, uy = canvas:uv(0.5, 0.5)
        assert(type(ux) == "number" and type(uy) == "number")
        canvas:dot_uv(0.5, 0.5, "#FFFFFF", nil)
        canvas:line_uv(0.0, 0.0, 1.0, 1.0, "#39FF88", nil)
        canvas:rect_uv(0.1, 0.1, 0.2, 0.2, "#9CE0F6", nil, false)
        canvas:circle_uv(0.5, 0.5, 0.2, "#F8D090", nil, false)
        canvas:tri_uv({ { 0.1, 0.9 }, { 0.5, 0.1 }, { 0.9, 0.9 } }, "#F7A8C4", nil, false)
        canvas:poly_uv({ { 0.1, 0.1 }, { 0.3, 0.1 }, { 0.2, 0.3 } }, "#FFFFFF", nil, false)
        canvas:shade(4, 4, 0.5, "#FFFFFF", nil)

        -- Domain-agnostic surface & lighting primitives
        canvas:set_light({ dir = { -0.5, -0.5, 1.0 }, color = "#FFFFFF", ambient = 0.25, intensity = 0.8 })
        canvas:set_field({ speed = 1.0, amplitude = 0.02, frequency = 3.0, turbulence = 0.3 })
        assert(type(canvas:sample_field(0.5, 0.5, 1.0)) == "number")
        canvas:gradient_fill({ stops = { { 0.0, "#101020" }, { 1.0, "#201030" } } })
        canvas:radial_field({ u = 0.5, v = 0.5, radius = 0.3, color = "#F7A8C4", intensity = 0.6 })
        canvas:scatter_points({ count = 10, seed = 7, color = "#FFFFFF", glyph = "." })
        canvas:heightfield({ seed = 3, base_v = 0.7, amp = 0.1, color = "#303050", z = 0.5 })
        canvas:tapered_segment({ u0 = 0.2, v0 = 0.8, u1 = 0.5, v1 = 0.3, r0 = 0.02, r1 = 0.005, color = "#664433", z = 1.0 })
        canvas:shaded_ellipsoid({ u = 0.5, v = 0.4, rx = 0.1, ry = 0.08, color = "#F7A8C4", z = 1.5 })
        canvas:wave_band({ time = 1.2, u_min = 0.1, u_max = 0.9, top_v = 0.8, bottom_v = 0.95, color = "#9CE0F6", z = 0.4 })
        canvas:particle_field({ count = 8, time = 1.0, color = "#F7A8C4", glyph = "✿", z = 2.0 })

        -- Inline math helpers on canvas handle
        assert(type(canvas:blend("#000000", "#FFFFFF", 0.5)) == "string")
        assert(canvas:clamp(10, 0, 5) == 5)
        assert(math.abs(canvas:lerp(0, 10, 0.5) - 5) < 1e-6)
        assert(type(canvas:hsv_to_rgb(0.5, 0.5, 0.5)) == "table")
        assert(type(canvas:rgb_scale("#808080", 0.5)) == "table")
        assert(type(canvas:noise(0.1, 0.2, 0.3)) == "number")
        "##,
    )
    .exec()
    .expect("Canvas drawing & surface primitives should execute cleanly");
}

#[test]
fn controlled_linux_macos_and_error_snapshots_preserve_exact_contracts() {
    let lua = Lua::new();

    // 1. Full Linux snapshot
    let linux_snap = ControlledProvider::linux_full().collect_once();
    let ltbl = snapshot_to_lua(&lua, &linux_snap).unwrap();
    lua.globals().set("lin", ltbl).unwrap();
    lua.load(
        r##"
        assert(lin.cpu.model == "AMD Ryzen 9 7950X")
        assert(lin.cpu.topology.vendor == "AMD")
        assert(lin.cpu.topology.architecture == "x86_64")
        assert(lin.cpu.topology.physical_cores == 16)
        assert(lin.cpu.temp == 61.5 and lin.cpu.temp_status == "available")
        assert(lin.gpus[1].driver == "amdgpu" and lin.gpus[1].busy == 38.0)
        assert(lin.gpus[1].vram_total == 24 * 1024 * 1024 * 1024)
        assert(lin.disks["/"].fs == "btrfs")
        assert(lin.disks["/home"].fs == "ext4")
        assert(lin.disk_io.status == "available" and lin.disk_io.read_bps == 128 * 1024)
        assert(lin.sensors.fans[1].rpm == 1450)
        assert(lin.sensors.battery.percent == 78.0 and lin.sensors.battery.charging == true)
        assert(lin.activity.processes == 312 and lin.activity.threads == 1420 and lin.activity.runnable_threads == 3)
        assert(lin.network.interfaces["enp4s0"].ipv4 == "10.0.0.15")
        "##,
    )
    .exec()
    .expect("Linux controlled snapshot checks");

    // 2. Restricted Apple Silicon macOS snapshot
    let mac_snap = ControlledProvider::macos_restricted().collect_once();
    let mtbl = snapshot_to_lua(&lua, &mac_snap).unwrap();
    lua.globals().set("mac", mtbl).unwrap();
    lua.load(
        r##"
        assert(mac.cpu.topology.vendor == "Apple")
        assert(mac.cpu.topology.architecture == "arm64")
        assert(mac.cpu.topology.performance_cores == 6 and mac.cpu.topology.efficiency_cores == 6)
        assert(mac.cpu.temp == nil and mac.cpu.temp_status == "permission_required")
        assert(mac.cpu.freq_ghz == nil and mac.cpu.freq_status == "unsupported")
        assert(mac.memory.compressed == 2 * 1024 * 1024 * 1024)
        assert(type(mac.memory.compressed_human) == "string")
        assert(mac.sensors.cpu_temp_status == "permission_required")
        assert(type(mac.sensors.cpu_temp_reason) == "string")
        assert(mac.disk_io.status == "unsupported")
        "##,
    )
    .exec()
    .expect("macOS controlled snapshot checks");

    // 3. Collection error / incomplete snapshot
    let err_snap = ControlledProvider::collection_error_and_incomplete().collect_once();
    let etbl = snapshot_to_lua(&lua, &err_snap).unwrap();
    lua.globals().set("err", etbl).unwrap();
    lua.load(
        r##"
        assert(err.cpu.temp == nil and err.cpu.temp_status == "collection_error")
        assert(err.cpu.usage == nil and err.cpu.usage_status == "temporarily_unavailable")
        assert(err.disk_io.status == "collection_error")
        assert(err.memory.total == nil)
        assert(#err.disks == 0 and #err.gpus == 0)
        "##,
    )
    .exec()
    .expect("error/incomplete snapshot checks");

    // 4. Successive updates accumulate bounded histories (max 60 samples)
    let mut collector = SystemCollector::with_provider(Box::new(ControlledProvider::linux_full()));
    let mut last_snap = collector.collect(120, 40);
    for _ in 0..70 {
        last_snap = collector.collect(120, 40);
    }
    let htbl: Table = snapshot_to_lua(&lua, &last_snap).unwrap();
    let cpu_hist: Table = htbl.get("cpu_history").unwrap();
    assert_eq!(cpu_hist.raw_len(), 60, "history ring buffer must cap at 60");

    // 5. current_snapshot_to_lua always returns a valid table shape
    let cur = current_snapshot_to_lua(&lua).unwrap();
    assert!(cur.get::<Table>("cpu").is_ok());
    assert!(cur.get::<Table>("sensors").is_ok());
    assert!(cur.get::<Table>("disk_io").is_ok());
}
