use egotop::cli::parser::{
    CliColorWhen, CliOperation, CliStartup, parse_from, resolve_color_enabled,
};
use egotop::cli::target::{TargetKind, classify_config_target, classify_install_target};
use egotop::packages::{
    PackagePaths, SilentProgress, UserPublisherManifest, publish_configuration,
};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempSandbox {
    base: PathBuf,
    home: PathBuf,
    xdg_config: PathBuf,
    cwd: PathBuf,
}

impl TempSandbox {
    fn new(label: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "egotop_cli_test_{label}_{}_{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        let xdg_config = home.join(".config");
        let cwd = base.join("cwd");
        fs::create_dir_all(&xdg_config).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        Self {
            base,
            home,
            xdg_config,
            cwd,
        }
    }

    fn pkg_paths(&self) -> PackagePaths {
        PackagePaths::from_roots(
            self.xdg_config.join("egotop"),
            self.xdg_config.join("egotop-publishes"),
        )
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_egotop"));
        c.current_dir(&self.cwd);
        c.env("HOME", &self.home);
        c.env("XDG_CONFIG_HOME", &self.xdg_config);
        c.env_remove("NO_COLOR");
        c.env("TERM", "xterm-256color");
        c
    }
}

impl Drop for TempSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn write_sample_pkg_dir(dir: &Path, title: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("egotop.lua"),
        format!(
            r#"
egotop.config({{ name = "{title}" }})
egotop.layout({{
    containers = {{
        egotop.container({{
            id = "main",
            title = "{title}",
            content = {{ egotop.text({{ content = "{title}" }}) }},
        }}),
    }},
}})
"#
        ),
    )
    .unwrap();
}

fn publish_zip_to(paths: &PackagePaths, src_dir: &Path, name: &str, version: &str) -> PathBuf {
    let mut meta = UserPublisherManifest::default();
    meta.package.name = Some(name.into());
    meta.package.version = Some(version.into());
    meta.package.authors = vec!["Tester".into()];
    meta.package.description = Some(format!("{name} test package"));
    meta.package.license = Some("MIT".into());
    meta.egotop.min_version = Some("0.1.0".into());

    let outcome = publish_configuration(
        paths,
        src_dir,
        &src_dir.join("egotop.lua"),
        &meta,
        &mut SilentProgress,
    )
    .unwrap();
    outcome.archive_path
}

#[test]
fn parser_supports_all_unix_flag_forms_and_dash_dash() {
    // -c x, -cx, --config=x, --config x, -dc x, -dcx
    let c1 = parse_from(["egotop", "-c", "sakura"]).unwrap();
    assert_eq!(c1.operation(), CliOperation::Dashboard);
    assert_eq!(c1.config.as_deref(), Some("sakura"));

    let c2 = parse_from(["egotop", "-csakura"]).unwrap();
    assert_eq!(c2.config.as_deref(), Some("sakura"));

    let c3 = parse_from(["egotop", "--config=sakura"]).unwrap();
    assert_eq!(c3.config.as_deref(), Some("sakura"));

    let c4 = parse_from(["egotop", "--config", "sakura"]).unwrap();
    assert_eq!(c4.config.as_deref(), Some("sakura"));

    let dc1 = parse_from(["egotop", "-dc", "sakura"]).unwrap();
    assert_eq!(dc1.operation(), CliOperation::Doctor);
    assert_eq!(dc1.config.as_deref(), Some("sakura"));

    let dc2 = parse_from(["egotop", "-dcsakrua"]).unwrap();
    assert_eq!(dc2.operation(), CliOperation::Doctor);
    assert_eq!(dc2.config.as_deref(), Some("sakrua"));

    let iq = parse_from(["egotop", "-iq", "./a.zip", "b"]).unwrap();
    assert_eq!(iq.operation(), CliOperation::Install);
    assert!(iq.quiet);
    assert_eq!(iq.targets, vec!["./a.zip", "b"]);

    let dash_dash = parse_from(["egotop", "-i", "--", "-weird.zip"]).unwrap();
    assert_eq!(dash_dash.operation(), CliOperation::Install);
    assert_eq!(dash_dash.targets, vec!["-weird.zip"]);

    let dash = parse_from([
        "egotop",
        "-p=2",
        "--startup=cursor",
        "--no-intro",
        "--color=always",
    ])
    .unwrap();
    assert_eq!(dash.page, Some(2));
    assert_eq!(dash.startup, Some(CliStartup::Cursor));
    assert!(dash.no_intro);
    assert_eq!(dash.color, CliColorWhen::Always);
}

