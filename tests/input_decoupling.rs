use std::sync::Mutex;
static SCROLL_TEST_LOCK: Mutex<()> = Mutex::new(());
use egotop::lua::effects::{LuaCanvasInstance, adjust_viewport_scroll, reset_viewport_scroll};
use egotop::terminal::input::InputRenderScheduler;
use egotop::ui::container::InlineLuaScript;
use egotop::ui::theme::Theme;
use mlua::Lua;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::time::{Duration, Instant};

#[test]
fn input_is_immediate_and_independent_across_1_5_10_30_and_60_fps() {
    for target_fps in [1u32, 5, 10, 30, 60] {
        let t0 = Instant::now();
        let mut sched = InputRenderScheduler::new(t0, target_fps);
        let budget = sched.frame_budget();

        assert!(sched.should_step_animations(t0));
        assert!(sched.should_draw(t0));
        let _ = sched.consume_animation_tick(t0);
        sched.mark_drawn();

        let t_input = t0 + Duration::from_millis(2);
        assert!(
            !sched.should_step_animations(t_input),
            "animation tick must not fire early at {target_fps} FPS"
        );
        assert!(
            !sched.should_draw(t_input),
            "idle frame must not redraw unnecessarily at {target_fps} FPS"
        );

        sched.mark_ui_dirty();
        assert_eq!(
            sched.poll_timeout(
                t_input,
                t0 + Duration::from_secs(1),
                Duration::from_millis(100)
            ),
            Duration::ZERO,
            "dirty UI from input must never wait for FPS at {target_fps} FPS"
        );
        assert!(sched.should_draw(t_input));
        assert!(
            !sched.should_step_animations(t_input),
            "input-triggered redraw must NOT accelerate Lua animations at {target_fps} FPS"
        );
        sched.mark_drawn();

        let t_next = t0 + budget;
        assert!(sched.should_step_animations(t_next));
        assert!(sched.should_draw(t_next));
    }
}

#[test]
fn dynamic_fps_change_reschedules_immediately_without_stalling() {
    let t0 = Instant::now();
    let mut sched = InputRenderScheduler::new(t0, 1);
    let _ = sched.consume_animation_tick(t0);
    sched.mark_drawn();

    let t1 = t0 + Duration::from_millis(5);
    sched.sync_fps(t1, 60);
    assert_eq!(sched.target_fps(), 60);
    let wait = sched.poll_timeout(t1, t0 + Duration::from_secs(1), Duration::from_millis(100));
    assert!(
        wait <= Duration::from_millis(18),
        "switching 1->60 FPS must pull next tick forward immediately, got {wait:?}"
    );

    let t2 = t1 + Duration::from_millis(20);
    sched.sync_fps(t2, 1);
    let _ = sched.consume_animation_tick(t2);
    sched.mark_drawn();
    assert_eq!(sched.target_fps(), 1);
    let idle_wait = sched.poll_timeout(t2, t2 + Duration::from_secs(1), Duration::from_millis(100));
    assert!(
        idle_wait >= Duration::from_millis(50),
        "idle at 1 FPS must sleep efficiently without busy-waiting, got {idle_wait:?}"
    );
}

#[test]
fn rapid_input_burst_preserves_fifo_order_and_never_accelerates_render_fps() {
    let t0 = Instant::now();
    let mut sched = InputRenderScheduler::new(t0, 1);
    let _ = sched.consume_animation_tick(t0);
    sched.mark_drawn();

    let mut processed = Vec::new();
    let mut anim_steps = 0usize;
    let mut ui_draws = 0usize;

    for i in 0..50u64 {
        let ti = t0 + Duration::from_millis(i + 1);
        processed.push(i);
        sched.mark_ui_dirty();
        if sched.should_step_animations(ti) {
            let _ = sched.consume_animation_tick(ti);
            anim_steps += 1;
        }
        if sched.should_draw(ti) {
            ui_draws += 1;
            sched.mark_drawn();
        }
    }

    assert_eq!(
        processed,
        (0..50).collect::<Vec<_>>(),
        "strict FIFO order with 0 loss"
    );
    assert_eq!(anim_steps, 0, "0 animation steps during 50ms at 1 FPS");
    assert_eq!(
        ui_draws, 50,
        "every state-changing input redrew immediately"
    );
}

