use crate::command::CommandLineState;
use crate::config::{BorderStyle, Config, ViewMode};
use crate::render::color::{Rgba, srgb_to_linear};
use crate::system::SystemSnapshot;
use crate::ui::borders::BorderChars;
use crate::ui::components::{
    ComponentAnimationStore, blit_isolated_canvas, render_animated_to_canvas,
};
use crate::ui::container::{
    BackgroundFill, ComponentCategory, ComponentKind, ContainerBackdrop, ContainerBorderConfig,
    ContainerConfig, ContainerGradient, GradientDirection, LayoutRegion,
};
use crate::ui::layout::{ComputedLayout, PlacedContainer};
use crate::ui::theme::{Theme, blend_color, parse_color};
use crate::ui::typography::RevealState;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub struct RenderContext<'a> {
    pub config: &'a Config,
    pub theme: &'a Theme,
    pub snapshot: &'a SystemSnapshot,
    pub reveal: &'a RevealState,
    pub view_mode: ViewMode,
    pub paused: bool,
    pub show_help: bool,
    pub fps: f32,
    pub status_toast: Option<&'a str>,
    pub transparent_bg: bool,
    pub config_error_count: usize,
}

impl<'a> RenderContext<'a> {
    pub fn panel_bg(&self) -> Color {
        self.theme.panel_background
    }

    pub fn panel_style(&self) -> Style {
        Style::default()
            .fg(self.theme.text)
            .bg(self.theme.panel_background)
    }

    pub fn border_style(&self, override_color: Option<&str>) -> Style {
        let color = match override_color.map(str::trim) {
            None | Some("") | Some("inherit") | Some("default") | Some("theme") => {
                self.theme.border
            }
            Some(c) => parse_color(c, self.theme.border),
        };
        Style::default().fg(color).bg(self.theme.panel_background)
    }
}

fn to_alignment(align: crate::config::Align) -> Alignment {
    match align {
        crate::config::Align::Left => Alignment::Left,
        crate::config::Align::Center => Alignment::Center,
        crate::config::Align::Right => Alignment::Right,
    }
}

pub fn render_containers(
    frame: &mut Frame,
    layout: &ComputedLayout,
    anim_store: &ComponentAnimationStore,
    ctx: &RenderContext,
) {
    let dest = frame.buffer_mut();
    for container in &layout.containers {
        render_placed_container(dest, container, anim_store, ctx);
    }
}