#[test]
fn parser_enforces_operation_exclusivity_target_counts_and_no_abbreviations() {
    // Two operations must fail (exit 2)
    for pair in [
        vec!["egotop", "-l", "-d"],
        vec!["egotop", "-i", "-r", "sakura"],
        vec!["egotop", "--show-config", "--check-config"],
        vec!["egotop", "--list-fonts", "--list-contexts"],
        vec!["egotop", "--publish", "a", "--activate", "b"],
        vec!["egotop", "--config-path", "--print-default-config"],
    ] {
        let err = parse_from(pair).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }

    // Target counts per operation
    assert_eq!(parse_from(["egotop", "-i"]).unwrap_err().exit_code(), 2);
    assert!(parse_from(["egotop", "-i", "a"]).is_ok());
    assert!(parse_from(["egotop", "-i", "./a.zip", "b"]).is_ok());

    assert_eq!(parse_from(["egotop", "-r"]).unwrap_err().exit_code(), 2);
    assert!(parse_from(["egotop", "-r", "a", "b"]).is_ok());

    assert_eq!(
        parse_from(["egotop", "--publish"]).unwrap_err().exit_code(),
        2
    );
    assert!(parse_from(["egotop", "--publish", "a"]).is_ok());
    assert_eq!(
        parse_from(["egotop", "--publish", "a", "b"])
            .unwrap_err()
            .exit_code(),
        2
    );

    assert_eq!(
        parse_from(["egotop", "--activate"])
            .unwrap_err()
            .exit_code(),
        2
    );
    assert!(parse_from(["egotop", "--activate", "a"]).is_ok());
    assert_eq!(
        parse_from(["egotop", "--activate", "a", "b"])
            .unwrap_err()
            .exit_code(),
        2
    );

    for zero_target_op in [
        "-l",
        "-d",
        "--list-fonts",
        "--list-contexts",
        "--show-config",
        "--config-path",
        "--check-config",
        "--print-default-config",
    ] {
        assert!(parse_from(["egotop", zero_target_op]).is_ok());
        assert_eq!(
            parse_from(["egotop", zero_target_op, "extra"])
                .unwrap_err()
                .exit_code(),
            2,
            "{zero_target_op} must reject positional target"
        );
    }

    // Positional target without operation -> usage error (exit 2)
    assert_eq!(parse_from(["egotop", "sakura"]).unwrap_err().exit_code(), 2);

    // No automatic abbreviation of long options
    for abbrev in ["--li", "--doc", "--list-f", "--check-con", "--show-con"] {
        assert_eq!(
            parse_from(["egotop", abbrev]).unwrap_err().exit_code(),
            2,
            "abbreviation {abbrev} must be rejected"
        );
    }
}

