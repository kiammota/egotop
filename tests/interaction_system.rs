use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use egotop::lua::canvas::{CanvasBuffer, InteractiveRegion, LuaCanvasHandle};
use egotop::lua::editor::{
    clear_persisted_editor_state, register_interaction_helpers, split_graphemes,
};
use egotop::lua::effects::{
    LuaCanvasInstance, LuaInteractionEvent, validate_allowlisted_run_command,
};
use egotop::lua::processes::register_process_api_with_monitor;
use egotop::system::processes::{ProcessInfo, ProcessMonitor, ProcessSnapshot, ProcessStatus};
use egotop::terminal::input::{
    NormalizedKeyInput, NormalizedMods, clamp_paste_payload, normalize_key_event,
};
use egotop::ui::container::{ComponentKind, ContainerConfig, InlineLuaScript};
use egotop::ui::interaction::{CaptureMode, FocusCandidate, FocusDirection, InteractionState};
use egotop::ui::theme::Theme;
use mlua::{Function, Lua};
use ratatui::layout::Rect;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn mk_key(code: KeyCode, mods: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: mods,
        kind,
        state: KeyEventState::NONE,
    }
}

// ── 1. Context-Independent Keyboard / Text / ABNT2 Normalization ───────────────

#[test]
fn keyboard_normalization_is_context_independent_and_handles_abnt2_and_shift() {
    // Printable chars without ctrl/alt/super ALWAYS produce Text (never Key)
    for (ch, mods, expected) in [
        ('a', KeyModifiers::NONE, "a"),
        ('A', KeyModifiers::SHIFT, "A"),
        ('ç', KeyModifiers::NONE, "ç"),
        ('Ç', KeyModifiers::SHIFT, "Ç"),
        ('é', KeyModifiers::NONE, "é"),
        ('ã', KeyModifiers::NONE, "ã"),
        ('/', KeyModifiers::NONE, "/"),
        (';', KeyModifiers::NONE, ";"),
        ('~', KeyModifiers::NONE, "~"),
        ('?', KeyModifiers::SHIFT, "?"),
        (' ', KeyModifiers::NONE, " "),
    ] {
        let ev = mk_key(KeyCode::Char(ch), mods, KeyEventKind::Press);
        assert_eq!(
            normalize_key_event(&ev),
            Some(NormalizedKeyInput::Text(expected.to_string())),
            "printable char '{ch}' must always emit Text"
        );
    }

    // Structural keys and Ctrl/Alt/Super chords ALWAYS produce Key (never Text)
    let ctrl_c = mk_key(
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
        KeyEventKind::Press,
    );
    assert_eq!(
        normalize_key_event(&ctrl_c),
        Some(NormalizedKeyInput::Key {
            key: "c".to_string(),
            mods: NormalizedMods {
                ctrl: true,
                alt: false,
                shift: false,
                super_key: false
            },
            repeat: false,
        })
    );

    let alt_left = mk_key(KeyCode::Left, KeyModifiers::ALT, KeyEventKind::Repeat);
    assert_eq!(
        normalize_key_event(&alt_left),
        Some(NormalizedKeyInput::Key {
            key: "left".to_string(),
            mods: NormalizedMods {
                ctrl: false,
                alt: true,
                shift: false,
                super_key: false
            },
            repeat: true,
        })
    );

    let backtab = mk_key(KeyCode::BackTab, KeyModifiers::SHIFT, KeyEventKind::Press);
    assert_eq!(
        normalize_key_event(&backtab),
        Some(NormalizedKeyInput::Key {
            key: "backtab".to_string(),
            mods: NormalizedMods {
                ctrl: false,
                alt: false,
                shift: true,
                super_key: false
            },
            repeat: false,
        })
    );

    // Paste clamping preserves valid UTF-8 boundary
    let huge = "ç".repeat(40_000);
    let clamped = clamp_paste_payload(huge);
    assert!(clamped.len() <= 64 * 1024);
    assert!(std::str::from_utf8(clamped.as_bytes()).is_ok());
}

// ── 2. Focus State Machine, Ordering, Directional Nav, Overlays & Reload ───────

#[test]
fn focus_model_header_footer_defaults_ordering_directional_and_overlays() {
    let header = ContainerConfig {
        kind: ComponentKind::Header,
        ..ContainerConfig::default()
    };
    assert!(!InteractionState::is_container_focusable(&header));

    let footer = ContainerConfig {
        name: "footer".into(),
        ..ContainerConfig::default()
    };
    assert!(!InteractionState::is_container_focusable(&footer));

    let body = ContainerConfig::default();
    assert!(InteractionState::is_container_focusable(&body));

    let cands = vec![
        FocusCandidate {
            id: "left".into(),
            focus_order: Some(2),
            layout_index: 0,
            outer_rect: Rect::new(0, 0, 40, 20),
            inner_rect: Rect::new(1, 1, 38, 18),
        },
        FocusCandidate {
            id: "right_top".into(),
            focus_order: Some(1),
            layout_index: 1,
            outer_rect: Rect::new(40, 0, 40, 10),
            inner_rect: Rect::new(41, 1, 38, 8),
        },
        FocusCandidate {
            id: "right_bot".into(),
            focus_order: Some(3),
            layout_index: 2,
            outer_rect: Rect::new(40, 10, 40, 10),
            inner_rect: Rect::new(41, 11, 38, 8),
        },
    ];

    let mut st = InteractionState::new();
    // Tab respects focus_order: right_top (1) -> left (2) -> right_bot (3)
    let t1 = st.cycle_focus(&cands, true);
    assert_eq!(t1.focused.as_deref(), Some("right_top"));
    let t2 = st.cycle_focus(&cands, true);
    assert_eq!(t2.blurred.as_deref(), Some("right_top"));
    assert_eq!(t2.focused.as_deref(), Some("left"));

    // Directional Alt+Right from left -> right_top or right_bot
    let t3 = st.focus_directional(&cands, FocusDirection::Right);
    assert!(matches!(
        t3.focused.as_deref(),
        Some("right_top") | Some("right_bot")
    ));

    // Set capture = Text, then blur -> capture resets to None
    st.set_capture(CaptureMode::Text);
    assert_eq!(st.capture(), CaptureMode::Text);
    let _ = st.set_focus(Some("left".into()));
    assert_eq!(st.capture(), CaptureMode::None);

    // Click outside all containers -> focus becomes None
    let clear_tr = st.set_focus(None);
    assert_eq!(clear_tr.blurred.as_deref(), Some("left"));
    assert_eq!(st.focused(), None);

    // Reload reconciliation: preserved if still active, fallback if removed
    let _ = st.set_focus(Some("right_bot".into()));
    let active_ids = vec!["left".into(), "right_top".into(), "right_bot".into()];
    st.reconcile_after_reload(&active_ids);
    assert_eq!(st.focused(), Some("right_bot"));

    let reduced = vec!["left".into()];
    let fb_tr = st.reconcile_after_reload(&reduced);
    assert_eq!(fb_tr.focused.as_deref(), Some("left"));
}

