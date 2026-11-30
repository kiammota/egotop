//! Container titles must preserve the exact casing from configuration.

use egotop::animation::{AnimationCatalog, TransitionPlayer, create_effect};
use egotop::command::CommandLineState;
use egotop::config::schema::ViewMode;
use egotop::config::{Config, EffectKind};
use egotop::config::theme_loader::ThemeEntry;
use egotop::system::SystemCollector;
use egotop::terminal::renderer::{CursorStartupState, draw_frame};
use egotop::ui::components::ComponentAnimationStore;
use egotop::ui::container::ContainerBorderConfig;
use egotop::ui::customizer::CustomizerState;
use egotop::ui::layout::compute_dashboard_layout;
use egotop::ui::theme::Theme;
use egotop::ui::typography::RevealState;
use egotop::ui::widgets::RenderContext;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

fn render_system_title_row(title: &str) -> String {
    let mut cfg = Config::default();
    if let Some(c) = cfg.ui.containers.iter_mut().find(|c| c.name == "system") {
        c.content.title = Some(title.to_string());
        c.border = Some(ContainerBorderConfig::titled(title));
        c.visible = true;
    }

    let theme = Theme::from_config(&cfg.theme);
    let area = Rect::new(0, 0, 100, 30);
    let layout = compute_dashboard_layout(area, &cfg, ViewMode::Dashboard);
    let mut collector = SystemCollector::new();
    let snapshot = collector.collect(area.width, area.height);
    let effect = create_effect(
        EffectKind::None,
        area.width,
        area.height,
        &cfg.background,
    );
    let mut anim_store = ComponentAnimationStore::new();
    let catalog = AnimationCatalog::load();
    anim_store.update_all(0.0, &layout, &cfg, &catalog);
    let transition = TransitionPlayer::new("none", &catalog, 0);
    let mut customizer = CustomizerState::default();
    let cmd_line = CommandLineState::default();
    let startup = CursorStartupState::new(false);
    let reveal = RevealState::complete();
    let themes = vec![ThemeEntry {
        name: "matrix".into(),
        theme: theme.clone(),
        source_path: None,
    }];
    let ctx = RenderContext {
        config: &cfg,
        theme: &theme,
        snapshot: &snapshot,
        reveal: &reveal,
        view_mode: ViewMode::Dashboard,
        paused: false,
        show_help: false,
        fps: 30.0,
        status_toast: None,
        transparent_bg: false,
        config_error_count: 0,
    };

    let backend = TestBackend::new(area.width, area.height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            draw_frame(
                frame,
                &cfg,
                effect.as_ref(),
                &transition,
                &anim_store,
                &mut customizer,
                &cmd_line,
                &startup,
                &themes,
                &catalog,
                &ctx,
            );
        })
        .unwrap();

    let buf = terminal.backend().buffer();
    let placed = layout.find_container("system").expect("system container");
    let y = placed.outer_rect.y;
    let mut row = String::new();
    for x in placed.outer_rect.x..placed.outer_rect.right() {
        row.push_str(buf.cell((x, y)).unwrap().symbol());
    }
    row
}

#[test]
fn uppercase_title_is_not_forced_to_lowercase() {
    let row = render_system_title_row("CPU GRAPH");
    assert!(
        row.contains("CPU GRAPH"),
        "expected uppercase title preserved, got: {row:?}"
    );
    assert!(
        !row.contains("cpu graph"),
        "must not lowercase the title: {row:?}"
    );
}

#[test]
fn mixed_case_title_is_preserved() {
    let row = render_system_title_row("Arch Linux");
    assert!(
        row.contains("Arch Linux"),
        "expected mixed case preserved, got: {row:?}"
    );
}

#[test]
fn lowercase_title_stays_lowercase() {
    let row = render_system_title_row("metrics");
    assert!(
        row.contains("metrics"),
        "expected lowercase preserved, got: {row:?}"
    );
}