fn render_placed_container(
    dest: &mut Buffer,
    placed: &PlacedContainer,
    anim_store: &ComponentAnimationStore,
    ctx: &RenderContext,
) {
    let outer = placed.outer_rect.intersection(*dest.area());
    if outer.width == 0 || outer.height == 0 {
        return;
    }

    let mut cont = placed.config.clone();
    if cont.region == LayoutRegion::Bottom && cont.kind == ComponentKind::Spinner {
        if !ctx.config.footer.enabled {
            return;
        }
        cont.content.text = Some(ctx.config.footer.text.clone());
        cont.align = ctx.config.footer.align;
        if let Some(col) = &ctx.config.footer.color {
            cont.color = Some(col.clone());
        }
        let anim = cont.animation.get_or_insert_with(Default::default);
        anim.style = ctx
            .config
            .footer
            .icon
            .clone()
            .or_else(|| ctx.config.footer.animation.clone());
        anim.fps = Some(ctx.config.footer.fps);
    }

    let style_override = ctx.config.container_styles.get(&placed.name);
    if let Some(ov) = style_override
        && let Some(fg) = &ov.foreground
    {
        cont.color = Some(fg.clone());
    }

    let eff_grad = style_override
        .and_then(|s| s.gradient.as_ref())
        .or(cont.gradient.as_ref());
    let has_grad = eff_grad.is_some();
    let opacity = style_override
        .and_then(|s| s.opacity)
        .or(cont.opacity)
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);

    let backdrop_opt = style_override
        .and_then(|s| s.backdrop.as_ref())
        .or(cont.backdrop.as_ref());

    let solid_panel_bg = match ctx.panel_bg() {
        Color::Reset if ctx.theme.background == Color::Reset => Color::Black,
        Color::Reset => ctx.theme.background,
        color => color,
    };
    let explicit_solid = match style_override.map(|s| &s.background) {
        Some(BackgroundFill::Solid(c)) => Some(parse_color(c, ctx.theme.panel_background)),
        Some(BackgroundFill::Transparent) => None,
        Some(BackgroundFill::Inherit) | None => {
            if cont.transparent {
                None
            } else {
                cont.background
                    .as_deref()
                    .map(|c| parse_color(c, solid_panel_bg))
            }
        }
    };

    let mut overlay_tint_over_backdrop: Option<(Color, f32)> = None;
    let bg = if backdrop_opt.is_some() {
        match explicit_solid {
            Some(c) if opacity < 0.999 => {
                overlay_tint_over_backdrop = Some((c, opacity));
                Color::Reset
            }
            Some(c) => apply_color_opacity(c, opacity),
            None => Color::Reset,
        }
    } else {
        match style_override.map(|s| &s.background) {
            Some(BackgroundFill::Transparent) => Color::Reset,
            Some(BackgroundFill::Solid(c)) => {
                apply_color_opacity(parse_color(c, ctx.theme.panel_background), opacity)
            }
            Some(BackgroundFill::Inherit) | None => {
                if cont.transparent {
                    Color::Reset
                } else {
                    let base = explicit_solid.unwrap_or(solid_panel_bg);
                    apply_color_opacity(base, opacity)
                }
            }
        }
    };

    if let Some(bd) = backdrop_opt {
        apply_cell_backdrop(dest, outer, bd, solid_panel_bg, overlay_tint_over_backdrop);
    }

    // `compute_dashboard_layout` resolves inheritance and style-table overrides once, before
    // both geometry and painting. The renderer consumes that resolved value without re-merging.
    let mut border = cont.border.clone().unwrap_or_default();
    if border.title.is_none() {
        border.title = cont.content.title.clone();
    }
    let (focused_id, cap_mode) = crate::lua::effects::focused_render_state();
    let is_focused = focused_id.as_deref() == Some(cont.name.as_str());
    if is_focused {
        let fb = ctx.theme.effective_focus_border();
        border.color = Some(crate::lua::canvas::color_to_hex(fb));
        if cap_mode == crate::ui::interaction::CaptureMode::Text {
            let base_title = border.title.clone().unwrap_or_else(|| cont.name.clone());
            border.title = Some(format!("{base_title} [TEXT]"));
        }
    }
    let resolved_style = border.style.unwrap_or(ctx.config.theme.border_type);
    let show_border = border.enabled && resolved_style != BorderStyle::None;

    // Paint the container's outer surface (background, gradient, border/title) inside an isolated buffer.
    let local_outer = Rect::new(0, 0, outer.width, outer.height);
    let mut outer_buf = Buffer::empty(local_outer);

    if let Some(grad) = eff_grad {
        render_gradient_bg_with_opacity(
            &mut outer_buf,
            local_outer,
            grad,
            ctx.theme.panel_background,
            opacity,
        );
    }

    if show_border && outer.width >= 2 && outer.height >= 2 {
        render_border_block_to_buf(&mut outer_buf, local_outer, &border, bg, !has_grad, ctx);
    } else {
        if !has_grad && bg != Color::Reset {
            Block::default()
                .style(Style::default().fg(ctx.theme.text).bg(bg))
                .render(local_outer, &mut outer_buf);
        }
        render_borderless_title_to_buf(&mut outer_buf, local_outer, border.title.as_deref(), ctx);
    }

    blit_buffer_strict(dest, outer, &outer_buf);

    let inner = placed.inner_rect.intersection(outer);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    // Render all container content strictly into its own isolated [0..inner.w, 0..inner.h) canvas.
    blit_isolated_canvas(dest, inner, |canvas_buf, local_inner| {
        if bg != Color::Reset {
            Block::default()
                .style(Style::default().bg(bg))
                .render(local_inner, canvas_buf);
        }
        if let Some(overlay) = anim_store.canvas_overlay(&cont.name) {
            overlay.instance.render(canvas_buf, local_inner, ctx.theme);
        }
        if !cont.canvas.is_empty() {
            cont.sync_canvas_owner();
            let _ = cont
                .canvas
                .render(canvas_buf, local_inner, bg, anim_store, ctx);
        } else if cont.inline_lua.is_some() || cont.kind == ComponentKind::Canvas {
            if anim_store.canvas_overlay(&cont.name).is_none() {
                render_animated_to_canvas(
                    canvas_buf,
                    local_inner,
                    &cont,
                    anim_store,
                    ctx.config,
                    ctx.theme,
                );
            }
        } else {
            match cont.category {
                ComponentCategory::Static => {
                    render_static_to_canvas(canvas_buf, local_inner, &cont, anim_store, ctx)
                }
                ComponentCategory::Dynamic => {
                    render_dynamic_to_canvas(canvas_buf, local_inner, &cont, ctx)
                }
                ComponentCategory::Animated => render_animated_to_canvas(
                    canvas_buf,
                    local_inner,
                    &cont,
                    anim_store,
                    ctx.config,
                    ctx.theme,
                ),
            }
        }
    });
}

fn blit_buffer_strict(dest: &mut Buffer, target: Rect, src: &Buffer) {
    let clipped = target.intersection(*dest.area());
    let max_w = clipped.width.min(src.area().width);
    let max_h = clipped.height.min(src.area().height);
    for dy in 0..max_h {
        for dx in 0..max_w {
            let s = &src[(dx, dy)];
            if s.symbol() == " " && s.bg == Color::Reset {
                continue;
            }
            if let Some(d) = dest.cell_mut((clipped.x + dx, clipped.y + dy)) {
                let preserved_bg = if s.bg == Color::Reset { d.bg } else { s.bg };
                *d = s.clone();
                d.set_bg(preserved_bg);
            }
        }
    }
}

pub fn apply_color_opacity(c: Color, opacity: f32) -> Color {
    let op = opacity.clamp(0.0, 1.0);
    if op >= 0.999 {
        return c;
    }
    match c {
        Color::Rgb(r, g, b) => Color::Rgb(
            ((r as f32) * op).round() as u8,
            ((g as f32) * op).round() as u8,
            ((b as f32) * op).round() as u8,
        ),
        other => other,
    }
}

fn ui_color_to_linear(c: Color, fallback: Rgba) -> Rgba {
    match c {
        Color::Rgb(r, g, b) => Rgba::new(
            srgb_to_linear(r as f32 / 255.0),
            srgb_to_linear(g as f32 / 255.0),
            srgb_to_linear(b as f32 / 255.0),
            1.0,
        ),
        Color::Black => Rgba::BLACK,
        Color::White => Rgba::WHITE,
        Color::DarkGray => Rgba::new(0.08, 0.08, 0.08, 1.0),
        Color::Gray => Rgba::new(0.25, 0.25, 0.25, 1.0),
        Color::Reset => fallback,
        _ => fallback,
    }
}