#[test]
fn parser_enforces_operation_modifier_matrix() {
    // Dashboard-only modifiers (-p, --startup, --no-intro)
    assert!(parse_from(["egotop", "-p", "1", "--startup", "normal", "--no-intro"]).is_ok());
    for op in [
        vec!["-l"],
        vec!["-d"],
        vec!["-i", "a"],
        vec!["-r", "a"],
        vec!["--publish", "a"],
        vec!["--activate", "a"],
        vec!["--list-fonts"],
        vec!["--list-contexts"],
        vec!["--show-config"],
        vec!["--config-path"],
        vec!["--check-config"],
        vec!["--print-default-config"],
    ] {
        for mod_flag in [
            vec!["-p", "1"],
            vec!["--startup", "cursor"],
            vec!["--no-intro"],
        ] {
            let mut argv = vec!["egotop"];
            argv.extend(op.iter().copied());
            argv.extend(mod_flag.iter().copied());
            assert_eq!(
                parse_from(argv.clone()).unwrap_err().exit_code(),
                2,
                "expected conflict for {argv:?}"
            );
        }
    }

    // -c allowed vs disallowed
    for ok_c in [
        vec!["egotop", "-c", "x"],
        vec!["egotop", "-dc", "x"],
        vec!["egotop", "--publish", "pkg", "-c", "x"],
        vec!["egotop", "--show-config", "-c", "x"],
        vec!["egotop", "--config-path", "-c", "x"],
        vec!["egotop", "--check-config", "-c", "x"],
    ] {
        assert!(parse_from(ok_c.clone()).is_ok(), "expected ok for {ok_c:?}");
    }
    for bad_c in [
        vec!["egotop", "-i", "a", "-c", "x"],
        vec!["egotop", "-r", "a", "-c", "x"],
        vec!["egotop", "-l", "-c", "x"],
        vec!["egotop", "--activate", "a", "-c", "x"],
        vec!["egotop", "--list-fonts", "-c", "x"],
        vec!["egotop", "--list-contexts", "-c", "x"],
        vec!["egotop", "--print-default-config", "-c", "x"],
    ] {
        assert_eq!(
            parse_from(bad_c.clone()).unwrap_err().exit_code(),
            2,
            "expected conflict for {bad_c:?}"
        );
    }

    // -f and --no-activate require --install
    assert!(parse_from(["egotop", "-i", "-f", "--no-activate", "a"]).is_ok());
    assert_eq!(parse_from(["egotop", "-f"]).unwrap_err().exit_code(), 2);
    assert_eq!(
        parse_from(["egotop", "-f", "-r", "a"])
            .unwrap_err()
            .exit_code(),
        2
    );
    assert_eq!(
        parse_from(["egotop", "--no-activate", "-l"])
            .unwrap_err()
            .exit_code(),
        2
    );

    // --non-interactive requires --publish, --install, or --update
    assert!(parse_from(["egotop", "--publish", "a", "--non-interactive"]).is_ok());
    assert!(parse_from(["egotop", "--install", "a", "--non-interactive"]).is_ok());
    assert!(parse_from(["egotop", "--update", "--non-interactive"]).is_ok());
    assert_eq!(
        parse_from(["egotop", "--non-interactive"])
            .unwrap_err()
            .exit_code(),
        2
    );
    assert_eq!(
        parse_from(["egotop", "--non-interactive", "-r", "a"])
            .unwrap_err()
            .exit_code(),
        2
    );

    // -q allowed vs disallowed
    for ok_q in [
        vec!["egotop", "-lq"],
        vec!["egotop", "-iq", "a"],
        vec!["egotop", "-rq", "a"],
        vec!["egotop", "-dq"],
        vec!["egotop", "--publish", "a", "-q"],
        vec!["egotop", "--activate", "a", "-q"],
        vec!["egotop", "--check-config", "-q"],
        vec!["egotop", "--list-fonts", "-q"],
    ] {
        assert!(parse_from(ok_q.clone()).is_ok(), "expected ok for {ok_q:?}");
    }
    for bad_q in [
        vec!["egotop", "-q"],
        vec!["egotop", "--show-config", "-q"],
        vec!["egotop", "--config-path", "-q"],
        vec!["egotop", "--print-default-config", "-q"],
        vec!["egotop", "--list-contexts", "-q"],
    ] {
        assert_eq!(
            parse_from(bad_q.clone()).unwrap_err().exit_code(),
            2,
            "expected conflict for {bad_q:?}"
        );
    }
}

