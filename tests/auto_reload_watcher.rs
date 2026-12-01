//! Automatic filesystem watcher → full reload integration tests.

use egotop::animation::AnimationCatalog;
use egotop::command::completion::{CompletionContext, CompletionEngine};
use egotop::command::{CommandRegistry, ParsedCommand, parse_command};
use egotop::config::Config;
use egotop::runtime::debouncer::WatchEventKind;
use egotop::runtime::{ConfigurationRuntime, RuntimePaths, is_ignored_watch_path};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unique_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("egotop-watch-{label}-{nanos}"));
    let _ = fs::remove_dir_all(&root);
    for sub in [
        "themes",
        "animations",
        "layouts",
        "fonts",
        "effects",
        "panels",
    ] {
        fs::create_dir_all(root.join(sub)).unwrap();
    }
    root
}

fn write(path: &Path, body: &str) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn poll_after_debounce(
    runtime: &mut ConfigurationRuntime,
) -> Option<egotop::runtime::RuntimeCommit> {
    // First poll enqueues injected events into the debouncer with `Instant::now()`.
    let _ = runtime.poll();
    std::thread::sleep(Duration::from_millis(150));
    // Second poll flushes the debounce window.
    runtime.poll()
}

fn start(root: PathBuf) -> ConfigurationRuntime {
    ConfigurationRuntime::start(RuntimePaths::from_root_dir(root), Config::default(), false)
}

#[test]
fn write_command_is_removed_from_parser_and_completion() {
    assert!(parse_command(":write").is_err());
    assert!(parse_command(":w").is_err());
    assert!(parse_command(":write config").is_err());
    assert_eq!(parse_command(":wq").unwrap(), ParsedCommand::Quit);
    assert_eq!(parse_command(":reload").unwrap(), ParsedCommand::Reload);
    assert_eq!(parse_command(":q").unwrap(), ParsedCommand::Quit);

    let registry = CommandRegistry::new();
    let themes = vec![];
    let animations = AnimationCatalog::load();
    let layouts = vec![];
    let containers = vec![];
    let ctx = CompletionContext {
        themes: &themes,
        animations: &animations,
        layouts: &layouts,
        containers: &containers,
    };
    let all = CompletionEngine::complete("", 0, &registry, &ctx);
    assert_eq!(
        all.items
            .iter()
            .filter(|i| i.insert_text == "write")
            .count(),
        0
    );
    assert!(
        all.items.iter().any(|i| i.insert_text == "reload"),
        "reload must remain"
    );
}

#[test]
fn ignored_paths_skip_editor_and_vcs_noise() {
    assert!(is_ignored_watch_path(Path::new("/tmp/foo.swp")));
    assert!(is_ignored_watch_path(Path::new("/tmp/file.lua~")));
    assert!(is_ignored_watch_path(Path::new("/tmp/.#egotop.lua")));
    assert!(is_ignored_watch_path(Path::new("/tmp/4913")));
    assert!(is_ignored_watch_path(Path::new("/proj/.git/config")));
    assert!(is_ignored_watch_path(Path::new(
        "/proj/target/debug/egotop"
    )));
    assert!(!is_ignored_watch_path(Path::new("/cfg/egotop.lua")));
    assert!(!is_ignored_watch_path(Path::new("/cfg/themes/nord.lua")));
}

#[test]
fn filesystem_modify_triggers_full_reload_via_poll() {
    let root = unique_root("mod");
    let cfg = root.join("egotop.lua");
    write(
        &cfg,
        r#"egotop.config({ name = "before", refresh_rate_ms = 1000 })"#,
    );
    let mut runtime = start(root.clone());
    let first = runtime.reload_all();
    assert!(!first.had_errors, "{}", first.summary);
    assert_eq!(runtime.state().config.general.name, "before");
    let generation = runtime.state().generation;

    write(
        &cfg,
        r#"egotop.config({ name = "after-edit", refresh_rate_ms = 1000 })"#,
    );
    runtime
        .watcher()
        .inject_event(cfg.clone(), WatchEventKind::Modified);

    // Debounce window is 120ms; wait and poll.
    let commit = poll_after_debounce(&mut runtime);
    assert!(
        commit.is_some(),
        "poll should produce a commit after debounce"
    );
    let commit = commit.unwrap();
    assert!(!commit.had_errors, "{}", commit.summary);
    assert!(commit.full_reload);
    assert!(runtime.state().generation > generation);
    assert_eq!(runtime.state().config.general.name, "after-edit");
}