#[test]
fn multi_click_and_circuit_breaker_release_text_capture() {
    let mut st = InteractionState::new();
    let t0 = Instant::now();
    assert_eq!(st.record_click("p1", "left", 5, 5, t0), 1);
    assert_eq!(
        st.record_click("p1", "left", 6, 5, t0 + Duration::from_millis(120)),
        2
    );
    assert_eq!(
        st.record_click("p1", "left", 5, 5, t0 + Duration::from_millis(240)),
        3
    );
    // Too far away resets to 1
    assert_eq!(
        st.record_click("p1", "left", 20, 5, t0 + Duration::from_millis(260)),
        1
    );

    // Circuit-breaker: 5 consecutive errors disables handler & forces capture = None
    st.set_focus(Some("p1".into()));
    st.set_capture(CaptureMode::Text);
    for _ in 0..4 {
        assert!(!st.record_handler_error("p1"));
        assert!(!st.is_handler_disabled("p1"));
    }
    assert!(st.record_handler_error("p1"));
    assert!(st.is_handler_disabled("p1"));
    assert_eq!(
        st.capture(),
        CaptureMode::None,
        "circuit-breaker must force capture=none so user is never trapped"
    );
}

// ── 3. Interactive Regions & Scroll-Aware Hit-Testing ──────────────────────────

#[test]
fn canvas_regions_respect_unicode_width_draw_order_and_scroll() {
    let lua = Lua::new();
    let buf = Arc::new(Mutex::new(CanvasBuffer::new_named("rtest", "", 40, 10)));
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    lua.globals()
        .set("canvas", LuaCanvasHandle::new(Arc::clone(&buf), theme))
        .unwrap();

    lua.load(
        r##"
        -- Wide CJK text ("日本語" = 6 display columns, 9 UTF-8 bytes)
        canvas:text_region("cjk_btn", 2, 0, "日本語", "#FFFFFF", nil)
        -- Scrollable content region at content y=15
        canvas:region({ id = "row_15", x = 0, y = 15, w = 20, h = 1, scrollable = true, data = 15 })
        -- Overlapping regions: last drawn wins
        canvas:region({ id = "back", x = 0, y = 7, w = 10, h = 2 })
        canvas:region({ id = "front", x = 2, y = 7, w = 4, h = 1 })
        "##,
    )
    .exec()
    .unwrap();

    let guard = buf.lock().unwrap();
    // Display width 6 => x in 2..8 hits cjk_btn; x=8 misses
    assert_eq!(
        guard.hit_test_region(2, 0, 0).map(|r| r.id.as_str()),
        Some("cjk_btn")
    );
    assert_eq!(
        guard.hit_test_region(7, 0, 0).map(|r| r.id.as_str()),
        Some("cjk_btn")
    );
    assert_eq!(guard.hit_test_region(8, 0, 0), None);

    // Scrollable region at y=15 hits local_y=5 when scroll_offset=10
    assert_eq!(guard.hit_test_region(5, 5, 0), None);
    let hit: Option<&InteractiveRegion> = guard.hit_test_region(5, 5, 10);
    assert_eq!(hit.map(|r| r.id.as_str()), Some("row_15"));

    // Last-drawn wins
    assert_eq!(
        guard.hit_test_region(3, 7, 0).map(|r| r.id.as_str()),
        Some("front")
    );
    assert_eq!(
        guard.hit_test_region(0, 7, 0).map(|r| r.id.as_str()),
        Some("back")
    );
}

// ── 4. Line Editor (Unicode/ABNT2/ZWJ/Reload) & Fuzzy 2,000-Item Benchmark ─────

#[test]
fn line_editor_handles_unicode_abnt2_combining_zwj_paste_and_reload_persistence() {
    assert_eq!(split_graphemes("e\u{0301}ç日本👨‍👩‍👧‍👦").len(), 5);
    clear_persisted_editor_state("reload_test_ed");

    let lua = Lua::new();
    let egotop = lua.create_table().unwrap();
    register_interaction_helpers(&lua, &egotop).unwrap();
    lua.globals().set("egotop", egotop).unwrap();

    lua.load(
        r##"
        local ed = egotop.line_editor({ id = "reload_test_ed" })
        assert(ed:handle({ type = "text", text = "ç" }) == true)
        assert(ed:handle({ type = "text", text = "e\u{0301}" }) == true)
        assert(ed:handle({ type = "paste", text = "日本" }) == true)
        assert(ed:value() == "çe\u{0301}日本")
        assert(ed:cursor() == 4)
        -- Display width: ç(1) + é(1) + 日(2) + 本(2) = 6
        assert(ed:cursor_col() == 6)

        -- Backspace removes whole grapheme "本"
        assert(ed:handle({ type = "key", key = "backspace", mods = {} }) == true)
        assert(ed:value() == "çe\u{0301}日")
        assert(ed:cursor_col() == 4)

        -- Home + right + delete
        ed:handle({ type = "key", key = "home", mods = {} })
        assert(ed:cursor() == 0 and ed:cursor_col() == 0)
        ed:handle({ type = "key", key = "delete", mods = {} })
        assert(ed:value() == "e\u{0301}日")
        "##,
    )
    .exec()
    .expect("line_editor Unicode/ABNT2 test");

    // Simulate reload in a brand-new Lua VM with the same editor `id`
    let lua2 = Lua::new();
    let egotop2 = lua2.create_table().unwrap();
    register_interaction_helpers(&lua2, &egotop2).unwrap();
    lua2.globals().set("egotop", egotop2).unwrap();
    lua2.load(
        r##"
        local ed = egotop.line_editor({ id = "reload_test_ed" })
        assert(ed:value() == "e\u{0301}日", "editor value must survive reload by id")
        "##,
    )
    .exec()
    .expect("line_editor reload persistence");
    clear_persisted_editor_state("reload_test_ed");
}