fn linear_to_ui_color(c: Rgba) -> Color {
    let (r, g, b) = c.to_srgb_u8();
    Color::Rgb(r, g, b)
}

/// Applies container `backdrop = { dim, blur, tint }` directly onto underlying terminal cells
/// before container border and panel text render, preserving `>= 4.5:1` contrast over animations.
pub fn apply_cell_backdrop(
    dest: &mut Buffer,
    area: Rect,
    backdrop: &ContainerBackdrop,
    fallback_bg: Color,
    overlay_tint: Option<(Color, f32)>,
) {
    let clipped = area.intersection(*dest.area());
    if clipped.width == 0 || clipped.height == 0 {
        return;
    }
    let full = *dest.area();
    let rad = (backdrop.blur as i32).clamp(0, 8);
    let pad_x0 = (clipped.x as i32 - rad).max(full.x as i32);
    let pad_y0 = (clipped.y as i32 - rad).max(full.y as i32);
    let pad_x1 = (clipped.x as i32 + clipped.width as i32 + rad - 1)
        .min(full.x as i32 + full.width as i32 - 1);
    let pad_y1 = (clipped.y as i32 + clipped.height as i32 + rad - 1)
        .min(full.y as i32 + full.height as i32 - 1);
    let pw = (pad_x1 - pad_x0 + 1).max(1) as usize;
    let ph = (pad_y1 - pad_y0 + 1).max(1) as usize;

    let fallback_lin = ui_color_to_linear(fallback_bg, Rgba::new(0.015, 0.02, 0.035, 1.0));
    let mut pad_bg = vec![fallback_lin; pw * ph];
    for py in 0..ph {
        for px in 0..pw {
            if let Some(c) = dest.cell((pad_x0 as u16 + px as u16, pad_y0 as u16 + py as u16)) {
                let bg_l = ui_color_to_linear(c.bg, fallback_lin);
                // When an underlying braille/sextant/half-block cell carries a bright fg glyph, blend
                // half its luminance into the spatial average so flashes/highlights blur evenly.
                let val = if c.symbol() != " " {
                    let fg_l = ui_color_to_linear(c.fg, bg_l);
                    bg_l.lerp_linear(fg_l, 0.35)
                } else {
                    bg_l
                };
                pad_bg[py * pw + px] = val;
            }
        }
    }

    let cw = clipped.width as usize;
    let ch = clipped.height as usize;
    let mut blurred = vec![fallback_lin; cw * ch];
    if rad > 0 {
        let mut horiz = vec![fallback_lin; cw * ph];
        for py in 0..ph {
            let row = &pad_bg[py * pw..(py + 1) * pw];
            for dx in 0..cw {
                let cx = (clipped.x as i32 + dx as i32) - pad_x0;
                let mut r_s = 0.0f32;
                let mut g_s = 0.0f32;
                let mut b_s = 0.0f32;
                let mut cnt = 0.0f32;
                for ox in -rad..=rad {
                    let sx = (cx + ox).clamp(0, pw as i32 - 1) as usize;
                    let c = row[sx];
                    r_s += c.r;
                    g_s += c.g;
                    b_s += c.b;
                    cnt += 1.0;
                }
                let inv = 1.0 / cnt;
                horiz[py * cw + dx] = Rgba::new(r_s * inv, g_s * inv, b_s * inv, 1.0);
            }
        }
        for dy in 0..ch {
            let cy = (clipped.y as i32 + dy as i32) - pad_y0;
            for dx in 0..cw {
                let mut r_s = 0.0f32;
                let mut g_s = 0.0f32;
                let mut b_s = 0.0f32;
                let mut cnt = 0.0f32;
                for oy in -rad..=rad {
                    let sy = (cy + oy).clamp(0, ph as i32 - 1) as usize;
                    let c = horiz[sy * cw + dx];
                    r_s += c.r;
                    g_s += c.g;
                    b_s += c.b;
                    cnt += 1.0;
                }
                let inv = 1.0 / cnt;
                blurred[dy * cw + dx] = Rgba::new(r_s * inv, g_s * inv, b_s * inv, 1.0);
            }
        }
    } else {
        for dy in 0..ch {
            let sy = ((clipped.y as i32 + dy as i32) - pad_y0) as usize;
            for dx in 0..cw {
                let sx = ((clipped.x as i32 + dx as i32) - pad_x0) as usize;
                blurred[dy * cw + dx] = pad_bg[sy * pw + sx];
            }
        }
    }

    let dim = backdrop.dim.clamp(0.0, 1.0);
    let keep = 1.0 - dim;
    let tint_lin = backdrop
        .tint
        .as_deref()
        .map(|s| ui_color_to_linear(parse_color(s, fallback_bg), fallback_lin));
    let ov_lin = overlay_tint.map(|(col, op)| (ui_color_to_linear(col, fallback_lin), op));

    for dy in 0..ch {
        for dx in 0..cw {
            let b = blurred[dy * cw + dx];
            let mut out = Rgba::new(b.r * keep, b.g * keep, b.b * keep, 1.0);
            if let Some(t) = tint_lin {
                let t_amt = if t.luminance() > 0.25 {
                    0.30 * keep
                } else {
                    (0.25 + dim * 0.55).clamp(0.0, 0.85)
                };
                out = out.lerp_linear(t, t_amt);
            }
            if let Some((ov, op)) = ov_lin {
                out = out.lerp_linear(ov, op.clamp(0.0, 1.0));
            }
            if let Some(cell) = dest.cell_mut((clipped.x + dx as u16, clipped.y + dy as u16)) {
                cell.set_bg(linear_to_ui_color(out));
                if cell.symbol() != " " {
                    let fg_l = ui_color_to_linear(cell.fg, out);
                    let fg_dim = fg_l.lerp_linear(out, (dim * 0.85).clamp(0.25, 0.95));
                    cell.set_fg(linear_to_ui_color(fg_dim));
                }
            }
        }
    }
}

