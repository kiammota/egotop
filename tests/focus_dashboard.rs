use egotop::animation::{AnimationCatalog, BackgroundPipeline, TransitionPlayer};
use egotop::command::{CommandLineState, CompletionContext};
use egotop::config::{ViewMode, paths};
use egotop::lua::{LuaAnimationRuntime, load_lua_config_from_path};
use egotop::packages::{PackageManifest, audit_package_directory};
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
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::path::PathBuf;

fn focus_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("packages/focus");
    if local.is_dir() {
        local
    } else {
        manifest
            .parent()
            .expect("workspace parent")
            .join("egotop-official-packages/packages/focus")
    }
}

#[test]
fn focus_manifest_and_security_audit_verify_cleanly() {
    let root = focus_root();
    let manifest = PackageManifest::load_from_path(&root.join("manifest.toml")).unwrap();
    assert_eq!(manifest.package.name, "focus");
    assert!(root.join("egotop.lua").is_file());
    let hash = egotop::packages::compute_package_hash_dir(&root).unwrap();
    assert_eq!(hash.len(), 64);

    let report = audit_package_directory(&root).unwrap();
    assert!(
        report.is_clean(),
        "packages/focus must pass security audit cleanly, got: {:?}",
        report.violations
    );
}

#[test]
fn focus_intro_and_dashboard_render_across_terminal_sizes() {
    let root = focus_root();
    let prev_root = paths::active_resource_root_override();
    paths::set_active_resource_root(Some(root.clone()));

    let bundle = load_lua_config_from_path(&root.join("egotop.lua"))
        .expect("packages/focus/egotop.lua must load cleanly");
    let cfg = bundle.config;
    assert_eq!(cfg.general.name, "focus");
    assert!(cfg.intro.enabled);
    assert_eq!(cfg.intro.script.as_deref(), Some("animations.focus_intro"));
    assert_eq!(cfg.background.lua_effects.len(), 1);
    assert_eq!(cfg.background.lua_effects[0].name, "focus_backdrop");

    for id in [
        "system_overview",
        "cpu",
        "memory",
        "storage",
        "network",
        "processes",
    ] {
        let cont = cfg
            .ui
            .containers
            .iter()
            .find(|c| c.name == id)
            .unwrap_or_else(|| panic!("missing focus container '{id}'"));
        assert_eq!(cont.canvas.owner_id(), id);
        assert_eq!(cont.canvas.len(), 1);
        assert!(cont.canvas.nodes()[0].is_animation());
    }

    let theme = Theme::from_config(&cfg.theme);

    // 1. Intro renders frame 0 without flashing dashboard, advances, and finishes
    let mut intro = LuaAnimationRuntime::start_intro(
        "animations.focus_intro",
        100,
        30,
        24,
        2400,
        theme.clone(),
    );
    assert!(intro.is_intro());
    assert!(!intro.is_finished());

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
    let f0_dump: String = frame0.content().iter().map(|c| c.symbol()).collect();
    assert!(!f0_dump.contains("DASHBOARD_LEAK_SENTINEL"));

    for _ in 0..16 {
        intro.update(0.05);
    }
    let mut mid_buf = Buffer::empty(area);
    intro.compose_intro(&mut mid_buf, area, &theme);
    let mid_dump: String = mid_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(mid_dump.contains("F O C U S") || mid_dump.contains("EGOTOP"));

    for _ in 0..45 {
        intro.update(0.05);
    }
    assert!(intro.is_finished());

    // 2. Full dashboard renders cleanly across terminal sizes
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

    let _ = CompletionContext {
        themes: &[],
        animations: &catalog,
        layouts: &[],
        containers: &[],
    };

    for (w, h) in [(80u16, 24u16), (120u16, 36u16), (160u16, 48u16)] {
        let snap = collector.collect(w, h);
        egotop::lua::metrics::publish(&snap);
        bg_pipe.resize(w, h, &cfg.background);
        let layout = compute_dashboard_layout(Rect::new(0, 0, w, h), &cfg, ViewMode::Dashboard);
        anim_store.update_all(0.1, &layout, &cfg, &catalog);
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
        assert!(
            dump.contains("System Overview"),
            "missing System Overview at {w}x{h}"
        );
        assert!(dump.contains("CPU"), "missing CPU at {w}x{h}");
        assert!(dump.contains("Memory"), "missing Memory at {w}x{h}");
        assert!(dump.contains("Processes"), "missing Processes at {w}x{h}");
    }

    paths::set_active_resource_root(prev_root);
}
