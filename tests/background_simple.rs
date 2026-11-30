use egotop::config::Config;
use egotop::lua::load_lua_config_str;
use egotop::animation::BackgroundPipeline;
use egotop::ui::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

#[test]
fn background_api_accepts_only_color_and_opacity() {
    let bundle = load_lua_config_str(
        r##"
        egotop.background({ color = "#010203", opacity = 0.5 })
        "##,
        "bg-simple",
        None,
    )
    .unwrap();
    assert_eq!(bundle.config.background.base.color.as_deref(), Some("#010203"));
    assert!((bundle.config.background.opacity - 0.5).abs() < f32::EPSILON);
    assert!(bundle.config.background.layers.is_empty());
    assert!(bundle.config.background.enabled);
}

#[test]
fn opacity_zero_and_one_are_valid() {
    for (op, _) in [(0.0, "zero"), (1.0, "one")] {
        let code = format!(
            r##"egotop.background({{ color = "#000000", opacity = {op} }})"##
        );
        let bundle = load_lua_config_str(&code, "bg-op", None).unwrap();
        assert!((bundle.config.background.opacity - op).abs() < f32::EPSILON);
    }
}

#[test]
fn pipeline_paints_without_layers() {
    let mut cfg = Config::default();
    cfg.background.opacity = 1.0;
    cfg.background.base.color = Some("#ff0000".into());
    let theme = Theme::from_config(&cfg.theme);
    let pipe = BackgroundPipeline::from_config_and_lua(&cfg.background, &[], 20, 10, Some(&theme));
    assert_eq!(pipe.layer_count(), 0);
    let mut buf = Buffer::empty(Rect::new(0, 0, 20, 10));
    pipe.render(&mut buf, Rect::new(0, 0, 20, 10), &cfg.background, &theme);
}
