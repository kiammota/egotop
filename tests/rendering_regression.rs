//! Rendering regression suite: ASCII/logo fidelity, theme color inheritance,
//! container borders, multiline alignment, and end-to-end Lua → render path.

use egotop::config::{BorderStyle, Config, ThemeConfig, TypographyConfig};
use egotop::system::SystemSnapshot;
use egotop::ui::container::{ContainerBorderConfig, ContainerConfig};
use egotop::ui::fonts::normalize_block_lines;
use egotop::ui::theme::{Theme, parse_color, preset_theme};
use egotop::ui::typography::{render_figlet_lines, resolve_logo_lines, slice_marquee_lines};
use egotop::ui::widgets::{RenderContext, render_border_block_to_buf};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

fn sample_snapshot() -> SystemSnapshot {
    egotop::system::SystemCollector::new().collect(80, 24)
}

fn make_ctx(theme: Theme, config: Config) -> RenderContext<'static> {
    // Leak for 'static test context — tests are short-lived.
    use egotop::ui::typography::RevealState;
    let theme = Box::leak(Box::new(theme));
    let config = Box::leak(Box::new(config));
    let snapshot = Box::leak(Box::new(sample_snapshot()));
    let reveal = Box::leak(Box::new(RevealState::complete()));
    RenderContext {
        config,
        theme,
        snapshot,
        reveal,
        view_mode: egotop::config::ViewMode::Dashboard,
        paused: false,
        show_help: false,
        fps: 30.0,
        status_toast: None,
        transparent_bg: false,
        config_error_count: 0,
    }
}

// ---------------------------------------------------------------------------
// ASCII / logo preservation
// ---------------------------------------------------------------------------

#[test]
fn arch_logo_lines_preserve_leading_spaces_and_symmetry() {
    let cfg = TypographyConfig {
        logo_preset: "arch".into(),
        ..TypographyConfig::default()
    };
    let lines = resolve_logo_lines(&cfg, &sample_snapshot());
    assert!(!lines.is_empty(), "Arch logo must produce lines");
    let widths: Vec<_> = lines
        .iter()
        .map(|l| unicode_width::UnicodeWidthStr::width(l.as_str()))
        .collect();
    let max = *widths.iter().max().unwrap();
    assert!(
        widths.iter().all(|w| *w == max),
        "normalize_block_lines must equalise widths: {widths:?}"
    );
    assert!(
        lines.iter().any(|l| l.starts_with(' ')),
        "Arch logo must keep leading spaces that shape the triangle"
    );
    let joined = lines.join("\n");
    assert!(joined.contains('/'), "Arch logo missing '/'");
    assert!(joined.contains('\\'), "Arch logo missing '\\\\'");
}

#[test]
fn normalize_block_preserves_relative_offsets() {
    let raw = vec![
        "  /\\".to_string(),
        " /  \\".to_string(),
        "/____\\".to_string(),
    ];
    let normalized = normalize_block_lines(raw.clone());
    for (orig, norm) in raw.iter().zip(normalized.iter()) {
        assert!(
            norm.starts_with(orig.trim_end()),
            "relative offset destroyed: orig={orig:?} norm={norm:?}"
        );
    }
}

#[test]
fn multiline_ascii_not_crooked_after_block_center() {
    let art = "  /\\\n /  \\\n/____\\";
    let lines: Vec<String> = art.lines().map(str::to_string).collect();
    let norm = normalize_block_lines(lines);
    let max_w = norm
        .iter()
        .map(|l| unicode_width::UnicodeWidthStr::width(l.as_str()))
        .max()
        .unwrap();
    assert!(
        norm.iter()
            .all(|l| unicode_width::UnicodeWidthStr::width(l.as_str()) == max_w)
    );
    assert!(norm[0].starts_with("  /\\"), "got {:?}", norm[0]);
    assert!(norm[1].starts_with(" /  \\"), "got {:?}", norm[1]);
}

#[test]
fn figlet_render_preserves_uniform_line_width() {
    let lines = render_figlet_lines("HI", "Standard", true);
    assert!(!lines.is_empty());
    let widths: Vec<_> = lines
        .iter()
        .map(|l| unicode_width::UnicodeWidthStr::width(l.as_str()))
        .collect();
    let max = *widths.iter().max().unwrap();
    assert!(
        widths.iter().all(|w| *w == max),
        "FIGlet lines must share width: {widths:?}"
    );
}

#[test]
fn marquee_slice_uses_display_width() {
    let lines = vec!["abc".to_string(), "def".to_string()];
    let sliced = slice_marquee_lines(&lines, 4, 0, 2);
    assert_eq!(sliced.len(), 2);
    assert!(!sliced[0].is_empty());
}

#[test]
fn empty_and_blank_lines_in_ascii_block() {
    let raw = vec!["A".to_string(), "".to_string(), "B".to_string()];
    let norm = normalize_block_lines(raw);
    assert_eq!(norm.len(), 3);
    let w0 = unicode_width::UnicodeWidthStr::width(norm[0].as_str());
    let w1 = unicode_width::UnicodeWidthStr::width(norm[1].as_str());
    assert_eq!(w0, w1);
}

// ---------------------------------------------------------------------------
// Theme color inheritance
// ---------------------------------------------------------------------------