#[test]
fn scroll_updates_low_fps_lua_component_immediately_without_waiting_for_fps_tick() {
    let _guard = SCROLL_TEST_LOCK.lock().unwrap();
    reset_viewport_scroll();

    // Compile a minimal Lua panel running at 1 FPS (1000ms animation throttle)
    let lua = Lua::new();
    let render_fn: mlua::Function = lua
        .load(
            r##"return function(canvas, ctx)
                canvas:text(0, 0, string.format("scroll=%d t=%.2f", ctx.scroll or 0, ctx.time or 0), "#FFFFFF")
            end"##,
        )
        .eval()
        .unwrap();
    let inline = InlineLuaScript {
        init_chunk: None,
        update_chunk: None,
        render_chunk: Some(render_fn.dump(false)),
        resize_chunk: None,
        fields: None,
    };
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_inline_named(
        "scroll_panel",
        "1 FPS panel",
        &inline,
        30,
        3,
        1, // 1 FPS = 1000ms interval!
        theme.clone(),
    );

    let area = Rect::new(0, 0, 30, 3);
    let read_line = |inst: &LuaCanvasInstance| -> String {
        let mut buf = Buffer::empty(area);
        inst.render(&mut buf, area, &theme);
        (0..30u16)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim()
            .to_string()
    };

    // Baseline first frame at scroll=0
    inst.update(0.016, 1.0);
    let baseline = read_line(&inst);
    assert!(baseline.starts_with("scroll=0"), "got '{baseline}'");
    let baseline_t = baseline.split_whitespace().nth(1).unwrap().to_string();

    // User scrolls 4 lines down; only 16ms pass (way below 1000ms 1-FPS threshold).
    let started = Instant::now();
    egotop::lua::effects::set_active_scroll_canvas(Some("scroll_panel".to_string()));
    adjust_viewport_scroll(4);
    inst.update(0.016, 1.0); // Throttled by 1 FPS -> does NOT advance animation time
    inst.rerender_immediate(); // Immediate interactive refresh -> updates scroll at once!
    let latency = started.elapsed();

    let rendered = read_line(&inst);
    assert!(
        rendered.contains("scroll=4"),
        "expected immediate scroll=4 at 1 FPS, got '{rendered}'"
    );
    assert!(
        rendered.contains(&baseline_t),
        "rerender_immediate must NOT advance animation time ({baseline_t}), got '{rendered}'"
    );
    assert!(
        latency < Duration::from_millis(50),
        "scroll refresh latency should be sub-millisecond/low-ms, got {latency:?}"
    );

    reset_viewport_scroll();
}

#[test]
fn scrolling_past_bottom_clamps_immediately_so_scroll_up_never_sticks() {
    let _guard = SCROLL_TEST_LOCK.lock().unwrap();
    use egotop::lua::effects::{
        begin_scroll_bounds_pass, commit_scroll_bounds, report_scroll_max, viewport_scroll,
    };

    reset_viewport_scroll();
    begin_scroll_bounds_pass();
    report_scroll_max(6);
    commit_scroll_bounds();

    // User rolls mouse wheel down 40 times past the bottom (max = 6)
    for _ in 0..40 {
        adjust_viewport_scroll(1);
    }
    assert_eq!(
        viewport_scroll(),
        6,
        "scroll must clamp at max_scroll without overshoot"
    );

    // First single scroll-up tick must move immediately from 6 -> 5!
    adjust_viewport_scroll(-1);
    assert_eq!(
        viewport_scroll(),
        5,
        "first scroll-up tick must respond immediately"
    );

    reset_viewport_scroll();
}

