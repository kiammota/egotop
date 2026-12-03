use egotop::config::ThemeConfig;
use egotop::lua::configure_lua_vm;
use egotop::lua::render_api::get_or_default_tracker;
use egotop::lua::render_surface::begin_frame_budget;
use egotop::lua::{CanvasBuffer, LuaCanvasHandle};
use egotop::render::dump::{canvas_to_ansi, canvas_to_rgb8, surface_to_rgb8, write_ppm_rgb};
use egotop::render::{
    BlendMode, ColorMode, DitherMode, EncodeMode, Encoder, EncoderOptions, ResourceTracker, Rgba,
    Surface, SurfaceChannelsSpec, WorkBudget,
};
use egotop::ui::theme::Theme;
use mlua::Lua;
use ratatui::style::Color;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn new_v2_lua(owner: &str) -> Lua {
    let lua = Lua::new();
    lua.set_app_data(ResourceTracker::for_container(owner));
    configure_lua_vm(&lua, None).expect("configure_lua_vm");
    begin_frame_budget(&lua);
    lua
}

#[test]
fn lua_surface_raster2d_cells_and_all_encoders_work_end_to_end() {
    let lua = new_v2_lua("m2_all_modes");
    let canvas_buf = Arc::new(Mutex::new(CanvasBuffer::new_named("m2", "test", 40, 20)));
    let handle = LuaCanvasHandle::new(
        Arc::clone(&canvas_buf),
        Theme::from_config(&ThemeConfig::default()),
    );
    lua.globals().set("canvas", handle).unwrap();

    lua.load(
        r##"
        local M = egotop.math
        local C = egotop.color
        local surf = egotop.surface({ canvas = canvas, mode = "quadrant", channels = { "depth", "normal" } })
        assert(surf.width == 80 and surf.height == 40)

        local ramp = C.ramp({
            { 0.0, "#05070E" },
            { 0.6, "#1E2F5E" },
            { 1.0, "#8CE8FF" },
        })
        surf:gradient({ kind = "linear", p0 = {0, 0}, p1 = {0, 1}, blend = "overwrite" }, ramp)

        -- Clip stack + AA shapes + tapered cubic bezier + polygon + circle
        surf:push_clip(4, 4, 72, 32)
        surf:polygon({ {8, 30}, {24, 14}, {38, 30} }, "#182438")
        surf:circle(56, 14, 7.5, "#FFD9A0", { fill = true, blend = "alpha" })
        surf:bezier(
            M.vec2(8, 22),
            M.vec2(26, 4),
            M.vec2(44, 34),
            M.vec2(70, 14),
            "#FF4E9A",
            { w0 = 3.2, w1 = 0.8, steps = 28, blend = "add" }
        )
        surf:polyline({ {10, 32}, {22, 28}, {34, 33} }, "#7AE8FF", { 2.0, 1.4, 0.8 })
        surf:pop_clip()

        local cells = canvas:cells()
        cells:line({ x0 = 4, y0 = 16, x1 = 34, y1 = 5, fg = "#FFFFFF", punch_surface = true })
        cells:splat(28, 7, 3.0, " .:*#", "#FFE8A8", { alpha = 0.8 })
        cells:put({ x = 2, y = 2, glyph = "@", fg = "#00FFC8", z = 5.0, punch_surface = true })

        -- Default octant must fail safely unless explicitly enabled
        local ok_oct, err_oct = pcall(function()
            return egotop.encoder({ mode = "octant", octant = false })
        end)
        assert(ok_oct)
        local ok_enc_oct = pcall(function()
            err_oct:encode(surf, canvas)
        end)
        assert(not ok_enc_oct, "octant should require octant=true")

        local modes = { "half_block", "quadrant", "braille", "sextant", "luma", "optimal_glyph", "edge_glyph", "hybrid" }
        for _, m in ipairs(modes) do
            local enc = egotop.encoder({ mode = m, color_mode = "truecolor", dither = "bayer" })
            local metrics = enc:encode(surf, canvas, { cells = cells })
            assert(metrics.bytes_cold > 0, "bytes_cold positive for " .. m)
            assert(metrics.cells_changed > 0, "cells_changed positive for " .. m)
        end

        -- Explicit octant mode enabled
        local oct_enc = egotop.encoder({ mode = "octant", octant = true, color_mode = "truecolor" })
        local om = oct_enc:encode(surf, canvas, { cells = cells })
        assert(om.bytes_cold > 0)

        -- Present directly into canvas + inspect canvas:metrics()
        local pm = canvas:present(surf, { mode = "hybrid", cells = cells })
        assert(pm.bytes_cold > 0)
        local cm = canvas:metrics()
        assert(cm.ms_cpu >= 0.0 and cm.work_units > 0)
        assert(egotop.glyph.for_angle(0.0) == "─")
        assert(egotop.glyph.for_density(1.0) == "@")
        "##,
    )
    .exec()
    .expect("Lua M2 scene must execute cleanly");

    let guard = canvas_buf.lock().unwrap();
    let punched = guard.get_cell(2, 2).expect("punched cell must exist");
    assert_eq!(punched.ch, "@");
}