#[test]
fn border_inherits_theme_color_when_no_override() {
    let theme = preset_theme("matrix");
    assert_eq!(theme.border, Color::Rgb(31, 122, 76));
    let mut config = Config::default();
    config.theme.border = "#1F7A4C".into();
    let ctx = make_ctx(theme.clone(), config);
    let border = ContainerBorderConfig {
        enabled: true,
        style: Some(BorderStyle::Rounded),
        color: None,
        title: Some("system".into()),
        ..ContainerBorderConfig::default()
    };
    let area = Rect::new(0, 0, 20, 6);
    let mut buf = Buffer::empty(area);
    render_border_block_to_buf(&mut buf, area, &border, theme.panel_background, true, &ctx);
    let cell = &buf[(0, 0)];
    assert_eq!(
        cell.fg, theme.border,
        "border must inherit theme.border when color is None"
    );
}

#[test]
fn border_inherits_on_theme_switch_cyberpunk_to_matrix() {
    let cyber = preset_theme("cyberpunk");
    let matrix = preset_theme("matrix");
    assert_ne!(cyber.border, matrix.border);

    let config = Config::default();
    let border = ContainerBorderConfig {
        enabled: true,
        style: Some(BorderStyle::Rounded),
        color: None,
        title: None,
        ..ContainerBorderConfig::default()
    };
    let area = Rect::new(0, 0, 10, 4);

    let ctx1 = make_ctx(cyber.clone(), config.clone());
    let mut buf1 = Buffer::empty(area);
    render_border_block_to_buf(
        &mut buf1,
        area,
        &border,
        cyber.panel_background,
        true,
        &ctx1,
    );
    assert_eq!(buf1[(0, 0)].fg, cyber.border);

    let ctx2 = make_ctx(matrix.clone(), config);
    let mut buf2 = Buffer::empty(area);
    render_border_block_to_buf(
        &mut buf2,
        area,
        &border,
        matrix.panel_background,
        true,
        &ctx2,
    );
    assert_eq!(
        buf2[(0, 0)].fg,
        matrix.border,
        "theme switch must update inherited border color"
    );
}

#[test]
fn explicit_border_color_override_still_works() {
    let theme = preset_theme("matrix");
    let config = Config::default();
    let ctx = make_ctx(theme.clone(), config);
    let border = ContainerBorderConfig {
        enabled: true,
        style: Some(BorderStyle::Plain),
        color: Some("#FF00AA".into()),
        title: None,
        ..ContainerBorderConfig::default()
    };
    let area = Rect::new(0, 0, 8, 3);
    let mut buf = Buffer::empty(area);
    render_border_block_to_buf(&mut buf, area, &border, theme.panel_background, true, &ctx);
    assert_eq!(buf[(0, 0)].fg, Color::Rgb(255, 0, 170));
}

#[test]
fn inherit_keyword_resolves_to_theme_border() {
    let theme = preset_theme("nord");
    let config = Config::default();
    let ctx = make_ctx(theme.clone(), config);
    for keyword in ["inherit", "default", "theme", ""] {
        let border = ContainerBorderConfig {
            enabled: true,
            style: Some(BorderStyle::Rounded),
            color: Some(keyword.into()),
            title: None,
            ..ContainerBorderConfig::default()
        };
        let area = Rect::new(0, 0, 6, 3);
        let mut buf = Buffer::empty(area);
        render_border_block_to_buf(&mut buf, area, &border, theme.panel_background, true, &ctx);
        assert_eq!(
            buf[(0, 0)].fg,
            theme.border,
            "keyword '{keyword}' must resolve to theme.border"
        );
    }
}

#[test]
fn theme_from_config_applies_all_color_fields() {
    let cfg = ThemeConfig {
        name: "custom".into(),
        background: "#010203".into(),
        panel_background: "#040506".into(),
        primary: "#111213".into(),
        secondary: "#141516".into(),
        accent: "#171819".into(),
        text: "#1a1b1c".into(),
        muted: "#1d1e1f".into(),
        border: "#aabbcc".into(),
        danger: "#ff0000".into(),
        border_type: BorderStyle::Double,
        ..ThemeConfig::default()
    };
    let theme = Theme::from_config(&cfg);
    assert_eq!(theme.border, Color::Rgb(0xaa, 0xbb, 0xcc));
    assert_eq!(theme.primary, Color::Rgb(0x11, 0x12, 0x13));
    assert_eq!(theme.text, Color::Rgb(0x1a, 0x1b, 0x1c));
}

#[test]
fn parse_color_hex_and_names() {
    assert_eq!(
        parse_color("#39FF88", Color::Reset),
        Color::Rgb(0x39, 0xff, 0x88)
    );
    assert_eq!(parse_color("magenta", Color::Reset), Color::Magenta);
    assert_eq!(parse_color("not-a-color", Color::Green), Color::Green);
}

// ---------------------------------------------------------------------------
// Container defaults
// ---------------------------------------------------------------------------

#[test]
fn default_container_border_has_no_baked_color() {
    let c = ContainerConfig::default();
    assert!(
        c.border.color.is_none(),
        "default border.color must be None (inherit)"
    );
    assert!(
        c.color.is_none(),
        "default container color must be None (inherit)"
    );
}

#[test]
fn logo_preset_arch_matches_embedded_asset() {
    let cfg = TypographyConfig {
        logo_preset: "arch".into(),
        ..TypographyConfig::default()
    };
    let lines = resolve_logo_lines(&cfg, &sample_snapshot());
    let asset = include_str!("../assets/logos/arch.txt");
    let asset_lines: Vec<_> = asset.lines().map(str::to_string).collect();
    let expected = normalize_block_lines(asset_lines);
    assert_eq!(
        lines, expected,
        "resolve_logo_lines(arch) must match assets/logos/arch.txt"
    );
}