pub fn render_gradient_bg_with_opacity(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    grad: &ContainerGradient,
    fallback: Color,
    opacity: f32,
) {
    if grad.colors.len() < 2 || area.width == 0 || area.height == 0 {
        return;
    }
    let parsed: Vec<Color> = grad
        .colors
        .iter()
        .map(|c| parse_color(c, fallback))
        .collect();
    let segments = parsed.len() - 1;

    for dy in 0..area.height {
        for dx in 0..area.width {
            let t = match grad.direction {
                GradientDirection::Horizontal => {
                    if area.width <= 1 {
                        0.0
                    } else {
                        dx as f32 / (area.width - 1) as f32
                    }
                }
                GradientDirection::Vertical => {
                    if area.height <= 1 {
                        0.0
                    } else {
                        dy as f32 / (area.height - 1) as f32
                    }
                }
            };
            let scaled = (t.clamp(0.0, 1.0)) * segments as f32;
            let idx = (scaled.floor() as usize).min(segments - 1);
            let local_t = scaled - idx as f32;
            let color =
                apply_color_opacity(blend_color(parsed[idx], parsed[idx + 1], local_t), opacity);
            if let Some(cell) = buf.cell_mut((area.x + dx, area.y + dy)) {
                cell.set_bg(color);
            }
        }
    }
}

pub fn render_border_block_to_buf(
    buf: &mut Buffer,
    area: Rect,
    border: &ContainerBorderConfig,
    bg: Color,
    clear_if_opaque: bool,
    ctx: &RenderContext,
) {
    // Explicit override only when a concrete color is set. Empty/"inherit"/"none"
    // must resolve from the active colorscheme so theme switches update all borders.
    let border_color = match border.color.as_deref().map(str::trim) {
        None | Some("") | Some("inherit") | Some("default") | Some("theme") => ctx.theme.border,
        Some(c) => parse_color(c, ctx.theme.border),
    };
    let border_chars_owned;
    let border_set = if let Some(explicit_style) = border.style {
        border_chars_owned = BorderChars::from_style(explicit_style);
        border_chars_owned.as_ratatui_set()
    } else {
        ctx.theme.borders.as_ratatui_set()
    };
    let mut b_style = Style::default().fg(border_color);
    let mut blk_style = Style::default().fg(ctx.theme.text);
    if clear_if_opaque {
        b_style = b_style.bg(bg);
        blk_style = blk_style.bg(bg);
    }
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_set(border_set)
        .border_style(b_style)
        .style(blk_style);

    if let Some(title) = &border.title
        && !title.is_empty()
    {
        // Preserve the exact casing supplied by the configuration / Lua API.
        block = block.title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(ctx.theme.primary)
                .add_modifier(Modifier::BOLD),
        ));
    }

    if clear_if_opaque && bg != Color::Reset {
        Clear.render(area, buf);
    }
    block.render(area, buf);
}

fn render_borderless_title_to_buf(
    buf: &mut Buffer,
    area: Rect,
    title: Option<&str>,
    ctx: &RenderContext,
) {
    let Some(title) = title.filter(|t| !t.is_empty()) else {
        return;
    };
    if area.width == 0 || area.height == 0 {
        return;
    }

    let (title_x, max_w) = if area.width >= 3 {
        (area.x.saturating_add(1), area.width.saturating_sub(2))
    } else {
        (area.x, area.width)
    };
    // Preserve the exact casing supplied by the configuration / Lua API.
    let title_area = Rect::new(title_x, area.y, max_w, 1);
    let span = Span::styled(
        format!(" {title} "),
        Style::default()
            .fg(ctx.theme.primary)
            .add_modifier(Modifier::BOLD),
    );
    Paragraph::new(Line::from(span)).render(title_area, buf);
}

fn render_static_to_canvas(
    buf: &mut Buffer,
    area: Rect,
    cont: &ContainerConfig,
    _anim_store: &ComponentAnimationStore,
    ctx: &RenderContext,
) {
    // Only generic text remains in Rust. Logos/greetings are pure Lua panels.
    match cont.kind {
        ComponentKind::Text => {
            if cont.content.text.is_some() {
                render_text_to_canvas(buf, area, cont, ctx);
            }
        }
        ComponentKind::Separator => render_separator_to_canvas(buf, area, cont, ctx),
        _ => {}
    }
}