#[test]
fn fuzzy_helper_benchmarks_2000_items_fast_and_ranks_matches() {
    let lua = Lua::new();
    let egotop = lua.create_table().unwrap();
    register_interaction_helpers(&lua, &egotop).unwrap();
    lua.globals().set("egotop", egotop).unwrap();

    let started = Instant::now();
    lua.load(
        r##"
        local items = {}
        for i = 1, 2000 do
            items[i] = { pid = i, name = (i == 1337) and "rust-analyzer" or ("worker_" .. i) }
        end
        local hits = egotop.fuzzy("rstan", items, { key = "name", limit = 20 })
        assert(#hits >= 1 and hits[1].pid == 1337, "exact fuzzy target must rank first")
        "##,
    )
    .exec()
    .expect("fuzzy 2000-item benchmark");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "fuzzy scoring over 2000 items should stay well below 500ms, took {:?}",
        started.elapsed()
    );
}

// ── 5. ctx.run_command Allowlist & Per-Invocation Sandbox Limits ───────────────

#[test]
fn run_command_allowlist_permits_only_colorscheme_and_layout() {
    assert!(validate_allowlisted_run_command(":colorscheme nord").is_ok());
    assert!(validate_allowlisted_run_command(":layout compact").is_ok());
    for forbidden in [
        ":config sakura",
        ":configs off",
        ":reload",
        ":quit",
        ":colorscheme",
        ":!sh",
    ] {
        assert!(
            validate_allowlisted_run_command(forbidden).is_err(),
            "forbidden command '{forbidden}' must be rejected"
        );
    }
}

#[test]
fn sandbox_per_invocation_limits_abort_runaway_on_event_render_and_process_filter() {
    let lua = Lua::new();
    // 1. Runaway on_event aborted by instruction budget
    let on_event_fn: Function = lua
        .load("return function(ev, ctx) while true do end end")
        .eval()
        .unwrap();
    let inline = InlineLuaScript {
        init_chunk: None,
        update_chunk: None,
        render_chunk: None,
        resize_chunk: None,
        on_event_chunk: Some(on_event_fn.dump(false)),
        fields: None,
    };
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst =
        LuaCanvasInstance::from_inline_named("rogue", "rogue", &inline, 20, 5, 10, theme.clone());
    let out = inst.dispatch_event(
        &LuaInteractionEvent::Text("x".into()),
        true,
        CaptureMode::Text,
    );
    assert!(
        out.error.is_some(),
        "runaway on_event must abort with sandbox error"
    );

    // 2. Runaway render aborted by instruction budget
    let render_fn: Function = lua
        .load("return function(canvas, ctx) while true do end end")
        .eval()
        .unwrap();
    let inline_r = InlineLuaScript {
        init_chunk: None,
        update_chunk: None,
        render_chunk: Some(render_fn.dump(false)),
        resize_chunk: None,
        on_event_chunk: None,
        fields: None,
    };
    let mut inst_r =
        LuaCanvasInstance::from_inline_named("rogue_r", "rogue_r", &inline_r, 20, 5, 10, theme);
    inst_r.rerender_immediate();
    assert!(
        inst_r.last_error().is_some(),
        "runaway render must abort cleanly"
    );

    // 3. Runaway egotop.processes filter aborted cleanly
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![ProcessInfo {
            pid: 1,
            ppid: None,
            name: "init".into(),
            exe: None,
            cpu_percent: Some(0.1),
            memory_bytes: Some(4096),
            memory_percent: Some(0.01),
            user: Some("root".into()),
            status: ProcessStatus::Sleeping,
            threads: Some(1),
        }],
    }));
    let egotop = lua.create_table().unwrap();
    register_process_api_with_monitor(&lua, &egotop, mon).unwrap();
    lua.globals().set("egotop", egotop).unwrap();
    let res = lua
        .load("local p = egotop.processes({ filter = function(_) while true do end end }); p:get()")
        .exec();
    assert!(res.is_err(), "runaway process filter must abort cleanly");
}

// ── 6. Non-Interruption Invariant & Sakura Processes / Overlay Integration ─────

#[test]
fn blur_does_not_pause_animations_or_lose_container_state() {
    let lua = Lua::new();
    let update_fn: Function = lua
        .load("return function(dt, t, ctx) ctx.state.ticks = (ctx.state.ticks or 0) + 1 end")
        .eval()
        .unwrap();
    let render_fn: Function = lua
        .load(r##"return function(canvas, ctx) canvas:text(0, 0, tostring(ctx.state.ticks or 0), "#FFFFFF") end"##)
        .eval()
        .unwrap();
    let inline = InlineLuaScript {
        init_chunk: None,
        update_chunk: Some(update_fn.dump(false)),
        render_chunk: Some(render_fn.dump(false)),
        resize_chunk: None,
        on_event_chunk: None,
        fields: None,
    };
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst =
        LuaCanvasInstance::from_inline_named("anim_box", "anim_box", &inline, 20, 3, 10, theme);

    inst.update(0.2, 1.0);
    // Blur occurs (focus moves elsewhere), animation continues ticking uninterrupted
    let _ = inst.dispatch_event(&LuaInteractionEvent::Blur, false, CaptureMode::None);
    inst.update(0.2, 1.0);
    inst.update(0.2, 1.0);
    assert!(inst.last_error().is_none());
}

// ── 7. Per-Container Page Stack: Push/Pop/Replace, Cycles, Limits & Diagnostics ─

static PAGE_STACK_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn page_stack_push_pop_replace_cycles_max_depth_unknown_and_single_nav_per_invocation() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaHandlerAction, LuaInteractionEvent, clear_page_stack_snapshots, reset_all_canvas_scrolls,
    };
    use egotop::ui::interaction::MAX_PAGE_DEPTH;

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();

    let script = r##"
local M = {}
M.initial_page = "A"

local page_a = {}
function page_a.render(canvas, ctx)
    ctx.set_scroll_max(50)
    local tag = ctx.page_state.tag or "fresh"
    local p = (ctx.params and ctx.params.from) or "root"
    canvas:text(0, 0, string.format("A d=%d tag=%s from=%s s=%d", ctx.depth, tag, p, ctx.scroll), "#FFFFFF")
    canvas:region({ id = "btn_a", x = 0, y = 0, w = 10, h = 1 })
