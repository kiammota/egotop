use egotop::packages::{
    BatchUpdatePolicy, ConfigRegistry, DependenciesSection, EgotopSection, FORK_DIR_PREFIX,
    PackageManifest, PackagePaths, PackageSection, SilentProgress, UserPublisherManifest,
    activate_configuration, compute_package_hash_dir, create_local_fork, execute_update_batch,
    inspect_local_modifications, list_installed_configs, prepare_update_batch,
    publish_configuration, read_and_parse_hash_file, remove_configuration, resolve_active_profile,
    resolve_installed_config, verify_installed_directory,
};
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

struct ForkSandbox {
    base: PathBuf,
    paths: PackagePaths,
}

impl ForkSandbox {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "egotop_fork_test_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let root_dir = base.join("config_home/egotop");
        let publishes_dir = base.join("config_home/egotop-publishes");
        fs::create_dir_all(&root_dir).unwrap();
        fs::create_dir_all(&publishes_dir).unwrap();
        Self {
            base,
            paths: PackagePaths::from_roots(root_dir, publishes_dir),
        }
    }

    fn cmd_env(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_egotop"));
        cmd.env("HOME", self.base.join("home"));
        cmd.env("XDG_CONFIG_HOME", self.base.join("config_home"));
        cmd.env("TERM", "xterm-256color");
        cmd.env_remove("NO_COLOR");
        cmd
    }
}

impl Drop for ForkSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn git_cmd(cwd: Option<&Path>, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("LC_ALL", "C");
    cmd.args([
        "-c",
        "user.name=Egotop Test",
        "-c",
        "user.email=test@egotop.local",
        "-c",
        "init.defaultBranch=main",
    ]);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd.output().expect("git binary required");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.canonicalize().unwrap().display())
}

fn write_pkg(dir: &Path, name: &str, version: &str, authors: &[&str], lua: &str) {
    fs::create_dir_all(dir).unwrap();
    let m = PackageManifest {
        package: PackageSection {
            name: name.into(),
            version: version.into(),
            authors: authors.iter().map(|s| (*s).to_string()).collect(),
            description: format!("{name} package"),
            license: "MIT".into(),
        },
        egotop: EgotopSection {
            min_version: "0.1.0".into(),
            api: None,
        },
        dependencies: DependenciesSection::default(),
    };
    fs::write(dir.join("manifest.toml"), m.to_toml_string().unwrap()).unwrap();
    fs::write(dir.join("egotop.lua"), lua).unwrap();
}

fn create_git_pkg_repo(
    sb: &ForkSandbox,
    repo_tag: &str,
    pkg_name: &str,
) -> (PathBuf, PathBuf, String) {
    let bare = sb.base.join(format!("{repo_tag}.git"));
    let work = sb.base.join(format!("{repo_tag}_work"));
    git_cmd(None, &["init", "--bare", bare.to_str().unwrap()]);
    git_cmd(
        None,
        &["clone", bare.to_str().unwrap(), work.to_str().unwrap()],
    );

    fs::create_dir_all(work.join("themes")).unwrap();
    write_pkg(
        &work,
        pkg_name,
        "1.0.0",
        &["UpstreamDev"],
        "local t = require('themes.base')\negotop.config({ name = t.id })\n",
    );
    fs::write(work.join("themes/base.lua"), "return { id = 'base_v1' }\n").unwrap();
    fs::write(work.join("notes.txt"), "initial notes v1\n").unwrap();
    git_cmd(Some(&work), &["add", "-A"]);
    git_cmd(Some(&work), &["commit", "-m", "v1.0.0"]);
    git_cmd(Some(&work), &["push", "origin", "main"]);

    let url = file_url(&bare);
    (bare, work, url)
}

