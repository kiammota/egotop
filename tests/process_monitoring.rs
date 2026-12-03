use egotop::lua::processes::register_process_api_with_monitor;
use egotop::system::processes::{
    MAX_PROCESS_REFRESH_MS, MIN_PROCESS_REFRESH_MS, ProcessCollector, ProcessInfo, ProcessMonitor,
    ProcessSnapshot, ProcessStatus,
};
use mlua::{Lua, Table};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn sample_proc(
    pid: u32,
    name: &str,
    cpu: Option<f32>,
    mem: Option<u64>,
    user: Option<&str>,
    status: ProcessStatus,
) -> ProcessInfo {
    ProcessInfo {
        pid,
        ppid: Some(1),
        name: name.to_string(),
        exe: Some(format!("/usr/bin/{name}")),
        cpu_percent: cpu,
        memory_bytes: mem,
        memory_percent: mem
            .map(|m| ((m as f64 / (16.0 * 1024.0 * 1024.0 * 1024.0)) * 100.0) as f32),
        user: user.map(str::to_string),
        status,
        threads: Some(4),
    }
}

fn make_lua_with_monitor(mon: Arc<ProcessMonitor>) -> Lua {
    let lua = Lua::new();
    let egotop = lua.create_table().unwrap();
    register_process_api_with_monitor(&lua, &egotop, mon).unwrap();
    lua.globals().set("egotop", egotop).unwrap();
    lua
}

// ── Rust Core Tests ────────────────────────────────────────────────────────────

#[test]
fn core_live_collector_finds_current_process_and_defers_cpu_until_second_sample() {
    let mut collector = ProcessCollector::new();
    let my_pid = std::process::id();

    let first = collector.collect();
    assert_eq!(first.generation, 1);
    assert!(
        !first.cpu_ready,
        "initial sample must not claim cpu_ready to avoid misleading CPU %"
    );
    let me_first = first
        .processes
        .iter()
        .find(|p| p.pid == my_pid)
        .expect("current test process must be visible");
    assert_eq!(
        me_first.cpu_percent, None,
        "initial sample must leave cpu_percent as None"
    );
    assert!(me_first.memory_bytes.unwrap_or(0) > 0);

    thread::sleep(Duration::from_millis(65));
    let second = collector.collect();
    assert_eq!(second.generation, 2);
    assert!(
        second.cpu_ready,
        "second sample after >= 50ms must have cpu_ready"
    );
    let me_second = second
        .processes
        .iter()
        .find(|p| p.pid == my_pid)
        .expect("current process must still be visible");
    assert!(
        me_second.cpu_percent.is_some(),
        "second sample must compute CPU delta for surviving process"
    );
}

#[test]
fn core_monitor_handles_empty_termination_restricted_and_refresh_clamping() {
    let empty_mon = ProcessMonitor::with_snapshot(ProcessSnapshot::default());
    assert!(empty_mon.snapshot().processes.is_empty());

    empty_mon.set_refresh_interval_ms(10);
    assert_eq!(empty_mon.refresh_interval_ms(), MIN_PROCESS_REFRESH_MS);
    empty_mon.set_refresh_interval_ms(999_999);
    assert_eq!(empty_mon.refresh_interval_ms(), MAX_PROCESS_REFRESH_MS);

    // Permission-restricted process (exe, user, cpu, memory, threads unavailable)
    let restricted = ProcessInfo {
        pid: 42,
        ppid: None,
        name: "kernel_worker".to_string(),
        exe: None,
        cpu_percent: None,
        memory_bytes: None,
        memory_percent: None,
        user: None,
        status: ProcessStatus::Sleeping,
        threads: None,
    };
    empty_mon.publish_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![
            restricted.clone(),
            sample_proc(
                99,
                "short_lived",
                Some(12.5),
                Some(1024 * 1024),
                Some("alice"),
                ProcessStatus::Running,
            ),
        ],
    });
    assert_eq!(empty_mon.snapshot().processes.len(), 2);

    // Simulate process 99 terminating between snapshots
    empty_mon.publish_snapshot(ProcessSnapshot {
        generation: 2,
        sampled_at_ms: 1100,
        cpu_ready: true,
        processes: vec![restricted],
    });
    let snap = empty_mon.snapshot();
    assert_eq!(snap.generation, 2);
    assert_eq!(snap.processes.len(), 1);
    assert_eq!(snap.processes[0].pid, 42);
    assert_eq!(snap.processes[0].exe, None);
    assert_eq!(snap.processes[0].cpu_percent, None);
}

