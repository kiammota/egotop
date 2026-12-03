use egotop::animation::{AnimationCatalog, BackgroundPipeline, TransitionPlayer};
use egotop::command::CommandLineState;
use egotop::config::{ViewMode, paths};
use egotop::lua::load_lua_config_from_path;
use egotop::packages::PackageManifest;
use egotop::system::SystemCollector;
use egotop::terminal::renderer::{CursorStartupState, draw_frame};
use egotop::ui::components::ComponentAnimationStore;
use egotop::ui::customizer::CustomizerState;
use egotop::ui::layout::compute_dashboard_layout;
use egotop::ui::theme::Theme;
use egotop::ui::typography::RevealState;
use egotop::ui::widgets::RenderContext;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use std::path::PathBuf;

fn sakura_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("packages/sakura");
    if local.is_dir() {
        local
    } else {
        manifest
            .parent()
            .expect("workspace parent")
            .join("egotop-official-packages/packages/sakura")
    }
}

#[test]
fn sakura_manifest_identity_and_integrity_verify_cleanly() {
    let root = sakura_root();
    let manifest = PackageManifest::load_from_path(&root.join("manifest.toml")).unwrap();
    assert_eq!(manifest.package.name, "sakura");
    assert!(root.join("egotop.lua").is_file());
    let hash = egotop::packages::compute_package_hash_dir(&root).unwrap();
    assert_eq!(hash.len(), 64);
}

#[test]
fn sakura_dashboard_loads_animates_and_renders_across_terminal_sizes() {
    let root = sakura_root();
    let prev_root = paths::active_resource_root_override();
    paths::set_active_resource_root(Some(root.clone()));

    let bundle = load_lua_config_from_path(&root.join("egotop.lua")).unwrap();
    let cfg = bundle.config;
    cfg.validate().unwrap();

    // Verify background declares the native animated Sakura landscape effect
    assert_eq!(cfg.background.lua_effects.len(), 1);
    assert_eq!(cfg.background.lua_effects[0].name, "sakura_landscape");

    // Verify strict Container -> Canvas -> Node ownership for the 3 dashboard panels
    for id in ["arch_identity", "system_info", "live_telemetry"] {
        let cont = cfg
            .ui
            .containers
            .iter()
            .find(|c| c.name == id)
            .expect("expected sakura container");
        assert_eq!(cont.canvas.owner_id(), id);
        assert_eq!(cont.canvas.len(), 1);
        assert!(cont.canvas.nodes()[0].is_animation());
        assert!(cont.transparent);
    }

    let theme = Theme::from_config(&cfg.theme);
    let catalog = AnimationCatalog::load();
    let mut collector = SystemCollector::new();
    let mut anim_store = ComponentAnimationStore::new();
    let mut bg_pipe = BackgroundPipeline::from_config_and_lua(
        &cfg.background,
        &cfg.background.lua_effects,
        120,
        36,
        Some(&theme),
    );
    assert_eq!(bg_pipe.layer_count(), 1);

    // Render across multiple terminal dimensions and verify continuous animation
    let mut frame_t0 = String::new();
    let mut frame_t2 = String::new();

    for (idx, (w, h)) in [(80u16, 24u16), (120, 36), (160, 48)]
        .into_iter()
        .enumerate()
    {
        let snap = collector.collect(w, h);
        bg_pipe.resize(w, h, &cfg.background);
        let layout = compute_dashboard_layout(Rect::new(0, 0, w, h), &cfg, ViewMode::Dashboard);
        anim_store.update_all(0.5, &layout, &cfg, &catalog);
        bg_pipe.update(0.1, &cfg.background);

        let reveal = RevealState::complete();
        let transition = TransitionPlayer::new("none", &catalog, 0);
        let mut customizer = CustomizerState::default();
        let cmd_line = CommandLineState::default();
        let startup = CursorStartupState::new(false);
        let themes = vec![];
        let rctx = RenderContext {
            config: &cfg,
            theme: &theme,
            snapshot: &snap,
            reveal: &reveal,
            view_mode: ViewMode::Dashboard,
            paused: false,
            show_help: false,
            fps: 24.0,
            status_toast: None,
            transparent_bg: false,
            config_error_count: 0,
        };

        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|frame| {
            draw_frame(
                frame,
                &cfg,
                &bg_pipe,
                &transition,
                &anim_store,
                &mut customizer,
                &cmd_line,
                &startup,
                &themes,
                &catalog,
                &rctx,
            );
        })
        .unwrap();

        let dump: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();

        // Real telemetry & landscape elements are present
        assert!(dump.contains("CPU"), "expected CPU telemetry at {w}x{h}");
        assert!(dump.contains("MEM"), "expected Memory telemetry at {w}x{h}");
        assert!(
            dump.contains('~') || dump.contains('*') || dump.contains('#'),
            "expected high-density ASCII landscape at {w}x{h}"
        );

        if idx == 1 {
            frame_t0 = dump;
            // Advance animation significantly and re-render at 120x36
            for _ in 0..20 {
                bg_pipe.update(0.1, &cfg.background);
                anim_store.update_all(0.5, &layout, &cfg, &catalog);
            }
            term.draw(|frame| {
                draw_frame(
                    frame,
                    &cfg,
                    &bg_pipe,
                    &transition,
                    &anim_store,
                    &mut customizer,
                    &cmd_line,
                    &startup,
                    &themes,
                    &catalog,
                    &rctx,
                );
            })
            .unwrap();
            frame_t2 = term
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
        }
    }

    assert_ne!(
        frame_t0, frame_t2,
        "Sakura landscape and telemetry must animate continuously across frames"
    );

    paths::set_active_resource_root(prev_root);
}

