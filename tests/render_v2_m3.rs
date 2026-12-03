use egotop::config::ThemeConfig;
use egotop::lua::configure_lua_vm;
use egotop::lua::render_surface::{LuaSurface, begin_frame_budget};
use egotop::lua::{CanvasBuffer, LuaCanvasHandle};
use egotop::render::ResourceTracker;
use egotop::render::dump::surface_to_rgb8;
use egotop::ui::theme::Theme;
use mlua::Lua;
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn new_v2_lua(owner: &str) -> Lua {
    let lua = Lua::new();
    lua.set_app_data(ResourceTracker::for_container(owner));
    configure_lua_vm(&lua, None).expect("configure_lua_vm");
    begin_frame_budget(&lua);
    lua
}

#[test]
fn compiled_kernel_runs_sdf_noise_loops_aux_channels_and_sampling() {
    let lua = new_v2_lua("m3_kernel");
    let canvas_buf = Arc::new(Mutex::new(CanvasBuffer::new_named("m3", "test", 40, 20)));
    let handle = LuaCanvasHandle::new(
        Arc::clone(&canvas_buf),
        Theme::from_config(&ThemeConfig::default()),
    );
    lua.globals().set("canvas", handle).unwrap();

    lua.load(
        r#"
        local K = egotop.K
        local M = egotop.math

        local u_time = K.uniform("time", "float")
        local k_scene = K.compile(function(p)
            -- Dead temporary node + constant folding checks
            local _dead = K.sin(p.uv.x * 100.0) * 99.0
            local cfold = K.sin(0.0) + 1.0 + 2.0

            local c = p.uv - M.vec2(0.5, 0.5)
            local rot = K.sdf2.rotate(c, u_time * 0.5)
            local d_box = K.sdf2.rounded_box(rot, M.vec2(0.18, 0.14), 0.04)
            local d_orb = K.sdf2.circle(c - M.vec2(0.12, 0.0), 0.12)
            local d = K.sdf2.smin(d_box, d_orb, 0.08)

            -- Bounded loop (3 iterations)
            local acc = K.loop(3, K.float(0.0), function(a, i)
                return a + K.fbm(K.vec3(p.uv * (2.0 + i), u_time * 0.1), 2, 2.0, 0.5, i) * 0.15
            end)

            local mask = 1.0 - K.smoothstep(-0.02, 0.02, d)
            local bg = K.mix(M.vec3(0.02, 0.04, 0.10), M.vec3(0.12, 0.20, 0.42), p.uv.y)
            local fg = K.vec3(0.35 + acc, 0.78, 0.96) * cfold * 0.3333
            local col = K.vec4(K.mix(bg, fg, mask), 1.0)
            local nrm = K.vec3(K.clamp(c.x * 2.0, -1.0, 1.0), K.clamp(c.y * 2.0, -1.0, 1.0), 1.0):normalize()
            return {
                color = col,
                depth = K.abs(d),
                normal = nrm,
                emissive = fg * mask,
            }
        end)

        -- Dead node stripped: instruction count stays compact
        assert(k_scene:instruction_count() < 120, "unexpected bloat: " .. k_scene:instruction_count())

        local s1 = egotop.surface({ w = 80, h = 40, channels = { "depth", "normal", "emissive" } })
        s1:run(k_scene, { time = 1.25 })

        local s2 = egotop.surface({ w = 80, h = 40, channels = { "depth", "normal", "emissive" } })
        s2:run(k_scene, { time = 1.25 })

        -- Second pass sampling first surface
        local k_post = K.compile(function(p)
            local base = p.surface:sample(p.uv)
            local right = p.surface:offset(1.0, 0.0)
            local rim = (base.rgb - right.rgb):length() * 2.0
            return K.vec4(base.rgb + K.vec3(rim, rim * 0.5, 0.0), 1.0)
        end)
        local out = egotop.surface(80, 40)
        out:run(k_post, { source = s1 })

        local pm = out:present(canvas, { mode = "quadrant", color_mode = "truecolor" })
        assert(pm.bytes_cold > 0 and pm.mean_luma > 0.0)

        -- Expose surfaces back to Rust for determinism comparison
        _G.s1 = s1
        _G.s2 = s2
        "#,
    )
    .exec()
    .expect("M3 kernel execution failed");

    let s1: LuaSurface = lua.globals().get("s1").unwrap();
    let s2: LuaSurface = lua.globals().get("s2").unwrap();
    let b1 = surface_to_rgb8(&s1.0.lock().unwrap());
    let b2 = surface_to_rgb8(&s2.0.lock().unwrap());
    assert_eq!(
        b1, b2,
        "Kernel execution across rayon threads must be bit-deterministic"
    );
}