#[test]
fn security_bounds_clipping_and_budget_overflow_do_not_panic() {
    let lua = new_v2_lua("m2_security");

    lua.load(
        r##"
        -- Oversized dimension must fail cleanly
        local ok_big, err_big = pcall(function()
            return egotop.surface({ w = 8192, h = 8192 })
        end)
        assert(not ok_big)
        assert(tostring(err_big):find("SECURITY") ~= nil)

        -- Zero/negative dims & per-container 64 MiB cap
        local allocs = {}
        local ok_oom = true
        for i = 1, 20 do
            local ok, s = pcall(function()
                return egotop.surface({ w = 512, h = 512, back_buffer = true })
            end)
            if not ok then
                ok_oom = false
                assert(tostring(s):find("SECURITY") ~= nil)
                break
            end
            table.insert(allocs, s)
        end
        assert(not ok_oom, "64 MiB container memory cap must enforce limit across surfaces")
        allocs = nil
        collectgarbage()

        -- Empty/out-of-bounds clip & OOB draw must never panic
        local s = egotop.surface(16, 16)
        s:push_clip(-100, -100, 4, 4)
        s:point(-9999, 9999, "#FFFFFF", 50.0)
        s:line(-500, -500, 500, 500, "#FF0000", 4.0)
        s:pop_clip()
        assert(s:get_pixel(0, 0).w == 0.0)
        "##,
    )
    .exec()
    .unwrap();

    assert!(get_or_default_tracker(&lua).allocated_bytes() > 0);

    // WorkBudget tight cap must abort cleanly without panicking
    let tracker = ResourceTracker::for_container("m2_budget");
    let surf = Surface::new(64, 32, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
    let mut enc = Encoder::new(EncoderOptions {
        mode: EncodeMode::OptimalGlyph,
        ..Default::default()
    });
    let mut canvas = CanvasBuffer::new(32, 16);
    let mut tight_budget = WorkBudget::new(500);
    let res = enc.encode(&surf, None, &mut canvas, Some(&mut tight_budget));
    assert!(res.is_err());
    assert!(res.unwrap_err().contains("[BUDGET]"));
    assert!(tight_budget.aborted);
}

#[test]
fn deterministic_render_and_headless_ppm_png_ansi_dumps() {
    let build_scene = || {
        let tracker = ResourceTracker::for_container("m2_dump");
        let mut s = Surface::new(96, 48, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        let ramp = egotop::render::ColorRamp::new(vec![
            (0.0, Rgba::from_hex("#060814").unwrap()),
            (0.55, Rgba::from_hex("#223462").unwrap()),
            (1.0, Rgba::from_hex("#FF74B8").unwrap()),
        ])
        .unwrap();
        s.fill_gradient(
            egotop::render::GradientFillKind::Linear {
                p0: egotop::render::Vec2::new(0.0, 0.0),
                p1: egotop::render::Vec2::new(0.0, 1.0),
            },
            &ramp,
            BlendMode::Overwrite,
            1.0,
        );
        s.draw_circle(
            70.0,
            15.0,
            8.0,
            true,
            1.0,
            Rgba::from_hex("#FFE2A8").unwrap(),
            BlendMode::Alpha,
        );
        s.draw_bezier(
            egotop::render::Vec2::new(6.0, 36.0),
            egotop::render::Vec2::new(32.0, 10.0),
            egotop::render::Vec2::new(62.0, 40.0),
            Some(egotop::render::Vec2::new(90.0, 20.0)),
            4.0,
            1.0,
            32,
            Rgba::from_hex("#4CF0FF").unwrap(),
            BlendMode::Add,
        );
        s
    };

    let s1 = build_scene();
    let s2 = build_scene();
    assert_eq!(surface_to_rgb8(&s1), surface_to_rgb8(&s2));

    let mut canvas1 = CanvasBuffer::new(48, 24);
    let mut canvas2 = CanvasBuffer::new(48, 24);
    let opts = EncoderOptions {
        mode: EncodeMode::Hybrid,
        color_mode: ColorMode::Truecolor,
        dither: DitherMode::Bayer4x4,
        ..Default::default()
    };
    let mut e1 = Encoder::new(opts.clone());
    let mut e2 = Encoder::new(opts);
    e1.encode(&s1, None, &mut canvas1, None).unwrap();
    e2.encode(&s2, None, &mut canvas2, None).unwrap();

    let ansi1 = canvas_to_ansi(&canvas1);
    let ansi2 = canvas_to_ansi(&canvas2);
    assert_eq!(ansi1, ansi2);

    // Also verify Color16 quantized dump does not panic
    let mut canvas16 = CanvasBuffer::new(48, 24);
    let mut e16 = Encoder::new(EncoderOptions {
        mode: EncodeMode::HalfBlock,
        color_mode: ColorMode::Color16,
        dither: DitherMode::BlueNoise,
        ..Default::default()
    });
    e16.encode(&s1, None, &mut canvas16, None).unwrap();
    assert!(matches!(
        canvas16.get_cell(10, 10).and_then(|c| c.fg),
        Some(
            Color::Black
                | Color::White
                | Color::Red
                | Color::Blue
                | Color::Cyan
                | Color::Yellow
                | Color::Magenta
                | Color::Green
                | Color::Gray
                | Color::DarkGray
                | Color::LightRed
                | Color::LightGreen
                | Color::LightYellow
                | Color::LightBlue
                | Color::LightMagenta
                | Color::LightCyan
        )
    ));

    // Write headless PPM, ANSI, and PNG dev dumps to target/render-dumps/
    let dump_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-dumps");
    fs::create_dir_all(&dump_dir).unwrap();

    let ppm_path = dump_dir.join("m2_surface.ppm");
    let surf_rgb = surface_to_rgb8(&s1);
    write_ppm_rgb(&ppm_path, s1.width, s1.height, &surf_rgb).unwrap();
    let ppm_bytes = fs::read(&ppm_path).unwrap();
    assert!(ppm_bytes.starts_with(b"P6\n96 48\n255\n"));

    let ansi_path = dump_dir.join("m2_frame.ansi.txt");
    fs::write(&ansi_path, &ansi1).unwrap();
    assert!(fs::metadata(&ansi_path).unwrap().len() > 200);

    let (cw, ch, cell_rgb) = canvas_to_rgb8(&canvas1, 6, 12);
    let png_path = dump_dir.join("m2_canvas.png");
    let file = File::create(&png_path).unwrap();
    let w = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w, cw, ch);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&cell_rgb).unwrap();
    drop(writer);

    let png_head = fs::read(&png_path).unwrap();
    assert!(png_head.starts_with(b"\x89PNG\r\n\x1a\n"));
}