#[test]
fn generic_surface_primitives_compose_diverse_scenes_without_domain_logic() {
    use egotop::animation::{
        GradientFillSpec, GradientStop, LightModel, ParticleFieldSpec, RadialFieldSpec,
        ScatterPointsSpec, ShadedEllipsoidSpec, SurfaceRgb, TaperedSegmentSpec, VectorField,
        WaveBandSpec, render_gradient_fill, render_particle_field, render_radial_field,
        render_scatter_points, render_shaded_ellipsoid, render_tapered_segment, render_wave_band,
    };
    use egotop::lua::CanvasBuffer;
    use std::collections::BTreeSet;
    use std::time::Instant;

    // Compose a sci-fi orbital/nebula scene using the exact same domain-agnostic Rust primitives
    let mut buf0 = CanvasBuffer::new(160, 48);
    let mut buf1 = CanvasBuffer::new(160, 48);

    let render_scifi = |buf: &mut CanvasBuffer, t: f32| {
        buf.begin_frame();
        buf.light = LightModel::default();
        buf.field = VectorField::default();
        render_gradient_fill(
            buf,
            &GradientFillSpec {
                stops: vec![
                    GradientStop {
                        t: 0.0,
                        color: SurfaceRgb::new(6.0, 8.0, 22.0),
                    },
                    GradientStop {
                        t: 1.0,
                        color: SurfaceRgb::new(20.0, 28.0, 56.0),
                    },
                ],
                horizontal: false,
                phase_offset: 0.0,
                z: 0.0,
                cache_tag: 77,
            },
        );
        render_radial_field(
            buf,
            &RadialFieldSpec {
                u: 0.30,
                v: 0.34,
                radius: 0.07,
                halo_radius: 0.24,
                aspect: 1.9,
                inner_color: SurfaceRgb::new(120.0, 240.0, 255.0),
                outer_color: SurfaceRgb::new(40.0, 96.0, 180.0),
                halo_color: SurfaceRgb::new(64.0, 128.0, 255.0),
                halo_strength: 0.35,
                noise_scale: 36.0,
                z: 0.5,
                ramp: " .:-=+*#".chars().collect(),
            },
        );
        render_scatter_points(
            buf,
            &ScatterPointsSpec {
                time: t,
                count: 80,
                seed: 9,
                u_min: 0.0,
                u_max: 1.0,
                v_min: 0.0,
                v_max: 1.0,
                pulse_speed: 2.0,
                threshold: 0.35,
                z: 0.6,
                color: SurfaceRgb::new(220.0, 236.0, 255.0),
                glyphs: vec![',', '.', '+', '*'],
            },
        );
        render_tapered_segment(
            buf,
            &TaperedSegmentSpec {
                u0: 0.45,
                v0: 0.80,
                u1: 0.72,
                v1: 0.42,
                r0: 0.02,
                r1: 0.008,
                z: 1.2,
                color_dark: SurfaceRgb::new(30.0, 42.0, 64.0),
                color_mid: SurfaceRgb::new(78.0, 102.0, 138.0),
                color_lit: SurfaceRgb::new(160.0, 200.0, 236.0),
                bg_blend: 0.85,
                noise_scale: 0.4,
                ramp: "M%#H=;:|".chars().collect(),
                light: buf.light,
            },
        );
        let (dx, dy) = buf.field.sample(0.68, 0.50, t);
        render_shaded_ellipsoid(
            buf,
            &ShadedEllipsoidSpec {
                u: 0.68 + dx,
                v: 0.50 + dy,
                rx: 0.16,
                ry: 0.11,
                z: 1.8,
                occlusion: 0.9,
                density: 0.92,
                noise_seed: 2.0,
                noise_phase: t * 0.5,
                palette: [
                    SurfaceRgb::new(28.0, 18.0, 56.0),
                    SurfaceRgb::new(82.0, 46.0, 148.0),
                    SurfaceRgb::new(150.0, 96.0, 218.0),
                    SurfaceRgb::new(228.0, 198.0, 255.0),
                ],
                ramp: ".,:;-~=+*#%@".chars().collect(),
                bg_blend: 0.30,
                light: buf.light,
            },
        );
        render_wave_band(
            buf,
            &WaveBandSpec {
                time: t,
                u_min: 0.18,
                u_max: 0.62,
                top_v: 0.76,
                bottom_v: 0.86,
                z: 0.9,
                wave_speed: 1.2,
                color_dark: SurfaceRgb::new(16.0, 28.0, 54.0),
                color_mid: SurfaceRgb::new(40.0, 74.0, 128.0),
                highlight: SurfaceRgb::new(140.0, 230.0, 255.0),
                highlight_u: 0.32,
            },
        );
        render_particle_field(
            buf,
            &ParticleFieldSpec {
                time: t,
                count: 64,
                seed: 42,
                vx: 0.11,
                vy: -0.02,
                osc_ax: 0.01,
                osc_ay: 0.008,
                osc_fx: 1.5,
                osc_fy: 2.0,
                z_min: 0.4,
                z_max: 3.5,
                palette: vec![
                    SurfaceRgb::new(120.0, 240.0, 255.0),
                    SurfaceRgb::new(210.0, 225.0, 255.0),
                ],
                glyphs: vec!['.', ',', '-', '=', '*'],
                far_glyphs: vec!['.', ','],
            },
        );
    };

    let started = Instant::now();
    render_scifi(&mut buf0, 0.0);
    let elapsed_ms = started.elapsed().as_millis();
    render_scifi(&mut buf1, 2.5);

    let mut non_space = 0usize;
    let mut distinct = BTreeSet::new();
    let mut diff_cells = 0usize;
    for y in 0..48u16 {
        for x in 0..160u16 {
            let c0 = buf0.get_cell(x, y);
            let c1 = buf1.get_cell(x, y);
            if let Some(cell) = c0
                && cell.ch != " "
                && cell.ch.is_ascii()
            {
                non_space += 1;
                distinct.insert(cell.ch.clone());
            }
            if c0.map(|c| c.ch.as_str()) != c1.map(|c| c.ch.as_str()) {
                diff_cells += 1;
            }
        }
    }

    assert!(
        non_space >= 800,
        "expected dense ASCII output, got {non_space}"
    );
    assert!(
        distinct.len() >= 10,
        "expected rich ASCII glyph variety, got {:?}",
        distinct
    );
    assert!(
        diff_cells >= 25,
        "expected animated delta across frames, got {diff_cells}"
    );
    assert!(elapsed_ms < 500, "frame took too long ({elapsed_ms} ms)");
}

