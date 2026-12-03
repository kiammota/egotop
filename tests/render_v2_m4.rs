use egotop::config::ThemeConfig;
use egotop::lua::configure_lua_vm;
use egotop::lua::render_sim::{LuaField, LuaPoints};
use egotop::lua::render_surface::{LuaSurface, begin_frame_budget};
use egotop::lua::{CanvasBuffer, LuaCanvasHandle};
use egotop::render::dump::{canvas_to_rgb8, surface_to_rgb8, write_ppm_rgb};
use egotop::render::{ResourceTracker, WorkBudget};
use egotop::ui::theme::Theme;
use mlua::Lua;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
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
fn field_2d_3d_caps_filtering_reduce_and_points_security() {
    let lua = new_v2_lua("m4_caps");
    lua.load(
        r#"
        local K = egotop.K
        -- Security caps on Field & Points
        local ok_f, err_f = pcall(function()
            return egotop.field({ width = 4096, height = 4096, channels = 4 })
        end)
        assert(not ok_f and tostring(err_f):find("SECURITY"))

        local ok_c = pcall(function()
            return egotop.field({ width = 8, height = 8, channels = 5 })
        end)
        assert(not ok_c)

        local ok_p, err_p = pcall(function()
            return egotop.points({ capacity = 250000 })
        end)
        assert(not ok_p and tostring(err_p):find("SECURITY"))

        -- 3D Field trilinear + mirror addressing + Gaussian splat + deterministic reduce
        local f3 = egotop.field({ width = 16, height = 16, depth = 16, channels = 2, filter = "trilinear", address = "mirror" })
        f3:splat({ 0.5, 0.5, 0.5 }, { 3.0, -5.0 }, 0.25)
        local s = f3:sample(0.5, 0.5, 0.5)
        assert(s.x > 1.5 and s.y < -2.0)
        local sum1 = f3:reduce("sum")
        local sum2 = f3:reduce("sum")
        assert(sum1.x == sum2.x and sum1.y == sum2.y)
        assert(f3:reduce("absmax").y > 4.0)

        -- Kernel sampling a 2D Field into another 2D Field
        local fa = egotop.field({ width = 16, height = 16, channels = 1 })
        local fb = egotop.field({ width = 16, height = 16, channels = 1 })
        fa:splat({ 0.5, 0.5 }, 2.0, 0.2)
        local k_copy = K.compile(function(p)
            return p.field("src"):offset(0, 0).x * 0.5
        end)
        fb:run(k_copy, { src = fa })
        assert(math.abs(fb:reduce("sum").x - fa:reduce("sum").x * 0.5) < 1e-2)
        "#,
    )
    .exec()
    .expect("M4 field/points caps failed");
}