#[test]
fn kernel_compiler_enforces_strict_types_and_security_bounds() {
    let lua = new_v2_lua("m3_errors");

    lua.load(
        r#"
        local K = egotop.kernel

        -- Type mismatch: Vec2 + Vec3
        local ok_ty, err_ty = pcall(function()
            return K.compile(function(p)
                local bad = p.uv + p.pos
                return K.vec4(bad.x, 0, 0, 1)
            end)
        end)
        assert(not ok_ty)
        assert(tostring(err_ty):find("Vec2") and tostring(err_ty):find("Vec3"))

        -- Swizzle out of range: .z on Vec2
        local ok_sw, err_sw = pcall(function()
            return K.compile(function(p)
                return K.vec4(p.uv.z, 0, 0, 1)
            end)
        end)
        assert(not ok_sw)
        assert(tostring(err_sw):find("Vec2"))

        -- Loop count > MAX_LOOP_ITERS (128) rejected
        local ok_rep, err_rep = pcall(function()
            return K.compile(function(p)
                local v = K.loop(200, K.float(0.0), function(a, i) return a + i end)
                return K.vec4(v, 0, 0, 1)
            end)
        end)
        assert(not ok_rep)
        assert(tostring(err_rep):find("SECURITY"))

        -- Missing or wrong uniform type rejected clearly
        local ku = K.compile(function(p)
            local speed = p.uniform("speed", "vec2")
            return K.vec4(p.uv + speed, 0, 1)
        end)
        local s = egotop.surface(16, 16)
        local ok_u1, err_u1 = pcall(function() s:run(ku, {}) end)
        assert(not ok_u1)
        assert(tostring(err_u1):find("speed"))

        local ok_u2, err_u2 = pcall(function() s:run(ku, { speed = 1.0 }) end)
        assert(not ok_u2)
        assert(tostring(err_u2):find("Vec2") and tostring(err_u2):find("Scalar"))

        -- Signed domain repetition with negative centered coordinates (Euclidean mod)
        local k_rep = K.compile(function(p)
            local q = K.sdf2.op_repeat(p.uv - 0.5, 0.25)
            local d = K.sdf2.circle(q, 0.05)
            local m = 1.0 - K.smoothstep(-0.005, 0.005, d)
            return K.vec4(m, m, m, 1.0)
        end)
        local srep = egotop.surface(64, 64)
        srep:run(k_rep)
        -- Symmetric mirror across (0,0) center: top-left quadrant equals bottom-right quadrant!
        local c0 = srep:get_pixel(16, 16)
        local c1 = srep:get_pixel(48, 48)
        assert(math.abs(c0.x - c1.x) < 0.05)
        "#,
    )
    .exec()
    .expect("M3 error checks failed");
}

#[test]
#[ignore = "M3 kernel throughput benchmark"]
fn m3_kernel_throughput_vs_m0_p2_baseline() {
    let lua = new_v2_lua("m3_bench");
    lua.load(
        r#"
        local K = egotop.K
        local M = egotop.math
        local t_u = K.uniform("t", "float")
        _G.k_m0 = K.compile(function(p)
            local d = K.length(p.uv - M.vec2(0.35, 0.30))
            local glow = K.exp(-d * 6.0)
            local wave = 0.5 + 0.5 * K.sin(p.uv.x * 12.0 + t_u) * K.sin(p.uv.y * 9.0 - t_u * 0.7)
            local r = 0.04 * (1.0 - p.uv.y) + 0.85 * p.uv.y + glow * 1.0 + wave * 0.08
            local g = 0.03 * (1.0 - p.uv.y) + 0.35 * p.uv.y + glow * 0.7 + wave * 0.05
            local b = 0.12 * (1.0 - p.uv.y) + 0.40 * p.uv.y + glow * 0.4 + wave * 0.10
            return K.vec4(r, g, b, 1.0)
        end)
        _G.surf = egotop.surface(380, 200)
        "#,
    )
    .exec()
    .unwrap();

    let surf: LuaSurface = lua.globals().get("surf").unwrap();
    let kernel: egotop::lua::render_kernel::LuaKernel = lua.globals().get("k_m0").unwrap();
    let mut times = Vec::new();
    for i in 0..10 {
        begin_frame_budget(&lua);
        let uniforms = vec![egotop::render::UniformVal::Scalar(1.5 + i as f32 * 0.01)];
        let t0 = Instant::now();
        kernel
            .0
            .run_on_surface(&mut surf.0.lock().unwrap(), &uniforms, &[], None, None)
            .unwrap();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if i >= 2 {
            times.push(ms);
        }
    }
    let mean = times.iter().sum::<f64>() / (times.len() as f64);
    println!("M3 Kernel VM 380x200 (190x50 Braille): mean={mean:.3}ms (vs M0 P1 Lua/px 25.43ms)");
}
