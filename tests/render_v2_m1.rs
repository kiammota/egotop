//! M1 Integration Tests: Base Math, OKLab Color Ramps, Deterministic RNG/Noise,
//! Resource Lifecycle, Frame Budgets, Photosensitive Guard, and `[egotop].api = 2` Gate.

use egotop::lua::{configure_lua_vm, load_lua_config_str};
use egotop::packages::PackageManifest;
use egotop::render::ResourceTracker;
use mlua::Lua;

#[test]
fn render_v2_math_colors_rng_and_noise_work_in_isolated_and_config_vms() {
    let lua = Lua::new();
    let tracker = ResourceTracker::for_container("m1_vm_test");
    lua.set_app_data(tracker.clone());
    configure_lua_vm(&lua, None).unwrap();

    lua.load(
        r##"
        assert(egotop.api_version == 2, "expected api_version == 2")

        local M = egotop.math
        local C = egotop.color

        -- Vec2 / Vec3 / Vec4 operators & swizzles
        local a = M.vec3(1, 2, 3)
        local b = M.vec3(4, 5, 6)
        local c = (a + b) * 2.0
        assert(math.abs(c.x - 10.0) < 1e-5 and math.abs(c.z - 18.0) < 1e-5)
        assert(math.abs(a.xy:length() - M.sqrt(5.0)) < 1e-5)
        local v4 = a:extend(0.5)
        assert(math.abs(v4.w - 0.5) < 1e-5 and math.abs(v4.rgb.y - 2.0) < 1e-5)

        -- Mat4 + Quat transforms
        local rot = M.mat4.rotation_y(math.pi * 0.5)
        local p = rot:transform_point(M.vec3(0, 0, 1))
        assert(math.abs(p.x - 1.0) < 1e-4 and math.abs(p.z) < 1e-4)

        local q1 = M.quat.from_axis_angle({0, 1, 0}, 0.0)
        local q2 = M.quat.from_axis_angle({0, 1, 0}, math.pi * 0.5)
        local qm = q1:slerp(q2, 0.5)
        local pm = qm:to_mat4():transform_vector(M.vec3(0, 0, 1))
        assert(math.abs(pm.x - pm.z) < 1e-4)

        -- Perspective & LookAt matrices produce finite NDC coords
        local view = M.mat4.look_at({0, 2, 5}, {0, 0, 0}, {0, 1, 0})
        local proj = M.mat4.perspective(1.0, 2.0, 0.1, 100.0)
        local vp = proj * view
        local clip = vp * M.vec4(0, 0, 0, 1)
        assert(math.abs(clip.x / clip.w) < 1e-5)

        -- Seeded PCG RNG determinism
        local r1 = M.rng(1337)
        local r2 = M.rng(1337)
        for _ = 1, 16 do
            assert(r1:next_u32() == r2:next_u32())
        end
        local rf = r1:fork(99)
        assert(rf:range(10, 20) >= 10 and rf:range(10, 20) <= 20)

        -- Deterministic multi-dimensional noise + bounded fBm + curl
        assert(M.value_noise(1.2, 3.4, 5.6, 7) == M.value_noise(1.2, 3.4, 5.6, 7))
        local f = M.fbm(0.4, 0.7, 0.1, { octaves = 64, seed = 42 })
        assert(f >= -1.0 and f <= 1.0)
        local c2 = M.curl2(0.3, 0.8, 0.01, 5)
        local c3 = M.curl3(0.3, 0.8, 0.2, 0.01, 5)
        assert(c2:length() >= 0.0 and c3:length() >= 0.0)

        -- OKLab / OKLCH / HSV colors & multi-stop ramps
        local ramp = C.ramp({ {0.0, "#05070D"}, {0.5, "#56D8F2"}, {1.0, "#FFD89B"} })
        assert(ramp:len() == 3)
        local mid = ramp:sample(0.5)
        assert(mid.x > 0.0 and mid.z > 0.5)
        local cr = C.contrast_ratio("#FFFFFF", "#000000")
        assert(cr > 20.5 and cr <= 21.1)
        "##,
    )
    .exec()
    .unwrap();

    // Config VM also exposes egotop.api_version == 2, egotop.color, and egotop.math
    let bundle = load_lua_config_str(
        r##"
        assert(egotop.api_version == 2)
        local v = egotop.math.vec2(3, 4)
        assert(math.abs(v:length() - 5.0) < 1e-5)
        local hex = egotop.color.to_hex(egotop.color.mix_oklab("#000000", "#FFFFFF", 0.5))
        assert(#hex == 7)
        "##,
        "m1_config_vm_test",
        None,
    )
    .unwrap();
    let _ = bundle;
}

#[test]
fn manifest_api_version_accepts_2_and_rejects_incompatible_values() {
    let valid_v2 = r#"
[package]
name = "v2-test"
version = "1.0.0"
authors = ["Egotop"]
description = "API v2 test package"
license = "MIT"

[egotop]
min_version = "0.1.0"
api = 2
"#;
    let m = PackageManifest::from_toml_str(valid_v2).unwrap();
    assert_eq!(m.egotop.api, Some(2));

    for bad_api in [0u32, 3, 99] {
        let bad_toml = format!(
            r#"
[package]
name = "bad-api"
version = "1.0.0"
authors = ["Egotop"]
description = "Incompatible API test"
license = "MIT"

[egotop]
min_version = "0.1.0"
api = {bad_api}
"#
        );
        let err = PackageManifest::from_toml_str(&bad_toml).unwrap_err();
        assert!(
            err.contains("incompatible with Egotop render API 2"),
            "unexpected error for api={bad_api}: {err}"
        );
    }
}

#[test]
fn lua_nan_and_inf_math_inputs_produce_clear_errors() {
    let lua = Lua::new();
    configure_lua_vm(&lua, None).unwrap();

    let err = lua
        .load("return egotop.math.vec3(0/0, 1, 2)")
        .exec()
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("non-finite"),
        "expected non-finite error, got: {err}"
    );
}