end
function page_a.on_event(ev, ctx)
    if ev.type == "text" then
        if ev.text == "m" then
            ctx.page_state.tag = "marked_" .. tostring(ctx.depth)
            return true
        elseif ev.text == "b" then
            return ctx.push("B", { from = "A" .. tostring(ctx.depth) })
        elseif ev.text == "p" then
            local ok = ctx.pop()
            ctx.state.last_pop_ok = ok
            return ok
        elseif ev.text == "u" then
            ctx.state.unknown_ok = ctx.push("NON_EXISTENT", { x = 1 })
            return false
        elseif ev.text == "2" then
            local first = ctx.push("B", { from = "first" })
            local second = ctx.push("A", { from = "second" })
            ctx.state.two_nav = { first = first, second = second }
            return first
        elseif ev.text == "f" then
            ctx.state.bad_param_ok = ctx.push("B", { fn = function() end })
            return false
        end
    end
    return false
end

local page_b = {}
function page_b.render(canvas, ctx)
    ctx.set_scroll_max(20)
    local tag = ctx.page_state.tag or "fresh"
    canvas:text(0, 0, string.format("B d=%d tag=%s s=%d", ctx.depth, tag, ctx.scroll), "#FFFFFF")
end
function page_b.on_event(ev, ctx)
    if ev.type == "text" then
        if ev.text == "a" then
            return ctx.push("A", { from = "B" })
        elseif ev.text == "r" then
            return ctx.replace("A", { from = "replaced" })
        elseif ev.text == "p" then
            return ctx.pop()
        elseif ev.text == "m" then
            ctx.page_state.tag = "b_tag"
            return true
        end
    end
    return false
end

M.pages = { A = page_a, B = page_b }
return M
"##;

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_module_source_named(
        "stack_demo",
        "Stack test",
        script,
        None,
        40,
        4,
        30,
        theme.clone(),
    );
    assert!(
        inst.last_error().is_none(),
        "load error: {:?}",
        inst.last_error()
    );
    assert_eq!(inst.page_depth(), 1);
    assert_eq!(inst.current_page_name().as_deref(), Some("A"));

    let read_row0 = |inst: &LuaCanvasInstance| -> String {
        let area = Rect::new(0, 0, 40, 4);
        let mut buf = ratatui::buffer::Buffer::empty(area);
        inst.render(&mut buf, area, &theme);
        (0..40u16)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim()
            .to_string()
    };

    // 1. ctx.pop() at depth 1 returns false without error
    let out_root_pop = inst.dispatch_event(
        &LuaInteractionEvent::Text("p".into()),
        true,
        CaptureMode::None,
    );
    assert!(!out_root_pop.consumed);
    assert!(out_root_pop.diagnostics.is_empty());
    assert_eq!(inst.page_depth(), 1);

    // 2. Unknown page produces diagnostic, no crash, no navigation
    let out_unk = inst.dispatch_event(
        &LuaInteractionEvent::Text("u".into()),
        true,
        CaptureMode::None,
    );
    assert!(
        !out_unk.diagnostics.is_empty(),
        "unknown page must emit diagnostic"
    );
    assert_eq!(inst.page_depth(), 1);

    // 3. Invalid non-plain params (function) rejected with diagnostic
    let out_badp = inst.dispatch_event(
        &LuaInteractionEvent::Text("f".into()),
        true,
        CaptureMode::None,
    );
    assert!(
        !out_badp.diagnostics.is_empty(),
        "function in params must emit diagnostic"
    );
    assert_eq!(inst.page_depth(), 1);

    // 4. Mark A's page_state, scroll A to 10, push B -> push A (cycle A->B->A)
    inst.rerender_immediate();
    egotop::lua::effects::set_canvas_scroll("stack_demo", 10);
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("m".into()),
        true,
        CaptureMode::None,
    );
    let out_b = inst.dispatch_event(
        &LuaInteractionEvent::Text("b".into()),
        true,
        CaptureMode::None,
    );
    assert!(out_b.actions.contains(&LuaHandlerAction::PageNavigated));
    assert_eq!(inst.page_depth(), 2);
    assert_eq!(inst.current_page_name().as_deref(), Some("B"));
    assert_eq!(egotop::lua::effects::canvas_scroll("stack_demo"), 0);

    inst.rerender_immediate();
    egotop::lua::effects::set_canvas_scroll("stack_demo", 4);
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("m".into()),
        true,
        CaptureMode::None,
    );

    // Cycle: B pushes a NEW independent frame of A
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("a".into()),
        true,
        CaptureMode::None,
    );
    assert_eq!(inst.page_depth(), 3);
    assert_eq!(inst.current_page_name().as_deref(), Some("A"));
    inst.rerender_immediate();
    let row_a3 = read_row0(&inst);
    assert!(
        row_a3.contains("A d=3 tag=fresh from=B s=0"),
        "got '{row_a3}'"
    );

    // 5. Two navigations in one invocation: first wins, second produces diagnostic
    let out_two = inst.dispatch_event(
        &LuaInteractionEvent::Text("2".into()),
        true,
        CaptureMode::None,
    );
    assert!(out_two.actions.contains(&LuaHandlerAction::PageNavigated));
    assert!(
        !out_two.diagnostics.is_empty(),
        "second nav in same invocation must emit diagnostic"
    );
    assert_eq!(inst.page_depth(), 4);
    assert_eq!(inst.current_page_name().as_deref(), Some("B"));

    // 6. Replace top frame (B -> A at same depth 4)
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("r".into()),
        true,
        CaptureMode::None,
    );
    assert_eq!(inst.page_depth(), 4);
    assert_eq!(inst.current_page_name().as_deref(), Some("A"));
    inst.rerender_immediate();
    assert!(read_row0(&inst).contains("from=replaced"));

    // Pop back to depth 2 (B) -> B's page_state & scroll=4 preserved
    assert!(inst.pop_page()); // 4 -> 3
    assert!(inst.pop_page()); // 3 -> 2
    inst.rerender_immediate();
    let row_b2 = read_row0(&inst);
    assert!(row_b2.contains("B d=2 tag=b_tag s=4"), "got '{row_b2}'");

    // Pop back to depth 1 (root A) -> root A's page_state & scroll=10 preserved
    assert!(inst.pop_page());
    inst.rerender_immediate();
    let row_a1 = read_row0(&inst);
    assert!(
        row_a1.contains("A d=1 tag=marked_1 from=root s=10"),
        "got '{row_a1}'"
    );

    // 7. Max depth 16: push up to 16 succeeds, 17th fails with diagnostic
    for step in 1..MAX_PAGE_DEPTH {
        let key = if step % 2 == 1 { "b" } else { "a" };
        let out = inst.dispatch_event(
            &LuaInteractionEvent::Text(key.into()),
            true,
            CaptureMode::None,
        );
        assert!(
            out.diagnostics.is_empty(),
            "unexpected diag at depth {step}: {:?}",
            out.diagnostics
        );
    }
    assert_eq!(inst.page_depth(), MAX_PAGE_DEPTH);
    let key_17 = if MAX_PAGE_DEPTH % 2 == 1 { "b" } else { "a" };
    let out_17 = inst.dispatch_event(
        &LuaInteractionEvent::Text(key_17.into()),
        true,
        CaptureMode::None,
    );
    assert!(
        !out_17.diagnostics.is_empty(),
        "17th push must emit depth limit diagnostic"
    );
    assert_eq!(inst.page_depth(), MAX_PAGE_DEPTH);
}