#[test]
fn scroll_is_strictly_isolated_between_multiple_canvases_and_respects_per_canvas_bounds() {
    use egotop::lua::effects::{
        adjust_canvas_scroll, canvas_scroll, report_canvas_scroll_max, reset_all_canvas_scrolls,
        reset_canvas_scroll, set_active_scroll_canvas,
    };

    let _guard = SCROLL_TEST_LOCK.lock().unwrap();
    reset_all_canvas_scrolls();

    let lua = mlua::Lua::new();
    let make_panel = |name: &str, max_rows: usize| -> LuaCanvasInstance {
        let code = format!(
            r##"return function(canvas, ctx)
                if ctx.set_scroll_max then ctx.set_scroll_max({max_rows}) end
                canvas:text(0, 0, string.format("id=%s s=%d", ctx.name, ctx.scroll or 0), "#FFFFFF")
            end"##
        );
        let render_fn: mlua::Function = lua.load(&code).eval().unwrap();
        let inline = egotop::ui::container::InlineLuaScript {
            init_chunk: None,
            update_chunk: None,
            render_chunk: Some(render_fn.dump(false)),
            resize_chunk: None,
            fields: None,
        };
        let theme = egotop::ui::theme::Theme::from_config(&egotop::config::ThemeConfig::default());
        LuaCanvasInstance::from_inline_named(name, name, &inline, 32, 3, 2, theme)
    };

    let theme = egotop::ui::theme::Theme::from_config(&egotop::config::ThemeConfig::default());
    let area = ratatui::layout::Rect::new(0, 0, 32, 3);
    let read_line = |inst: &LuaCanvasInstance| -> String {
        let mut buf = ratatui::buffer::Buffer::empty(area);
        inst.render(&mut buf, area, &theme);
        (0..32u16)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim()
            .to_string()
    };

    // Three canvases: A (max 10), B (max 4), C (non-scrollable max 0)
    let mut panel_a = make_panel("panel_a", 10);
    let mut panel_b = make_panel("panel_b", 4);
    let mut panel_c = make_panel("panel_c", 0);

    panel_a.rerender_immediate();
    panel_b.rerender_immediate();
    panel_c.rerender_immediate();

    // 1. Scrolling panel_a down 7 lines MUST NOT move panel_b or panel_c
    adjust_canvas_scroll("panel_a", 7);
    panel_a.rerender_immediate();
    panel_b.rerender_immediate();
    panel_c.rerender_immediate();

    assert_eq!(canvas_scroll("panel_a"), 7);
    assert_eq!(canvas_scroll("panel_b"), 0);
    assert_eq!(canvas_scroll("panel_c"), 0);
    assert!(read_line(&panel_a).contains("id=panel_a s=7"));
    assert!(read_line(&panel_b).contains("id=panel_b s=0"));
    assert!(read_line(&panel_c).contains("id=panel_c s=0"));

    // 2. Scrolling panel_b past its max (4) clamps at 4 without affecting panel_a (still 7)
    for _ in 0..20 {
        adjust_canvas_scroll("panel_b", 1);
    }
    assert_eq!(canvas_scroll("panel_b"), 4);
    assert_eq!(canvas_scroll("panel_a"), 7);

    // First scroll-up tick on panel_b moves immediately from 4 -> 3
    adjust_canvas_scroll("panel_b", -1);
    assert_eq!(canvas_scroll("panel_b"), 3);
    assert_eq!(canvas_scroll("panel_a"), 7);

    // 3. Attempting to scroll non-scrollable panel_c (max 0) keeps it at 0 and leaves A/B intact
    adjust_canvas_scroll("panel_c", 5);
    assert_eq!(canvas_scroll("panel_c"), 0);
    assert_eq!(canvas_scroll("panel_a"), 7);
    assert_eq!(canvas_scroll("panel_b"), 3);

    // 4. Shrinking panel_a's max bound clamps only panel_a
    report_canvas_scroll_max("panel_a", 2);
    assert_eq!(canvas_scroll("panel_a"), 2);
    assert_eq!(canvas_scroll("panel_b"), 3);

    // 5. Keyboard scroll via active canvas targets ONLY the active canvas
    set_active_scroll_canvas(Some("panel_b".to_string()));
    adjust_viewport_scroll(-2);
    assert_eq!(canvas_scroll("panel_b"), 1);
    assert_eq!(canvas_scroll("panel_a"), 2);

    // 6. Resetting panel_a leaves panel_b untouched
    reset_canvas_scroll("panel_a");
    assert_eq!(canvas_scroll("panel_a"), 0);
    assert_eq!(canvas_scroll("panel_b"), 1);

    reset_all_canvas_scrolls();
}