fn render_header_to_canvas(
    buf: &mut Buffer,
    area: Rect,
    cont: &ContainerConfig,
    ctx: &RenderContext,
) {
    let header = &ctx.config.header;
    if !header.enabled || area.width == 0 || area.height == 0 {
        return;
    }

    let now = chrono::Local::now();
    let time = if header.show_clock {
        now.format(&ctx.config.general.time_format).to_string()
    } else {
        String::new()
    };
    let date = if header.show_date {
        now.format(&ctx.config.general.date_format).to_string()
    } else {
        String::new()
    };
    let cpu = ctx
        .snapshot
        .hardware
        .cpu
        .usage_percent
        .map(|value| format!("{value:.0}"))
        .unwrap_or_else(|| "--".to_string());
    let memory = ctx
        .snapshot
        .hardware
        .memory
        .usage_percent()
        .map(|value| format!("{value:.0}"))
        .unwrap_or_else(|| "--".to_string());
    let view = ctx.view_mode.label().to_ascii_lowercase();
    let mut indicators = view.clone();
    if ctx.paused {
        indicators.push_str(" · paused");
    }
    let fps = if header.show_fps {
        format!("{:.0}", ctx.fps)
    } else {
        String::new()
    };

    let line = if let Some(format) = header.format.as_deref() {
        format
            .replace("{name}", &ctx.config.general.name)
            .replace("{time}", &time)
            .replace("{date}", &date)
            .replace("{cpu}", &cpu)
            .replace("{mem}", &memory)
            .replace("{fps}", &fps)
            .replace("{view}", if header.show_indicators { &view } else { "" })
            .replace(
                "{indicators}",
                if header.show_indicators {
                    &indicators
                } else {
                    ""
                },
            )
            .replace("{status}", if ctx.paused { "paused" } else { "running" })
    } else {
        let mut parts = vec![ctx.config.general.name.clone()];
        if header.show_clock {
            parts.push(time);
        }
        if header.show_date {
            parts.push(date);
        }
        parts.push(format!("CPU {cpu}% · MEM {memory}%"));
        if header.show_indicators {
            parts.push(indicators);
        }
        if header.show_fps {
            parts.push(format!("{:.0} FPS", ctx.fps));
        }
        parts.join("  │  ")
    };

    // A header is deliberately a single line, even if a larger region was assigned.
    let one_line = Rect::new(area.x, area.y, area.width, 1);
    let color = header
        .color
        .as_deref()
        .or(cont.color.as_deref())
        .map(|value| parse_color(value, ctx.theme.primary))
        .unwrap_or(ctx.theme.primary);
    let align = match header.align {
        crate::config::Align::Left => Alignment::Left,
        crate::config::Align::Center => Alignment::Center,
        crate::config::Align::Right => Alignment::Right,
    };
    let visible =
        truncate_display_width(line.lines().next().unwrap_or_default(), area.width as usize);
    Paragraph::new(Line::from(Span::styled(
        visible,
        Style::default().fg(color),
    )))
    .alignment(align)
    .render(one_line, buf);
}

fn render_dynamic_to_canvas(
    buf: &mut Buffer,
    area: Rect,
    cont: &ContainerConfig,
    ctx: &RenderContext,
) {
    if cont.kind == ComponentKind::Header {
        render_header_to_canvas(buf, area, cont, ctx);
    }
    // Visual presentation for system/telemetry/hardware/cpu/memory/etc. lives in Lua.
    // Containers should use kind=Canvas with inline render or a panel script.
    // Legacy kinds intentionally render nothing so no presentation remains in Rust.
}

fn render_text_to_canvas(
    buf: &mut Buffer,
    area: Rect,
    cont: &ContainerConfig,
    ctx: &RenderContext,
) {
    let text = cont
        .content
        .text
        .as_deref()
        .unwrap_or(&ctx.config.general.message);
    // Component color is an explicit override; otherwise inherit theme text.
    let fg = cont
        .color
        .as_deref()
        .map(|c| parse_color(c, ctx.theme.text))
        .unwrap_or(ctx.theme.text);
    let bg = cont
        .background
        .as_deref()
        .map(|c| parse_color(c, ctx.panel_bg()))
        .unwrap_or_else(|| ctx.panel_bg());

    let mut span_style = Style::default().fg(fg);
    if cont.background.is_some() && bg != Color::Reset {
        span_style = span_style.bg(bg);
    }

    // Multi-line content (ASCII art, logos, preformatted blocks) must preserve
    // leading/trailing spaces and relative line offsets. Trimming + per-line
    // centering independently would crook any structured ASCII block.
    let is_multiline = text.lines().count() > 1;
    let lines: Vec<Line> = text
        .lines()
        .map(|l| Line::from(Span::styled(l.to_string(), span_style)))
        .collect();
    let align = to_alignment(cont.align);
    if is_multiline {
        // Block-aware path: no wrap/trim so glyph columns stay aligned.
        render_ascii_block(buf, area, &lines, align, span_style);
    } else {
        Paragraph::new(lines)
            .alignment(align)
            .wrap(Wrap { trim: true })
            .render(area, buf);
    }
}

/// Renders a multi-line text block while preserving the relative horizontal
/// offsets of every line (critical for ASCII art / logos). Centering and
/// right-alignment are applied to the *block* using the widest line's display
/// width, never to each line independently after trimming.
fn render_ascii_block(
    buf: &mut Buffer,
    area: Rect,
    lines: &[Line],
    align: Alignment,
    style: Style,
) {
    if area.width == 0 || area.height == 0 || lines.is_empty() {
        return;
    }
    let max_w = lines
        .iter()
        .map(|l| l.width())
        .max()
        .unwrap_or(0)
        .min(area.width as usize);
    let block_x = match align {
        Alignment::Center => area.x + (area.width.saturating_sub(max_w as u16)) / 2,
        Alignment::Right => area.x + area.width.saturating_sub(max_w as u16),
        Alignment::Left => area.x,
    };
    for (row_idx, line) in lines.iter().enumerate() {
        if row_idx as u16 >= area.height {
            break;
        }
        let y = area.y + row_idx as u16;
        // Reconstruct the plain string to preserve exact spaces.
        let raw: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let mut col = 0usize;
        for ch in raw.chars() {
            let w = ch.width().unwrap_or(1).max(1);
            if col + w > max_w {
                break;
            }
            let x = block_x + col as u16;
            if x < area.x + area.width
                && let Some(cell) = buf.cell_mut((x, y))
            {
                let mut enc = [0u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut enc));
                cell.set_style(style);
            }
            col += w;
        }
    }
}

