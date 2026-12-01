use egotop::animation::{
    AnimationCatalog, BackgroundEffect, BackgroundPipeline, TransitionPlayer,
};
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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("configs/sakura")
}

#[test]
fn sakura_manifest_identity_and_integrity_verify_cleanly() {
    let root = sakura_root();
    let manifest = PackageManifest::load_from_path(&root.join("manifest.toml")).unwrap();
    let lua_src = std::fs::read_to_string(root.join("egotop.lua")).unwrap();
    manifest.verify_identity_against_lua(&lua_src).unwrap();

    let rel_paths: Vec<String> = manifest.integrity.files.keys().cloned().collect();
    let actual = egotop::packages::compute_file_hashes(&root, &rel_paths).unwrap();
    assert_eq!(actual, manifest.integrity.files);
    assert_eq!(
        egotop::packages::compute_package_integrity_hash(&actual),
        manifest.integrity.hash
    );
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

    for (idx, (w, h)) in [(80u16, 24u16), (120, 36), (160, 48)].into_iter().enumerate() {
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
        assert!(dump.contains('▀'), "expected subpixel landscape at {w}x{h}");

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