fn push_git_update(work: &Path, pkg_name: &str, version: &str, base_id: &str) {
    write_pkg(
        work,
        pkg_name,
        version,
        &["UpstreamDev"],
        &format!(
            "local t = require('themes.base')\negotop.config({{ name = t.id }})\n-- {version}\n"
        ),
    );
    fs::write(
        work.join("themes/base.lua"),
        format!("return {{ id = '{base_id}' }}\n"),
    )
    .unwrap();
    git_cmd(Some(work), &["add", "-A"]);
    git_cmd(Some(work), &["commit", "-m", version]);
    git_cmd(Some(work), &["push", "origin", "main"]);
}

#[test]
fn clean_package_updates_without_prompt_even_with_non_interactive_and_quiet() {
    let sb = ForkSandbox::new("clean_update");
    let (_bare, work, url) = create_git_pkg_repo(&sb, "clean", "alpha");

    assert!(
        sb.cmd_env()
            .args(["-i", &url])
            .output()
            .unwrap()
            .status
            .success()
    );

    push_git_update(&work, "alpha", "1.1.0", "base_v2");

    // No local modifications -> `egotop -u -q` proceeds directly with zero prompt!
    let upd = sb.cmd_env().args(["-u", "-q"]).output().unwrap();
    assert!(
        upd.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&upd.stderr)
    );

    let (installed, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].version, "1.1.0");
    assert!(!installed[0].is_fork());
}