#[test]
fn gallery_scene4_eulerian_fluid_2d_and_scene5_25k_particles() {
    let lua = new_v2_lua("m4_scenes");
    let canvas_buf = Arc::new(Mutex::new(CanvasBuffer::new_named("m4", "scenes", 80, 30)));
    let handle = LuaCanvasHandle::new(
        Arc::clone(&canvas_buf),
        Theme::from_config(&ThemeConfig::default()),
    );
    lua.globals().set("canvas", handle).unwrap();

    lua.load(
        r##"
        local K = egotop.K
        local M = egotop.math

        -- Scene 4: 2D Eulerian Fluid Simulation (128x128)
        local vel_a = egotop.field({ width = 128, height = 128, channels = 2, filter = "bilinear", address = "clamp" })
        local vel_b = egotop.field({ width = 128, height = 128, channels = 2, filter = "bilinear", address = "clamp" })
        local div_f = egotop.field({ width = 128, height = 128, channels = 1, filter = "nearest", address = "clamp" })
        local press_a = egotop.field({ width = 128, height = 128, channels = 1, filter = "bilinear", address = "clamp" })
        local press_b = egotop.field({ width = 128, height = 128, channels = 1, filter = "bilinear", address = "clamp" })
        local dye_a = egotop.field({ width = 128, height = 128, channels = 3, filter = "bilinear", address = "clamp" })
        local dye_b = egotop.field({ width = 128, height = 128, channels = 3, filter = "bilinear", address = "clamp" })

        local u_dt = K.uniform("dt", "float")
        local k_advect_v = K.compile(function(p)
            local v = p.field("vel"):sample(p.uv).xy
            return p.field("vel"):sample(p.uv - v * u_dt).xy * 0.995
        end)
        local k_div = K.compile(function(p)
            local fv = p.field("vel")
            local l = fv:offset(-1, 0).x
            local r = fv:offset(1, 0).x
            local t = fv:offset(0, -1).y
            local b = fv:offset(0, 1).y
            return -0.5 * ((r - l) + (b - t))
        end)
        local k_jacobi = K.compile(function(p)
            local fp = p.field("p")
            local l = fp:offset(-1, 0).x
            local r = fp:offset(1, 0).x
            local t = fp:offset(0, -1).x
            local b = fp:offset(0, 1).x
            local d = p.field("div"):offset(0, 0).x
            return (l + r + t + b + d) * 0.25
        end)
        local k_project = K.compile(function(p)
            local fp = p.field("p")
            local gx = 0.5 * (fp:offset(1, 0).x - fp:offset(-1, 0).x)
            local gy = 0.5 * (fp:offset(0, 1).x - fp:offset(0, -1).x)
            local v = p.field("vel"):offset(0, 0).xy
            return v - K.vec2(gx, gy)
        end)
        local k_advect_dye = K.compile(function(p)
            local v = p.field("vel"):sample(p.uv).xy
            return p.field("dye"):sample(p.uv - v * u_dt).xyz * 0.992
        end)
        local k_fluid_shade = K.compile(function(p)
            local d = p.field("dye"):sample(p.uv).xyz
            local v = p.field("vel"):sample(p.uv).xy
            local glow = K.vec3(0.03, 0.05, 0.12) * v:length() * 2.5
            return K.vec4(d + glow, 1.0)
        end)

        _G.step_fluid = function(step)
            local ang = step * 0.45
            local sx = 0.5 + math.cos(ang) * 0.15
            local sy = 0.5 + math.sin(ang) * 0.15
            vel_a:splat({ sx, sy }, { math.cos(ang + 1.2) * 0.8, math.sin(ang + 1.2) * 0.8 }, 0.08)
            dye_a:splat({ sx, sy }, { 0.95, 0.35 + 0.5 * math.sin(ang), 0.75 }, 0.06)

            vel_b:run(k_advect_v, { vel = vel_a, dt = 0.03 })
            vel_a:swap(vel_b)
            div_f:run(k_div, { vel = vel_a })
            press_a:clear(0.0)
            for _ = 1, 12 do
                press_b:run(k_jacobi, { div = div_f, p = press_a })
                press_a:swap(press_b)
            end
            vel_b:run(k_project, { vel = vel_a, p = press_a })
            vel_a:swap(vel_b)
            dye_b:run(k_advect_dye, { vel = vel_a, dye = dye_a, dt = 0.03 })
            dye_a:swap(dye_b)
        end

        _G.finish_fluid = function()
            local dye_sum = dye_a:reduce("sum")
            assert(dye_sum.x == dye_sum.x and dye_sum.x > 5.0, "fluid dye sum finite and positive")
            local surf_fluid = egotop.surface(160, 80)
            surf_fluid:run(k_fluid_shade, { dye = dye_a, vel = vel_a })
            _G.surf_fluid = surf_fluid
        end

        -- Scene 5: 25,000 streak particles + wind field + SDF collider impacts
        local wind = egotop.field({ width = 32, height = 16, channels = 2, address = "wrap" })
        local k_wind = K.compile(function(p)
            local c = K.curl2(p.uv * 3.0, 0.02, 7)
            return K.vec2(0.18 + c.x * 0.25, 0.05 + c.y * 0.12)
        end)
        wind:fill(k_wind)

        local pts = egotop.points({ capacity = 30000 })
        local splashes = egotop.points({ capacity = 12000 })
        pts:emit({
            count = 25000,
            pos_min = { 0.0, 0.0, 0.2 },
            pos_max = { 1.0, 0.95, 1.0 },
            vel_min = { -0.05, 0.55, 0.0 },
            vel_max = { 0.10, 1.15, 0.0 },
            color = "#5EC8FF",
            color_b = "#C6EEFF",
            size = 1.0,
            size_max = 1.5,
            life = 1.5,
            life_max = 2.5,
            seed = 9001,
        })
        assert(pts:count() == 25000)

        -- Collider along bottom shelf (`y = 0.88`, returns signed distance above surface)
        local k_ground = K.compile(function(p)
            return 0.88 - p.pos.y
        end)

        _G.step_rain = function()
            pts:step(0.03, {
                gravity = { 0.0, 0.8, 0.0 },
                drag = 0.15,
                field = wind,
                field_strength = 1.2,
                bounds = "wrap",
                sdf = k_ground,
                restitution = 0.35,
            })
            splashes:emit_from_impacts(pts, {
                per_impact = 2,
                speed = 0.15,
                spread = 0.9,
                color = "#B0F0FF",
                size = 1.2,
                life = 0.3,
                seed = 77,
            })
            splashes:step(0.03, { gravity = { 0.0, 1.1, 0.0 }, drag = 0.5, bounds = "kill" })
        end

        _G.finish_rain = function()
            assert(pts:impacts_count() > 0 or splashes:count() > 0, "SDF collider must capture surface impacts")
            local surf_rain = egotop.surface({ canvas = canvas, mode = "quadrant" })
            surf_rain:clear("#050814")
            surf_rain:points(pts, { shape = "streak", coord_space = "uv", blend = "add", streak_scale = 0.025, opacity = 0.7 })
            surf_rain:points(splashes, { shape = "disc", coord_space = "uv", blend = "add", size_scale = 1.3 })

            local metrics = surf_rain:present(canvas, { mode = "quadrant", color_mode = "truecolor" })
            assert(metrics.mean_luma > 0.005)
            _G.surf_rain = surf_rain
        end
        "##,
    )
    .exec()
    .expect("M4 Scene 4 & 5 setup failed");

    let step_fluid: mlua::Function = lua.globals().get("step_fluid").unwrap();
    for s in 1..=6u32 {
        begin_frame_budget(&lua);
        step_fluid.call::<()>(s).expect("step_fluid");
    }
    begin_frame_budget(&lua);
    let finish_fluid: mlua::Function = lua.globals().get("finish_fluid").unwrap();
    finish_fluid.call::<()>(()).expect("finish_fluid");

    let step_rain: mlua::Function = lua.globals().get("step_rain").unwrap();
    for _ in 0..3 {
        begin_frame_budget(&lua);
        step_rain.call::<()>(()).expect("step_rain");
    }
    begin_frame_budget(&lua);
    let finish_rain: mlua::Function = lua.globals().get("finish_rain").unwrap();
    finish_rain.call::<()>(()).expect("finish_rain");

    // Dump PPM & PNG previews for Scene 4 & Scene 5 cleanly
    let dump_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-dumps");
    fs::create_dir_all(&dump_dir).unwrap();
    for (name, key) in [
        ("m4_scene4_fluid", "surf_fluid"),
        ("m4_scene5_rain", "surf_rain"),
    ] {
        let surf: LuaSurface = lua.globals().get(key).unwrap();
        let s = surf.0.lock().unwrap();
        let rgb = surface_to_rgb8(&s);
        write_ppm_rgb(
            &dump_dir.join(format!("{name}.ppm")),
            s.width,
            s.height,
            &rgb,
        )
        .unwrap();
        let f = File::create(dump_dir.join(format!("{name}.png"))).unwrap();
        let mut enc = png::Encoder::new(BufWriter::new(f), s.width, s.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
    let _ = canvas_to_rgb8(&canvas_buf.lock().unwrap(), 6, 12);
}

#[test]
#[ignore = "M4 release benchmark"]
fn m4_release_benchmark_fluid_and_50k_points() {
    let lua = new_v2_lua("m4_bench");
    lua.load(
        r##"
        local K = egotop.K
        local vel_a = egotop.field({ width = 128, height = 128, channels = 2 })
        local vel_b = egotop.field({ width = 128, height = 128, channels = 2 })
        local div_f = egotop.field({ width = 128, height = 128, channels = 1 })
        local press_a = egotop.field({ width = 128, height = 128, channels = 1 })
        local press_b = egotop.field({ width = 128, height = 128, channels = 1 })
        local dye_a = egotop.field({ width = 128, height = 128, channels = 3 })
        local dye_b = egotop.field({ width = 128, height = 128, channels = 3 })

        local u_dt = K.uniform("dt", "float")
        _G.k_advect_v = K.compile(function(p)
            local v = p.field("vel"):sample(p.uv).xy
            return p.field("vel"):sample(p.uv - v * u_dt).xy * 0.995
        end)
        _G.k_div = K.compile(function(p)
            local fv = p.field("vel")
            return -0.5 * ((fv:offset(1, 0).x - fv:offset(-1, 0).x) + (fv:offset(0, 1).y - fv:offset(0, -1).y))
        end)
        _G.k_jacobi = K.compile(function(p)
            local fp = p.field("p")
            return (fp:offset(-1, 0).x + fp:offset(1, 0).x + fp:offset(0, -1).x + fp:offset(0, 1).x + p.field("div"):offset(0, 0).x) * 0.25
        end)
        _G.k_project = K.compile(function(p)
            local fp = p.field("p")
            local g = K.vec2(fp:offset(1, 0).x - fp:offset(-1, 0).x, fp:offset(0, 1).x - fp:offset(0, -1).x) * 0.5
            return p.field("vel"):offset(0, 0).xy - g
        end)
        _G.k_advect_dye = K.compile(function(p)
            local v = p.field("vel"):sample(p.uv).xy
            return p.field("dye"):sample(p.uv - v * u_dt).xyz * 0.992
        end)
        _G.k_shade = K.compile(function(p)
            return K.vec4(p.field("dye"):sample(p.uv).xyz, 1.0)
        end)

        vel_a:splat({ 0.5, 0.5 }, { 1.0, 0.5 }, 0.1)
        dye_a:splat({ 0.5, 0.5 }, { 1.0, 0.6, 0.9 }, 0.1)
        _G.vel_a = vel_a; _G.vel_b = vel_b; _G.div_f = div_f; _G.press_a = press_a; _G.press_b = press_b
        _G.dye_a = dye_a; _G.dye_b = dye_b
        _G.surf_fluid = egotop.surface(380, 200)

        local wind = egotop.field({ width = 32, height = 16, channels = 2, address = "wrap" })
        wind:fill(K.compile(function(p) return K.curl2(p.uv * 4.0, 0.02, 1) * 0.2 end))
        _G.wind = wind
        local pts = egotop.points({ capacity = 50000 })
        pts:emit({
            count = 50000,
            pos_min = { 0.0, 0.0, 0.1 }, pos_max = { 1.0, 1.0, 1.0 },
            vel_min = { -0.05, 0.6, 0.0 }, vel_max = { 0.1, 1.2, 0.0 },
            color = "#70D0FF", size = 1.0, life = 10.0, seed = 42,
        })
        _G.pts = pts
        _G.surf_pts = egotop.surface(380, 200)
        "##,
    )
    .exec()
    .unwrap();

    let run_fluid: mlua::Function = lua
        .load(
            r#"
            return function()
                vel_b:run(k_advect_v, { vel = vel_a, dt = 0.016 })
                vel_a:swap(vel_b)
                div_f:run(k_div, { vel = vel_a })
                press_a:clear(0.0)
                for _ = 1, 12 do
                    press_b:run(k_jacobi, { div = div_f, p = press_a })
                    press_a:swap(press_b)
                end
                vel_b:run(k_project, { vel = vel_a, p = press_a })
                vel_a:swap(vel_b)
                dye_b:run(k_advect_dye, { vel = vel_a, dye = dye_a, dt = 0.016 })
                dye_a:swap(dye_b)
                surf_fluid:run(k_shade, { dye = dye_a })
            end
            "#,
        )
        .eval()
        .unwrap();

    let mut fluid_ms = Vec::new();
    for i in 0..8 {
        begin_frame_budget(&lua);
        let t0 = Instant::now();
        run_fluid.call::<()>(()).unwrap();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if i >= 2 {
            fluid_ms.push(ms);
        }
    }
    let f_mean = fluid_ms.iter().sum::<f64>() / (fluid_ms.len() as f64);

    let pts: LuaPoints = lua.globals().get("pts").unwrap();
    let wind: LuaField = lua.globals().get("wind").unwrap();
    let surf_pts: LuaSurface = lua.globals().get("surf_pts").unwrap();
    let wind_snap = wind.0.lock().unwrap().snapshot();
    let mut pts_ms = Vec::new();
    for i in 0..8 {
        let mut budget = WorkBudget::new(100_000_000);
        let t0 = Instant::now();
        pts.0
            .lock()
            .unwrap()
            .step(
                egotop::render::PointsStepOpts {
                    dt: 0.016,
                    gravity: egotop::render::Vec3::new(0.0, 0.5, 0.0),
                    bounds: egotop::render::BoundsMode::Wrap,
                    ..Default::default()
                },
                Some(&wind_snap),
                None,
                Some(&mut budget),
            )
            .unwrap();
        surf_pts
            .0
            .lock()
            .unwrap()
            .clear(egotop::render::Rgba::BLACK);
        pts.0
            .lock()
            .unwrap()
            .render_to_surface(
                &mut surf_pts.0.lock().unwrap(),
                egotop::render::PointsRenderOpts {
                    shape: egotop::render::PointShape::Streak,
                    coord_space: egotop::render::PointCoordSpace::Uv,
                    blend: egotop::render::BlendMode::Add,
                    ..Default::default()
                },
                Some(&mut budget),
            )
            .unwrap();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if i >= 2 {
            pts_ms.push(ms);
        }
    }
    let p_mean = pts_ms.iter().sum::<f64>() / (pts_ms.len() as f64);
    println!(
        "M4 Release Bench | Fluid 128x128 (12 Jacobi + shade 380x200): mean={f_mean:.3}ms ({:.1} fps) | 50k Points step+streak 380x200: mean={p_mean:.3}ms ({:.1} fps)",
        1000.0 / f_mean,
        1000.0 / p_mean
    );
}