fn render_separator_to_canvas(
    buf: &mut Buffer,
    area: Rect,
    cont: &ContainerConfig,
    ctx: &RenderContext,
) {
    let ch = cont
        .content
        .separator_char
        .as_deref()
        .and_then(|s| s.chars().next())
        .unwrap_or('─');
    let fg = cont
        .color
        .as_deref()
        .map(|c| parse_color(c, ctx.theme.border))
        .unwrap_or(ctx.theme.border);
    let bg = ctx.panel_bg();

    let style = Style::default().fg(fg).bg(bg);
    if area.height == 1 {
        let line: String = std::iter::repeat_n(ch, area.width as usize).collect();
        buf.set_stringn(area.x, area.y, &line, area.width as usize, style);
    } else {
        let x = area.x + area.width / 2;
        for y in area.y..area.bottom() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ch);
                cell.set_style(style);
            }
        }
    }
}

pub fn render_command_line(
    frame: &mut Frame,
    screen: Rect,
    cmd_state: &CommandLineState,
    ctx: &RenderContext,
) {
    if screen.height == 0 || screen.width == 0 {
        return;
    }

    let cmd_rect = Rect::new(screen.x, screen.bottom().saturating_sub(1), screen.width, 1);
    let base_bg = if ctx.transparent_bg {
        Color::Reset
    } else {
        ctx.theme.background
    };
    let bar_style = Style::default().fg(ctx.theme.text).bg(base_bg);

    // Integrate the command line directly on the absolute bottom row of the terminal
    // with no container, window, borders, title, or panel background.
    let buf = frame.buffer_mut();
    for x in cmd_rect.x..cmd_rect.right() {
        if let Some(cell) = buf.cell_mut((x, cmd_rect.y)) {
            cell.set_symbol(" ");
            cell.set_style(bar_style);
        }
    }

    if cmd_state.active {
        if cmd_state.popup_open && !cmd_state.suggestions.is_empty() && screen.height >= 2 {
            render_vim_wildmenu(frame, screen, cmd_rect.y, cmd_state, ctx, base_bg);
        }

        let mut cursor = cmd_state.cursor.min(cmd_state.buffer.len());
        while cursor > 0 && !cmd_state.buffer.is_char_boundary(cursor) {
            cursor -= 1;
        }
        let before = &cmd_state.buffer[..cursor];
        let (cursor_ch, after) = if cursor < cmd_state.buffer.len() {
            let ch = cmd_state.buffer[cursor..].chars().next().unwrap_or(' ');
            let next = cursor + ch.len_utf8();
            (ch.to_string(), &cmd_state.buffer[next..])
        } else {
            (" ".to_string(), "")
        };

        let cursor_fg = if base_bg == Color::Reset {
            Color::Black
        } else {
            base_bg
        };

        let line = Line::from(vec![
            Span::styled(
                ":",
                Style::default()
                    .fg(ctx.theme.primary)
                    .bg(base_bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(before.to_string(), bar_style),
            Span::styled(
                cursor_ch,
                Style::default()
                    .fg(cursor_fg)
                    .bg(ctx.theme.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(after.to_string(), bar_style),
        ]);
        frame.render_widget(Paragraph::new(line).style(bar_style), cmd_rect);
    } else if let Some(msg) = ctx.status_toast {
        let msg_text = truncate_display_width(msg, cmd_rect.width as usize);
        let line = Line::from(Span::styled(
            msg_text,
            Style::default().fg(ctx.theme.accent).bg(base_bg),
        ));
        frame.render_widget(Paragraph::new(line).style(bar_style), cmd_rect);
    }
}

pub fn render_command_line_with_footer(
    frame: &mut Frame,
    screen: Rect,
    _footer_rect: Option<Rect>,
    cmd_state: &CommandLineState,
    ctx: &RenderContext,
) {
    render_command_line(frame, screen, cmd_state, ctx);
}

fn render_vim_wildmenu(
    frame: &mut Frame,
    screen: Rect,
    cmd_y: u16,
    cmd_state: &CommandLineState,
    ctx: &RenderContext,
    base_bg: Color,
) {
    if cmd_y <= screen.y || screen.width < 4 {
        return;
    }

    let wild_y = cmd_y - 1;
    let wild_rect = Rect::new(screen.x, wild_y, screen.width, 1);
    let strip_style = Style::default().fg(ctx.theme.text).bg(base_bg);

    let buf = frame.buffer_mut();
    for x in wild_rect.x..wild_rect.right() {
        if let Some(cell) = buf.cell_mut((x, wild_rect.y)) {
            cell.set_symbol(" ");
            cell.set_style(strip_style);
        }
    }

    let sel = cmd_state.selected_suggestion;
    let total = cmd_state.suggestions.len();
    let max_w = wild_rect.width as usize;

    // Determine starting index so the selected suggestion stays visible in the horizontal wildmenu.
    let mut start_idx = 0usize;
    if let Some(sel_idx) = sel {
        let mut width_from_start = 0usize;
        for i in 0..=sel_idx.min(total.saturating_sub(1)) {
            width_from_start += cmd_state.suggestions[i].label.width() + 2;
        }
        while width_from_start > max_w.saturating_sub(4) && start_idx < sel_idx {
            width_from_start =
                width_from_start.saturating_sub(cmd_state.suggestions[start_idx].label.width() + 2);
            start_idx += 1;
        }
    }

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used_w = 0usize;
    if start_idx > 0 {
        spans.push(Span::styled(
            "< ",
            Style::default().fg(ctx.theme.muted).bg(base_bg),
        ));
        used_w += 2;
    }

    let hi_fg = if base_bg == Color::Reset {
        Color::Black
    } else {
        base_bg
    };

    let mut clipped_right = false;
    for (idx, item) in cmd_state.suggestions.iter().enumerate().skip(start_idx) {
        let token = format!(" {} ", item.label);
        let tw = token.width();
        if used_w + tw + 2 > max_w && !spans.is_empty() {
            clipped_right = idx < total;
            break;
        }
        let is_selected = sel == Some(idx);
        let style = if is_selected {
            Style::default()
                .fg(hi_fg)
                .bg(ctx.theme.primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ctx.theme.primary).bg(base_bg)
        };
        spans.push(Span::styled(token, style));
        used_w += tw;
    }

    if clipped_right && used_w + 2 <= max_w {
        spans.push(Span::styled(
            " >",
            Style::default().fg(ctx.theme.muted).bg(base_bg),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(strip_style),
        wild_rect,
    );

    // Optional borderless single-line description/arg hint directly above wildmenu for the selected item.
    if let Some(sel_idx) = sel
        && let Some(item) = cmd_state.suggestions.get(sel_idx)
        && wild_y > screen.y
    {
        let hint_y = wild_y - 1;
        let hint_rect = Rect::new(screen.x, hint_y, screen.width, 1);
        let buf = frame.buffer_mut();
        for x in hint_rect.x..hint_rect.right() {
            if let Some(cell) = buf.cell_mut((x, hint_rect.y)) {
                cell.set_symbol(" ");
                cell.set_style(strip_style);
            }
        }
        let hint_text = match item.expected_arg.as_deref() {
            Some(arg) if !arg.is_empty() => {
                format!(" {} {} - {}", item.label, arg, item.description)
            }
            _ => format!(" {} - {}", item.label, item.description),
        };
        let truncated = truncate_display_width(&hint_text, hint_rect.width as usize);
        let hint_line = Line::from(Span::styled(
            truncated,
            Style::default().fg(ctx.theme.muted).bg(base_bg),
        ));
        frame.render_widget(Paragraph::new(hint_line).style(strip_style), hint_rect);
    }
}
pub fn truncate_display_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let clean;
    let src = if s.contains(['\n', '\r', '\t']) {
        clean = s
            .chars()
            .map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                other => other,
            })
            .collect::<String>();
        clean.as_str()
    } else {
        s
    };

    if src.width() <= max_width {
        return src.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let limit = max_width - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in src.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > limit {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

/// Slices a single-line string into a horizontal viewport of `max_width` display columns
/// starting at `scroll_x` display columns, adding discrete `‹` / `›` indicators only on
/// edges where content is hidden. Never truncates when `total_width <= max_width` and `scroll_x == 0`.
pub fn slice_horizontal_window(s: &str, max_width: usize, scroll_x: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let clean: String = if s.contains(['\n', '\r', '\t']) {
        s.chars()
            .map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                other => other,
            })
            .collect()
    } else {
        s.to_string()
    };

    let total_w = clean.width();
    if total_w <= max_width && scroll_x == 0 {
        return clean;
    }

    let max_offset = total_w.saturating_sub(max_width);
    let offset = scroll_x.min(max_offset);
    let has_left = offset > 0;
    let has_right = offset + max_width < total_w;

    if max_width == 1 {
        return if has_left {
            "‹".to_string()
        } else if has_right {
            "›".to_string()
        } else {
            clean.chars().take(1).collect()
        };
    }

    let left_pad = usize::from(has_left);
    let right_pad = usize::from(has_right);
    if left_pad + right_pad >= max_width {
        return "‹›".chars().take(max_width).collect();
    }

    let win_start = offset + left_pad;
    let win_end = offset + max_width - right_pad;

    let mut out = String::new();
    if has_left {
        out.push('‹');
    }

    let mut col = 0usize;
    let mut emitted = 0usize;
    let body_cap = win_end - win_start;
    for ch in clean.chars() {
        let cw = ch.width().unwrap_or(0);
        if col + cw <= win_start {
            col += cw;
            continue;
        }
        if col >= win_end {
            break;
        }
        if col < win_start {
            // Wide char partially clipped on the left edge: pad with space.
            let skip = (col + cw).saturating_sub(win_start).min(body_cap - emitted);
            for _ in 0..skip {
                out.push(' ');
                emitted += 1;
            }
            col += cw;
            continue;
        }
        if emitted + cw > body_cap {
            break;
        }
        out.push(ch);
        emitted += cw;
        col += cw;
    }

    if has_right {
        while emitted < body_cap {
            out.push(' ');
            emitted += 1;
        }
        out.push('›');
    }

    out
}

pub fn pad_display_width(s: &str, width: usize) -> String {
    let mut out = truncate_display_width(s, width);
    let w = out.width();
    if w < width {
        out.push_str(&" ".repeat(width - w));
    }
    out
}

pub fn allocate_three_column_widths(
    available_width: usize,
    preferred_name_width: usize,
    min_name_width: usize,
    preferred_tag_width: usize,
) -> (usize, usize, usize) {
    if available_width == 0 {
        return (0, 0, 0);
    }

    let min_name = min_name_width.min(available_width).max(1);
    let pref_name = preferred_name_width.max(min_name).min(available_width);

    if preferred_tag_width == 0 {
        let desc_budget = available_width.saturating_sub(pref_name);
        if desc_budget >= 4 {
            return (pref_name, 0, desc_budget);
        }
        if available_width >= min_name + 4 {
            let name_w = available_width.saturating_sub(4).min(pref_name);
            return (name_w, 0, available_width - name_w);
        }
        return (available_width, 0, 0);
    }

    let tag_w = preferred_tag_width.min(available_width.saturating_sub(min_name));
    let name_w = pref_name.min(available_width.saturating_sub(tag_w));
    let desc_w = available_width.saturating_sub(name_w + tag_w);
    (name_w, tag_w, desc_w)
}

#[cfg(test)]
mod header_render_tests {
    use super::*;
    use crate::config::Config;
    use crate::system::SystemCollector;

    fn header_context<'a>(
        config: &'a Config,
        theme: &'a Theme,
        snapshot: &'a SystemSnapshot,
        reveal: &'a RevealState,
    ) -> RenderContext<'a> {
        RenderContext {
            config,
            theme,
            snapshot,
            reveal,
            view_mode: ViewMode::Dashboard,
            paused: false,
            show_help: false,
            fps: 60.0,
            status_toast: None,
            transparent_bg: true,
            config_error_count: 0,
        }
    }

    #[test]
    fn header_configuration_reaches_renderer_and_runtime_changes_are_visible() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.config({ name = "first-name" })
            egotop.header({
                enabled = true,
                format = "{name}",
                show_clock = false,
                show_date = false,
                show_indicators = false,
                color = "#123456",
                align = "right",
            })
            egotop.layout({
                containers = {
                    { id = "header", kind = "header", region = "top", height = 1 },
                },
            })
            "##,
            "header-render-integration-test",
            None,
        )
        .expect("Lua Header configuration should load");
        let mut config = bundle.config;
        let container = config
            .ui
            .containers
            .iter()
            .find(|container| container.name == "header")
            .expect("the Lua layout should register its Header")
            .clone();
        assert_eq!(container.kind, ComponentKind::Header);
        let theme = Theme::from_config(&config.theme);
        let mut collector = SystemCollector::new();
        let snapshot = collector.collect(40, 4);
        let reveal = RevealState::complete();
        let area = Rect::new(0, 0, 40, 2);
        let mut buffer = Buffer::empty(area);

        {
            let context = header_context(&config, &theme, &snapshot, &reveal);
            render_dynamic_to_canvas(&mut buffer, area, &container, &context);
        }
        let first_line = (0..40)
            .map(|x| buffer[(x, 0)].symbol())
            .collect::<Vec<_>>()
            .concat();
        assert!(first_line.ends_with("first-name"));
        assert_eq!(buffer[(30, 0)].fg, Color::Rgb(0x12, 0x34, 0x56));
        assert!(buffer[(0, 1)].symbol().trim().is_empty());

        config.general.name = "updated".into();
        let mut updated = Buffer::empty(area);
        {
            let context = header_context(&config, &theme, &snapshot, &reveal);
            render_dynamic_to_canvas(&mut updated, area, &container, &context);
        }
        let updated_line = (0..40)
            .map(|x| updated[(x, 0)].symbol())
            .collect::<Vec<_>>()
            .concat();
        assert!(updated_line.ends_with("updated"));
    }

    #[test]
    fn disabled_header_leaves_its_canvas_untouched() {
        let mut config = Config::base_default();
        config.header.enabled = false;
        let theme = Theme::from_config(&config.theme);
        let mut collector = SystemCollector::new();
        let snapshot = collector.collect(20, 2);
        let container = ContainerConfig {
            kind: ComponentKind::Header,
            ..ContainerConfig::default()
        };
        let area = Rect::new(0, 0, 20, 1);
        let mut buffer = Buffer::empty(area);
        let reveal = RevealState::complete();
        let context = header_context(&config, &theme, &snapshot, &reveal);
        render_dynamic_to_canvas(&mut buffer, area, &container, &context);
        assert!(buffer.content.iter().all(|cell| cell.symbol() == " "));
    }

    #[test]
    fn horizontal_window_never_truncates_when_fitting_and_shows_edge_markers() {
        // Fits within max_width -> returned intact without ellipsis or markers.
        assert_eq!(
            slice_horizontal_window("AMD Ryzen 9 7950X", 20, 0),
            "AMD Ryzen 9 7950X"
        );
        // Overflow at offset 0 -> only right marker `›`.
        let w0 = slice_horizontal_window("0123456789ABCDEF", 8, 0);
        assert_eq!(w0, "0123456›");
        assert!(!w0.contains('‹'));
        // Middle offset -> both `‹` and `›`.
        let w_mid = slice_horizontal_window("0123456789ABCDEF", 8, 4);
        assert_eq!(w_mid, "‹56789A›");
        // End offset -> only left marker `‹`.
        let w_end = slice_horizontal_window("0123456789ABCDEF", 8, 99);
        assert_eq!(w_end, "‹9ABCDEF");
        assert!(!w_end.contains('›'));
        // UTF-8 multi-byte / wide characters are never sliced mid-codepoint.
        let utf8 = slice_horizontal_window("✿ Arch Linux (x86_64)", 12, 2);
        assert!(utf8.starts_with('‹'));
        assert!(utf8.ends_with('›'));
    }
}