#[test]
fn fork_multi_file_mods_multi_pkg_update_single_warning_lifecycle_and_publish_ban() {
    let sb = ForkSandbox::new("multi_fork_lifecycle");
    let (_b1, w1, u1) = create_git_pkg_repo(&sb, "repo1", "alpha");
    let (_b2, w2, u2) = create_git_pkg_repo(&sb, "repo2", "beta");
    let (_b3, w3, u3) = create_git_pkg_repo(&sb, "repo3", "gamma");

    assert!(
        sb.cmd_env()
            .args(["-i", &u1])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        sb.cmd_env()
            .args(["-i", &u2, "--no-activate"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        sb.cmd_env()
            .args(["-i", &u3, "--no-activate"])
            .output()
            .unwrap()
            .status
            .success()
    );

    // Modify 1 file in alpha
    let alpha_rec = match resolve_installed_config(&sb.paths, "alpha").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected alpha: {other:?}"),
    };
    let alpha_dir = sb.paths.packages_dir.join(&alpha_rec.dir_name);
    fs::write(
        alpha_dir.join("egotop.lua"),
        "-- user single-file edit\nlocal t = require('themes.base')\negotop.config({ name = t.id })\n",
    )
    .unwrap();

    // Modify MULTIPLE files in beta (modify egotop.lua, modify theme, add custom_panel.lua, remove notes.txt)
    let beta_rec = match resolve_installed_config(&sb.paths, "beta").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected beta: {other:?}"),
    };
    let beta_dir = sb.paths.packages_dir.join(&beta_rec.dir_name);
    fs::write(
        beta_dir.join("egotop.lua"),
        "-- user multi-file edit\nlocal c = require('custom_panel')\negotop.config({ name = c.tag })\n",
    )
    .unwrap();
    fs::write(
        beta_dir.join("themes/base.lua"),
        "return { id = 'user_theme' }\n",
    )
    .unwrap();
    fs::write(
        beta_dir.join("custom_panel.lua"),
        "return { tag = 'custom' }\n",
    )
    .unwrap();
    fs::remove_file(beta_dir.join("notes.txt")).unwrap();

    // Keep gamma 100% clean (unmodified)
    push_git_update(&w1, "alpha", "1.1.0", "alpha_v2");
    push_git_update(&w2, "beta", "1.1.0", "beta_v2");
    push_git_update(&w3, "gamma", "1.1.0", "gamma_v2");

    // First verify non-interactive / quiet protection refuses to discard edits silently.
    let quiet_nonint = sb
        .cmd_env()
        .args(["-u", "--non-interactive", "--quiet"])
        .output()
        .unwrap();
    assert_eq!(quiet_nonint.status.code(), Some(1));
    let q_err = String::from_utf8_lossy(&quiet_nonint.stderr);
    assert!(q_err.contains(
        "You have locally modified packages that may be overwritten during this update."
    ));
    assert!(q_err.contains("alpha"));
    assert!(q_err.contains("beta"));
    assert!(!q_err.contains("gamma")); // gamma wasn't modified!

    // Interactive PTY `egotop -u` -> choose option `1` (`Fork modified packages`)!
    let (code, pty_out) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-u"],
        &sb.base,
        &[("1\n", 600)],
    );
    assert_eq!(code, 0, "PTY output:\n{pty_out}");
    assert_eq!(
        pty_out
            .matches(
                "You have locally modified packages that may be overwritten during this update."
            )
            .count(),
        1,
        "Warning must appear exactly once per update invocation:\n{pty_out}"
    );
    assert!(pty_out.contains("~ egotop.lua"), "PTY output:\n{pty_out}");
    assert!(
        pty_out.contains("+ custom_panel.lua"),
        "PTY output:\n{pty_out}"
    );
    assert!(pty_out.contains("- notes.txt"), "PTY output:\n{pty_out}");
    assert!(
        pty_out.contains("Fork modified packages"),
        "PTY output:\n{pty_out}"
    );
    assert!(pty_out.contains("Replace all"), "PTY output:\n{pty_out}");
    assert!(pty_out.contains("Abort"), "PTY output:\n{pty_out}");

    // Now we MUST have:
    // - alpha v1.1.0 (clean, updated, still ACTIVE!)
    // - beta v1.1.0 (clean, updated)
    // - gamma v1.1.0 (clean, updated, no fork created for gamma)
    // - forked-<hash> for alpha edits
    // - forked-<hash> for beta edits
    let (records, active_hash) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(records.len(), 5, "records: {records:#?}");

    let forks: Vec<_> = records.iter().filter(|r| r.is_fork()).collect();
    assert_eq!(forks.len(), 2);

    let alpha_fork = forks.iter().find(|r| r.name == "alpha").unwrap();
    let beta_fork = forks.iter().find(|r| r.name == "beta").unwrap();
    assert!(alpha_fork.dir_name.starts_with(FORK_DIR_PREFIX));
    assert!(beta_fork.dir_name.starts_with(FORK_DIR_PREFIX));

    // Verify fork integrity (`hash.egotop` + directory verification) & lineage metadata!
    let beta_fork_dir = sb.paths.packages_dir.join(&beta_fork.dir_name);
    verify_installed_directory(&beta_fork_dir).unwrap();
    assert!(
        !inspect_local_modifications(&beta_fork_dir, Some(beta_fork))
            .unwrap()
            .is_edited
    );
    assert_eq!(
        read_and_parse_hash_file(&beta_fork_dir.join("hash.egotop")).unwrap(),
        beta_fork.package_hash
    );
    assert!(beta_fork_dir.join("custom_panel.lua").is_file());
    assert!(!beta_fork_dir.join("notes.txt").exists());
    assert!(
        fs::read_to_string(beta_fork_dir.join("egotop.lua"))
            .unwrap()
            .contains("-- user multi-file edit")
    );
    let fork_meta = beta_fork.origin.as_ref().unwrap().fork.as_ref().unwrap();
    assert_eq!(fork_meta.parent_name, "beta");
    assert_eq!(fork_meta.parent_version, "1.0.0");
    assert_eq!(fork_meta.parent_package_hash, beta_rec.package_hash);
    assert_eq!(
        fork_meta.parent_origin_url.as_deref(),
        Some(u2.strip_suffix(".git").unwrap_or(&u2))
    );
    assert!(fork_meta.parent_commit.is_some());

    // TTY `egotop -l` shows fork badge and lineage clearly
    let (list_code, list_tty) = run_in_pty(env!("CARGO_BIN_EXE_egotop"), &["-l"], &sb.base, &[]);
    assert_eq!(list_code, 0, "PTY list:\n{list_tty}");
    assert!(list_tty.contains("[FORK]"), "PTY list:\n{list_tty}");
    assert!(
        list_tty.contains("FORK of beta@1.0.0"),
        "PTY list:\n{list_tty}"
    );

    // Original alpha was updated to 1.1.0, is clean, and stayed ACTIVE!
    let new_alpha = match resolve_installed_config(&sb.paths, "alpha").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected updated alpha: {other:?}"),
    };
    assert_eq!(new_alpha.version, "1.1.0");
    assert!(!new_alpha.is_fork());
    assert_eq!(
        active_hash.as_deref(),
        Some(new_alpha.package_hash.as_str())
    );

    // Publishing a fork MUST be blocked at BOTH package layer (`publish_configuration`) and CLI!
    let mut pub_meta = UserPublisherManifest::default();
    pub_meta.package.name = Some("sneaky-fork".into());
    pub_meta.package.version = Some("1.0.0".into());
    pub_meta.package.authors = vec!["User".into()];
    pub_meta.package.description = Some("Fork attempt".into());
    pub_meta.package.license = Some("MIT".into());
    let lib_err = publish_configuration(
        &sb.paths,
        &beta_fork_dir,
        &beta_fork_dir.join("egotop.lua"),
        &pub_meta,
        &mut SilentProgress,
    )
    .unwrap_err();
    assert!(
        lib_err.contains("Cannot publish a locally forked package"),
        "got: {lib_err}"
    );
    pub_meta.save(&sb.paths.user_manifest_path).unwrap();

    // Activate fork -> `egotop --publish` and `egotop --publish -c forked-...` MUST fail!
    activate_configuration(&sb.paths, beta_fork.fork_id().unwrap()).unwrap();
    let cli_pub_active = sb
        .cmd_env()
        .args(["--publish", "try-active", "--non-interactive"])
        .output()
        .unwrap();
    assert_eq!(cli_pub_active.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cli_pub_active.stderr).contains("fork"));

    let cli_pub_c = sb
        .cmd_env()
        .args([
            "--publish",
            "try-explicit",
            "--non-interactive",
            "-c",
            beta_fork.fork_id().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(cli_pub_c.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cli_pub_c.stderr).contains("fork"));

    // Standalone independent copy with user's own identity CAN be published normally!
    let standalone = sb.base.join("my_standalone");
    fs::create_dir_all(standalone.join("themes")).unwrap();
    fs::write(
        standalone.join("egotop.lua"),
        fs::read_to_string(beta_fork_dir.join("egotop.lua")).unwrap(),
    )
    .unwrap();
    fs::write(
        standalone.join("custom_panel.lua"),
        fs::read_to_string(beta_fork_dir.join("custom_panel.lua")).unwrap(),
    )
    .unwrap();
    let mut own_meta = UserPublisherManifest::default();
    own_meta.package.name = Some("my-custom-beta".into());
    own_meta.package.version = Some("1.0.0".into());
    own_meta.package.authors = vec!["IndependentUser".into()];
    own_meta.package.description = Some("My independent package".into());
    own_meta.package.license = Some("MIT".into());
    let pub_ok = publish_configuration(
        &sb.paths,
        &standalone,
        &standalone.join("egotop.lua"),
        &own_meta,
        &mut SilentProgress,
    )
    .unwrap();
    assert!(pub_ok.archive_path.is_file());

    // Updating original alpha AGAIN (v1.2.0) MUST update original alpha and NEVER touch alpha_fork!
    push_git_update(&w1, "alpha", "1.2.0", "alpha_v3");
    let alpha_fork_hash_before =
        compute_package_hash_dir(&sb.paths.packages_dir.join(&alpha_fork.dir_name)).unwrap();

    // Explicit `egotop -u <fork_id>` MUST refuse to auto-update a fork!
    let upd_fork_err = sb
        .cmd_env()
        .args(["-u", alpha_fork.fork_id().unwrap()])
        .output()
        .unwrap();
    assert_eq!(upd_fork_err.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&upd_fork_err.stderr).contains("independent local fork"));

    // `egotop -u` updates alpha -> 1.2.0 cleanly without touching forks!
    let upd_again = sb.cmd_env().args(["-u"]).output().unwrap();
    assert!(
        upd_again.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&upd_again.stderr)
    );
    let alpha_v12 = match resolve_installed_config(&sb.paths, "alpha").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected alpha v1.2: {other:?}"),
    };
    assert_eq!(alpha_v12.version, "1.2.0");
    assert_eq!(
        compute_package_hash_dir(&sb.paths.packages_dir.join(&alpha_fork.dir_name)).unwrap(),
        alpha_fork_hash_before
    );

    // Independent removal:
    // 1) Removing original `beta` leaves `beta_fork` 100% intact and active!
    remove_configuration(&sb.paths, "beta").unwrap();
    assert!(beta_fork_dir.is_dir());
    verify_installed_directory(&beta_fork_dir).unwrap();
    assert_eq!(
        resolve_active_profile(&sb.paths).config_path(),
        beta_fork_dir.join("egotop.lua")
    );

    // 2) Removing `alpha_fork` via `forked-<hash>` leaves original `alpha` 100% intact!
    remove_configuration(&sb.paths, alpha_fork.fork_id().unwrap()).unwrap();
    assert!(sb.paths.packages_dir.join(&alpha_v12.dir_name).is_dir());
    verify_installed_directory(&sb.paths.packages_dir.join(&alpha_v12.dir_name)).unwrap();
}