#[test]
fn target_classification_is_purely_lexical_without_filesystem_fallback() {
    assert_eq!(classify_config_target("sakura"), TargetKind::Name);
    assert_eq!(classify_config_target("sakura@1.0.0"), TargetKind::Name);
    assert_eq!(classify_config_target("./sakura"), TargetKind::Path);
    assert_eq!(classify_config_target("dir/sakura"), TargetKind::Path);
    assert_eq!(classify_config_target("sakura.lua"), TargetKind::Path);

    assert_eq!(classify_install_target("sakura"), TargetKind::Name);
    assert_eq!(classify_install_target("sakura@1.0.0"), TargetKind::Name);
    assert_eq!(classify_install_target("packages/sakura"), TargetKind::Path);
    assert_eq!(classify_install_target("./pkg"), TargetKind::Path);
    assert_eq!(classify_install_target("pkg.zip"), TargetKind::Path);

    // End-to-end verification: a file/dir literally named `sakura` in CWD must NEVER
    // be used when `-c sakura` or `-i sakura` is given.
    let sb = TempSandbox::new("lexical_no_fallback");
    fs::write(
        sb.cwd.join("sakura"),
        "egotop.config({ name = 'cwd-trap' })\n",
    )
    .unwrap();

    let res = sb
        .cmd()
        .args(["--config-path", "-c", "sakura"])
        .output()
        .unwrap();
    assert_eq!(res.status.code(), Some(1));
    assert!(res.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&res.stderr);
    assert_eq!(
        stderr.trim(),
        "egotop: configuração 'sakura' não encontrada (veja: egotop -l)"
    );

    // Explicitly passing `./sakura` (contains `/`) classifies as Path and uses the CWD file.
    let res_path = sb
        .cmd()
        .args(["--config-path", "-c", "./sakura"])
        .output()
        .unwrap();
    assert_eq!(res_path.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&res_path.stdout).trim(), "./sakura");

    // A name ending in `.lua` is classified as Path and must NOT fall back to an installed config
    // even if an installed config literally named `foo.lua` existed (or failed to open).
    let res_ext = sb
        .cmd()
        .args(["--config-path", "-c", "nonexistent.lua"])
        .output()
        .unwrap();
    assert_eq!(res_ext.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&res_ext.stdout).trim(),
        "nonexistent.lua"
    );

    // `-i sakura` must ignore `./sakura` in CWD and search only publishes_dir.
    let pkg_src = sb.base.join("src_pkg");
    write_sample_pkg_dir(&pkg_src, "Sakura");
    let _published_zip = publish_zip_to(&sb.pkg_paths(), &pkg_src, "sakura", "1.0.0");

    // Missing path `./missing.zip` must NOT fall back to published package `sakura`.
    let bad_zip = sb.cmd().args(["-i", "./missing.zip"]).output().unwrap();
    assert_eq!(bad_zip.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad_zip.stderr).contains("egotop: "));

    // Also test a directory named `trap` in CWD with manifest.toml: `egotop -i trap`
    // must treat `trap` as a Name (not found in publishes), never installing `./trap`.
    let trap_dir = sb.cwd.join("trap");
    write_sample_pkg_dir(&trap_dir, "Trap");
    fs::write(trap_dir.join("manifest.toml"), "[package]\nname = 'trap'\n").unwrap();
    let trap_out = sb.cmd().args(["-i", "trap"]).output().unwrap();
    assert_eq!(trap_out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&trap_out.stderr).contains("published package 'trap' not found")
    );
}