#[test]
fn text_rows_strip_background_ascii_glyphs_while_preserving_bg_color() {
    use egotop::ui::components::blit_isolated_canvas;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;

    let area = Rect::new(0, 0, 20, 4);
    let mut dest = Buffer::empty(area);
    let bg_col = Color::Rgb(42, 24, 68);
    for y in 0..4u16 {
        for x in 0..20u16 {
            dest[(x, y)]
                .set_symbol("*")
                .set_fg(Color::Rgb(236, 140, 182))
                .set_bg(bg_col);
        }
    }

    blit_isolated_canvas(&mut dest, area, |scratch, _| {
        // Row 1 has text with spaces; Row 2 is empty (should keep background '*' glyphs!)
        for (i, ch) in "Core 16".chars().enumerate() {
            let mut b = [0u8; 4];
            scratch[(i as u16, 1)]
                .set_symbol(ch.encode_utf8(&mut b))
                .set_fg(Color::White);
        }
    });

    // On row 1 (text row): space between "Core" and "16" AND trailing cells have '*' cleared,
    // while the smooth background color is preserved!
    assert_eq!(dest[(4, 1)].symbol(), " ");
    assert_eq!(dest[(4, 1)].bg, bg_col);
    assert_eq!(dest[(12, 1)].symbol(), " ");
    assert_eq!(dest[(12, 1)].bg, bg_col);

    // On row 2 (empty row): background ASCII art '*' stays intact!
    assert_eq!(dest[(4, 2)].symbol(), "*");
    assert_eq!(dest[(4, 2)].bg, bg_col);
}