#[test]
fn fork_identifier_collision_creates_unique_dirs_and_rebuild_preserves_both() {
    let sb = ForkSandbox::new("collision");
    let (_bare, work, url) = create_git_pkg_repo(&sb, "col", "colpkg");
    assert!(
        sb.cmd_env()
            .args(["-i", &url])
            .output()
            .unwrap()
            .status
            .success()
    );

    let rec = match resolve_installed_config(&sb.paths, "colpkg").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected found: {other:?}"),
    };
    let pkg_dir = sb.paths.packages_dir.join(&rec.dir_name);
    fs::write(
        pkg_dir.join("egotop.lua"),
        "egotop.config({ name = 'same_edit' })\n",
    )
    .unwrap();

    // First fork -> `forked-<hash>`
    let f1 = create_local_fork(&sb.paths, &rec).unwrap();
    // Second fork of identical content -> MUST NOT overwrite or fail, allocates `forked-<hash>-2`!
    let f2 = create_local_fork(&sb.paths, &rec).unwrap();

    assert_ne!(f1.fork_id, f2.fork_id);
    assert!(f1.fork_id.starts_with(FORK_DIR_PREFIX));
    assert!(f2.fork_id.starts_with(&format!("{}-", f1.fork_id)));
    assert!(f1.fork_dir.is_dir());
    assert!(f2.fork_dir.is_dir());

    // Registry rebuild preserves all 3 records independently and resolves each fork uniquely!
    fs::remove_file(&sb.paths.registry_path).unwrap();
    let rebuilt = ConfigRegistry::rebuild_from_disk(&sb.paths.packages_dir, None).unwrap();
    assert_eq!(rebuilt.configs.len(), 3);
    verify_installed_directory(&f1.fork_dir).unwrap();
    verify_installed_directory(&f2.fork_dir).unwrap();
    assert!(matches!(
        resolve_installed_config(&sb.paths, &f2.fork_id).unwrap(),
        egotop::packages::ProfileResolution::Found(r) if r.dir_name == f2.fork_id
    ));
    let _ = work;
}