#[test]
fn core_concurrent_snapshot_access_is_consistent_and_lock_free_of_deadlocks() {
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot::default()));
    let mut handles = Vec::new();

    for t in 0..6 {
        let m = Arc::clone(&mon);
        handles.push(thread::spawn(move || {
            for _ in 0..80 {
                let s = m.snapshot();
                assert!(s.processes.len() <= 50);
                let _ = t;
            }
        }));
    }

    for g in 1..=30u64 {
        let procs = (0..(g as usize % 40 + 1))
            .map(|i| {
                sample_proc(
                    i as u32 + 1,
                    "worker",
                    Some(1.5),
                    Some(4096),
                    Some("root"),
                    ProcessStatus::Running,
                )
            })
            .collect();
        mon.publish_snapshot(ProcessSnapshot {
            generation: g,
            sampled_at_ms: g * 100,
            cpu_ready: true,
            processes: procs,
        });
    }

    for h in handles {
        h.join().unwrap();
    }
}

#[test]
fn core_large_process_collection_2000_entries_sorts_and_limits_cleanly() {
    let procs: Vec<ProcessInfo> = (1..=2000u32)
        .map(|i| {
            sample_proc(
                i,
                &format!("proc_{i}"),
                Some((i % 100) as f32),
                Some((i as u64) * 1024 * 64),
                Some(if i % 2 == 0 { "root" } else { "user" }),
                if i % 5 == 0 {
                    ProcessStatus::Running
                } else {
                    ProcessStatus::Sleeping
                },
            )
        })
        .collect();
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 500,
        cpu_ready: true,
        processes: procs,
    }));
    let lua = make_lua_with_monitor(mon);
    let egotop_tbl: Table = lua.globals().get("egotop").unwrap();
    egotop::lua::editor::register_interaction_helpers(&lua, &egotop_tbl).unwrap();
    lua.load(
        r##"
        local pv = egotop.processes({
            fields = { "pid", "name", "cpu", "memory", "status" },
            sort = { field = "memory", order = "desc" },
            limit = 25,
        })
        local rows = pv:get()
        assert(#rows == 25)
        assert(rows[1].pid == 2000)
        assert(pv:count() == 2000)
        "##,
    )
    .exec()
    .expect("large 2000-process collection should work cleanly");
}

// ── Lua API Positive, Filtering, Sorting & Caching Tests ───────────────────────