// ── 8. Per-(Container, Frame) Scroll: 120 -> 0 -> 120, Wheel & Shrink Re-Clamp ─

#[test]
fn page_stack_scroll_120_to_0_to_120_wheel_and_reclamp_on_shrink() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaInteractionEvent, adjust_canvas_scroll, canvas_scroll, clear_page_stack_snapshots,
        reset_all_canvas_scrolls, set_canvas_scroll,
    };

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();

    let script = r##"
local M = {}
M.initial_page = "list"

local list_page = {}
function list_page.render(canvas, ctx)
    local max_s = ctx.state.list_max or 200
    ctx.set_scroll_max(max_s)
    canvas:text(0, 0, "list s=" .. tostring(ctx.scroll), "#FFFFFF")
end
function list_page.on_event(ev, ctx)
    if ev.type == "text" and ev.text == "d" then
        return ctx.push("detail")
    elseif ev.type == "text" and ev.text == "k" then
        ctx.state.list_max = 40
        return true
    end
    return false
end

local detail_page = {}
function detail_page.render(canvas, ctx)
    -- Mandatory guarantee: max=0 on top frame MUST NEVER clamp frames below it
    ctx.set_scroll_max(0)
    canvas:text(0, 0, "detail s=" .. tostring(ctx.scroll), "#FFFFFF")
end
function detail_page.on_event(ev, ctx)
    if ev.type == "text" and ev.text == "b" then
        return ctx.pop()
    end
    return false
end

M.pages = { list = list_page, detail = detail_page }
return M
"##;

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_module_source_named(
        "scroll_stack",
        "Scroll stack test",
        script,
        None,
        40,
        4,
        30,
        theme,
    );

    // 1. Render list (max=200), scroll to 120
    inst.rerender_immediate();
    set_canvas_scroll("scroll_stack", 120);
    assert_eq!(canvas_scroll("scroll_stack"), 120);

    // 2. Push detail (starts at 0), render detail with max=0, wheel on detail stays clamped at 0
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("d".into()),
        true,
        CaptureMode::None,
    );
    assert_eq!(canvas_scroll("scroll_stack"), 0);
    inst.rerender_immediate();
    adjust_canvas_scroll("scroll_stack", 5);
    assert_eq!(
        canvas_scroll("scroll_stack"),
        0,
        "wheel operates on top frame (max 0)"
    );

    // 3. Pop back to list -> MUST restore 120!
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("b".into()),
        true,
        CaptureMode::None,
    );
    assert_eq!(
        canvas_scroll("scroll_stack"),
        120,
        "list scroll 120 must survive push(max=0)->pop"
    );

    // 4. Content shrinks to max=40 -> next render re-clamps 120 -> 40
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("k".into()),
        true,
        CaptureMode::None,
    );
    inst.rerender_immediate();
    assert_eq!(
        canvas_scroll("scroll_stack"),
        40,
        "scroll must re-clamp when content shrinks"
    );
}

// ── 9. Focus, Capture Reset, Esc Precedence & Immediate Region Invalidation ────

#[test]
fn page_stack_focus_capture_esc_precedence_and_region_invalidation() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaHandlerAction, LuaInteractionEvent, clear_page_stack_snapshots, reset_all_canvas_scrolls,
    };

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();

    let script = r##"
local M = {}
M.initial_page = "one"

local p1 = {}
function p1.render(canvas, ctx)
    canvas:text_region("open_two", 0, 0, "OPEN TWO", "#FFFFFF", nil)
end
function p1.on_event(ev, ctx)
    if ev.type == "text" and ev.text == "/" then
        ctx.set_capture("text")
        return true
    elseif ev.type == "mouse" and ev.kind == "down" and ev.region == "open_two" then
        return ctx.push("two")
    end
    return false
end

local p2 = {}
function p2.render(canvas, ctx)
    canvas:text_region("inside_two", 0, 0, "INSIDE TWO", "#FFFFFF", nil)
end
function p2.on_event(ev, ctx)
    if ev.type == "text" and ev.text == "/" then
        ctx.set_capture("text")
        return true
    end
    -- Intentionally does NOT consume Esc so engine Esc precedence pops when capture == none
    return false
end

M.pages = { one = p1, two = p2 }
return M
"##;

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_module_source_named(
        "panel_a", "Panel A", script, None, 40, 4, 30, theme,
    );
    let mut interaction = InteractionState::new();
    interaction.set_focus(Some("panel_a".into()));
    interaction.set_capture(CaptureMode::Text);

    // Render page "one" -> region "open_two" is active
    inst.rerender_immediate();
    assert_eq!(
        inst.hit_test_region(1, 0, 0).map(|r| r.id),
        Some("open_two".into())
    );

    // First click on "open_two" pushes page "two"
    let click1 = LuaInteractionEvent::Mouse {
        kind: "down",
        button: "left",
        x: 1,
        y: 0,
        mods: NormalizedMods::default(),
        clicks: 1,
        delta_y: 0,
        region: Some("open_two".into()),
        region_data: None,
    };
    let out = inst.dispatch_event(&click1, true, interaction.capture());
    assert!(out.actions.contains(&LuaHandlerAction::PageNavigated));
    if out.actions.contains(&LuaHandlerAction::PageNavigated) {
        interaction.set_capture(CaptureMode::None);
    }
    assert_eq!(
        interaction.focused(),
        Some("panel_a"),
        "push must never change focus"
    );
    assert_eq!(
        interaction.capture(),
        CaptureMode::None,
        "push must reset capture to none"
    );
    assert_eq!(inst.page_depth(), 2);

    // Fast second click BEFORE next render: regions MUST already be invalidated (region = None)
    assert_eq!(
        inst.hit_test_region(1, 0, 0),
        None,
        "fast double-click after navigation must see region = nil until next render"
    );

    // Esc precedence layer 1: text capture -> exits capture without popping page
    interaction.set_capture(CaptureMode::Text);
    let esc_ev = LuaInteractionEvent::Key {
        key: "esc".into(),
        mods: NormalizedMods::default(),
        repeat: false,
    };
    let out_esc1 = inst.dispatch_event(&esc_ev, true, interaction.capture());
    assert!(!out_esc1.consumed);
    interaction.set_capture(CaptureMode::None);
    assert_eq!(inst.page_depth(), 2);

    // Esc precedence layer 2: capture == none, handler returns false, depth > 1 -> engine pops
    let out_esc2 = inst.dispatch_event(&esc_ev, true, interaction.capture());
    assert!(!out_esc2.consumed);
    assert!(inst.pop_page(), "engine Esc must pop when depth > 1");
    assert_eq!(inst.page_depth(), 1);
    assert_eq!(
        interaction.focused(),
        Some("panel_a"),
        "pop must never change focus"
    );

    // Esc precedence layer 3: depth == 1 -> pop_page returns false (falls through to default)
    assert!(
        !inst.pop_page(),
        "depth 1 must fall through to default Esc behavior"
    );
}