#[test]
fn replace_all_and_abort_choices_behave_transactional_and_explicitly() {
    let sb = ForkSandbox::new("replace_abort");
    let (_bare, work, url) = create_git_pkg_repo(&sb, "ra", "delta");
    assert!(
        sb.cmd_env()
            .args(["-i", &url])
            .output()
            .unwrap()
            .status
            .success()
    );

    let rec = match resolve_installed_config(&sb.paths, "delta").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected found: {other:?}"),
    };
    let installed_dir = sb.paths.packages_dir.join(&rec.dir_name);
    let custom_lua = "-- keep on abort\negotop.config({ name = 'local_only' })\n";
    fs::write(installed_dir.join("egotop.lua"), custom_lua).unwrap();

    push_git_update(&work, "delta", "1.1.0", "delta_v2");

    // 1. Choose `3` (Abort) in PTY -> exit 1, zero forks created, local file bytes preserved!
    let (code_abort, out_abort) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-u"],
        &sb.base,
        &[("3\n", 600)],
    );
    assert_eq!(code_abort, 1, "PTY output:\n{out_abort}");
    assert_eq!(
        fs::read_to_string(installed_dir.join("egotop.lua")).unwrap(),
        custom_lua
    );
    let (after_abort, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(after_abort.len(), 1);
    assert!(!after_abort[0].is_fork());

    // 2. Choose `2` (Replace all) in PTY -> explicit discard warning, zero forks created, updated!
    let (code_rep, out_rep) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-u"],
        &sb.base,
        &[("2\n", 600)],
    );
    assert_eq!(code_rep, 0, "PTY output:\n{out_rep}");
    assert!(
        out_rep.contains("Local modifications were discarded for: delta"),
        "PTY output:\n{out_rep}"
    );
    let (after_replace, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(after_replace.len(), 1);
    assert_eq!(after_replace[0].version, "1.1.0");
    assert!(!after_replace[0].is_fork());
    assert!(
        !inspect_local_modifications(
            &sb.paths.packages_dir.join(&after_replace[0].dir_name),
            Some(&after_replace[0])
        )
        .unwrap()
        .is_edited
    );
}

