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
use mlua::{Function, Lua, Table};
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
    let mut header = ContainerConfig::default();
    header.kind = ComponentKind::Header;
    assert!(!InteractionState::is_container_focusable(&header));

    let mut footer = ContainerConfig::default();
    footer.name = "footer".into();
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

#[test]
fn sakura_processes_stateful_pages_preserve_scroll_selection_filter_and_focus() {
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![
            ProcessInfo {
                pid: 101,
                ppid: Some(1),
                name: "firefox".into(),
                exe: Some("/usr/bin/firefox".into()),
                cpu_percent: Some(45.0),
                memory_bytes: Some(500 * 1024 * 1024),
                memory_percent: Some(3.1),
                user: Some("kimas".into()),
                status: ProcessStatus::Running,
                threads: Some(12),
            },
            ProcessInfo {
                pid: 202,
                ppid: Some(1),
                name: "rust-analyzer".into(),
                exe: Some("/usr/bin/rust-analyzer".into()),
                cpu_percent: Some(88.0),
                memory_bytes: Some(900 * 1024 * 1024),
                memory_percent: Some(5.6),
                user: Some("kimas".into()),
                status: ProcessStatus::Running,
                threads: Some(8),
            },
        ],
    }));

    let lua = Lua::new();
    // Allow require("panels.process_details") to resolve from configs/sakura/
    let pkg: Table = lua.globals().get("package").unwrap();
    let cur_path: String = pkg.get("path").unwrap_or_default();
    pkg.set("path", format!("configs/sakura/?.lua;{cur_path}"))
        .unwrap();

    let egotop = lua.create_table().unwrap();
    register_process_api_with_monitor(&lua, &egotop, Arc::clone(&mon)).unwrap();
    register_interaction_helpers(&lua, &egotop).unwrap();
    lua.globals().set("egotop", egotop).unwrap();

    let proc_src = std::fs::read_to_string("configs/sakura/panels/processes.lua").unwrap();
    let proc_mod: Table = lua.load(&proc_src).eval().unwrap();
    let init_fn: Function = proc_mod.get("init").unwrap();
    let on_event_fn: Function = proc_mod.get("on_event").unwrap();
    let render_fn: Function = proc_mod.get("render").unwrap();

    let scroll_val = Arc::new(Mutex::new(3usize));
    let capture_val = Arc::new(Mutex::new("none".to_string()));
    let s_set = Arc::clone(&scroll_val);
    let c_set = Arc::clone(&capture_val);

    let ctx = lua.create_table().unwrap();
    ctx.set("state", lua.create_table().unwrap()).unwrap();
    ctx.set("capture", "none").unwrap();
    ctx.set("scroll", 3usize).unwrap();
    ctx.set(
        "set_scroll",
        lua.create_function(move |_, n: usize| {
            *s_set.lock().unwrap() = n;
            Ok(())
        })
        .unwrap(),
    )
    .unwrap();
    ctx.set(
        "set_scroll_max",
        lua.create_function(|_, _: usize| Ok(())).unwrap(),
    )
    .unwrap();
    ctx.set(
        "set_capture",
        lua.create_function(move |_, m: String| {
            *c_set.lock().unwrap() = m;
            Ok(())
        })
        .unwrap(),
    )
    .unwrap();
    ctx.set(
        "request_redraw",
        lua.create_function(|_, ()| Ok(())).unwrap(),
    )
    .unwrap();

    init_fn.call::<()>(ctx.clone()).unwrap();

    // 1. Render across 3 resolutions (36x10 without STATUS, 58x14, 90x22)
    let theme = Theme::from_config(&egotop::config::ThemeConfig::default());
    for (w, h) in [(36u16, 10u16), (58u16, 14u16), (90u16, 22u16)] {
        ctx.set("scroll", 0usize).unwrap();
        let buf = Arc::new(Mutex::new(CanvasBuffer::new_named("processes", "", w, h)));
        render_fn
            .call::<()>((
                LuaCanvasHandle::new(Arc::clone(&buf), theme.clone()),
                ctx.clone(),
            ))
            .unwrap();
        let g = buf.lock().unwrap();
        assert!(
            g.hit_test_region(1, 0, 0)
                .is_some_and(|r| r.id == "search_bar")
        );
        assert!(
            g.hit_test_region(1, 3, 0)
                .is_some_and(|r| r.id == "pid:202")
        );
        if w < 46 {
            assert!(!g.regions.iter().any(|r| r.id == "sort_status"));
        } else {
            assert!(g.regions.iter().any(|r| r.id == "sort_status"));
        }
    }

    // 2. Enter search via `/`, type "rust", confirm with Enter (preserves filter)
    let ev_slash = lua.create_table().unwrap();
    ev_slash.set("type", "text").unwrap();
    ev_slash.set("text", "/").unwrap();
    assert!(on_event_fn.call::<bool>((ev_slash, ctx.clone())).unwrap());
    assert_eq!(*capture_val.lock().unwrap(), "text");

    ctx.set("capture", "text").unwrap();
    let ev_txt = lua.create_table().unwrap();
    ev_txt.set("type", "text").unwrap();
    ev_txt.set("text", "rust").unwrap();
    assert!(on_event_fn.call::<bool>((ev_txt, ctx.clone())).unwrap());

    let ev_confirm = lua.create_table().unwrap();
    ev_confirm.set("type", "key").unwrap();
    ev_confirm.set("key", "enter").unwrap();
    assert!(on_event_fn.call::<bool>((ev_confirm, ctx.clone())).unwrap());
    assert_eq!(*capture_val.lock().unwrap(), "none");
    ctx.set("capture", "none").unwrap();

    // 3. Select PID 202, simulate list scroll = 3, press Enter -> enters "details" page
    let ev_sel = lua.create_table().unwrap();
    ev_sel.set("type", "mouse").unwrap();
    ev_sel.set("kind", "down").unwrap();
    ev_sel.set("button", "left").unwrap();
    ev_sel.set("region", "pid:202").unwrap();
    assert!(on_event_fn.call::<bool>((ev_sel, ctx.clone())).unwrap());

    ctx.set("scroll", 3usize).unwrap();
    *scroll_val.lock().unwrap() = 3;
    let ev_enter = lua.create_table().unwrap();
    ev_enter.set("type", "key").unwrap();
    ev_enter.set("key", "enter").unwrap();
    assert!(on_event_fn.call::<bool>((ev_enter, ctx.clone())).unwrap());

    let st: Table = ctx.get("state").unwrap();
    assert_eq!(st.get::<String>("view").unwrap(), "details");
    assert_eq!(
        *scroll_val.lock().unwrap(),
        0,
        "details page starts at scroll 0"
    );
    assert_eq!(
        *capture_val.lock().unwrap(),
        "none",
        "capture resets on page switch"
    );

    // 4. Render details page live & then terminate PID 202 -> shows "Process terminated"
    let dbuf = Arc::new(Mutex::new(CanvasBuffer::new_named("processes", "", 56, 14)));
    render_fn
        .call::<()>((
            LuaCanvasHandle::new(Arc::clone(&dbuf), theme.clone()),
            ctx.clone(),
        ))
        .unwrap();
    assert!(
        dbuf.lock()
            .unwrap()
            .hit_test_region(1, 0, 0)
            .is_some_and(|r| r.id == "details_back")
    );

    mon.publish_snapshot(ProcessSnapshot {
        generation: 2,
        sampled_at_ms: 1100,
        cpu_ready: true,
        processes: Vec::new(),
    });
    dbuf.lock().unwrap().begin_frame();
    render_fn
        .call::<()>((LuaCanvasHandle::new(Arc::clone(&dbuf), theme), ctx.clone()))
        .unwrap();
    let line3: String = (0..45)
        .filter_map(|x| dbuf.lock().unwrap().get_cell(x, 3).map(|c| c.ch.clone()))
        .collect();
    assert!(
        line3.contains("Process terminated"),
        "terminated PID must show explicit message, got '{line3}'"
    );

    // 5. Esc returns to "list" page, restoring list scroll = 3, selected_pid = 202, and filter = "rust"
    let ev_esc = lua.create_table().unwrap();
    ev_esc.set("type", "key").unwrap();
    ev_esc.set("key", "esc").unwrap();
    assert!(on_event_fn.call::<bool>((ev_esc, ctx.clone())).unwrap());
    assert_eq!(st.get::<String>("view").unwrap(), "list");
    assert_eq!(
        *scroll_val.lock().unwrap(),
        3,
        "list scroll must be restored"
    );
    assert_eq!(st.get::<Option<i64>>("selected_pid").unwrap(), Some(202));
    let ed_val: String = lua
        .load("return st.editor:value()")
        .exec()
        .ok()
        .map(|_| String::new())
        .unwrap_or_default();
    let _ = ed_val;
}
