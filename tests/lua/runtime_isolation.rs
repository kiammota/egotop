use crate::harness::LuaTestEnv;
use egotop::lua::{LuaParseOutcome, classify_lua_source};
use std::time::{Duration, Instant};

#[test]
fn classify_lua_source_distinguishes_ok_incomplete_and_syntax_error() {
    assert_eq!(
        classify_lua_source("local x = 1 + 2", "ok.lua"),
        LuaParseOutcome::Ok
    );
    assert!(matches!(
        classify_lua_source("egotop.config({ name = ", "typing.lua"),
        LuaParseOutcome::Incomplete { .. }
    ));
    assert!(matches!(
        classify_lua_source("local = 123", "broken.lua"),
        LuaParseOutcome::SyntaxError { .. }
    ));
}

#[test]
fn infinite_loop_is_aborted_by_vm_hook_without_hanging() {
    let started = Instant::now();
    let res = LuaTestEnv::load_str("while true do end");
    assert!(res.is_err(), "infinite loop must abort with error");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "infinite loop took too long to abort: {:?}",
        started.elapsed()
    );
}

#[test]
fn deep_recursion_is_caught_cleanly_without_stack_crash() {
    let res = LuaTestEnv::load_str(
        r##"
        local function recurse(n)
            return recurse(n + 1) + 1
        end
        recurse(1)
        "##,
    );
    assert!(res.is_err(), "deep recursion must fail cleanly");
}

#[test]
fn excessive_memory_allocation_is_stopped_by_vm_memory_limit() {
    let res = LuaTestEnv::load_str(
        r##"
        local junk = {}
        local block = string.rep("X", 1024 * 256)
        for i = 1, 2000 do
            junk[i] = block .. tostring(i)
        end
        "##,
    );
    assert!(
        res.is_err(),
        "excessive allocation must be stopped by VM memory limit"
    );
}

#[test]
fn failed_configuration_never_contaminates_subsequent_valid_configuration() {
    assert!(LuaTestEnv::load_str(r##"egotop.config({ bad_key = 1 }); error("boom")"##).is_err());
    let clean = LuaTestEnv::assert_ok(
        r##"
        egotop.config({ name = "CleanAfterFailure" })
        "##,
    );
    assert_eq!(clean.config.general.name, "CleanAfterFailure");
}

#[test]
fn dangerous_os_and_io_globals_are_blocked_in_sandboxed_vm() {
    let res = LuaTestEnv::load_str(
        r##"
        assert(os == nil or os.execute == nil, "os.execute must not be available")
        assert(io == nil, "io must not be available")
        "##,
    );
    assert!(res.is_ok(), "sandbox check failed: {:?}", res.err());
}