#[test]
fn failed_fork_or_upstream_error_rolls_back_with_zero_leftovers() {
    let sb = ForkSandbox::new("rollback");
    let (_b1, w1, u1) = create_git_pkg_repo(&sb, "rb1", "good_pkg");
    let (_b2, w2, u2) = create_git_pkg_repo(&sb, "rb2", "bad_fork_pkg");

    assert!(
        sb.cmd_env()
            .args(["-i", &u1])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        sb.cmd_env()
            .args(["-i", &u2, "--no-activate"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let r1 = match resolve_installed_config(&sb.paths, "good_pkg").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected good_pkg: {other:?}"),
    };
    let r2 = match resolve_installed_config(&sb.paths, "bad_fork_pkg").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected bad_fork_pkg: {other:?}"),
    };

    // Modify good_pkg legitimately, and inject a forbidden `.sh` file inside bad_fork_pkg so
    // `create_local_fork` fails when executing the batch for bad_fork_pkg!
    fs::write(
        sb.paths.packages_dir.join(&r1.dir_name).join("egotop.lua"),
        "-- user edit on good_pkg\negotop.config({ name = 'good' })\n",
    )
    .unwrap();
    fs::write(
        sb.paths.packages_dir.join(&r2.dir_name).join("evil.sh"),
        "#!/bin/sh\necho bad\n",
    )
    .unwrap();

    push_git_update(&w1, "good_pkg", "1.1.0", "good_v2");
    push_git_update(&w2, "bad_fork_pkg", "1.1.0", "bad_v2");

    // Step A: Execute batch with ForkModified -> fork 1 succeeds, fork 2 fails -> fork 1 MUST roll back!
    let batch = prepare_update_batch(&sb.paths, &[], None).unwrap();
    let err = execute_update_batch(&sb.paths, batch, BatchUpdatePolicy::ForkModified).unwrap_err();
    assert!(err.contains("bad_fork_pkg"), "got: {err}");

    let (after_fail, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(after_fail.len(), 2);
    assert!(after_fail.iter().all(|r| !r.is_fork()));
    assert!(after_fail.iter().all(|r| r.version == "1.0.0"));

    // No temp staging dirs leaked inside `packages_dir`!
    for entry in fs::read_dir(&sb.paths.packages_dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(!name.starts_with('.'), "leftover temp dir '{name}'");
    }

    // Step B: Malicious upstream Lua fails preflight BEFORE creating any forks or altering `good_pkg`!
    fs::remove_file(sb.paths.packages_dir.join(&r2.dir_name).join("evil.sh")).unwrap();
    write_pkg(
        &w1,
        "good_pkg",
        "1.2.0",
        &["UpstreamDev"],
        "os.execute('id')\n",
    );
    git_cmd(Some(&w1), &["add", "-A"]);
    git_cmd(Some(&w1), &["commit", "-m", "malicious"]);
    git_cmd(Some(&w1), &["push", "origin", "main"]);

    let preflight_err = prepare_update_batch(&sb.paths, &["good_pkg".into()], None).unwrap_err();
    assert!(preflight_err.contains("[SECURITY]"), "got: {preflight_err}");
    assert!(
        fs::read_to_string(sb.paths.packages_dir.join(&r1.dir_name).join("egotop.lua"))
            .unwrap()
            .contains("-- user edit on good_pkg")
    );
}

#[cfg(unix)]
fn run_in_pty(
    bin: &str,
    args: &[&str],
    sandbox_base: &Path,
    keys: &[(&str, u64)],
) -> (i32, String) {
    unsafe {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let ws = libc::winsize {
            ws_row: 36,
            ws_col: 110,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &ws
            ),
            0
        );

        let flags = libc::fcntl(master, libc::F_GETFL);
        libc::fcntl(master, libc::F_SETFL, flags | libc::O_NONBLOCK);

        let pid = libc::fork();
        assert!(pid >= 0);
        if pid == 0 {
            libc::close(master);
            libc::setsid();
            libc::ioctl(slave, libc::TIOCSCTTY as _, 0);
            libc::dup2(slave, 0);
            libc::dup2(slave, 1);
            libc::dup2(slave, 2);
            if slave > 2 {
                libc::close(slave);
            }

            std::env::set_var("HOME", sandbox_base.join("home"));
            std::env::set_var("XDG_CONFIG_HOME", sandbox_base.join("config_home"));
            std::env::set_var("TERM", "xterm-256color");

            let c_bin = CString::new(bin).unwrap();
            let mut c_args: Vec<CString> = Vec::with_capacity(args.len() + 1);
            c_args.push(c_bin.clone());
            for a in args {
                c_args.push(CString::new(*a).unwrap());
            }
            let ptrs: Vec<*const libc::c_char> = c_args
                .iter()
                .map(|s| s.as_ptr())
                .chain(std::iter::once(std::ptr::null()))
                .collect();
            libc::execv(c_bin.as_ptr(), ptrs.as_ptr());
            libc::_exit(127);
        }

        libc::close(slave);

        let mut output = Vec::new();
        let mut key_idx = 0usize;
        let deadline = Instant::now() + Duration::from_secs(12);
        let start = Instant::now();
        let mut buf = [0u8; 4096];

        loop {
            let n = libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
            if n > 0 {
                output.extend_from_slice(&buf[..n as usize]);
            }

            if key_idx < keys.len()
                && !output.is_empty()
                && start.elapsed() >= Duration::from_millis(keys[key_idx].1)
            {
                let k = keys[key_idx].0.as_bytes();
                libc::write(master, k.as_ptr() as *const libc::c_void, k.len());
                key_idx += 1;
            }

            let mut status: libc::c_int = 0;
            let waited = libc::waitpid(pid, &mut status, libc::WNOHANG);
            if waited == pid {
                loop {
                    let tail = libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
                    if tail <= 0 {
                        break;
                    }
                    output.extend_from_slice(&buf[..tail as usize]);
                }
                libc::close(master);
                let code = if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else {
                    1
                };
                return (code, String::from_utf8_lossy(&output).to_string());
            }

            if Instant::now() > deadline {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
                libc::close(master);
                panic!(
                    "PTY process timed out. Output so far:\n{}",
                    String::from_utf8_lossy(&output)
                );
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
}