#[test]
fn strict_lua_api_rejects_unknown_fields_and_supports_intro_and_fps() {
    use egotop::lua::load_lua_config_str;

    // Valid egotop.config({ fps = ... }) and egotop.intro({ ... })
    let ok_src = r#"
egotop.config({ name = "ok", fps = 30 })
egotop.intro({ enabled = true, script = "animations.sakura_intro", duration_ms = 2200, skippable = true })
egotop.header({ enabled = true, align = "center" })
egotop.footer({ enabled = false })
"#;
    let bundle = load_lua_config_str(ok_src, "strict_ok.lua", None).unwrap();
    assert_eq!(bundle.config.general.animation_fps, 30);
    assert!(bundle.config.intro.enabled);
    assert_eq!(
        bundle.config.intro.script.as_deref(),
        Some("animations.sakura_intro")
    );
    assert_eq!(bundle.config.intro.duration_ms, 2200);
    assert!(bundle.config.intro.skippable);

    // Unknown fields MUST fail loudly across all API entrypoints
    let invalid_cases = [
        r#"egotop.config({ name = "bad", non_existent_flag = true })"#,
        r#"egotop.intro({ enabled = true, script = "x", fake_key = 123 })"#,
        r##"egotop.background({ color = "#000000", unknown_bg_prop = 1 })"##,
        r#"egotop.header({ enabled = true, bogus_header = "nope" })"#,
        r#"egotop.footer({ enabled = true, bogus_footer = 42 })"#,
        r##"egotop.theme({ primary = "#ffffff", nonexistent_color = "#123456" })"##,
        r#"egotop.container({ title = "x", typo_field = true })"#,
        r#"egotop.text({ content = "hi", invalid_text_key = 1 })"#,
        r#"egotop.animation({ type = "spinner", invalid_anim_key = 1 })"#,
    ];

    for bad in invalid_cases {
        let err = load_lua_config_str(bad, "strict_bad.lua", None).unwrap_err();
        assert!(
            err.contains("Unknown field"),
            "expected 'Unknown field' error for `{bad}`, got: {err}"
        );
    }
}

#[test]
fn sakura_intro_loads_renders_and_finishes_within_duration() {
    use egotop::lua::LuaAnimationRuntime;
    use ratatui::buffer::Buffer;

    let root = sakura_root();
    let prev_root = paths::active_resource_root_override();
    paths::set_active_resource_root(Some(root));

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut intro = LuaAnimationRuntime::start_intro(
        "animations.sakura_intro",
        100,
        30,
        24,
        1200,
        theme.clone(),
    );
    assert!(intro.is_intro());
    assert!(!intro.is_finished());

    // Frame 0 must already cover the buffer without flashing dashboard content underneath.
    let area = Rect::new(0, 0, 100, 30);
    let mut frame0 = Buffer::empty(area);
    for y in 0..30 {
        frame0.set_string(
            0,
            y,
            "DASHBOARD_LEAK_SENTINEL",
            ratatui::style::Style::default(),
        );
    }
    intro.compose_intro(&mut frame0, area, &theme);
    let frame0_rendered: String = frame0.content().iter().map(|c| c.symbol()).collect();
    assert!(
        !frame0_rendered.contains("DASHBOARD_LEAK_SENTINEL"),
        "frame 0 of intro must cover the entire buffer without flashing dashboard content"
    );

    // Advance mid-intro and render
    for _ in 0..10 {
        intro.update(0.05);
    }
    let mut buf = Buffer::empty(Rect::new(0, 0, 100, 30));
    intro.compose_intro(&mut buf, Rect::new(0, 0, 100, 30), &theme);
    let rendered: String = buf.content().iter().map(|c| c.symbol()).collect();
    assert!(
        rendered.contains("Egotop") || rendered.contains("SAKURA"),
        "expected Sakura intro text to render"
    );

    // Advance past 1200ms -> intro finishes cleanly
    for _ in 0..30 {
        intro.update(0.05);
    }
    assert!(
        intro.is_finished(),
        "intro must finish after duration_ms elapses"
    );

    paths::set_active_resource_root(prev_root);
}