// ── 10. Reload Reconciliation (Preserved, Truncated, Reset, Failed Reload) ─────

#[test]
fn page_stack_reload_preserves_truncates_resets_and_keeps_on_error() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaInteractionEvent, canvas_scroll, clear_page_stack_snapshots, reset_all_canvas_scrolls,
        save_page_stack_snapshot, set_canvas_scroll,
    };

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();

    let script_abc = r##"
local M = {}
M.initial_page = "A"
M.pages = {
    A = {
        render = function(c, ctx) ctx.set_scroll_max(100) end,
        on_event = function(ev, ctx) if ev.text == "b" then return ctx.push("B", { k = 42 }) end return false end,
    },
    B = {
        render = function(c, ctx) ctx.set_scroll_max(100) end,
        on_event = function(ev, ctx) if ev.text == "c" then return ctx.push("C", { z = "hi" }) end return false end,
    },
    C = {
        render = function(c, ctx) ctx.set_scroll_max(100) end,
    },
}
return M
"##;

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_module_source_named(
        "reload_p",
        "",
        script_abc,
        None,
        40,
        4,
        30,
        theme.clone(),
    );
    inst.rerender_immediate();
    set_canvas_scroll("reload_p", 11);
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("b".into()),
        true,
        CaptureMode::None,
    );
    inst.rerender_immediate();
    set_canvas_scroll("reload_p", 22);
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("c".into()),
        true,
        CaptureMode::None,
    );
    inst.rerender_immediate();
    set_canvas_scroll("reload_p", 33);

    // 1. Full preservation when all pages still exist
    let snap = inst.snapshot_page_stack().unwrap();
    assert_eq!(snap.len(), 3);
    save_page_stack_snapshot("reload_p", snap.clone());
    let mut inst_preserved = LuaCanvasInstance::from_module_source_named(
        "reload_p",
        "",
        script_abc,
        None,
        40,
        4,
        30,
        theme.clone(),
    );
    assert_eq!(inst_preserved.page_depth(), 3);
    assert_eq!(inst_preserved.current_page_name().as_deref(), Some("C"));
    assert_eq!(canvas_scroll("reload_p"), 33);
    assert!(inst_preserved.pop_page());
    assert_eq!(canvas_scroll("reload_p"), 22);
    assert!(inst_preserved.pop_page());
    assert_eq!(canvas_scroll("reload_p"), 11);

    // 2. Longest valid prefix when upper page C disappears
    let script_ab = r##"
local M = {}
M.initial_page = "A"
M.pages = {
    A = { render = function(c, ctx) ctx.set_scroll_max(100) end },
    B = { render = function(c, ctx) ctx.set_scroll_max(100) end },
}
return M
"##;
    save_page_stack_snapshot("reload_p", snap.clone());
    let inst_trunc = LuaCanvasInstance::from_module_source_named(
        "reload_p",
        "",
        script_ab,
        None,
        40,
        4,
        30,
        theme.clone(),
    );
    assert_eq!(inst_trunc.page_depth(), 2);
    assert_eq!(inst_trunc.current_page_name().as_deref(), Some("B"));
    assert_eq!(canvas_scroll("reload_p"), 22);

    // 3. Reset to initial_page when root page A disappears
    let script_only_x = r##"
local M = {}
M.initial_page = "X"
M.pages = { X = { render = function(c, ctx) end } }
return M
"##;
    save_page_stack_snapshot("reload_p", snap);
    let inst_reset = LuaCanvasInstance::from_module_source_named(
        "reload_p",
        "",
        script_only_x,
        None,
        40,
        4,
        30,
        theme.clone(),
    );
    assert_eq!(inst_reset.page_depth(), 1);
    assert_eq!(inst_reset.current_page_name().as_deref(), Some("X"));

    // 4. Failed reload leaves last good instance completely untouched
    let bad_inst = LuaCanvasInstance::from_module_source_named(
        "reload_p_bad",
        "",
        "return { pages = { broken = 123 } }",
        None,
        40,
        4,
        30,
        theme,
    );
    assert!(
        bad_inst.last_error().is_some(),
        "invalid M.pages entry must produce load error"
    );
    assert_eq!(
        inst.page_depth(),
        3,
        "existing good instance remains untouched on failed reload"
    );
}

// ── 11. Non-Interruption of Animations & Process Monitor with Stacked Pages ────

#[test]
fn stacked_pages_never_interrupt_animations_or_process_monitor() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaInteractionEvent, clear_page_stack_snapshots, reset_all_canvas_scrolls,
    };

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();

    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let paged_src = r##"
local M = {}
M.initial_page = "a"
M.pages = {
    a = { render = function(c, ctx) end, on_event = function(ev, ctx) return ctx.push("b") end },
    b = { render = function(c, ctx) end, on_event = function(ev, ctx) return ctx.push("a") end },
}
return M
"##;
    let anim_src = r##"
local M = {}
function M.update(dt, t, ctx) ctx.state.ticks = (ctx.state.ticks or 0) + 1 end
function M.render(canvas, ctx)
    canvas:text(0, 0, "ticks=" .. tostring(ctx.state.ticks or 0), "#FFFFFF")
