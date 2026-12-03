use egotop::config::ThemeConfig;
use egotop::lua::configure_lua_vm;
use egotop::lua::render_surface::{LuaSurface, begin_frame_budget};
use egotop::lua::{CanvasBuffer, LuaCanvasHandle};
use egotop::render::ResourceTracker;
use egotop::render::dump::{canvas_to_rgb8, surface_to_rgb8, write_ppm_rgb};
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

fn surface_luma_and_depth(lua: &Lua, key: &str) -> (f32, f32, f32) {
    let surf: LuaSurface = lua.globals().get(key).unwrap();
    let s = surf.0.lock().unwrap();
    let n = s.rgba.len().max(1) as f32;
    let mut sum = 0.0f32;
    let mut peak = 0.0f32;
    for c in &s.rgba {
        let l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        sum += l;
        peak = peak.max(l);
    }
    let min_d = s
        .depth
        .as_ref()
        .map(|d| d.iter().copied().fold(f32::INFINITY, f32::min))
        .unwrap_or(1.0);
    (sum / n, peak, min_d)
}

fn dump_surface_png_ppm(name: &str, lua: &Lua, key: &str) -> Vec<u8> {
    let dump_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-dumps");
    fs::create_dir_all(&dump_dir).unwrap();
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
    rgb
}

#[test]
fn m5_security_caps_and_mesh_builders() {
    let lua = new_v2_lua("m5_caps");
    lua.load(
        r##"
        local M = egotop.math
        local K = egotop.K

        -- Security: excessive mesh vertices/triangles rejected
        local ok_s, err_s = pcall(function()
            return egotop.mesh.sphere(1.0, 500, 500)
        end)
        assert(not ok_s and tostring(err_s):find("SECURITY"))

        -- Security: excessive lights (> 16) rejected
        local sc = egotop.scene3d()
        for i = 1, 16 do
            sc:light({ kind = "point", pos = { i, 2, 0 }, intensity = 0.2 })
        end
        local ok_l, err_l = pcall(function()
            sc:light({ kind = "point", pos = { 0, 5, 0 }, intensity = 1.0 })
        end)
        assert(not ok_l and tostring(err_l):find("SECURITY"))

        -- Security: nested K.raymarch inside SDF subkernel rejected
        local ok_n, err_n = pcall(function()
            return K.compile(function(p)
                local ro = K.vec3(0, 0, 3)
                local rd = K.vec3(p.uv.x - 0.5, p.uv.y - 0.5, -1):normalize()
                return K.raymarch({
                    ro = ro,
                    rd = rd,
                    sdf = function(pos)
                        local inner = K.raymarch({
                            ro = pos,
                            rd = K.vec3(0, 0, -1),
                            sdf = function(q) return K.sdf3.sphere(q, 1.0) end
                        })
                        return inner.dist
                    end
                }).dist
            end)
        end)
        assert(not ok_n and tostring(err_n):find("SECURITY"))

        -- Security / validation: negative / out-of-range mesh index rejected
        local ok_idx = pcall(function()
            return egotop.mesh.new({
                vertices = { { pos = {0,0,0} }, { pos = {1,0,0} }, { pos = {0,1,0} } },
                indices = { 0, 1, 99 }
            })
        end)
        assert(not ok_idx)

        -- Mesh constructors + transform + merge + clone + instancing + ortho + fog
        local raw = egotop.mesh.new({
            vertices = {
                { pos = { -1, 0, 0 }, color = "#FF6060" },
                { pos = {  1, 0, 0 }, color = "#60FF60" },
                { pos = {  0, 1.5, 0 }, color = "#6080FF" },
            },
            indices = { 0, 1, 2 },
            compute_normals = true,
        })
        assert(raw:vertex_count() == 3 and raw:triangle_count() == 1 and raw:memory_bytes() > 0)

        local b = egotop.mesh.box(1.0, 0.5, 1.0)
        local c = egotop.mesh.cylinder(0.25, 0.8, 12, true)
        local k_cone = egotop.mesh.cone(0.35, 0.7, 12, true)
        local tor = egotop.mesh.torus(0.6, 0.18, 14, 10)
        local rev = egotop.mesh.revolve({ { 0.1, -0.4 }, { 0.4, 0.0 }, { 0.15, 0.4 } }, 12)
        local ext = egotop.mesh.extrude({ { -0.5, -0.2 }, { 0.5, -0.2 }, { 0.3, 0.3 }, { -0.3, 0.3 } }, 0.5)
        b:merge(c, M.mat4.translation(0, 0.5, 0), "#FFE080")
        b:merge(k_cone, { transform = M.mat4.translation(0, -0.4, 0) })
        b:merge(tor, M.mat4.rotation_x(1.57))
        b:merge(rev, M.mat4.translation(1.2, 0, 0))
        b:merge(ext, M.mat4.translation(-1.2, 0, 0))
        b:transform(M.mat4.scale(0.8))
        b:compute_normals()
        local b2 = b:clone()
        assert(b2:triangle_count() == b:triangle_count())

        local sc2 = egotop.scene3d({ msaa = 4, shadow_size = 128 })
        sc2:set_camera({ eye = { 0, 1.5, 5 }, target = { 0, 0, 0 }, ortho_half_height = 2.5 })
        sc2:set_ambient("#243050", "#101218")
        sc2:light({ kind = "spot", pos = { 2, 4, 3 }, dir = { -0.4, -0.8, -0.5 }, color = "#FFD8A0", intensity = 1.6, inner_angle = 15, outer_angle = 35 })
        sc2:fog({ color = "#0B101C", start = 2.0, end_dist = 14.0, exp = false })
        sc2:draw(b2, {
            instances = {
                M.mat4.translation(-1.0, 0, 0),
                { model = M.mat4.translation(1.0, 0, 0), color = "#80E0FF" }
            }
        })
        local s = egotop.surface(120, 60)
        sc2:render(s)
        _G.s_caps = s
        "##,
    )
    .exec()
    .expect("M5 security caps & mesh builders failed");
    let (mean_l, peak_l, _) = surface_luma_and_depth(&lua, "s_caps");
    assert!(
        mean_l > 0.005 && peak_l > 0.05,
        "unexpected mean={mean_l} peak={peak_l}"
    );
}

