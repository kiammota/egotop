//! M0 Headless Baseline & Kernel Viability Benchmark Harness
//!
//! Run in release mode:
//!   cargo test --release --test render_v2_bench -- --ignored --nocapture

use egotop::animation::{AnimationCatalog, BackgroundPipeline, TransitionPlayer};
use egotop::command::CommandLineState;
use egotop::config::{ViewMode, paths};
use egotop::lua::{LuaAnimationRuntime, load_lua_config_from_path};
use egotop::system::SystemCollector;
use egotop::terminal::renderer::{CursorStartupState, draw_frame_with_lua};
use egotop::ui::components::ComponentAnimationStore;
use egotop::ui::customizer::CustomizerState;
use egotop::ui::theme::Theme;
use egotop::ui::typography::RevealState;
use egotop::ui::widgets::RenderContext;
use mlua::Lua;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

fn cyber_rain_root() -> Option<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest_dir.join("packages/cyber-rain");
    if local.is_dir() {
        return Some(local);
    }
    let sibling = manifest_dir
        .parent()?
        .join("egotop-official-packages/packages/cyber-rain");
    sibling.is_dir().then_some(sibling)
}

fn stats_ms(samples: &[f64]) -> (f64, f64, f64) {
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    let min = s.first().copied().unwrap_or(0.0);
    let mean = s.iter().sum::<f64>() / (s.len().max(1) as f64);
    let p95_idx = ((s.len() as f64) * 0.95).floor() as usize;
    let p95 = s
        .get(p95_idx.min(s.len().saturating_sub(1)))
        .copied()
        .unwrap_or(mean);
    (min, mean, p95)
}

/// Estimates ANSI SGR + glyph bytes emitted between two ratatui frames.
fn estimate_ansi_bytes(prev: Option<&Buffer>, curr: &Buffer) -> usize {
    let area = *curr.area();
    let mut bytes = 0usize;
    let mut last_fg: Option<Color> = None;
    let mut last_bg: Option<Color> = None;
    let mut last_x: Option<u16> = None;
    let mut last_y: Option<u16> = None;

    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let c = &curr[(x, y)];
            if let Some(p) = prev {
                let pc = &p[(x, y)];
                if c.symbol() == pc.symbol()
                    && c.fg == pc.fg
                    && c.bg == pc.bg
                    && c.modifier == pc.modifier
                {
                    continue;
                }
            }
            let contiguous = last_y == Some(y) && last_x.is_some_and(|lx| lx + 1 == x);
            if !contiguous {
                // ESC[row;colH (~8 bytes avg)
                bytes += 8;
            }
            if last_fg != Some(c.fg) {
                bytes += match c.fg {
                    Color::Rgb(_, _, _) => 19,
                    Color::Reset => 4,
                    _ => 5,
                };
                last_fg = Some(c.fg);
            }
            if last_bg != Some(c.bg) {
                bytes += match c.bg {
                    Color::Rgb(_, _, _) => 19,
                    Color::Reset => 4,
                    _ => 5,
                };
                last_bg = Some(c.bg);
            }
            bytes += c.symbol().len();
            last_x = Some(x);
            last_y = Some(y);
        }
    }
    bytes
}