#[test]
fn lua_api_field_selection_filtering_sorting_unavailable_and_live_updates() {
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 250,
        cpu_ready: true,
        processes: vec![
            sample_proc(
                10,
                "firefox",
                Some(35.0),
                Some(500 * 1024 * 1024),
                Some("kimas"),
                ProcessStatus::Running,
            ),
            sample_proc(
                20,
                "rust-analyzer",
                Some(82.5),
                Some(1200 * 1024 * 1024),
                Some("kimas"),
                ProcessStatus::Running,
            ),
            sample_proc(
                30,
                "systemd",
                Some(0.2),
                Some(12 * 1024 * 1024),
                Some("root"),
                ProcessStatus::Sleeping,
            ),
            ProcessInfo {
                pid: 40,
                ppid: None,
                name: "kworker".to_string(),
                exe: None,
                cpu_percent: None,
                memory_bytes: None,
                memory_percent: None,
                user: None,
                status: ProcessStatus::Idle,
                threads: None,
            },
        ],
    }));

    let lua = make_lua_with_monitor(Arc::clone(&mon));
    lua.load(
        r##"
        -- 1. Field selection & CPU descending sort (nil sinks to bottom)
        local pv = egotop.processes({
            refresh_interval = 1000,
            fields = { "pid", "name", "cpu", "status" },
            sort = { field = "cpu", order = "desc" },
        })
        local rows = pv:get()
        assert(#rows == 4)
        assert(rows[1].name == "rust-analyzer" and rows[1].cpu == 82.5)
        assert(rows[2].name == "firefox")
        assert(rows[3].name == "systemd")
        assert(rows[4].name == "kworker" and rows[4].cpu == nil)
        -- Unselected fields must not be populated
        assert(rows[1].memory == nil and rows[1].exe == nil and rows[1].user == nil)

        -- Repeated get() on same generation returns consistent cached data
        local rows2 = pv:get()
        assert(#rows2 == 4 and rows2[1].pid == rows[1].pid)

        -- Dynamic sort & limit mutations
        pv:set_sort("pid", "asc")
        pv:set_limit(2)
        local limited = pv:get()
        assert(#limited == 2 and limited[1].pid == 10 and limited[2].pid == 20)
        assert(pv:count() == 4)

        -- 2. Declarative filter
        local filtered = egotop.processes({
            filter = { user = "kimas", status = "running", min_cpu = 40.0 },
            sort = { field = "cpu", order = "desc" },
        })
        local frows = filtered:get()
        assert(#frows == 1 and frows[1].name == "rust-analyzer")

        -- Empty filter matches everything
        local empty_f = egotop.processes({ filter = {} })
        assert(#empty_f:get() == 4)

        -- 3. Custom Lua predicate filter
        local custom = egotop.processes({
            filter = function(p)
                return p.pid >= 30
            end,
            sort = { field = "pid", order = "desc" },
        })
        local crows = custom:get()
        assert(#crows == 2 and crows[1].pid == 40 and crows[2].pid == 30)

        -- Meta inspection
        local meta = pv:meta()
        assert(meta.generation == 1 and meta.total == 4 and meta.cpu_ready == true)
        "##,
    )
    .exec()
    .expect("Lua process API positive tests");

    // Publish generation 2 and verify live update invalidates cache automatically
    mon.publish_snapshot(ProcessSnapshot {
        generation: 2,
        sampled_at_ms: 1250,
        cpu_ready: true,
        processes: vec![sample_proc(
            99,
            "new_proc",
            Some(99.0),
            Some(64 * 1024 * 1024),
            Some("kimas"),
            ProcessStatus::Running,
        )],
    });

    lua.load(
        r##"
        local pv = egotop.processes()
        local rows = pv:get()
        assert(#rows == 1 and rows[1].pid == 99 and rows[1].name == "new_proc")
        assert(pv:meta().generation == 2)
        "##,
    )
    .exec()
    .expect("Lua process API live update");
}

// ── Lua API Negative & Error Handling Tests ────────────────────────────────────

#[test]
fn lua_api_rejects_invalid_configs_and_propagates_callback_errors_cleanly() {
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![sample_proc(
            1,
            "init",
            Some(0.1),
            Some(4096),
            Some("root"),
            ProcessStatus::Sleeping,
        )],
    }));
    let lua = make_lua_with_monitor(mon);
    let egotop_tbl: Table = lua.globals().get("egotop").unwrap();
    egotop::lua::editor::register_interaction_helpers(&lua, &egotop_tbl).unwrap();

    let invalid_cases = [
        r##"egotop.processes({ unknown_key = 1 })"##,
        r##"egotop.processes({ fields = {} })"##,
        r##"egotop.processes({ fields = { "not_a_field" } })"##,
        r##"egotop.processes({ fields = { 123 } })"##,
        r##"egotop.processes({ fields = "pid" })"##,
        r##"egotop.processes({ sort = { field = "invalid_sort" } })"##,
        r##"egotop.processes({ sort = { field = "cpu", order = "sideways" } })"##,
        r##"egotop.processes({ sort = "cpu" })"##,
        r##"egotop.processes({ refresh_interval = 0 })"##,
        r##"egotop.processes({ refresh_interval = -500 })"##,
        r##"egotop.processes({ refresh_interval = 50 })"##,
        r##"egotop.processes({ refresh_interval = 999999 })"##,
        r##"egotop.processes({ refresh_interval = 0/0 })"##,
        r##"egotop.processes({ refresh_interval = "fast" })"##,
        r##"egotop.processes({ limit = 0 })"##,
        r##"egotop.processes({ limit = -5 })"##,
        r##"egotop.processes({ limit = "ten" })"##,
        r##"egotop.processes({ filter = { bogus = 1 } })"##,
        r##"egotop.processes({ filter = { min_cpu = -1 } })"##,
        r##"egotop.processes({ filter = { pid = 0 } })"##,
        r##"egotop.processes({ filter = 12345 })"##,
        r##"local p = egotop.processes(); p:set_sort("nope", "asc")"##,
        r##"local p = egotop.processes(); p:set_limit(0)"##,
        r##"local p = egotop.processes(); p:set_refresh_interval(10)"##,
        r##"local p = egotop.processes({ filter = function(_) error("user boom") end }); p:get()"##,
    ];

    for script in invalid_cases {
        let res = lua.load(script).exec();
        assert!(
            res.is_err(),
            "Expected clear Lua error for invalid usage: {script}"
        );
    }
}

// ── Sakura Example Consumer Verification (Isolated from Core) ──────────────────

#[test]
fn sakura_processes_panel_renders_cleanly_across_resolutions_and_states() {
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: false,
        processes: vec![
            sample_proc(
                101,
                "very-long-process-name-that-must-truncate-cleanly",
                None,
                Some(256 * 1024 * 1024),
                Some("user"),
                ProcessStatus::Running,
            ),
            sample_proc(
                202,
                "sshd",
                None,
                Some(8 * 1024 * 1024),
                Some("root"),
                ProcessStatus::Sleeping,
            ),
        ],
    }));
    let lua = make_lua_with_monitor(Arc::clone(&mon));
    let pkg: Table = lua.globals().get("package").unwrap();
    let cur_p: String = pkg.get("path").unwrap_or_default();
    let sakura_root = if std::path::Path::new("packages/sakura").is_dir() {
        "packages/sakura"
    } else {
        "../egotop-official-packages/packages/sakura"
    };
    pkg.set("path", format!("{sakura_root}/?.lua;{cur_p}"))
        .unwrap();
    let src = std::fs::read_to_string(format!("{sakura_root}/panels/processes.lua"))
        .expect("sakura panels/processes.lua must exist");
    let module: Table = lua.load(&src).eval().expect("eval sakura processes.lua");
    let init: mlua::Function = module.get("init").unwrap();
    let render: mlua::Function = module.get("render").unwrap();

    let ctx = lua.create_table().unwrap();
    ctx.set("state", lua.create_table().unwrap()).unwrap();
    ctx.set("scroll", 0usize).unwrap();
    ctx.set(
        "set_scroll",
        lua.create_function(|_, _v: usize| Ok(())).unwrap(),
    )
    .unwrap();
    ctx.set(
        "set_scroll_max",
        lua.create_function(|_, _max: usize| Ok(())).unwrap(),
    )
    .unwrap();
    init.call::<()>(ctx.clone()).expect("init sakura processes");

    let theme = egotop::ui::theme::Theme::from_config(&egotop::config::ThemeConfig::default());
    for (w, h) in [(32u16, 8u16), (56u16, 12u16), (90u16, 20u16)] {
        let buf = Arc::new(std::sync::Mutex::new(egotop::lua::CanvasBuffer::new_named(
            "processes",
            "",
            w,
            h,
        )));
        let canvas = egotop::lua::LuaCanvasHandle::new(buf, theme.clone());
        render
            .call::<()>((canvas, ctx.clone()))
            .unwrap_or_else(|e| panic!("sakura processes render failed at {w}x{h}: {e}"));
    }
}