#[test]
fn gallery_scenes_2_3_and_6_render_deterministically_and_pass_checks() {
    let lua = new_v2_lua("m5_gallery");
    let canvas_buf = Arc::new(Mutex::new(CanvasBuffer::new_named("m5", "gallery", 90, 28)));
    let handle = LuaCanvasHandle::new(
        Arc::clone(&canvas_buf),
        Theme::from_config(&ThemeConfig::default()),
    );
    lua.globals().set("canvas", handle).unwrap();

    lua.load(
        r##"
        local M = egotop.math
        local K = egotop.K
        local C = egotop.color

        -- =====================================================================
        -- Gallery Scene 2: Rotating lit cube + wireframe kernel + 4x MSAA
        -- =====================================================================
        local cube = egotop.mesh.box(1.5, 1.5, 1.5)
        local floor2 = egotop.mesh.plane(8.0, 8.0, 2, 2)
        local wire_k = K.compile(function(p)
            local u = p.uv.x
            local v = p.uv.y
            local edge = K.min(K.min(u, 1.0 - u), K.min(v, 1.0 - v))
            local wire = 1.0 - K.smoothstep(0.03, 0.09, edge)
            local ndl = K.max(K.dot(p.normal, K.vec3(0.45, 0.80, 0.40):normalize()), 0.0)
            local base = K.mix(K.vec3(0.08, 0.14, 0.26), K.vec3(0.24, 0.56, 0.92), ndl * 0.85 + 0.15)
            local glow = K.vec3(0.45, 0.95, 1.0)
            return K.vec4(K.mix(base, glow, wire * 0.85), 1.0)
        end)
        local sc2 = egotop.scene3d({ msaa = 4, shadow_size = 256, clear_color = "#060812" })
        sc2:set_camera({ eye = { 2.6, 2.0, 3.2 }, target = { 0, 0.25, 0 }, fov = 45 })
        sc2:set_ambient("#1E2844", "#090B12")
        sc2:light({ kind = "directional", dir = { 0.5, 0.9, 0.4 }, color = "#FFF0DC", intensity = 1.8, cast_shadow = true })
        sc2:draw(floor2, { model = M.mat4.translation(0, -1.0, 0), albedo = "#182032", roughness = 0.7 })
        sc2:draw(cube, {
            model = M.mat4.translation(0, 0.35, 0) * M.mat4.rotation_y(0.65) * M.mat4.rotation_x(0.35),
            kernel = wire_k,
            uniforms = {}
        })
        local surf2 = egotop.surface(180, 100, { channels = { "depth", "normal" } })
        sc2:render(surf2)
        _G.surf2 = surf2
        _G.sc2 = sc2

        local enc2 = egotop.encoder({ mode = "sextant", dither = "bayer" })
        surf2:present(canvas, { encoder = enc2 })

        -- =====================================================================
        -- Gallery Scene 3: Turntable silhouette car + shadow + planar reflection
        -- =====================================================================
        local chassis = egotop.mesh.extrude({
            { -1.65, -0.22 },
            {  1.65, -0.22 },
            {  1.72,  0.14 },
            {  0.95,  0.26 },
            {  0.40,  0.66 },
            { -0.78,  0.66 },
            { -1.45,  0.26 },
            { -1.70,  0.10 },
        }, 1.18)
        -- Cabin glass accent block + spoiler
        local spoiler = egotop.mesh.box(0.28, 0.06, 1.24)
        chassis:merge(spoiler, M.mat4.translation(-1.42, 0.44, 0), "#D83048")
        -- 4 wheels (torus tires + cylinder hubs rotated to face Z axis)
        local tire = egotop.mesh.torus(0.29, 0.11, 20, 10)
        tire:transform(M.mat4.rotation_x(math.pi * 0.5))
        local hub = egotop.mesh.cylinder(0.19, 0.22, 16, true)
        hub:transform(M.mat4.rotation_x(math.pi * 0.5))
        local wheel = tire:clone()
        wheel:merge(hub, M.mat4.identity(), "#A8B4C6")

        local wheel_offsets = {
            { -1.02, -0.22,  0.71 },
            {  1.06, -0.22,  0.71 },
            { -1.02, -0.22, -0.71 },
            {  1.06, -0.22, -0.71 },
        }
        local floor3 = egotop.mesh.plane(10.0, 10.0, 4, 4)

        local angle = 0.72
        local car_tr = M.mat4.translation(0, 0.62, 0) * M.mat4.rotation_y(angle)
        local sc3 = egotop.scene3d({ msaa = 4, shadow_size = 256, clear_color = "#05070E" })
        sc3:set_camera({ eye = { 3.2, 1.55, 3.6 }, target = { 0, 0.45, 0 }, fov = 42 })
        sc3:set_ambient("#1B243B", "#07090F")
        sc3:light({ kind = "directional", dir = { 0.45, 1.0, 0.35 }, color = "#FFF2DE", intensity = 2.0, cast_shadow = true })
        sc3:light({ kind = "point", pos = { -2.4, 1.8, -1.8 }, color = "#FF406E", intensity = 3.2, range = 9.0 })
        sc3:reflection_plane({ point = { 0, 0, 0 }, normal = { 0, 1, 0 }, reflectivity = 0.42 })
        sc3:fog({ color = "#070A14", start = 4.5, end_dist = 15.0 })

        sc3:draw(floor3, { albedo = "#1B2336", roughness = 0.35 })
        sc3:draw(chassis, { model = car_tr, albedo = "#E8384F", roughness = 0.24, metallic = 0.65, specular = 1.2 })
        local wheel_insts = {}
        for _, o in ipairs(wheel_offsets) do
            table.insert(wheel_insts, { model = car_tr * M.mat4.translation(o[1], o[2], o[3]), color = "#242A36" })
        end
        sc3:draw(wheel, { roughness = 0.45, metallic = 0.3, instances = wheel_insts })

        local surf3 = egotop.surface(180, 100, { channels = { "depth", "normal" } })
        sc3:render(surf3)
        _G.surf3 = surf3

        -- =====================================================================
        -- Gallery Scene 6: 3D Volumetric Cloud Field + Raymarched SDF Metaballs
        -- =====================================================================
        local cloud3d = egotop.field({ width = 32, height = 16, depth = 32, channels = 4, filter = "trilinear", address = "clamp" })
        cloud3d:fill(K.compile(function(p)
            local q = p.pos * 2.0 - 1.0
            local r = K.length(q * K.vec3(0.95, 1.35, 0.95))
            local n = K.fbm(p.pos * 3.5, 3, 2.0, 0.5, 7)
            local d = K.max((1.0 - r) * 0.9 + (n - 0.42) * 1.15, 0.0)
            local em = K.max(0.0, 1.0 - p.uv.y * 1.6) * d * 0.25
            return K.vec4(d, em * 1.1, em * 0.65, em * 0.35)
        end))

        local u_time = K.uniform("time", "float")
        local sc6_kernel = K.compile(function(p)
            local uv = p.pixel_aspect
            local ro = K.vec3(0.0, 0.25, 3.35)
            local rd = K.vec3(uv.x, -uv.y, -1.15):normalize()
            local ldir = K.vec3(0.55, 0.85, 0.45):normalize()

            local rm = K.raymarch({
                ro = ro,
                rd = rd,
                steps = 44,
                max_dist = 14.0,
                light_dir = ldir,
                sdf = function(pos)
                    local b = K.sin(u_time * 1.4) * 0.35
                    local s1 = K.sdf3.sphere(pos - K.vec3(-0.48 + b, -0.05, 0.0), 0.52)
                    local s2 = K.sdf3.sphere(pos - K.vec3(0.52 - b, 0.18, 0.15), 0.44)
                    local t1 = K.sdf3.torus(pos - K.vec3(0.0, -0.25, -0.1), 0.58, 0.14)
                    return K.sdf3.smin(K.sdf3.smin(s1, s2, 0.32), t1, 0.28)
                end
            })

            local vol = K.volume_march({
                ro = ro,
                rd = rd,
                field = "cloud",
                steps = 24,
                light_steps = 3,
                absorption = 1.8,
                scatter = 1.1,
                phase_g = 0.52,
                density_scale = 2.2,
                light_dir = ldir,
                bounds_min = { -1.8, -0.8, -1.4 },
                bounds_max = {  1.8,  1.2,  1.4 },
                light_color = { 1.0, 0.92, 0.78 },
                ambient_color = { 0.16, 0.24, 0.42 },
            })

            -- Sky backdrop
            local sky = K.mix(K.vec3(0.04, 0.07, 0.15), K.vec3(0.18, 0.28, 0.48), K.clamp(p.uv.y * 1.1, 0.0, 1.0))
            local diff = K.max(K.dot(rm.normal, ldir), 0.0)
            local fres = K.pow(1.0 - K.max(K.dot(rm.normal, -rd), 0.0), 3.0)
            local surf_col = K.vec3(0.24, 0.65, 0.96) * (0.18 + 0.82 * diff * rm.shadow) * rm.ao
                           + K.vec3(0.95, 0.65, 0.35) * fres * 0.45
            local bg_and_sdf = K.mix(sky, surf_col, rm.hit)
            -- Front/back blend cloud volume over SDF/sky
            local final_rgb = bg_and_sdf * (1.0 - vol.w * 0.85) + vol.xyz
            return K.vec4(final_rgb, 1.0)
        end)

        local surf6 = egotop.surface(180, 100)
        _G.surf6 = surf6
        _G.sc6_kernel = sc6_kernel
        _G.cloud3d = cloud3d
        "##,
    )
    .exec()
    .expect("M5 gallery scenes 2 & 3 failed");

    begin_frame_budget(&lua);
    lua.load(
        r#"
        _G.surf6:run(_G.sc6_kernel, { time = 0.8, cloud = _G.cloud3d })
        "#,
    )
    .exec()
    .expect("M5 gallery scene 6 pass A failed");

    begin_frame_budget(&lua);
    lua.load(
        r#"
        local surf6_repeat = egotop.surface(180, 100)
        surf6_repeat:run(_G.sc6_kernel, { time = 0.8, cloud = _G.cloud3d })
        _G.surf6_repeat = surf6_repeat
        "#,
    )
    .exec()
    .expect("M5 gallery scene 6 pass B failed");

    let (m2, p2, d2) = surface_luma_and_depth(&lua, "surf2");
    assert!(
        d2 < 1.0 && m2 > 0.01 && p2 > 0.1,
        "Scene 2 stats invalid: mean={m2} peak={p2} min_depth={d2}"
    );
    let (m3, p3, d3) = surface_luma_and_depth(&lua, "surf3");
    assert!(
        d3 < 1.0 && m3 > 0.01 && p3 > 0.15,
        "Scene 3 stats invalid: mean={m3} peak={p3} min_depth={d3}"
    );
    let (m6, p6, _) = surface_luma_and_depth(&lua, "surf6");
    assert!(
        m6 > 0.02 && p6 > 0.15,
        "Scene 6 stats invalid: mean={m6} peak={p6}"
    );

    let rgb2_a = dump_surface_png_ppm("m5_scene2_cube", &lua, "surf2");
    begin_frame_budget(&lua);
    // Re-render Scene 2 into fresh surface to confirm bit-exact determinism
    lua.load(
        r#"
        _G.surf2_b = egotop.surface(180, 100, { channels = { "depth", "normal" } })
        _G.sc2:render(_G.surf2_b)
        "#,
    )
    .exec()
    .unwrap();
    let surf2_b: egotop::lua::render_surface::LuaSurface = lua.globals().get("surf2_b").unwrap();
    let rgb2_b = surface_to_rgb8(&surf2_b.0.lock().unwrap());
    assert_eq!(rgb2_a, rgb2_b, "Scene 2 must be strictly deterministic");

    let rgb3 = dump_surface_png_ppm("m5_scene3_car", &lua, "surf3");
    assert!(!rgb3.is_empty());

    let rgb6_a = dump_surface_png_ppm("m5_scene6_volume", &lua, "surf6");
    let surf6_b: egotop::lua::render_surface::LuaSurface =
        lua.globals().get("surf6_repeat").unwrap();
    let rgb6_b = surface_to_rgb8(&surf6_b.0.lock().unwrap());
    assert_eq!(rgb6_a, rgb6_b, "Scene 6 must be strictly deterministic");

    let _ = canvas_to_rgb8(&canvas_buf.lock().unwrap(), 6, 12);
}