#[test]
fn legacy_subcommands_return_usage_error_exit_2() {
    let sb = TempSandbox::new("legacy_subcmds");
    for args in [
        vec!["doctor"],
        vec!["config"],
        vec!["config", "show"],
        vec!["install", "sakura"],
        vec!["remove", "sakura"],
        vec!["publish"],
        vec!["fonts", "list"],
        vec!["context", "list"],
        vec!["help"],
    ] {
        let out = sb.cmd().args(&args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "legacy invocation {args:?} should exit with 2, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

#[test]
fn color_precedence_and_no_color_spec_behavior() {
    // Precedence: --color > non-empty NO_COLOR > TERM=dumb > TTY
    assert!(resolve_color_enabled(
        CliColorWhen::Always,
        Some(OsStr::new("1")),
        Some("dumb"),
        false
    ));
    assert!(!resolve_color_enabled(
        CliColorWhen::Never,
        None,
        Some("xterm-256color"),
        true
    ));
    // Non-empty NO_COLOR disables auto color on TTY
    assert!(!resolve_color_enabled(
        CliColorWhen::Auto,
        Some(OsStr::new("1")),
        Some("xterm-256color"),
        true
    ));
    // Empty NO_COLOR="" does NOT disable color per no-color.org
    assert!(resolve_color_enabled(
        CliColorWhen::Auto,
        Some(OsStr::new("")),
        Some("xterm-256color"),
        true
    ));
    // TERM=dumb disables auto color on TTY
    assert!(!resolve_color_enabled(
        CliColorWhen::Auto,
        None,
        Some("dumb"),
        true
    ));
    // Non-TTY disables auto color
    assert!(!resolve_color_enabled(
        CliColorWhen::Auto,
        None,
        Some("xterm-256color"),
        false
    ));
    assert!(resolve_color_enabled(
        CliColorWhen::Auto,
        None,
        Some("xterm-256color"),
        true
    ));

    // Subprocess checks for ANSI codes
    let sb = TempSandbox::new("color_subproc");
    let no_color = sb.cmd().args(["-d"]).env("NO_COLOR", "1").output().unwrap();
    assert!(!String::from_utf8_lossy(&no_color.stdout).contains('\x1b'));
    assert!(!String::from_utf8_lossy(&no_color.stderr).contains('\x1b'));

    let dumb = sb.cmd().args(["-d"]).env("TERM", "dumb").output().unwrap();
    assert!(!String::from_utf8_lossy(&dumb.stdout).contains('\x1b'));
    assert!(!String::from_utf8_lossy(&dumb.stderr).contains('\x1b'));

    let forced_color = sb
        .cmd()
        .args(["-d", "--color=always"])
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&forced_color.stdout).contains('\x1b'));
}

#[test]
fn list_format_streams_quiet_doctor_edited_and_epipe() {
    let sb = TempSandbox::new("list_doctor_epipe");
    let paths = sb.pkg_paths();
    fs::create_dir_all(&paths.root_dir).unwrap();

    let src1 = sb.base.join("pkg_alpha");
    write_sample_pkg_dir(&src1, "Alpha");
    let zip1 = publish_zip_to(&paths, &src1, "alpha", "1.0.0");

    let src2 = sb.base.join("pkg_beta");
    write_sample_pkg_dir(&src2, "Beta");
    let _zip2 = publish_zip_to(&paths, &src2, "beta", "2.3.4");

    // Install alpha via path and beta via published name (suppressing progress with -q)
    let inst_out = sb
        .cmd()
        .args(["-iq", zip1.to_str().unwrap(), "beta"])
        .output()
        .unwrap();
    assert_eq!(
        inst_out.status.code(),
        Some(0),
        "install stderr: {}",
        String::from_utf8_lossy(&inst_out.stderr)
    );
    // Progress suppressed with -q on stderr; stdout contains installed results
    assert!(inst_out.stderr.is_empty());
    let inst_stdout = String::from_utf8_lossy(&inst_out.stdout);
    assert!(inst_stdout.contains("alpha@1.0.0"));
    assert!(inst_stdout.contains("beta@2.3.4"));

    // Non-TTY `-l`: `NAME VERSION` separated by space, no markers, no `original`, no ANSI
    let list_out = sb.cmd().args(["-l"]).output().unwrap();
    assert_eq!(list_out.status.code(), Some(0));
    assert!(list_out.stderr.is_empty());
    let list_str = String::from_utf8_lossy(&list_out.stdout);
    assert!(!list_str.contains('\x1b'));
    assert!(!list_str.contains("original"));
    assert!(!list_str.contains("[EDITED]"));
    assert_eq!(
        list_str.lines().collect::<Vec<_>>(),
        vec!["alpha 1.0.0", "beta 2.3.4"]
    );

    // `-lq`: only names
    let list_q = sb.cmd().args(["-lq"]).output().unwrap();
    assert_eq!(list_q.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&list_q.stdout)
            .lines()
            .collect::<Vec<_>>(),
        vec!["alpha", "beta"]
    );

    // Edit alpha locally -> [EDITED] status in -d must emit [WARN] on stderr and still exit 0
    let (records, _) = egotop::packages::list_installed_configs(&paths).unwrap();
    let alpha_rec = records.iter().find(|r| r.name == "alpha").unwrap();
    let alpha_lua = paths
        .packages_dir
        .join(&alpha_rec.dir_name)
        .join("egotop.lua");
    let orig_alpha = fs::read_to_string(&alpha_lua).unwrap();
    fs::write(&alpha_lua, format!("{orig_alpha}\n-- edited\n")).unwrap();

    let doc_edited = sb.cmd().args(["-d", "-c", "alpha"]).output().unwrap();
    assert_eq!(
        doc_edited.status.code(),
        Some(0),
        "doctor with EDITED warning only must exit 0, stderr: {}",
        String::from_utf8_lossy(&doc_edited.stderr)
    );
    assert!(String::from_utf8_lossy(&doc_edited.stderr).contains("[WARN]"));
    assert!(!String::from_utf8_lossy(&doc_edited.stderr).contains("[FAIL]"));

    // `--activate original` restores original; `-r alpha beta` removes both
    let act_orig = sb.cmd().args(["--activate", "original"]).output().unwrap();
    assert_eq!(act_orig.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&act_orig.stdout).trim(), "original");

    let rem_out = sb.cmd().args(["-r", "alpha", "beta"]).output().unwrap();
    assert_eq!(rem_out.status.code(), Some(0));
    // Progress lines on stderr when not quiet
    assert!(String::from_utf8_lossy(&rem_out.stderr).contains("Removed alpha@1.0.0"));
    assert_eq!(
        String::from_utf8_lossy(&rem_out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        vec!["alpha@1.0.0", "beta@2.3.4"]
    );

    // EPIPE test via shell pipeline `egotop -l | head -n 1` (using 2 fresh installs)
    let _ = sb.cmd().args(["-iq", "alpha", "beta"]).output().unwrap();
    let bin = env!("CARGO_BIN_EXE_egotop");
    let pipe_out = Command::new("sh")
        .arg("-c")
        .arg(format!("'{bin}' -l | head -n 1"))
        .env("HOME", &sb.home)
        .env("XDG_CONFIG_HOME", &sb.xdg_config)
        .output()
        .unwrap();
    assert!(pipe_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&pipe_out.stdout).trim(),
        "alpha 1.0.0"
    );
    assert!(pipe_out.stderr.is_empty());
}