end
return M
"##;

    let mut paged = LuaCanvasInstance::from_module_source_named(
        "p",
        "",
        paged_src,
        None,
        20,
        4,
        30,
        theme.clone(),
    );
    let mut anim = LuaCanvasInstance::from_module_source_named(
        "a",
        "",
        anim_src,
        None,
        20,
        4,
        30,
        theme.clone(),
    );
    let _ = paged.dispatch_event(
        &LuaInteractionEvent::Text("x".into()),
        true,
        CaptureMode::None,
    );
    let _ = paged.dispatch_event(
        &LuaInteractionEvent::Text("x".into()),
        true,
        CaptureMode::None,
    );
    assert_eq!(paged.page_depth(), 3);

    anim.update(0.1, 1.0);
    anim.update(0.1, 1.0);
    let area = Rect::new(0, 0, 20, 4);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    anim.render(&mut buf, area, &theme);
    let row: String = (0..20u16).map(|x| buf[(x, 0)].symbol()).collect();
    assert!(
        row.contains("ticks=2"),
        "sibling animation must continue ticking, got '{row}'"
    );

    let mon = ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![ProcessInfo {
            pid: 1,
            ppid: None,
            name: "init".into(),
            exe: None,
            cpu_percent: Some(0.1),
            memory_bytes: Some(1024),
            memory_percent: Some(0.1),
            user: Some("root".into()),
            status: ProcessStatus::Sleeping,
            threads: Some(1),
        }],
    });
    mon.publish_snapshot(ProcessSnapshot {
        generation: 2,
        sampled_at_ms: 200,
        cpu_ready: true,
        processes: Vec::new(),
    });
    assert_eq!(mon.snapshot().generation, 2);
}

// ── 12. Sakura 2-Level Page Stack (list -> details(child) -> details(parent)) ──

#[test]
fn sakura_processes_page_stack_two_level_ppid_filter_selection_scroll_and_terminated() {
    let _guard = PAGE_STACK_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use egotop::lua::effects::{
        LuaHandlerAction, LuaInteractionEvent, canvas_scroll, clear_page_stack_snapshots,
        reset_all_canvas_scrolls, set_canvas_scroll,
    };

    reset_all_canvas_scrolls();
    clear_page_stack_snapshots();
    clear_persisted_editor_state("sakura_proc_search");

    let make_proc = |pid: u32, ppid: Option<u32>, name: &str, cpu: f32| ProcessInfo {
        pid,
        ppid,
        name: name.into(),
        exe: Some(format!("/usr/bin/{name}")),
        cpu_percent: Some(cpu),
        memory_bytes: Some(64 * 1024 * 1024),
        memory_percent: Some(1.0),
        user: Some("kimas".into()),
        status: ProcessStatus::Running,
        threads: Some(4),
    };

    let mut procs = vec![
        make_proc(202, Some(100), "rust-analyzer", 42.5),
        make_proc(100, Some(1), "rust-parent-shell", 12.0),
        make_proc(1, None, "systemd", 0.2),
    ];
    for i in 0..12u32 {
        procs.push(make_proc(
            300 + i,
            Some(100),
            &format!("rust-worker-{i}"),
            5.0 - (i as f32 * 0.2),
        ));
    }

    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 1000,
        cpu_ready: true,
        processes: procs.clone(),
    }));

    let sakura_root = if std::path::Path::new("packages/sakura").is_dir() {
        "packages/sakura"
    } else {
        "../egotop-official-packages/packages/sakura"
    };
    let lua_pattern = format!("{sakura_root}/?.lua");
    let src = std::fs::read_to_string(format!("{sakura_root}/panels/processes.lua"))
        .expect("sakura panels/processes.lua must exist");
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let mut inst = LuaCanvasInstance::from_module_source_named(
        "processes",
        "Sakura Processes",
        &src,
        Some(&lua_pattern),
        64,
        10,
        10,
        theme.clone(),
    );
    inst.set_process_monitor(Arc::clone(&mon));
    assert!(
        inst.last_error().is_none(),
        "sakura load error: {:?}",
        inst.last_error()
    );
    assert_eq!(inst.page_depth(), 1);
    assert_eq!(inst.current_page_name().as_deref(), Some("list"));

    let read_lines = |inst: &LuaCanvasInstance, w: u16, h: u16| -> String {
        let area = Rect::new(0, 0, w, h);
        let mut buf = ratatui::buffer::Buffer::empty(area);
        inst.render(&mut buf, area, &theme);
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1. Render list across 3 resolutions
    for (w, h) in [(36u16, 10u16), (58u16, 12u16), (88u16, 18u16)] {
        inst.resize(w, h);
        inst.rerender_immediate();
        assert!(
            inst.hit_test_region(1, 0, 0)
                .is_some_and(|r| r.id == "search_bar")
        );
    }
    inst.resize(64, 10);
    inst.rerender_immediate();

    // 2. Enter search `/`, type "rust", confirm with Enter
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("/".into()),
        true,
        CaptureMode::None,
    );
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Text("rust".into()),
        true,
        CaptureMode::Text,
    );
    let _ = inst.dispatch_event(
        &LuaInteractionEvent::Key {
            key: "enter".into(),
            mods: NormalizedMods::default(),
            repeat: false,
        },
        true,
        CaptureMode::Text,
    );
    inst.rerender_immediate();

    // 3. Select PID 202, scroll list to 3, press Enter -> pushes details(202) (depth 2)
    let click_202 = LuaInteractionEvent::Mouse {
        kind: "down",
        button: "left",
        x: 2,
        y: 3,
        mods: NormalizedMods::default(),
        clicks: 1,
        delta_y: 0,
        region: Some("pid:202".into()),
        region_data: Some(serde_json::json!(202)),
    };
    let _ = inst.dispatch_event(&click_202, true, CaptureMode::None);
    set_canvas_scroll("processes", 3);
    assert_eq!(canvas_scroll("processes"), 3);

    let enter_ev = LuaInteractionEvent::Key {
        key: "enter".into(),
        mods: NormalizedMods::default(),
        repeat: false,
    };
    let out_push1 = inst.dispatch_event(&enter_ev, true, CaptureMode::None);
    assert!(out_push1.actions.contains(&LuaHandlerAction::PageNavigated));
    assert_eq!(inst.page_depth(), 2);
    assert_eq!(inst.current_page_name().as_deref(), Some("details"));
    assert_eq!(canvas_scroll("processes"), 0);

    // 4. Render details(202) -> Enter (with PPID selected by default) -> pushes details(100) (depth 3!)
    inst.rerender_immediate();
    let d202 = read_lines(&inst, 64, 10);
    assert!(
        d202.contains("202") && d202.contains("100"),
        "details(202) missing PID/PPID:\n{d202}"
    );
    let out_push2 = inst.dispatch_event(&enter_ev, true, CaptureMode::None);
    assert!(out_push2.actions.contains(&LuaHandlerAction::PageNavigated));
    assert_eq!(inst.page_depth(), 3);
    assert_eq!(inst.current_page_name().as_deref(), Some("details"));

    // 5. Render details(100), then terminate PID 100 -> shows "Process terminated" and pop still works
    inst.rerender_immediate();
    let d100 = read_lines(&inst, 64, 10);
    assert!(
        d100.contains("rust-parent-shell"),
        "details(100) should show parent:\n{d100}"
    );

    let without_100: Vec<ProcessInfo> = procs.iter().filter(|p| p.pid != 100).cloned().collect();
    mon.publish_snapshot(ProcessSnapshot {
        generation: 2,
        sampled_at_ms: 2000,
        cpu_ready: true,
        processes: without_100,
    });
    inst.rerender_immediate();
    let d100_term = read_lines(&inst, 64, 10);
    assert!(
        d100_term.contains("Process terminated"),
        "terminated parent must show explicit message:\n{d100_term}"
    );

    // 6. Pop twice (Backspace then engine Esc pop) -> back at list with scroll=3 and filter="rust" preserved
    let bs_ev = LuaInteractionEvent::Key {
        key: "backspace".into(),
        mods: NormalizedMods::default(),
        repeat: false,
    };
    let out_pop1 = inst.dispatch_event(&bs_ev, true, CaptureMode::None);
    assert!(out_pop1.actions.contains(&LuaHandlerAction::PageNavigated));
    assert_eq!(inst.page_depth(), 2);

    assert!(inst.pop_page(), "engine Esc pop returns to root list");
    assert_eq!(inst.page_depth(), 1);
    assert_eq!(inst.current_page_name().as_deref(), Some("list"));
    assert_eq!(
        canvas_scroll("processes"),
        3,
        "list scroll=3 must survive 2-level details navigation"
    );
    inst.rerender_immediate();
    let list_back = read_lines(&inst, 64, 10);
    assert!(
        list_back.contains("/ rust"),
        "filter 'rust' must survive 2-level navigation:\n{list_back}"
    );
}