#[test]
#[ignore = "M5 release benchmark"]
fn m5_release_benchmark_3d_and_volumetrics() {
    let lua = new_v2_lua("m5_bench");
    lua.load(
        r##"
        local M = egotop.math
        local K = egotop.K

        -- Scene 2 setup: 380x100 sextant (~190x50 cells) MSAA cube
        local cube = egotop.mesh.box(1.5, 1.5, 1.5)
        local floor2 = egotop.mesh.plane(8.0, 8.0, 1, 1)
        local wire_k = K.compile(function(p)
            local u = p.uv.x; local v = p.uv.y
            local edge = K.min(K.min(u, 1.0 - u), K.min(v, 1.0 - v))
            local wire = 1.0 - K.smoothstep(0.04, 0.08, edge)
            local ndl = K.max(K.dot(p.normal, K.vec3(0.45, 0.80, 0.40):normalize()), 0.0)
            return K.vec4(K.mix(K.vec3(0.1, 0.2, 0.4) * (0.2 + ndl), K.vec3(0.4, 0.9, 1.0), wire), 1.0)
        end)
        local sc2 = egotop.scene3d({ msaa = 4, shadow_size = 256, clear_color = "#060812" })
        sc2:set_camera({ eye = { 2.6, 2.0, 3.2 }, target = { 0, 0.25, 0 } })
        sc2:light({ kind = "directional", dir = { 0.5, 0.9, 0.4 }, color = "#FFF0DC", intensity = 1.8, cast_shadow = true })
        _G.sc2 = sc2; _G.cube = cube; _G.floor2 = floor2; _G.wire_k = wire_k
        _G.surf2 = egotop.surface(380, 100)

        -- Scene 3 setup: car + wheels + planar reflection floor at 380x100
        local chassis = egotop.mesh.extrude({
            { -1.65, -0.22 }, { 1.65, -0.22 }, { 1.72, 0.14 }, { 0.95, 0.26 },
            { 0.40, 0.66 }, { -0.78, 0.66 }, { -1.45, 0.26 }, { -1.70, 0.10 },
        }, 1.32)
        local wheel = egotop.mesh.torus(0.29, 0.11, 16, 8)
        wheel:transform(M.mat4.rotation_x(math.pi * 0.5))
        local floor3 = egotop.mesh.plane(8.0, 8.0, 2, 2)
        local sc3 = egotop.scene3d({ msaa = 4, shadow_size = 256, clear_color = "#05070E" })
        sc3:set_camera({ eye = { 3.2, 1.55, 3.6 }, target = { 0, 0.45, 0 } })
        sc3:light({ kind = "directional", dir = { 0.45, 1.0, 0.35 }, color = "#FFF2DE", intensity = 1.9, cast_shadow = true })
        sc3:light({ kind = "point", pos = { -2.4, 1.8, -1.8 }, color = "#FF406E", intensity = 3.2, range = 9.0 })
        sc3:reflection_plane({ point = { 0, 0, 0 }, normal = { 0, 1, 0 }, reflectivity = 0.42 })
        _G.sc3 = sc3; _G.chassis = chassis; _G.wheel = wheel; _G.floor3 = floor3
        _G.surf3 = egotop.surface(380, 100)

        -- Scene 6 setup: medium quality (~240x80) volumetric clouds + raymarched metaballs
        local cloud = egotop.field({ width = 32, height = 16, depth = 32, channels = 4, filter = "trilinear" })
        cloud:fill(K.compile(function(p)
            local q = p.pos * 2.0 - 1.0
            local d = K.max(1.0 - K.length(q) + (K.fbm(p.pos * 3.0, 2, 2.0, 0.5, 3) - 0.5), 0.0)
            return K.vec4(d, 0.1 * d, 0.08 * d, 0.05 * d)
        end))
        local u_t = K.uniform("t", "float")
        local k6 = K.compile(function(p)
            local uv = p.pixel_aspect
            local ro = K.vec3(0, 0.2, 3.3)
            local rd = K.vec3(uv.x, -uv.y, -1.15):normalize()
            local ld = K.vec3(0.5, 0.85, 0.4):normalize()
            local rm = K.raymarch({
                ro = ro, rd = rd, steps = 32, light_dir = ld,
                sdf = function(pos)
                    local b = K.sin(u_t) * 0.35
                    return K.sdf3.smin(
                        K.sdf3.sphere(pos - K.vec3(-0.45 + b, 0, 0), 0.5),
                        K.sdf3.sphere(pos - K.vec3(0.45 - b, 0.15, 0), 0.42),
                        0.3
                    )
                end
            })
            local vol = K.volume_march({
                ro = ro, rd = rd, field = "cloud", steps = 16, light_steps = 2,
                bounds_min = { -1.6, -0.8, -1.2 }, bounds_max = { 1.6, 1.0, 1.2 },
            })
            local diff = K.max(K.dot(rm.normal, ld), 0.0)
            local col = K.mix(K.vec3(0.05, 0.08, 0.16), K.vec3(0.3, 0.7, 1.0) * (0.2 + 0.8 * diff), rm.hit)
            return K.vec4(col * (1.0 - vol.w) + vol.xyz, 1.0)
        end)
        _G.cloud = cloud; _G.k6 = k6; _G.surf6 = egotop.surface(240, 80)
        "##,
    )
    .exec()
    .unwrap();

    let step2: mlua::Function = lua
        .load(
            r#"
            return function(a)
                sc2:clear_draws()
                sc2:draw(floor2, { model = egotop.math.mat4.translation(0, -1, 0) })
                sc2:draw(cube, { model = egotop.math.mat4.translation(0, 0.35, 0) * egotop.math.mat4.rotation_y(a), kernel = wire_k, uniforms = {} })
                sc2:render(surf2)
            end
            "#,
        )
        .eval()
        .unwrap();

    let step3: mlua::Function = lua
        .load(
            r##"
            local M = egotop.math
            local offs = { { -1.02, -0.22, 0.68 }, { 1.06, -0.22, 0.68 }, { -1.02, -0.22, -0.68 }, { 1.06, -0.22, -0.68 } }
            return function(a)
                sc3:clear_draws()
                sc3:draw(floor3, { albedo = "#0F1422", roughness = 0.35 })
                local tr = M.mat4.translation(0, 0.62, 0) * M.mat4.rotation_y(a)
                sc3:draw(chassis, { model = tr, albedo = "#E8384F", roughness = 0.24, metallic = 0.65 })
                local inst = {}
                for _, o in ipairs(offs) do
                    table.insert(inst, { model = tr * M.mat4.translation(o[1], o[2], o[3]), color = "#242A36" })
                end
                sc3:draw(wheel, { instances = inst })
                sc3:render(surf3)
            end
            "##,
        )
        .eval()
        .unwrap();

    let step6: mlua::Function = lua
        .load("return function(a) surf6:run(k6, { t = a, cloud = cloud }) end")
        .eval()
        .unwrap();

    for (label, fn_run, n) in [
        ("Scene 2 Cube 380x100 MSAA=4", &step2, 20),
        ("Scene 3 Car+Shadow+Mirror 380x100", &step3, 15),
        ("Scene 6 VolCloud+SDF 240x80", &step6, 15),
    ] {
        begin_frame_budget(&lua);
        fn_run.call::<()>(0.0f32).unwrap();
        let t0 = Instant::now();
        for i in 1..=n {
            begin_frame_budget(&lua);
            fn_run.call::<()>(i as f32 * 0.05).unwrap();
        }
        let mean_ms = t0.elapsed().as_secs_f64() * 1000.0 / (n as f64);
        eprintln!(
            "[M5 Bench] {label}: mean={mean_ms:.3}ms ({:.1} fps)",
            1000.0 / mean_ms
        );
    }
}