#[test]
#[ignore = "M0 release benchmark"]
fn m0_cyber_rain_baseline_and_viability_prototypes() {
    let sizes = [(80u16, 24u16), (190u16, 50u16), (300u16, 80u16)];

    // -------------------------------------------------------------------------
    // PART 1: Cyber-Rain current baseline across 80x24, 190x50, 300x80
    // -------------------------------------------------------------------------
    if let Some(root) = cyber_rain_root() {
        println!("\n=== PART 1: CYBER-RAIN BASELINE ({}) ===", root.display());
        let prev_root = paths::active_resource_root_override();
        paths::set_active_resource_root(Some(root.clone()));

        let bundle = load_lua_config_from_path(&root.join("egotop.lua")).unwrap();
        let cfg = bundle.config;
        let theme = Theme::from_config(&cfg.theme);
        let catalog = AnimationCatalog::load();
        let mut collector = SystemCollector::new();

        for &(w, h) in &sizes {
            let mut bg_pipe = BackgroundPipeline::from_config_and_lua(
                &cfg.background,
                &cfg.background.lua_effects,
                w,
                h,
                Some(&theme),
            );
            let mut anim_store = ComponentAnimationStore::new();
            let snap = collector.collect(w, h);
            let layout = egotop::ui::layout::compute_dashboard_layout(
                Rect::new(0, 0, w, h),
                &cfg,
                ViewMode::Dashboard,
            );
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

            let mut bg_only_ms = Vec::new();
            let mut full_dash_ms = Vec::new();
            let mut prev_buf: Option<Buffer> = None;
            let mut diff_bytes = Vec::new();

            let mut bg_scratch = Buffer::empty(Rect::new(0, 0, w, h));
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();

            for f in 0..25 {
                let dt = 1.0 / 24.0;
                // Measure background update + render alone
                let t0 = Instant::now();
                bg_pipe.update(dt, &cfg.background);
                bg_scratch.reset();
                bg_pipe.render(
                    &mut bg_scratch,
                    Rect::new(0, 0, w, h),
                    &cfg.background,
                    &theme,
                );
                let bg_dt = t0.elapsed().as_secs_f64() * 1000.0;

                // Measure full dashboard frame (bg + panels + draw_frame)
                let t1 = Instant::now();
                anim_store.update_all(dt, &layout, &cfg, &catalog);
                term.draw(|frame| {
                    draw_frame_with_lua(
                        frame,
                        &cfg,
                        &bg_pipe,
                        &transition,
                        None,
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
                let full_dt = t1.elapsed().as_secs_f64() * 1000.0;

                if f >= 5 {
                    bg_only_ms.push(bg_dt);
                    full_dash_ms.push(full_dt);
                    let cur = term.backend().buffer();
                    diff_bytes.push(estimate_ansi_bytes(prev_buf.as_ref(), cur) as f64);
                    prev_buf = Some(cur.clone());
                }
            }

            // Also measure Intro scenes (Scenes 1..5 sampled)
            let mut intro_ms = Vec::new();
            let intro_script = cfg.intro.script.as_deref().expect("cyber-rain has intro");
            let mut intro_rt = LuaAnimationRuntime::start_intro(
                intro_script,
                w,
                h,
                30,
                cfg.intro.duration_ms,
                theme.clone(),
            );
            let mut intro_buf = Buffer::empty(Rect::new(0, 0, w, h));
            for f in 0..25 {
                let t0 = Instant::now();
                intro_rt.update(0.45);
                intro_buf.reset();
                intro_rt.render(&mut intro_buf, Rect::new(0, 0, w, h));
                let dt_ms = t0.elapsed().as_secs_f64() * 1000.0;
                if f >= 3 {
                    intro_ms.push(dt_ms);
                }
            }

            let (b_min, b_mean, b_p95) = stats_ms(&bg_only_ms);
            let (d_min, d_mean, d_p95) = stats_ms(&full_dash_ms);
            let (i_min, i_mean, i_p95) = stats_ms(&intro_ms);
            let (_, bytes_mean, bytes_p95) = stats_ms(&diff_bytes);
            println!(
                "  {w:>3}x{h:<2} | bg: mean={b_mean:.3}ms (min={b_min:.3}, p95={b_p95:.3}) | dash: mean={d_mean:.3}ms (min={d_min:.3}, p95={d_p95:.3}) | intro: mean={i_mean:.3}ms (min={i_min:.3}, p95={i_p95:.3}) | diff={bytes_mean:.0} B (p95={bytes_p95:.0} B)"
            );
        }

        paths::set_active_resource_root(prev_root);
    } else {
        println!("Skipping PART 1: cyber-rain not found next to repo");
    }

    // -------------------------------------------------------------------------
    // PART 2: Viability Prototypes across subpixel Braille resolutions
    //   80x24  -> 160x96   =  15,360 px
    //   190x50 -> 380x200  =  76,000 px
    //   300x80 -> 600x320  = 192,000 px
    // -------------------------------------------------------------------------
    println!("\n=== PART 2: VIABILITY PROTOTYPES ===");
    for &(w, h) in &sizes {
        let pw = (w as usize) * 2;
        let ph = (h as usize) * 4;
        let npx = pw * ph;

        // --- Prototype 1: Per-pixel Lua callback ---
        let lua = Lua::new();
        let instr_counter = Arc::new(AtomicU64::new(0));
        let counter_hook = Arc::clone(&instr_counter);
        let _ = lua.set_hook(
            mlua::HookTriggers::new().every_nth_instruction(1000),
            move |_, _| {
                counter_hook.fetch_add(1000, Ordering::Relaxed);
                Ok(mlua::VmState::Continue)
            },
        );
        let shader_fn: mlua::Function = lua
            .load(
                r#"
                local sqrt, exp, sin = math.sqrt, math.exp, math.sin
                return function(u, v, t)
                    local dx = u - 0.35
                    local dy = v - 0.30
                    local glow = exp(-sqrt(dx * dx + dy * dy) * 6.0)
                    local wave = 0.5 + 0.5 * sin(u * 12.0 + t) * sin(v * 9.0 - t * 0.7)
                    local r = 0.04 * (1.0 - v) + 0.85 * v + glow * 1.0 + wave * 0.08
                    local g = 0.03 * (1.0 - v) + 0.35 * v + glow * 0.7 + wave * 0.05
                    local b = 0.12 * (1.0 - v) + 0.40 * v + glow * 0.4 + wave * 0.10
                    return r, g, b
                end
                "#,
            )
            .eval()
            .unwrap();

        let mut p1_buf = vec![0.0f32; npx * 4];
        let mut p1_ms = Vec::new();
        let mut p1_instrs = 0u64;
        let runs = if npx > 80_000 { 2 } else { 5 };
        for iter in 0..runs {
            instr_counter.store(0, Ordering::Relaxed);
            let t0 = Instant::now();
            let inv_w = 1.0 / (pw as f64);
            let inv_h = 1.0 / (ph as f64);
            for py in 0..ph {
                let v = (py as f64 + 0.5) * inv_h;
                for px in 0..pw {
                    let u = (px as f64 + 0.5) * inv_w;
                    let (r, g, b): (f32, f32, f32) = shader_fn.call((u, v, 1.5f64)).unwrap();
                    let o = (py * pw + px) * 4;
                    p1_buf[o] = r;
                    p1_buf[o + 1] = g;
                    p1_buf[o + 2] = b;
                    p1_buf[o + 3] = 1.0;
                }
            }
            p1_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            if iter == runs - 1 {
                p1_instrs = instr_counter.load(Ordering::Relaxed);
            }
        }
        let (_, p1_mean, _) = stats_ms(&p1_ms);

        // --- Prototype 2: Compiled expression bytecode in Rust (Scalar 1T vs Parallel Threads) ---
        #[derive(Clone, Copy)]
        enum Op {
            LoadU(usize),
            LoadV(usize),
            Const(usize, f32),
            Sub(usize, usize, usize),
            Mul(usize, usize, usize),
            Add(usize, usize, usize),
            Sqrt(usize, usize),
            Exp(usize, usize),
            Sin(usize, usize),
        }
        // Same exact mathematical formula compiled once into flat register bytecode!
        let program = [
            Op::LoadU(0),
            Op::LoadV(1),
            Op::Const(2, 0.35),
            Op::Const(3, 0.30),
            Op::Sub(4, 0, 2), // dx = u - 0.35
            Op::Sub(5, 1, 3), // dy = v - 0.30
            Op::Mul(6, 4, 4), // dx^2
            Op::Mul(7, 5, 5), // dy^2
            Op::Add(8, 6, 7),
            Op::Sqrt(9, 8), // len
            Op::Const(10, -6.0),
            Op::Mul(11, 9, 10),
            Op::Exp(12, 11), // glow
            Op::Const(13, 12.0),
            Op::Mul(14, 0, 13),
            Op::Const(15, 1.5),
            Op::Add(16, 14, 15),
            Op::Sin(17, 16), // sin(u*12+t)
            Op::Const(18, 9.0),
            Op::Mul(19, 1, 18),
            Op::Const(20, -1.05),
            Op::Add(21, 19, 20),
            Op::Sin(22, 21), // sin(v*9-0.7t)
            Op::Mul(23, 17, 22),
            Op::Const(24, 0.5),
            Op::Mul(25, 23, 24),
            Op::Add(26, 25, 24), // wave
        ];

        #[inline(never)]
        fn eval_row(ops: &[Op], row_out: &mut [f32], py: usize, pw: usize, ph: usize) {
            let v = (py as f32 + 0.5) / (ph as f32);
            let inv_w = 1.0 / (pw as f32);
            for (px, dst) in row_out.chunks_exact_mut(4).enumerate() {
                let u = (px as f32 + 0.5) * inv_w;
                let mut regs = [0.0f32; 32];
                for &op in ops {
                    match op {
                        Op::LoadU(d) => regs[d] = u,
                        Op::LoadV(d) => regs[d] = v,
                        Op::Const(d, c) => regs[d] = c,
                        Op::Sub(d, a, b) => regs[d] = regs[a] - regs[b],
                        Op::Mul(d, a, b) => regs[d] = regs[a] * regs[b],
                        Op::Add(d, a, b) => regs[d] = regs[a] + regs[b],
                        Op::Sqrt(d, a) => regs[d] = regs[a].sqrt(),
                        Op::Exp(d, a) => regs[d] = regs[a].exp(),
                        Op::Sin(d, a) => regs[d] = regs[a].sin(),
                    }
                }
                let glow = regs[12];
                let wave = regs[26];
                let iv = 1.0 - v;
                dst[0] = 0.04 * iv + 0.85 * v + glow + wave * 0.08;
                dst[1] = 0.03 * iv + 0.35 * v + glow * 0.7 + wave * 0.05;
                dst[2] = 0.12 * iv + 0.40 * v + glow * 0.4 + wave * 0.10;
                dst[3] = 1.0;
            }
        }

        let mut p2_buf = vec![0.0f32; npx * 4];
        let mut p2_1t = Vec::new();
        for f in 0..30 {
            let t0 = Instant::now();
            for (py, row) in p2_buf.chunks_exact_mut(pw * 4).enumerate() {
                eval_row(&program, row, py, pw, ph);
            }
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            if f >= 5 {
                p2_1t.push(dt);
            }
        }
        let (_, p2_1t_mean, _) = stats_ms(&p2_1t);

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let mut p2_mt = Vec::new();
        for f in 0..30 {
            let t0 = Instant::now();
            let rows_per = (ph / threads).max(1);
            std::thread::scope(|s| {
                for (chunk_idx, chunk) in p2_buf.chunks_mut(rows_per * pw * 4).enumerate() {
                    let y_start = chunk_idx * rows_per;
                    s.spawn(move || {
                        for (dy, row) in chunk.chunks_exact_mut(pw * 4).enumerate() {
                            eval_row(&program, row, y_start + dy, pw, ph);
                        }
                    });
                }
            });
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            if f >= 5 {
                p2_mt.push(dt);
            }
        }
        let (_, p2_mt_mean, _) = stats_ms(&p2_mt);

        // --- Prototype 3: Hybrid (Lua uniform table + compiled kernel + half-block encode to Buffer) ---
        let hybrid_lua = Lua::new();
        let u_counter = Arc::new(AtomicU64::new(0));
        let uc_hook = Arc::clone(&u_counter);
        let _ = hybrid_lua.set_hook(
            mlua::HookTriggers::new().every_nth_instruction(100),
            move |_, _| {
                uc_hook.fetch_add(100, Ordering::Relaxed);
                Ok(mlua::VmState::Continue)
            },
        );
        let frame_fn: mlua::Function = hybrid_lua
            .load("return function(t) return { 0.35 + 0.1 * math.sin(t), 0.30 } end")
            .eval()
            .unwrap();
        let half_h = (h as usize) * 2;
        let half_w = w as usize;
        let mut h_px = vec![0.0f32; half_w * half_h * 4];
        let mut out_buf = Buffer::empty(Rect::new(0, 0, w, h));
        let mut p3_ms = Vec::new();
        for f in 0..30 {
            let t0 = Instant::now();
            let _uniforms: mlua::Table = frame_fn.call(f as f64 * 0.03).unwrap();
            let rows_per = (half_h / threads).max(1);
            std::thread::scope(|s| {
                for (chunk_idx, chunk) in h_px.chunks_mut(rows_per * half_w * 4).enumerate() {
                    let y_start = chunk_idx * rows_per;
                    s.spawn(move || {
                        for (dy, row) in chunk.chunks_exact_mut(half_w * 4).enumerate() {
                            eval_row(&program, row, y_start + dy, half_w, half_h);
                        }
                    });
                }
            });
            // Half-block encode (1x2 subcells per terminal cell -> truecolor fg + bg)
            for cy in 0..(h as usize) {
                for cx in 0..(w as usize) {
                    let top_i = ((cy * 2) * half_w + cx) * 4;
                    let bot_i = ((cy * 2 + 1) * half_w + cx) * 4;
                    let fg = Color::Rgb(
                        (h_px[top_i].clamp(0.0, 1.0) * 255.0) as u8,
                        (h_px[top_i + 1].clamp(0.0, 1.0) * 255.0) as u8,
                        (h_px[top_i + 2].clamp(0.0, 1.0) * 255.0) as u8,
                    );
                    let bg = Color::Rgb(
                        (h_px[bot_i].clamp(0.0, 1.0) * 255.0) as u8,
                        (h_px[bot_i + 1].clamp(0.0, 1.0) * 255.0) as u8,
                        (h_px[bot_i + 2].clamp(0.0, 1.0) * 255.0) as u8,
                    );
                    out_buf[(cx as u16, cy as u16)]
                        .set_symbol("▀")
                        .set_fg(fg)
                        .set_bg(bg);
                }
            }
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            if f >= 5 {
                p3_ms.push(dt);
            }
        }
        let (_, p3_mean, _) = stats_ms(&p3_ms);
        let hyb_bytes = estimate_ansi_bytes(None, &out_buf);

        println!(
            "  {w:>3}x{h:<2} ({pw}x{ph}={npx} px) | P1 Lua-per-px: {p1_mean:.2}ms (~{p1_instrs} lua instrs) | P2 Kernel-1T: {p2_1t_mean:.3}ms | P2 Kernel-{threads}T: {p2_mt_mean:.3}ms ({:.1}x vs P1) | P3 Hybrid+HalfBlock: {p3_mean:.3}ms (~{hyb_bytes} B cold)",
            p1_mean / p2_mt_mean.max(1e-6)
        );
    }
}