#[test]
fn invalid_file_keeps_lkg_and_watcher_recovers_on_fix() {
    let root = unique_root("recover");
    let cfg = root.join("egotop.lua");
    write(
        &cfg,
        r#"egotop.config({ name = "good", refresh_rate_ms = 1000 })"#,
    );
    let mut runtime = start(root.clone());
    assert!(!runtime.reload_all().had_errors);
    let name = runtime.state().config.general.name.clone();
    let generation = runtime.state().generation;

    write(&cfg, "egotop.config({ name = ");
    runtime
        .watcher()
        .inject_event(cfg.clone(), WatchEventKind::Modified);
    let bad = poll_after_debounce(&mut runtime).expect("debounced bad reload");
    assert!(bad.had_errors);
    assert_eq!(runtime.state().generation, generation);
    assert_eq!(runtime.state().config.general.name, name);

    write(
        &cfg,
        r#"egotop.config({ name = "fixed", refresh_rate_ms = 1000 })"#,
    );
    runtime
        .watcher()
        .inject_event(cfg.clone(), WatchEventKind::Modified);
    let ok = poll_after_debounce(&mut runtime).expect("recovery reload");
    assert!(!ok.had_errors, "{}", ok.summary);
    assert_eq!(runtime.state().config.general.name, "fixed");
}

#[test]
fn theme_create_and_delete_trigger_full_reload() {
    let root = unique_root("theme-fs");
    write(&root.join("egotop.lua"), r#"egotop.config({ name = "t" })"#);
    let mut runtime = start(root.clone());
    assert!(!runtime.reload_all().had_errors);

    let theme = root.join("themes/flash.lua");
    write(
        &theme,
        r##"
return {
  name = "flash",
  primary = "#FF0000",
  background = "#000000",
  text = "#FFFFFF",
  border = "#111111",
}
"##,
    );
    runtime
        .watcher()
        .inject_event(theme.clone(), WatchEventKind::Created);
    let commit = poll_after_debounce(&mut runtime).expect("create reload");
    assert!(!commit.had_errors, "{}", commit.summary);
    assert!(commit.full_reload);
    assert!(runtime.state().themes.contains_key("flash"));

    fs::remove_file(&theme).unwrap();
    runtime
        .watcher()
        .inject_event(theme, WatchEventKind::Removed);
    let commit = poll_after_debounce(&mut runtime).expect("delete reload");
    assert!(!commit.had_errors, "{}", commit.summary);
    assert!(!runtime.state().themes.contains_key("flash"));
}

#[test]
fn rapid_events_debounce_to_single_full_reload() {
    let root = unique_root("debounce");
    let cfg = root.join("egotop.lua");
    write(&cfg, r#"egotop.config({ name = "n0" })"#);
    let mut runtime = start(root.clone());
    assert!(!runtime.reload_all().had_errors);
    let gen0 = runtime.state().generation;

    for i in 1..=5 {
        write(&cfg, &format!(r#"egotop.config({{ name = "n{i}" }})"#));
        runtime
            .watcher()
            .inject_event(cfg.clone(), WatchEventKind::Modified);
    }
    let _ = runtime.poll(); // enqueue
    std::thread::sleep(Duration::from_millis(160));
    let mut commits = 0;
    while let Some(c) = runtime.poll() {
        commits += 1;
        assert!(c.full_reload || c.had_errors || !c.summary.is_empty());
    }
    // At least one reload applied the latest content.
    assert!(runtime.state().generation > gen0);
    assert_eq!(runtime.state().config.general.name, "n5");
    assert!(commits <= 2, "debounced to few reloads, got {commits}");
}

#[test]
fn ignored_noise_does_not_reload() {
    let root = unique_root("noise");
    let cfg = root.join("egotop.lua");
    write(&cfg, r#"egotop.config({ name = "stable" })"#);
    let mut runtime = start(root.clone());
    assert!(!runtime.reload_all().had_errors);
    let generation = runtime.state().generation;

    let noise = root.join("egotop.lua.swp");
    write(&noise, "junk");
    runtime
        .watcher()
        .inject_event(noise, WatchEventKind::Modified);
    assert!(poll_after_debounce(&mut runtime).is_none());
    assert_eq!(runtime.state().generation, generation);
    assert_eq!(runtime.state().config.general.name, "stable");
}

#[test]
fn watch_roots_include_resource_directories() {
    let root = unique_root("roots");
    let paths = RuntimePaths::from_root_dir(root.clone());
    let roots = paths.watch_roots();
    assert!(roots.iter().any(|r| r == &root));
    assert!(
        roots
            .iter()
            .any(|r| r.ends_with("themes") || root.join("themes").starts_with(r))
    );
}
