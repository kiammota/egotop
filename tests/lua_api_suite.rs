//! Comprehensive Neovim-inspired Lua API test suite for Egotop.
//!
//! Run all functional, negative, ownership, runtime, metrics, fuzz, and regression tests:
//!   cargo test --test lua_api_suite
//!
//! Run heavy stress/stability benchmarks separately:
//!   cargo test --test lua_api_suite -- --ignored

#[path = "lua/harness.rs"]
mod harness;

#[path = "lua/api_functions.rs"]
mod api_functions;

#[path = "lua/invalid_inputs.rs"]
mod invalid_inputs;

#[path = "lua/ownership_lifecycle.rs"]
mod ownership_lifecycle;

#[path = "lua/runtime_isolation.rs"]
mod runtime_isolation;

#[path = "lua/canvas_and_metrics.rs"]
mod canvas_and_metrics;

#[path = "lua/fuzz_and_properties.rs"]
mod fuzz_and_properties;

#[path = "lua/regressions.rs"]
mod regressions;

#[path = "lua/stress_stability.rs"]
mod stress_stability;