#[test]
fn dashboard_requires_tty_without_entering_raw_mode() {
    let sb = TempSandbox::new("no_tty");
    let out = sb
        .cmd()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "must not enter raw/alt screen");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("egotop: "), "got: {stderr}");
}

#[cfg(unix)]
#[test]
fn pty_launches_dashboard_without_args_and_renders_tty_list() {
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::time::{Duration, Instant};

    let sb = TempSandbox::new("pty_checks");
    let paths = sb.pkg_paths();
    fs::create_dir_all(&paths.root_dir).unwrap();
    let src = sb.base.join("pkg_pty");
    write_sample_pkg_dir(&src, "PtyPkg");
    let zip_path = publish_zip_to(&paths, &src, "ptypkg", "1.2.3");
    let install_res = sb
        .cmd()
        .args(["-iq", zip_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(install_res.status.code(), Some(0));

    // Helper closure to run binary connected to a real PTY
    let run_in_pty = |args: &[&str], send_quit: bool| -> (i32, String) {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let ws = libc::winsize {
            ws_row: 30,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        unsafe {
            libc::ioctl(master, libc::TIOCSWINSZ, &ws);
        }

        let slave_in = unsafe { Stdio::from_raw_fd(libc::dup(slave)) };
        let slave_out = unsafe { Stdio::from_raw_fd(libc::dup(slave)) };
        let slave_err = unsafe { Stdio::from_raw_fd(slave) };

        let mut child = Command::new(env!("CARGO_BIN_EXE_egotop"))
            .args(args)
            .env("HOME", &sb.home)
            .env("XDG_CONFIG_HOME", &sb.xdg_config)
            .env("TERM", "xterm-256color")
            .env_remove("NO_COLOR")
            .stdin(slave_in)
            .stdout(slave_out)
            .stderr(slave_err)
            .spawn()
            .unwrap();

        let mut master_file = unsafe { fs::File::from_raw_fd(master) };

        // Set non-blocking read on master to drain until child exits
        let flags = unsafe { libc::fcntl(master, libc::F_GETFL) };
        unsafe { libc::fcntl(master, libc::F_SETFL, flags | libc::O_NONBLOCK) };

        let mut captured = Vec::new();
        let mut last_quit_sent: Option<Instant> = None;
        let start = Instant::now();
        loop {
            let mut buf = [0u8; 4096];
            match master_file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = &buf[..n];
                    let prev_len = captured.len();
                    captured.extend_from_slice(chunk);
                    let window_start = prev_len.saturating_sub(8);
                    let tail = &captured[window_start..];
                    if tail.windows(4).any(|w| w == b"\x1b[6n") {
                        let _ = master_file.write_all(b"\x1b[1;1R");
                        let _ = master_file.flush();
                    }
                    if tail.windows(4).any(|w| w == b"\x1b[?u") {
                        let _ = master_file.write_all(b"\x1b[?0u");
                        let _ = master_file.flush();
                    }
                    if tail.windows(4).any(|w| w == b"\x1b[0c")
                        || tail.windows(3).any(|w| w == b"\x1b[c")
                    {
                        let _ = master_file.write_all(b"\x1b[?1;2c");
                        let _ = master_file.flush();
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if send_quit
                && captured.windows(8).any(|w| w == b"\x1b[?1049h")
                && last_quit_sent
                    .map(|t| t.elapsed() > Duration::from_millis(150))
                    .unwrap_or(true)
            {
                let _ = master_file.write_all(b"q");
                let _ = master_file.flush();
                last_quit_sent = Some(Instant::now());
            }
            if let Some(status) = child.try_wait().unwrap() {
                // Drain remaining bytes
                loop {
                    match master_file.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => captured.extend_from_slice(&buf[..n]),
                    }
                }
                return (
                    status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&captured).into_owned(),
                );
            }
            if start.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                panic!(
                    "PTY child timed out for args {args:?}; captured ({} bytes): {:?}",
                    captured.len(),
                    String::from_utf8_lossy(&captured)
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let status = child.wait().unwrap();
        (
            status.code().unwrap_or(-1),
            String::from_utf8_lossy(&captured).into_owned(),
        )
    };

    // 1. `-l` in TTY preserves human table format + ANSI
    let (list_code, list_tty_out) = run_in_pty(&["-l"], false);
    assert_eq!(list_code, 0);
    assert!(list_tty_out.contains("EGOTOP CONFIGURATIONS"));
    assert!(list_tty_out.contains("ptypkg"));
    assert!(list_tty_out.contains("active"));
    assert!(list_tty_out.contains('\x1b'));

    // 2. `--color=never` in TTY removes ANSI
    let (nocolor_flag_code, nocolor_flag_out) = run_in_pty(&["-l", "--color=never"], false);
    assert_eq!(nocolor_flag_code, 0);
    assert!(!nocolor_flag_out.contains('\x1b'));

    // 3. `egotop` without args launches dashboard in PTY and exits cleanly on `q`
    let (tui_code, tui_out) = run_in_pty(&[], true);
    assert_eq!(tui_code, 0, "tui_out: {tui_out}");
    assert!(tui_out.contains("\x1b[?1049h"));
}

#[test]
fn publish_and_security_rejection_route_progress_and_errors_to_stderr() {
    let sb = TempSandbox::new("publish_security");
    let pkg_dir = sb.base.join("my_cfg");
    write_sample_pkg_dir(&pkg_dir, "MyPublish");

    // 1. Missing user metadata with --publish and --non-interactive exits 1 with `egotop:` on stderr
    let fail_pub = sb
        .cmd()
        .args([
            "--publish",
            "mypub",
            "--non-interactive",
            "-c",
            pkg_dir.join("egotop.lua").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(fail_pub.status.code(), Some(1));
    assert!(fail_pub.stdout.is_empty());
    assert!(String::from_utf8_lossy(&fail_pub.stderr).starts_with("egotop: "));

    // 2. Seed manifest metadata and publish cleanly: progress on stderr, archive path on stdout
    let paths = sb.pkg_paths();
    let mut meta = UserPublisherManifest::default();
    meta.package.name = Some("placeholder".into());
    meta.package.version = Some("0.2.0".into());
    meta.package.authors = vec!["Author".into()];
    meta.package.description = Some("Desc".into());
    meta.package.license = Some("MIT".into());
    meta.save(&paths.user_manifest_path).unwrap();

    let ok_pub = sb
        .cmd()
        .args([
            "--publish",
            "mypub",
            "--non-interactive",
            "-c",
            pkg_dir.join("egotop.lua").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        ok_pub.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&ok_pub.stderr)
    );
    let archive_path = String::from_utf8_lossy(&ok_pub.stdout).trim().to_string();
    assert!(archive_path.ends_with("mypub-0.2.0.zip"));
    assert!(Path::new(&archive_path).is_file());
    assert!(String::from_utf8_lossy(&ok_pub.stderr).contains("Calculating package hash"));

    // 3. Installing an unsafe script package routes `[SECURITY]` to stderr with `egotop: ` prefix
    let bad_zip = sb.base.join("evil.zip");
    {
        use std::io::Write;
        use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
        let f = fs::File::create(&bad_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("evil/egotop.lua", opts).unwrap();
        w.write_all(b"os.execute('id')\n").unwrap();
        w.finish().unwrap();
    }
    let bad_inst = sb
        .cmd()
        .args(["-i", bad_zip.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(bad_inst.status.code(), Some(1));
    assert!(bad_inst.stdout.is_empty());
    let bad_err = String::from_utf8_lossy(&bad_inst.stderr);
    assert!(bad_err.contains("egotop: [SECURITY]"), "got: {bad_err}");
}

#[test]
fn documentation_and_repo_contain_no_legacy_cli_forms() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let forbidden_phrases = [
        "egotop config",
        "egotop install",
        "egotop publish",
        "egotop remove",
        "egotop fonts",
        "egotop context",
        "egotop doctor",
        "egotop help",
        "config validate",
        "config show",
        "`config path`",
        "config off",
        "fonts list",
        "context list",
    ];

    let mut files_to_scan = Vec::new();
    for fixed in ["README.md", "AGENT.md", "CONTRIBUTING.md"] {
        let p = repo_root.join(fixed);
        if p.is_file() {
            files_to_scan.push(p);
        }
    }
    for dir_name in ["docs", ".github", "docker", "packages", "lua", "src"] {
        collect_text_files(&repo_root.join(dir_name), &mut files_to_scan);
    }

    let mut violations = Vec::new();
    for file in files_to_scan {
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        let rel = file.strip_prefix(repo_root).unwrap_or(&file);
        for (line_no, line) in content.lines().enumerate() {
            for phrase in forbidden_phrases {
                if line.contains(phrase) {
                    violations.push(format!(
                        "{}:{}: found legacy CLI reference '{}'",
                        rel.display(),
                        line_no + 1,
                        phrase
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Legacy CLI forms remain in repository:\n{}",
        violations.join("\n")
    );
}

fn collect_text_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_text_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}
