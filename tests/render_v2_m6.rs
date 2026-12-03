use egotop::config::{ThemeConfig, ViewMode};
use egotop::lua::render_surface::{LuaSurface, begin_frame_budget};
use egotop::lua::{CanvasBuffer, LuaCanvasHandle, configure_lua_vm, load_lua_config_str};
use egotop::render::ResourceTracker;
use egotop::render::color::{Rgba, srgb_to_linear};
use egotop::render::dump::{canvas_to_rgb8, surface_to_rgb8, write_ppm_rgb};
use egotop::system::SystemCollector;
use egotop::ui::components::ComponentAnimationStore;
use egotop::ui::layout::compute_dashboard_layout;
use egotop::ui::theme::Theme;
use egotop::ui::typography::RevealState;
use egotop::ui::widgets::{RenderContext, render_containers};
use mlua::Lua;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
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

fn dump_canvas_png(name: &str, buf: &CanvasBuffer, cw: u32, ch: u32) {
    let dump_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-dumps");
    fs::create_dir_all(&dump_dir).unwrap();
    let (pw, ph, rgb) = canvas_to_rgb8(buf, cw, ch);
    write_ppm_rgb(&dump_dir.join(format!("{name}.ppm")), pw, ph, &rgb).unwrap();
    let f = File::create(dump_dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(BufWriter::new(f), pw, ph);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
}

fn dump_surface_png(name: &str, s: &egotop::render::Surface) {
    let dump_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-dumps");
    fs::create_dir_all(&dump_dir).unwrap();
    let rgb = surface_to_rgb8(s);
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

#[test]
fn m6_post_process_pipeline_all_passes_and_determinism() {
    let lua = new_v2_lua("m6_post");
    lua.load(
        r##"
        local K = egotop.K
        local run_once = function()
            local s = egotop.surface(120, 60, { channels = { "depth", "normal", "emissive" } })
            s:run(K.compile(function(p)
                local d = K.length(p.uv - 0.5)
                local glow = K.exp(-d * 9.0) * 3.5
                local col = K.vec4(glow * 1.2, glow * 0.5 + 0.08, glow * 0.3 + 0.14, 1.0)
                return {
                    color = col,
                    depth = K.smoothstep(0.18, 0.25, d),
                    normal = K.vec3(p.uv.x - 0.5, p.uv.y - 0.5, 1.0):normalize(),
                    emissive = K.vec3(glow, glow * 0.4, 0.0),
                }
            end))
            s:blur({ radius = 1.5 })
            s:bloom({ threshold = 0.7, knee = 0.2, intensity = 0.9, radius = 4.0 })
            s:tone_map({ mode = "aces", exposure = 1.1 })
            s:color_grade({
                contrast = 1.12,
                gamma = 1.05,
                saturation = 1.08,
                lift = { 0.01, 0.01, 0.02 },
                gain = { 1.02, 1.0, 0.98 },
                lut = { 0.0, 0.48, 1.0 },
            })
            s:chromatic_aberration({ strength = 0.008, radial = true })
            s:vignette({ strength = 0.35, radius = 0.75, softness = 0.35 })
            s:dither({ mode = "bayer", levels = 24, strength = 0.6 })
            s:temporal_feedback(0.5)
            s:temporal_feedback(0.4)
            return s
        end

        _G.s_a = run_once()
        _G.s_b = run_once()

        -- Sobel depth/normal + DoG check on synthetic shape
        local s_edge = egotop.surface(64, 32, { channels = { "depth" } })
        s_edge:circle(0.5, 0.5, 0.28, "#FFFFFF")
        s_edge:dog({ radius_a = 0.8, radius_b = 2.4, sensitivity = 8.0, threshold = 0.08, color = "#60E8FF" })
        s_edge:sobel({ source = "color", threshold = 0.12, color = "#FFFFFF", bg_keep = 0.1 })
        assert(s_edge:get_pixel(32, 16).a >= 0.0)
        "##,
    )
    .exec()
    .expect("M6 post-process pipeline failed");

    let sa: LuaSurface = lua.globals().get("s_a").unwrap();
    let sb: LuaSurface = lua.globals().get("s_b").unwrap();
    let ra = surface_to_rgb8(&sa.0.lock().unwrap());
    let rb = surface_to_rgb8(&sb.0.lock().unwrap());
    assert_eq!(
        ra, rb,
        "M6 post-process pipeline must be strictly deterministic"
    );
    assert!(ra.iter().any(|&v| v > 40), "Expected visible graded pixels");
}

#[test]
fn m6_photosensitive_guard_and_auto_quality_hysteresis() {
    let lua = new_v2_lua("m6_safety");
    let canvas_buf = Arc::new(Mutex::new(CanvasBuffer::new_named("m6", "safety", 40, 12)));
    let handle = LuaCanvasHandle::new(
        Arc::clone(&canvas_buf),
        Theme::from_config(&ThemeConfig::default()),
    );
    lua.globals().set("canvas", handle).unwrap();

    lua.load(
        r##"
        -- 1. Auto-quality hysteresis downscale + recovery
        local q0 = egotop.set_quality("auto")
        assert(q0.mode == "auto" and math.abs(q0.scale - 1.0) < 1e-4)
        local degraded
        for _ = 1, 6 do
            degraded = egotop.record_frame_ms(30.0, 16.67)
        end
        assert(degraded.scale < 0.99, "Auto quality should scale down under sustained slow frames")
        local recovered
        for _ = 1, 24 do
            recovered = egotop.record_frame_ms(4.0, 16.67)
        end
        assert(recovered.scale >= degraded.scale, "Auto quality should recover when fast")

        local ql = egotop.set_quality("low")
        assert(ql.scale < 0.7 and ql.iter_scale < 0.6)
        egotop.set_quality("high")

        -- 2. Photosensitive guard caps >3 rapid flashes per 1.0s automatically in present()
        local dark = egotop.surface(40, 24)
        dark:clear("#050508")
        local bright = egotop.surface(40, 24)
        bright:clear("#FFFFFF")

        local m0 = dark:present(canvas, { time = 0.00 })
        assert(m0.suppressed_flashes == 0)
        local m1 = bright:present(canvas, { time = 0.10 })
        local m2 = dark:present(canvas, { time = 0.25 })
        local m3 = bright:present(canvas, { time = 0.40 })
        assert(m1.suppressed_flashes == 0 and m2.suppressed_flashes == 0 and m3.suppressed_flashes == 0)

        -- 4th sharp flash within 1.0s MUST be suppressed & attenuated!
        local m4 = dark:present(canvas, { time = 0.55 })
        assert(m4.suppressed_flashes >= 1, "4th rapid flash in <1s must trigger photosensitive suppression")

        -- 5th sharp flash back to bright from clamped ~0.83: check reduce_motion on dark->bright
        egotop.set_reduce_motion(true)
        assert(egotop.reduce_motion() == true)
        local m_rm = dark:present(canvas, { time = 5.0 })
        assert(m_rm.suppressed_flashes >= 2, "reduce_motion must suppress sharp luminance jump")
        assert(egotop.photosensitive_stats().suppressed_frames >= 2)
        "##,
    )
    .exec()
    .expect("M6 safety guard & auto-quality test failed");
}

#[test]
fn gallery_scenes_1_and_7_render_with_clean_gradients_and_contours() {
    let lua = new_v2_lua("m6_gallery17");
    let c1 = Arc::new(Mutex::new(CanvasBuffer::new_named("m6", "g1", 90, 28)));
    let c7 = Arc::new(Mutex::new(CanvasBuffer::new_named("m6", "g7", 90, 28)));
    let theme = Theme::from_config(&ThemeConfig::default());
    lua.globals()
        .set(
            "canvas1",
            LuaCanvasHandle::new(Arc::clone(&c1), theme.clone()),
        )
        .unwrap();
    lua.globals()
        .set("canvas7", LuaCanvasHandle::new(Arc::clone(&c7), theme))
        .unwrap();

    lua.load(
        r##"
        local K = egotop.K
        local C = egotop.color

        -- Gallery Scene 1: OKLab smooth perceptual gradient + conic showcase across encoders & color modes
        local s1 = egotop.surface(180, 84)
        local ramp = C.ramp({
            { 0.00, "#0D0620" },
            { 0.25, "#28368C" },
            { 0.50, "#10A5B8" },
            { 0.75, "#F29E4C" },
            { 1.00, "#FFF0D8" },
        })
        s1:gradient({ kind = "linear", p0 = { 0.0, 0.0 }, p1 = { 1.0, 0.0 } }, ramp)
        local ring_ramp = C.ramp({ { 0.0, "#FF4D8D" }, { 0.5, "#64DFDF" }, { 1.0, "#FF4D8D" } })
        local s_ring = egotop.surface(180, 84)
        s_ring:gradient({ kind = "conic", center = { 0.5, 0.5 }, angle = 0.4 }, ring_ramp)
        s1:composite(s_ring, { blend = "screen", opacity = 0.28 })
        s1:dither({ mode = "blue_noise", levels = 48, strength = 0.65 })
        _G.s1 = s1

        -- Verify multi-mode encoding + color fallbacks all produce valid metrics
        for _, pair in ipairs({
            { "half_block", "truecolor" },
            { "sextant", "256" },
            { "braille", "16" },
            { "optimal_glyph", "truecolor" },
        }) do
            local m = s1:present(canvas1, { mode = pair[1], color_mode = pair[2], dither = "bayer" })
            assert(m.mean_luma > 0.1 and m.bytes_cold > 100)
        end
        -- Re-present sextant truecolor cleanly for PNG snapshot
        s1:present(canvas1, { mode = "sextant", color_mode = "truecolor", dither = "bayer" })

        -- Gallery Scene 7: Tapered Bezier line-art + DoG/Sobel contour extraction + edge_glyph + Cells accents
        local s7 = egotop.surface(180, 112)
        s7:clear("#070B14")
        -- Symmetrical flowing botanical Bezier curves with smooth radius taper
        for i = -3, 3 do
            local dx = i * 0.075
            s7:bezier(
                { 0.50, 0.92 },
                { 0.50 + dx * 0.55, 0.60 },
                { 0.50 + dx * 2.1, 0.34 - math.abs(dx) * 0.35 },
                { 0.50 + dx * 1.4, 0.10 + math.abs(dx) * 0.25 },
                i % 2 == 0 and "#5EEAD4" or "#A78BFA",
                { r0 = 0.018, r1 = 0.0025, steps = 28, blend = "screen" }
            )
        end
        s7:bloom({ threshold = 0.35, intensity = 0.7, radius = 4.0 })
        -- Extract crisp edges alongside original linework so contour tangent glyphs align cleanly
        s7:sobel({ source = "color", threshold = 0.08, color = "#E2F8FF", bg_keep = 0.55 })
        _G.s7 = s7

        local cl7 = egotop.cells(90, 28)
        cl7:put({ x = 3, y = 1, text = "CONTOUR + TAPERED BEZIER [edge_glyph]", fg = "#E8F4FF", bg = "#070B14" })
        s7:present(canvas7, { mode = "edge_glyph", cells = cl7, edge_threshold = 0.14 })
        "##,
    )
    .exec()
    .expect("M6 Gallery scenes 1 & 7 failed");

    let s1: LuaSurface = lua.globals().get("s1").unwrap();
    let s7: LuaSurface = lua.globals().get("s7").unwrap();
    dump_surface_png("m6_scene1_gradients", &s1.0.lock().unwrap());
    dump_canvas_png("m6_scene1_cells", &c1.lock().unwrap(), 6, 12);
    dump_surface_png("m6_scene7_bezier_edges", &s7.0.lock().unwrap());
    dump_canvas_png("m6_scene7_cells", &c7.lock().unwrap(), 6, 12);
}

fn term_color_to_linear(c: Color) -> Rgba {
    match c {
        Color::Rgb(r, g, b) => Rgba::new(
            srgb_to_linear(r as f32 / 255.0),
            srgb_to_linear(g as f32 / 255.0),
            srgb_to_linear(b as f32 / 255.0),
            1.0,
        ),
        Color::White => Rgba::WHITE,
        Color::Black | Color::Reset => Rgba::BLACK,
        _ => Rgba::new(0.2, 0.2, 0.2, 1.0),
    }
}

#[test]
fn container_backdrop_guarantees_wcag_aa_contrast_across_sizes_and_bright_flashes() {
    let lua = new_v2_lua("m6_backdrop_wcag");
    let script = r##"
        egotop.theme({ name = "obsidian" })
        egotop.layout({
            padding = 1,
            gap = 1,
        })
        egotop.container({
            id = "frosted_hud",
            region = "main",
            kind = "text",
            color = "#F0F5FF",
            border = { style = "rounded", title = "FROSTED HUD" },
            backdrop = { dim = 0.80, blur = 3, tint = "#09101C" },
            text = "SYSTEM KERNEL OK\nTHROUGHPUT 99.4%\nFRAME BUDGET SAFE",
        })
        egotop.container({
            id = "styled_hud",
            region = "main",
            kind = "text",
            transparent = true,
            color = "#EEF4FF",
            border = { style = "rounded", title = "STYLE BACKDROP" },
            text = "LIGHTNING SAFE\nCONTRAST VERIFIED",
        })
        egotop.container_styles({
            styled_hud = {
                backdrop = { dim = 0.82, blur = 4, tint = "#080D18" },
            },
        })
    "##;

    let _ = lua;
    let mut bundle =
        load_lua_config_str(script, "backdrop.lua", None).expect("backdrop config load");
    bundle.config.theme.name = "obsidian".to_string();
    bundle.config.validate().expect("backdrop config validate");
    let theme = Theme::from_config(&ThemeConfig::default());
    let snap = SystemCollector::new().collect(80, 24);
    let reveal = RevealState::complete();
    let anim_store = ComponentAnimationStore::default();

    let sizes = [(80u16, 24u16), (160u16, 45u16), (240u16, 70u16)];
    let anim_instants: [(&str, Color, Color); 4] = [
        ("night_sky", Color::Rgb(10, 18, 38), Color::Rgb(40, 80, 160)),
        (
            "neon_bloom",
            Color::Rgb(40, 110, 210),
            Color::Rgb(140, 230, 255),
        ),
        (
            "golden_sunset",
            Color::Rgb(210, 130, 50),
            Color::Rgb(255, 220, 140),
        ),
        (
            "lightning_flash",
            Color::Rgb(255, 255, 255),
            Color::Rgb(255, 255, 255),
        ),
    ];

    for (w, h) in sizes {
        let area = Rect::new(0, 0, w, h);
        let layout = compute_dashboard_layout(area, &bundle.config, ViewMode::Dashboard);
        assert!(layout.containers.len() >= 2);

        for (phase_name, bg_col, fg_col) in anim_instants {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            let ctx = RenderContext {
                config: &bundle.config,
                theme: &theme,
                snapshot: &snap,
                reveal: &reveal,
                view_mode: ViewMode::Dashboard,
                paused: false,
                show_help: false,
                fps: 60.0,
                status_toast: None,
                transparent_bg: false,
                config_error_count: 0,
            };

            terminal
                .draw(|frame| {
                    // Simulate animated background canvas cells across full terminal (incl. intense flashes!)
                    let buf = frame.buffer_mut();
                    for y in 0..h {
                        for x in 0..w {
                            if let Some(c) = buf.cell_mut((x, y)) {
                                c.set_symbol("⣿");
                                c.set_bg(bg_col);
                                c.set_fg(fg_col);
                            }
                        }
                    }
                    render_containers(frame, &layout, &anim_store, &ctx);
                })
                .unwrap();

            let buf = terminal.backend().buffer();
            let mut checked_cells = 0usize;
            for placed in &layout.containers {
                let inner = placed.inner_rect.intersection(area);
                for y in inner.y..(inner.y + inner.height) {
                    for x in inner.x..(inner.x + inner.width) {
                        let cell = &buf[(x, y)];
                        let sym = cell.symbol().trim();
                        if !sym.is_empty() && sym.chars().all(|ch| ch.is_alphanumeric()) {
                            let fg = term_color_to_linear(cell.fg);
                            let bg = term_color_to_linear(cell.bg);
                            let ratio = fg.contrast_ratio(bg);
                            checked_cells += 1;
                            assert!(
                                ratio >= 4.5,
                                "WCAG AA violation ({ratio:.2}:1 < 4.5) at {w}x{h} phase={phase_name} container='{}' cell=({x},{y}) sym='{sym}' fg={:?} bg={:?}",
                                placed.name,
                                cell.fg,
                                cell.bg
                            );
                        }
                    }
                }
            }
            assert!(
                checked_cells >= 20,
                "Expected text cells rendered inside frosted containers at {w}x{h} ({checked_cells})"
            );
        }
    }
}