#[test]
fn sakura_processes_filter_cursor_mid_text_has_no_phantom_space() {
    use mlua::ObjectLike;
    let mon = Arc::new(ProcessMonitor::with_snapshot(ProcessSnapshot {
        generation: 1,
        sampled_at_ms: 100,
        cpu_ready: true,
        processes: vec![sample_proc(
            101,
            "firefox",
            Some(12.0),
            Some(64 * 1024 * 1024),
            Some("user"),
            ProcessStatus::Running,
        )],
    }));
    let lua = make_lua_with_monitor(mon);
    let egotop_tbl: Table = lua.globals().get("egotop").unwrap();
    egotop::lua::editor::register_interaction_helpers(&lua, &egotop_tbl).unwrap();
    let pkg: Table = lua.globals().get("package").unwrap();
    let cur_p: String = pkg.get("path").unwrap_or_default();
    let sakura_root = if std::path::Path::new("packages/sakura").is_dir() {
        "packages/sakura"
    } else {
        "../egotop-official-packages/packages/sakura"
    };
    pkg.set("path", format!("{sakura_root}/?.lua;{cur_p}"))
        .unwrap();
    let src = std::fs::read_to_string(format!("{sakura_root}/panels/processes.lua")).unwrap();
    let module: Table = lua.load(&src).eval().unwrap();
    let init: mlua::Function = module.get("init").unwrap();
    let on_event: mlua::Function = module.get("on_event").unwrap();
    let render: mlua::Function = module.get("render").unwrap();

    let ctx = lua.create_table().unwrap();
    ctx.set("state", lua.create_table().unwrap()).unwrap();
    ctx.set("scroll", 0usize).unwrap();
    ctx.set("capture", "text").unwrap();
    ctx.set(
        "set_scroll",
        lua.create_function(|_, _v: usize| Ok(())).unwrap(),
    )
    .unwrap();
    ctx.set(
        "set_scroll_max",
        lua.create_function(|_, _max: usize| Ok(())).unwrap(),
    )
    .unwrap();
    ctx.set(
        "request_redraw",
        lua.create_function(|_, ()| Ok(())).unwrap(),
    )
    .unwrap();
    ctx.set(
        "set_capture",
        lua.create_function(|_, _mode: String| Ok(())).unwrap(),
    )
    .unwrap();
    init.call::<()>(ctx.clone()).unwrap();

    for ch in ["f", "i"] {
        let ev = lua.create_table().unwrap();
        ev.set("type", "text").unwrap();
        ev.set("text", ch).unwrap();
        on_event.call::<bool>((ev, ctx.clone())).unwrap();
    }
    let left_ev = lua.create_table().unwrap();
    left_ev.set("type", "key").unwrap();
    left_ev.set("key", "left").unwrap();
    left_ev.set("mods", lua.create_table().unwrap()).unwrap();
    on_event.call::<bool>((left_ev, ctx.clone())).unwrap();

    let st: Table = ctx.get("state").unwrap();
    let ed: mlua::AnyUserData = st.get("editor").unwrap();
    let val: String = ed.call_method("value", ()).unwrap();
    assert_eq!(val, "fi");

    let theme = egotop::ui::theme::Theme::from_config(&egotop::config::ThemeConfig::default());
    for t in [0.0f64, 0.6f64] {
        ctx.set("time", t).unwrap();
        let buf = Arc::new(std::sync::Mutex::new(egotop::lua::CanvasBuffer::new_named(
            "processes",
            "",
            60,
            10,
        )));
        let canvas = egotop::lua::LuaCanvasHandle::new(Arc::clone(&buf), theme.clone());
        render.call::<()>((canvas, ctx.clone())).unwrap();
        let guard = buf.lock().unwrap();
        let row0: String = (0..10)
            .map(|x| guard.get_cell(x, 0).map_or(" ", |c| c.ch.as_str()))
            .collect();
        assert!(
            row0.starts_with("/ fi"),
            "expected '/ fi' without phantom space at t={t}, got {row0:?}"
        );
    }
}