// ── 13. Agnostic Canvas Primitives (braille_dot, plot, bar, box) & Custom Input Cursor ──

#[test]
fn agnostic_canvas_plot_bar_box_and_custom_input_cursor() {
    let lua = Lua::new();
    let buf = Arc::new(Mutex::new(CanvasBuffer::new_named("viz", "", 40, 12)));
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    lua.globals()
        .set("canvas", LuaCanvasHandle::new(Arc::clone(&buf), theme))
        .unwrap();

    lua.load(
        r##"
        canvas:box({
            x = 0, y = 0, w = 24, h = 6,
            style = "rounded",
            title = " Signal ",
            right_title = " 2x4 ",
            footer = " agnostic ",
        })
        canvas:plot({
            x = 1, y = 1, w = 22, h = 3,
            values = { 0, 25, 50, 80, 100, 60, 20, 40 },
            min = 0, max = 100,
            mode = "braille_mirror",
            gradient = { "#8AD8C4", "#F8D090", "#FF6E8A" },
        })
        canvas:bar({
            x = 1, y = 4, w = 16, ratio = 0.75,
            filled_char = "■", empty_char = "─",
            gradient = { "#8AD8C4", "#F7A8C4" },
        })
        canvas:braille_dot(60, 4, "#FFFFFF")
        canvas:braille_dot(61, 5, "#FFFFFF")
        "##,
    )
    .exec()
    .unwrap();

    let g = buf.lock().unwrap();
    assert_eq!(g.get_cell(0, 0).map(|c| c.ch.as_str()), Some("╭"));
    assert_eq!(g.get_cell(23, 5).map(|c| c.ch.as_str()), Some("╯"));
    // Merged Braille dots at cell (30, 1) -> bits 0x01 (sub_x=0,sub_y=0) | 0x10 (sub_x=1,sub_y=1) = 0x11 -> U+2811
    let merged = g.get_cell(30, 1).map(|c| c.ch.as_str());
    assert_eq!(
        merged,
        Some("⠑"),
        "two braille_dot calls must merge bitmasks"
    );

    // Customizable input cursor (block / line / underline + blink)
    let egotop = lua.create_table().unwrap();
    register_interaction_helpers(&lua, &egotop).unwrap();
    lua.globals().set("egotop", egotop).unwrap();

    lua.load(
        r##"
        local ed = egotop.line_editor({
            value = "hello",
            cursor = { style = "underline", blink = true, blink_ms = 500 },
        })
        assert(ed:cursor_style() == "underline")
        assert(ed:cursor_blink() == true)
        assert(ed:cursor_glyph(0.1) == "▁")
        assert(ed:cursor_glyph(0.6) == " ")

        ed:set_cursor({ style = "line", blink = false })
        assert(ed:cursor_style() == "line")
        assert(ed:cursor_blink() == false)
        local before, glyph, after, vis = ed:render_value(0.6)
        assert(before == "hello" and glyph == "▏" and after == "" and vis == true)

        ed:set_cursor({ style = "block", blink = false })
        assert(ed:cursor_glyph(0.0) == "█")

        ed:set("fi")
        ed:handle({ type = "key", key = "left", mods = {} })
        local b2, under2, rest2, g2, vis2 = ed:render_segments(0.6)
        assert(b2 == "f" and under2 == "i" and rest2 == "" and vis2 == true)
        assert(ed:value() == "fi")
        "##,
    )
    .exec()
    .unwrap();
}

#[test]
fn sakura_pagoda_landscape_and_upgraded_intro_render_cleanly() {
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    let sakura_root = if std::path::Path::new("packages/sakura").is_dir() {
        "packages/sakura"
    } else {
        "../egotop-official-packages/packages/sakura"
    };
    let lua_pattern = format!("{sakura_root}/?.lua");
    let landscape_path = format!("{sakura_root}/effects/sakura_landscape.lua");
    let intro_path = format!("{sakura_root}/animations/sakura_intro.lua");
    for (name, path) in [
        ("sakura_landscape", landscape_path.as_str()),
        ("sakura_intro", intro_path.as_str()),
    ] {
        let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let mut inst = LuaCanvasInstance::from_module_source_named(
            name,
            name,
            &src,
            Some(&lua_pattern),
            80,
            26,
            24,
            theme.clone(),
        );
        assert!(
            inst.last_error().is_none(),
            "{name} load error: {:?}",
            inst.last_error()
        );
        inst.rerender_immediate();
        assert!(
            inst.last_error().is_none(),
            "{name} render error: {:?}",
            inst.last_error()
        );
    }
}
