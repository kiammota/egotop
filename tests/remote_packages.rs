use egotop::cli::selector::{
    ConfirmChoice, ConfirmPrompt, InstalledPackageStatus, PackageSelectorState,
};
use egotop::packages::{
    ConfigRegistry, ConflictResolution, DependenciesSection, EgotopSection, OriginKind,
    PackageManifest, PackagePaths, PackageSection, ParsedRemoteSource, SilentProgress,
    UserPublisherManifest, VersionPin, discover_packages_in_dir, fetch_remote_source,
    inspect_local_modifications, list_installed_configs, parse_remote_source,
    publish_configuration, resolve_active_profile, resolve_installed_config, select_update_targets,
    update_installed_remote_record,
};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

struct TestSandbox {
    base: PathBuf,
    paths: PackagePaths,
}

impl TestSandbox {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "egotop_remote_test_{tag}_{}_{}",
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

impl Drop for TestSandbox {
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
    let out = cmd.output().expect("git binary must exist for tests");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.canonicalize().unwrap().display())
}

fn write_minimal_package(dir: &Path, name: &str, version: &str, authors: &[&str], lua_body: &str) {
    fs::create_dir_all(dir).unwrap();
    let manifest = PackageManifest {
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
    fs::write(
        dir.join("manifest.toml"),
        manifest.to_toml_string().unwrap(),
    )
    .unwrap();
    fs::write(dir.join("egotop.lua"), lua_body).unwrap();
}

#[test]
fn parse_remote_source_variants_and_security_guards() {
    assert_eq!(
        parse_remote_source("github.com/alice/themes", None).unwrap(),
        ParsedRemoteSource::GitRepo {
            repo_url: "https://github.com/alice/themes".into(),
            display_source: "github.com/alice/themes".into(),
            requested_ref: None,
            tree_segments: vec![],
            subpath: None,
        }
    );

    assert_eq!(
        parse_remote_source("https://github.com/alice/themes.git@v1.2.0", None).unwrap(),
        ParsedRemoteSource::GitRepo {
            repo_url: "https://github.com/alice/themes".into(),
            display_source: "https://github.com/alice/themes.git@v1.2.0".into(),
            requested_ref: Some("v1.2.0".into()),
            tree_segments: vec![],
            subpath: None,
        }
    );

    assert_eq!(
        parse_remote_source(
            "https://github.com/alice/themes/tree/feat/dark/configs/sakura",
            None
        )
        .unwrap(),
        ParsedRemoteSource::GitRepo {
            repo_url: "https://github.com/alice/themes".into(),
            display_source: "https://github.com/alice/themes/tree/feat/dark/configs/sakura".into(),
            requested_ref: None,
            tree_segments: vec![
                "feat".into(),
                "dark".into(),
                "configs".into(),
                "sakura".into()
            ],
            subpath: None,
        }
    );

    assert_eq!(
        parse_remote_source("https://github.com/alice/themes/releases/latest", None).unwrap(),
        ParsedRemoteSource::GitHubRelease {
            repo_url: "https://github.com/alice/themes".into(),
            display_source: "https://github.com/alice/themes/releases/latest".into(),
            owner: "alice".into(),
            repo: "themes".into(),
            tag: None,
        }
    );

    assert_eq!(
        parse_remote_source("https://github.com/alice/themes/releases/tag/v2.0.0", None).unwrap(),
        ParsedRemoteSource::GitHubRelease {
            repo_url: "https://github.com/alice/themes".into(),
            display_source: "https://github.com/alice/themes/releases/tag/v2.0.0".into(),
            owner: "alice".into(),
            repo: "themes".into(),
            tag: Some("v2.0.0".into()),
        }
    );

    assert_eq!(
        parse_remote_source("https://example.com/dl/sakura-1.0.0.zip", None).unwrap(),
        ParsedRemoteSource::DirectZip {
            url: "https://example.com/dl/sakura-1.0.0.zip".into(),
            display_source: "https://example.com/dl/sakura-1.0.0.zip".into(),
        }
    );

    // `@` in `ssh://git@host/...` must NOT be confused with `@ref`.
    assert_eq!(
        parse_remote_source("ssh://git@example.com/alice/themes.git", Some("main")).unwrap(),
        ParsedRemoteSource::GitRepo {
            repo_url: "ssh://git@example.com/alice/themes.git".into(),
            display_source: "ssh://git@example.com/alice/themes.git".into(),
            requested_ref: Some("main".into()),
            tree_segments: vec![],
            subpath: None,
        }
    );

    // Security rejections: leading `-`, whitespace/control chars, and `--rev` on direct `.zip`.
    assert!(parse_remote_source("--upload-pack=evil", None).is_err());
    assert!(parse_remote_source("https://example.com/pkg.zip", Some("main")).is_err());
    assert!(parse_remote_source("https://github.com/a/b", Some("--evil")).is_err());
}

#[test]
fn git_repo_discovery_branches_tags_commits_and_duplicate_name_coexistence() {
    let sb = TestSandbox::new("git_discover");
    let bare_a = sb.base.join("repo_a.git");
    let work_a = sb.base.join("work_a");
    let bare_b = sb.base.join("repo_b.git");
    let work_b = sb.base.join("work_b");

    git_cmd(None, &["init", "--bare", bare_a.to_str().unwrap()]);
    git_cmd(
        None,
        &["clone", bare_a.to_str().unwrap(), work_a.to_str().unwrap()],
    );

    write_minimal_package(
        &work_a.join("configs/alpha"),
        "alpha",
        "1.0.0",
        &["Alice", "Bob"],
        "egotop.config({ name = 'alpha_v1' })\n",
    );
    write_minimal_package(
        &work_a.join("configs/beta"),
        "beta",
        "1.0.0",
        &["Alice"],
        "egotop.config({ name = 'beta_v1' })\n",
    );
    git_cmd(Some(&work_a), &["add", "-A"]);
    git_cmd(Some(&work_a), &["commit", "-m", "v1.0.0"]);
    git_cmd(Some(&work_a), &["tag", "v1.0.0"]);
    let commit_v1 = {
        let out = Command::new("git")
            .args(["-C", work_a.to_str().unwrap(), "rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };

    // Commit v2.0.0 on main + a slash branch `feat/gamma`
    write_minimal_package(
        &work_a.join("configs/alpha"),
        "alpha",
        "2.0.0",
        &["Alice", "Bob"],
        "egotop.config({ name = 'alpha_v2' })\n",
    );
    git_cmd(Some(&work_a), &["add", "-A"]);
    git_cmd(Some(&work_a), &["commit", "-m", "v2.0.0"]);
    git_cmd(Some(&work_a), &["tag", "v2.0.0"]);
    git_cmd(Some(&work_a), &["push", "origin", "main", "--tags"]);

    git_cmd(Some(&work_a), &["checkout", "-b", "feat/gamma"]);
    fs::remove_dir_all(work_a.join("configs")).unwrap();
    write_minimal_package(
        &work_a,
        "alpha",
        "2.1.0",
        &["GammaDev"],
        "egotop.config({ name = 'gamma_branch' })\n",
    );
    git_cmd(Some(&work_a), &["add", "-A"]);
    git_cmd(Some(&work_a), &["commit", "-m", "feat gamma"]);
    git_cmd(Some(&work_a), &["push", "origin", "feat/gamma"]);

    let repo_a_url = file_url(&bare_a);

    // 1. Multi-package discovery without executing Lua (even if alpha has no egotop.lua run yet)
    let fetched_all = fetch_remote_source(&repo_a_url, None).unwrap();
    match &fetched_all.payload {
        egotop::packages::FetchedPayload::Directory { discovered, .. } => {
            assert_eq!(discovered.len(), 2);
            assert_eq!(discovered[0].manifest.package.name, "alpha");
            assert_eq!(discovered[0].manifest.package.version, "2.0.0");
            assert_eq!(discovered[0].rel_path, "configs/alpha");
            assert_eq!(discovered[1].manifest.package.name, "beta");
            assert_eq!(discovered[1].rel_path, "configs/beta");
        }
        _ => panic!("expected directory payload"),
    }

    // 2. Non-interactive CLI must refuse ambiguous multi-package repo without choosing blindly.
    let multi_non_interactive = sb
        .cmd_env()
        .args(["-i", &repo_a_url, "--non-interactive"])
        .output()
        .unwrap();
    assert_eq!(multi_non_interactive.status.code(), Some(1));
    let err_txt = String::from_utf8_lossy(&multi_non_interactive.stderr);
    assert!(
        err_txt.contains("We found multiple Egotop packages in this repository."),
        "got: {err_txt}"
    );

    // 3. Tag `1.0.0` variant (`v1.0.0`) + `--rev feat/gamma` + exact commit pin
    let fetched_tag = fetch_remote_source(&repo_a_url, Some("1.0.0")).unwrap();
    assert_eq!(
        fetched_tag.origin_template.version_pin,
        VersionPin::Tag("v1.0.0".into())
    );
    assert_eq!(
        fetched_tag.origin_template.resolved_commit.as_deref(),
        Some(commit_v1.as_str())
    );

    let fetched_commit = fetch_remote_source(&repo_a_url, Some(&commit_v1[..8])).unwrap();
    assert_eq!(
        fetched_commit.origin_template.version_pin,
        VersionPin::Commit(commit_v1.clone())
    );

    // Install `alpha` from `feat/gamma` via CLI (`-i` with 1 package installs directly without prompt)
    let cli_branch = sb
        .cmd_env()
        .args(["-i", &repo_a_url, "--rev", "feat/gamma"])
        .output()
        .unwrap();
    assert!(
        cli_branch.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cli_branch.stderr)
    );

    // 4. Create second independent bare repo `repo_b` ALSO publishing a package named `alpha`!
    git_cmd(None, &["init", "--bare", bare_b.to_str().unwrap()]);
    git_cmd(
        None,
        &["clone", bare_b.to_str().unwrap(), work_b.to_str().unwrap()],
    );
    write_minimal_package(
        &work_b,
        "alpha",
        "1.0.0",
        &["OtherAuthor"],
        "egotop.config({ name = 'alpha_from_repo_b' })\n",
    );
    git_cmd(Some(&work_b), &["add", "-A"]);
    git_cmd(Some(&work_b), &["commit", "-m", "init repo b"]);
    git_cmd(Some(&work_b), &["push", "origin", "main"]);
    let repo_b_url = file_url(&bare_b);

    let cli_repo_b = sb
        .cmd_env()
        .args(["-i", &repo_b_url, "--no-activate"])
        .output()
        .unwrap();
    assert!(
        cli_repo_b.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cli_repo_b.stderr)
    );

    // Both `alpha` packages coexist cleanly with distinct origins & hashes!
    let (installed, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed.len(), 2);
    assert_ne!(installed[0].package_hash, installed[1].package_hash);
    assert_ne!(
        installed[0].origin.as_ref().unwrap().source_url,
        installed[1].origin.as_ref().unwrap().source_url
    );

    // Deleting registry.toml rebuilds both records including `.egotop-origin.toml` intact.
    fs::remove_file(&sb.paths.registry_path).unwrap();
    let rebuilt = ConfigRegistry::rebuild_from_disk(&sb.paths.packages_dir, None).unwrap();
    assert_eq!(rebuilt.configs.len(), 2);
    assert!(rebuilt.configs.iter().all(|c| c.origin.is_some()));

    // Bare `alpha` query returns Ambiguous listing both origins; origin URL query disambiguates cleanly!
    assert!(matches!(
        resolve_installed_config(&sb.paths, "alpha").unwrap(),
        egotop::packages::ProfileResolution::Ambiguous(list) if list.len() == 2
    ));
    assert!(matches!(
        resolve_installed_config(&sb.paths, &repo_b_url).unwrap(),
        egotop::packages::ProfileResolution::Found(rec) if rec.authors == vec!["OtherAuthor"]
    ));

    // Also verify `discover_packages_in_dir` handles single-package subdir directly.
    let single_sub = discover_packages_in_dir(&work_a, None).unwrap();
    assert_eq!(single_sub.len(), 1);
}

#[test]
fn selector_state_machine_operations() {
    let sb = TestSandbox::new("selector");
    write_minimal_package(
        &sb.base.join("a"),
        "alpha",
        "1.0.0",
        &["A"],
        "egotop.config({})\n",
    );
    write_minimal_package(
        &sb.base.join("b"),
        "beta",
        "2.0.0",
        &["B", "C"],
        "egotop.config({})\n",
    );
    write_minimal_package(
        &sb.base.join("c"),
        "gamma",
        "3.0.0",
        &["G"],
        "egotop.config({})\n",
    );

    let discovered = discover_packages_in_dir(&sb.base, None).unwrap();
    assert_eq!(discovered.len(), 3);

    let mut sel = PackageSelectorState::from_packages(&discovered);
    assert_eq!(sel.cursor, 0);
    assert!(sel.selected_indices().is_empty());

    sel.move_up(); // wraps cleanly to last
    assert_eq!(sel.cursor, 2);
    sel.toggle_current();
    assert_eq!(sel.selected_indices(), vec![2]);

    sel.move_down(); // wraps back to 0
    assert_eq!(sel.cursor, 0);
    sel.select_all();
    assert_eq!(sel.selected_indices(), vec![0, 1, 2]);
    assert!(
        sel.format_summary_line(1, 100)
            .contains("[x]  2. beta 2.0.0 by B, C")
    );

    sel.deselect_all();
    assert!(sel.selected_indices().is_empty());
    assert!(
        sel.format_summary_line(1, 100)
            .contains("[ ]  2. beta 2.0.0 by B, C")
    );
}

#[test]
fn selector_installed_comparison_and_repair_or_abort_state_machine() {
    let sb = TestSandbox::new("selector_installed");
    write_minimal_package(
        &sb.base.join("alpha"),
        "alpha",
        "1.0.0",
        &["A"],
        "egotop.config({})\n",
    );
    write_minimal_package(
        &sb.base.join("beta"),
        "beta",
        "2.0.0",
        &["B"],
        "egotop.config({})\n",
    );
    let discovered = discover_packages_in_dir(&sb.base, None).unwrap();
    let installed_statuses = vec![
        Some(InstalledPackageStatus {
            installed_version: "1.0.0".to_string(),
            installed_hash: "aaaa1111bbbb2222".to_string(),
            is_modified: false,
        }),
        None,
    ];

    let mut sel =
        PackageSelectorState::from_packages_with_installed(&discovered, &installed_statuses);
    assert!(sel.has_installed());
    assert_eq!(sel.installed_count(), 1);
    assert!(
        sel.format_summary_line(0, 100)
            .contains("(already installed)")
    );
    assert!(
        !sel.format_summary_line(1, 100)
            .contains("already installed")
    );

    // Clicking / toggling an already-installed package opens the Reinstall confirmation prompt.
    assert!(sel.activate_index(0, true));
    assert!(matches!(
        sel.confirm,
        Some(ConfirmPrompt::ReinstallItem { index: 0, .. })
    ));

    // Choosing Abort cancels reinstall and keeps the item unchecked.
    sel.confirm_set_choice(ConfirmChoice::Abort);
    assert!(sel.apply_confirm_choice().is_none());
    assert!(!sel.items[0].selected);

    // Selecting it again and confirming Reinstall returns a force-reinstall outcome.
    assert!(sel.activate_index(0, true));
    sel.confirm_set_choice(ConfirmChoice::ReinstallOrRepair);
    let outcome = sel
        .apply_confirm_choice()
        .expect("should confirm reinstall");
    assert_eq!(outcome.selections, vec![(0, true)]);

    // Selecting Repair action opens RepairOrAbort prompt and confirms cleanly.
    assert!(sel.open_repair_prompt());
    assert!(matches!(
        sel.confirm,
        Some(ConfirmPrompt::RepairOrAbort { .. })
    ));
    let repaired = sel.apply_confirm_choice().expect("repair should proceed");
    assert_eq!(repaired.selections, vec![(0, true)]);
}

struct MockHttpServer {
    addr: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockHttpServer {
    fn start(routes: BTreeMap<String, (u16, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, body) = routes
                            .get(path)
                            .cloned()
                            .unwrap_or_else(|| (404, b"not found".to_vec()));
                        let reason = if status == 200 { "OK" } else { "Not Found" };
                        let header = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn build_zip_from_dir(paths: &PackagePaths, pkg_dir: &Path, name: &str, version: &str) -> Vec<u8> {
    let mut meta = UserPublisherManifest::default();
    meta.package.name = Some(name.into());
    meta.package.version = Some(version.into());
    meta.package.authors = vec!["HttpTester".into()];
    meta.package.description = Some(format!("{name} package"));
    meta.package.license = Some("MIT".into());
    meta.egotop.min_version = Some("0.1.0".into());

    let out = publish_configuration(
        paths,
        pkg_dir,
        &pkg_dir.join("egotop.lua"),
        &meta,
        &mut SilentProgress,
    )
    .unwrap();
    let bytes = fs::read(&out.archive_path).unwrap();
    let _ = fs::remove_file(&out.archive_path);
    bytes
}

#[test]
fn http_direct_zip_hosted_dir_and_malicious_package_rejection() {
    let sb = TestSandbox::new("http_install");
    let pub_paths = PackagePaths::from_roots(sb.base.join("pub_root"), sb.base.join("pub_zips"));

    // Package v1.0.0 ZIP
    let v1_dir = sb.base.join("src_v1");
    fs::create_dir_all(v1_dir.join("themes")).unwrap();
    fs::write(
        v1_dir.join("themes/sea.lua"),
        "return {\n  bg = '#001122',\n}\n",
    )
    .unwrap();
    fs::write(
        v1_dir.join("egotop.lua"),
        "local t = require('themes.sea')\negotop.config({ name = t.bg })\n",
    )
    .unwrap();
    let zip_v1 = build_zip_from_dir(&pub_paths, &v1_dir, "ocean", "1.0.0");

    // Package v1.1.0 ZIP
    let v2_dir = sb.base.join("src_v2");
    fs::create_dir_all(v2_dir.join("themes")).unwrap();
    fs::write(
        v2_dir.join("themes/sea.lua"),
        "return {\n  bg = '#002244',\n}\n",
    )
    .unwrap();
    fs::write(
        v2_dir.join("egotop.lua"),
        "local t = require('themes.sea')\negotop.config({ name = t.bg })\n",
    )
    .unwrap();
    let zip_v2 = build_zip_from_dir(&pub_paths, &v2_dir, "ocean", "1.1.0");

    // Malicious hosted package calling os.execute (must be blocked statically before running Lua)
    let evil_dir = sb.base.join("src_evil");
    let evil_marker = sb.base.join("PWNED");
    write_minimal_package(
        &evil_dir,
        "evilpkg",
        "1.0.0",
        &["Mallory"],
        &format!(
            "os.execute('touch {}')\negotop.config({{}})\n",
            evil_marker.display()
        ),
    );
    let evil_hash = egotop::packages::compute_package_hash_dir(&evil_dir).unwrap();
    let evil_hash_file = egotop::packages::format_hash_file_contents(&evil_hash);

    // Valid hosted directory files
    let hosted_dir = sb.base.join("src_hosted");
    fs::create_dir_all(hosted_dir.join("themes")).unwrap();
    fs::write(
        hosted_dir.join("themes/dawn.lua"),
        "return { color = '#ffaa88' }\n",
    )
    .unwrap();
    write_minimal_package(
        &hosted_dir,
        "dawn",
        "1.0.0",
        &["DawnAuthor"],
        "local d = require('themes.dawn')\negotop.config({ name = d.color })\n",
    );
    let hosted_hash = egotop::packages::compute_package_hash_dir(&hosted_dir).unwrap();
    let hosted_hash_file = egotop::packages::format_hash_file_contents(&hosted_hash);

    // Server 1 serves ZIP v1, hosted dir, and malicious hosted dir
    let mut routes = BTreeMap::new();
    routes.insert("/ocean.zip".into(), (200, zip_v1));
    routes.insert(
        "/dawn/manifest.toml".into(),
        (200, fs::read(hosted_dir.join("manifest.toml")).unwrap()),
    );
    routes.insert(
        "/dawn/hash.egotop".into(),
        (200, hosted_hash_file.into_bytes()),
    );
    routes.insert(
        "/dawn/egotop.lua".into(),
        (200, fs::read(hosted_dir.join("egotop.lua")).unwrap()),
    );
    routes.insert(
        "/dawn/themes/dawn.lua".into(),
        (200, fs::read(hosted_dir.join("themes/dawn.lua")).unwrap()),
    );
    routes.insert(
        "/evil/manifest.toml".into(),
        (200, fs::read(evil_dir.join("manifest.toml")).unwrap()),
    );
    routes.insert(
        "/evil/hash.egotop".into(),
        (200, evil_hash_file.into_bytes()),
    );
    routes.insert(
        "/evil/egotop.lua".into(),
        (200, fs::read(evil_dir.join("egotop.lua")).unwrap()),
    );

    let server1 = MockHttpServer::start(routes);

    // 1. Direct ZIP install over HTTP succeeds with DirectZip origin & verified hash.egotop
    let zip_url = format!("{}/ocean.zip", server1.addr);
    let out_zip = sb.cmd_env().args(["-i", &zip_url]).output().unwrap();
    assert!(
        out_zip.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_zip.stderr)
    );
    let (installed, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(
        installed[0].origin.as_ref().unwrap().kind,
        OriginKind::DirectZip
    );

    // 2. Hosted HTTP directory install succeeds including `require('themes.dawn')` asset
    let hosted_url = format!("{}/dawn", server1.addr);
    let out_hosted = sb
        .cmd_env()
        .args(["-i", &hosted_url, "--no-activate"])
        .output()
        .unwrap();
    assert!(
        out_hosted.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_hosted.stderr)
    );
    let dawn_rec = match resolve_installed_config(&sb.paths, "dawn").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected dawn record, got {other:?}"),
    };
    assert_eq!(
        dawn_rec.origin.as_ref().unwrap().kind,
        OriginKind::DirectHosted
    );
    assert!(
        sb.paths
            .packages_dir
            .join(&dawn_rec.dir_name)
            .join("themes/dawn.lua")
            .is_file()
    );

    // 3. Malicious hosted package MUST fail static audit and NEVER touch `evil_marker`
    let evil_url = format!("{}/evil", server1.addr);
    let out_evil = sb.cmd_env().args(["-i", &evil_url]).output().unwrap();
    assert_eq!(out_evil.status.code(), Some(1));
    assert!(!evil_marker.exists());
    assert!(
        String::from_utf8_lossy(&out_evil.stderr).contains("[SECURITY]"),
        "stderr: {}",
        String::from_utf8_lossy(&out_evil.stderr)
    );

    drop(server1);

    // 4. Test DirectZip update (`egotop -u ocean`): rebind mock endpoint or update via direct record
    let mut routes2 = BTreeMap::new();
    routes2.insert("/ocean.zip".into(), (200, zip_v2));
    let server2 = MockHttpServer::start(routes2);

    // Point ocean's stored origin URL to server2 port (simulating same URL updated upstream)
    let ocean_rec = match resolve_installed_config(&sb.paths, "ocean").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected ocean, got {other:?}"),
    };
    let ocean_dir = sb.paths.packages_dir.join(&ocean_rec.dir_name);
    let mut upd_origin = ocean_rec.origin.clone().unwrap();
    upd_origin.source_url = format!("{}/ocean.zip", server2.addr);
    egotop::packages::save_origin_metadata(&ocean_dir, &upd_origin).unwrap();

    let out_upd = sb.cmd_env().args(["-u", "ocean"]).output().unwrap();
    assert!(
        out_upd.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_upd.stderr)
    );
    let new_ocean = match resolve_installed_config(&sb.paths, "ocean").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected updated ocean, got {other:?}"),
    };
    assert_eq!(new_ocean.version, "1.1.0");
    assert_ne!(new_ocean.package_hash, ocean_rec.package_hash);
}

#[test]
fn smart_git_update_adds_modifies_renames_removes_preserves_edits_and_guards_conflicts() {
    let sb = TestSandbox::new("git_smart_update");
    let bare = sb.base.join("upstream.git");
    let work = sb.base.join("work");
    git_cmd(None, &["init", "--bare", bare.to_str().unwrap()]);
    git_cmd(
        None,
        &["clone", bare.to_str().unwrap(), work.to_str().unwrap()],
    );

    // Commit 1 (v1.0.0): initial package with 25-line egotop.lua, old_theme.lua, and obsolete.txt
    fs::create_dir_all(work.join("themes")).unwrap();
    let v1_lua = "\
-- line 1: user customizable header
local accent = '#ff0000'
-- line 3
-- line 4
-- line 5
-- line 6
-- line 7
-- line 8
-- line 9
-- line 10
-- line 11
-- line 12
-- line 13
-- line 14
-- line 15
-- line 16
-- line 17
-- line 18
-- line 19
local theme = require('themes.theme_main')
egotop.config({ name = theme.title .. ':' .. accent })
";
    write_minimal_package(&work, "sakura_fork", "1.0.0", &["Dev"], v1_lua);
    fs::write(
        work.join("themes/theme_main.lua"),
        "return { title = 'v1' }\n",
    )
    .unwrap();
    fs::write(
        work.join("themes/old_name.lua"),
        "return {\n  a = 1,\n  b = 2,\n  c = 3,\n  d = 4,\n  e = 5,\n}\n",
    )
    .unwrap();
    fs::write(work.join("obsolete.txt"), "remove me later\n").unwrap();
    git_cmd(Some(&work), &["add", "-A"]);
    git_cmd(Some(&work), &["commit", "-m", "v1.0.0"]);
    git_cmd(Some(&work), &["tag", "v1.0.0"]);
    git_cmd(Some(&work), &["push", "origin", "main", "--tags"]);

    let repo_url = file_url(&bare);

    // Install from main branch (active by default!)
    let inst = sb.cmd_env().args(["-i", &repo_url]).output().unwrap();
    assert!(
        inst.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inst.stderr)
    );

    let (installed_before, active_before) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed_before.len(), 1);
    let rec_v1 = &installed_before[0];
    assert_eq!(active_before.as_deref(), Some(rec_v1.package_hash.as_str()));

    // User locally customizes line 2 of egotop.lua (far from line 20+) -> marks EDITED
    let v1_installed_dir = sb.paths.packages_dir.join(&rec_v1.dir_name);
    let local_edited_lua = v1_lua.replace("local accent = '#ff0000'", "local accent = '#00ffaa'");
    fs::write(v1_installed_dir.join("egotop.lua"), &local_edited_lua).unwrap();
    assert!(
        inspect_local_modifications(&v1_installed_dir, Some(rec_v1))
            .unwrap()
            .is_edited
    );

    // Upstream pushes Commit 2 (v1.1.0):
    // - modifies manifest.toml -> 1.1.0
    // - modifies bottom of egotop.lua (appends status comment at end)
    // - renames themes/old_name.lua -> themes/new_name.lua
    // - adds extras.lua
    // - removes obsolete.txt
    let v2_lua = format!("{v1_lua}-- upstream addition v1.1.0\n");
    write_minimal_package(&work, "sakura_fork", "1.1.0", &["Dev"], &v2_lua);
    fs::rename(
        work.join("themes/old_name.lua"),
        work.join("themes/new_name.lua"),
    )
    .unwrap();
    fs::write(work.join("extras.lua"), "return { enabled = true }\n").unwrap();
    fs::remove_file(work.join("obsolete.txt")).unwrap();
    git_cmd(Some(&work), &["add", "-A"]);
    git_cmd(Some(&work), &["commit", "-m", "v1.1.0"]);
    git_cmd(Some(&work), &["tag", "v1.1.0"]);
    git_cmd(Some(&work), &["push", "origin", "main", "--tags"]);

    // 1. CLI `egotop -u --non-interactive` MUST refuse to touch locally modified packages safely.
    let cli_refuse = sb
        .cmd_env()
        .args(["-u", "--non-interactive"])
        .output()
        .unwrap();
    assert_eq!(cli_refuse.status.code(), Some(1));
    let refuse_stderr = String::from_utf8_lossy(&cli_refuse.stderr);
    assert!(
        refuse_stderr.contains(
            "You have locally modified packages that may be overwritten during this update."
        ),
        "stderr: {refuse_stderr}"
    );
    assert!(
        refuse_stderr.contains("~ egotop.lua"),
        "must identify locally modified files, stderr: {refuse_stderr}"
    );
    assert!(
        v1_installed_dir.is_dir(),
        "original dir must remain untouched"
    );

    // 2. Direct library 3-way merge preserves non-conflicting local edits & applies add/modify/rename/remove.
    let direct_merge = update_installed_remote_record(
        &sb.paths,
        rec_v1,
        None,
        false,
        true,
        |_conflicted, _changes| Ok(ConflictResolution::Abort),
    )
    .unwrap();
    let upd_changes = match direct_merge {
        egotop::packages::UpdateResult::Updated { changes, .. } => changes,
        other => panic!("expected Updated, got {other:?}"),
    };
    assert!(upd_changes.added.contains(&"extras.lua".to_string()));
    assert!(upd_changes.renamed.contains(&(
        "themes/old_name.lua".to_string(),
        "themes/new_name.lua".to_string()
    )));
    assert!(upd_changes.removed.contains(&"obsolete.txt".to_string()));

    let (installed_after, active_after) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed_after.len(), 1);
    let rec_v2 = &installed_after[0];
    assert_eq!(rec_v2.version, "1.1.0");
    // Remains active after update!
    assert_eq!(active_after.as_deref(), Some(rec_v2.package_hash.as_str()));
    assert!(
        !v1_installed_dir.exists(),
        "old dir must be swapped out cleanly"
    );

    let v2_installed_dir = sb.paths.packages_dir.join(&rec_v2.dir_name);
    let merged_lua = fs::read_to_string(v2_installed_dir.join("egotop.lua")).unwrap();
    assert!(merged_lua.contains("local accent = '#00ffaa'"));
    assert!(merged_lua.contains("-- upstream addition v1.1.0"));
    assert!(v2_installed_dir.join("extras.lua").is_file());
    assert!(v2_installed_dir.join("themes/new_name.lua").is_file());
    assert!(!v2_installed_dir.join("themes/old_name.lua").exists());
    assert!(!v2_installed_dir.join("obsolete.txt").exists());
    assert!(
        inspect_local_modifications(&v2_installed_dir, Some(rec_v2))
            .unwrap()
            .is_edited
    );

    // Upstream pushes Commit 3 (v1.2.0) colliding on the EXACT `local accent` line!
    let v3_lua = v2_lua.replace("local accent = '#ff0000'", "local accent = '#ff00ff'");
    write_minimal_package(&work, "sakura_fork", "1.2.0", &["Dev"], &v3_lua);
    git_cmd(Some(&work), &["add", "-A"]);
    git_cmd(Some(&work), &["commit", "-m", "v1.2.0 conflict"]);
    git_cmd(Some(&work), &["push", "origin", "main"]);

    // Non-interactive conflict MUST abort cleanly and leave v2 installed dir byte-for-byte intact!
    let upd_conflict = sb
        .cmd_env()
        .args(["-u", "--non-interactive"])
        .output()
        .unwrap();
    assert_eq!(upd_conflict.status.code(), Some(1));
    let after_abort_lua = fs::read_to_string(v2_installed_dir.join("egotop.lua")).unwrap();
    assert_eq!(after_abort_lua, merged_lua);

    // Also test programmatic `ConflictResolution::KeepLocal` works cleanly!
    let targets = select_update_targets(&sb.paths, &["sakura_fork".into()]).unwrap();
    let keep_res = update_installed_remote_record(
        &sb.paths,
        &targets[0],
        None,
        false,
        true,
        |_files, _changes| Ok(ConflictResolution::KeepLocal),
    )
    .unwrap();
    match keep_res {
        egotop::packages::UpdateResult::Updated {
            install_dir,
            updated,
            ..
        } => {
            assert_eq!(updated.version, "1.2.0");
            let kept_lua = fs::read_to_string(install_dir.join("egotop.lua")).unwrap();
            assert!(kept_lua.contains("local accent = '#00ffaa'"));
            assert!(!kept_lua.contains("<<<<<<<"));
        }
        other => panic!("expected Updated with KeepLocal, got {other:?}"),
    }

    // Finally switch to pinned tag `v1.0.0` via `--rev` and verify subsequent `-u` stays pinned!
    let pin_out = sb
        .cmd_env()
        .args(["-u", "sakura_fork", "--rev", "v1.0.0", "--force"])
        .output()
        .unwrap();
    assert!(
        pin_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&pin_out.stderr)
    );
    let pinned_rec = match resolve_installed_config(&sb.paths, "sakura_fork").unwrap() {
        egotop::packages::ProfileResolution::Found(r) => r,
        other => panic!("expected found, got {other:?}"),
    };
    assert_eq!(pinned_rec.version, "1.0.0");
    assert_eq!(
        pinned_rec.origin.as_ref().unwrap().version_pin,
        VersionPin::Tag("v1.0.0".into())
    );

    // Bare `egotop -u` keeps tag pin untouched!
    let stay_pinned = sb.cmd_env().args(["-u"]).output().unwrap();
    assert!(stay_pinned.status.success());
    assert!(String::from_utf8_lossy(&stay_pinned.stdout).contains("up-to-date"));
    assert_eq!(
        resolve_active_profile(&sb.paths)
            .config_path()
            .parent()
            .unwrap(),
        sb.paths.packages_dir.join(&pinned_rec.dir_name)
    );
}

#[test]
fn pty_interactive_selector_multi_package_install_and_cancel() {
    let sb = TestSandbox::new("pty_selector");
    let multi_dir = sb.base.join("multi_repo");
    write_minimal_package(
        &multi_dir.join("one"),
        "one",
        "1.0.0",
        &["Alice"],
        "egotop.config({ name = 'one' })\n",
    );
    write_minimal_package(
        &multi_dir.join("two"),
        "two",
        "1.0.0",
        &["Bob"],
        "egotop.config({ name = 'two' })\n",
    );

    // Initialize local git repo so we pass a `file://` URL with multiple packages
    let bare = sb.base.join("multi.git");
    git_cmd(None, &["init", "--bare", bare.to_str().unwrap()]);
    let clone_tmp = sb.base.join("multi_clone");
    git_cmd(
        None,
        &["clone", bare.to_str().unwrap(), clone_tmp.to_str().unwrap()],
    );
    write_minimal_package(
        &clone_tmp.join("one"),
        "one",
        "1.0.0",
        &["Alice"],
        "egotop.config({ name = 'one' })\n",
    );
    write_minimal_package(
        &clone_tmp.join("two"),
        "two",
        "1.0.0",
        &["Bob"],
        "egotop.config({ name = 'two' })\n",
    );
    git_cmd(Some(&clone_tmp), &["add", "-A"]);
    git_cmd(Some(&clone_tmp), &["commit", "-m", "multi"]);
    git_cmd(Some(&clone_tmp), &["push", "origin", "main"]);
    let url = file_url(&bare);

    // Test 1: press Space (select item 1 `one`), then Enter -> installs ONLY `one`!
    let (code1, pty_out1) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-i", &url],
        &sb.base,
        &[(" ", 400), ("\r", 150)],
    );
    assert_eq!(code1, 0, "PTY output:\n{pty_out1}");
    assert!(
        pty_out1.contains("We found multiple Egotop packages in this repository."),
        "PTY output:\n{pty_out1}"
    );
    let (installed, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].name, "one");

    // Test 2: press 'q' to cancel cleanly -> nothing new installed, exit code 1.
    let (code2, pty_out2) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-i", &url],
        &sb.base,
        &[("q", 300)],
    );
    assert_eq!(code2, 1, "PTY output:\n{pty_out2}");
    let (installed_after_cancel, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed_after_cancel.len(), 1);
}

#[cfg(unix)]
#[test]
fn pty_selector_resize_no_duplicate_headers_and_reinstall_prompt() {
    let sb = TestSandbox::new("pty_selector_resize");
    let bare = sb.base.join("multi.git");
    git_cmd(None, &["init", "--bare", bare.to_str().unwrap()]);
    let clone_tmp = sb.base.join("multi_clone");
    git_cmd(
        None,
        &["clone", bare.to_str().unwrap(), clone_tmp.to_str().unwrap()],
    );
    write_minimal_package(
        &clone_tmp.join("one"),
        "one",
        "1.0.0",
        &["Alice"],
        "egotop.config({ name = 'one' })\n",
    );
    write_minimal_package(
        &clone_tmp.join("two"),
        "two",
        "1.0.0",
        &["Bob"],
        "egotop.config({ name = 'two' })\n",
    );
    git_cmd(Some(&clone_tmp), &["add", "-A"]);
    git_cmd(Some(&clone_tmp), &["commit", "-m", "multi"]);
    git_cmd(Some(&clone_tmp), &["push", "origin", "main"]);
    let url = file_url(&bare);

    // Install `one` first, then corrupt a managed file locally to verify Repair restores it.
    let (code_init, _) = run_in_pty(
        env!("CARGO_BIN_EXE_egotop"),
        &["-i", &url],
        &sb.base,
        &[(" ", 300), ("\r", 150)],
    );
    assert_eq!(code_init, 0);
    let (installed, _) = list_installed_configs(&sb.paths).unwrap();
    assert_eq!(installed.len(), 1);
    let one_cfg = sb
        .paths
        .packages_dir
        .join(&installed[0].dir_name)
        .join("egotop.lua");
    fs::write(&one_cfg, "egotop.config({ name = 'corrupted' })\n").unwrap();

    // Open `-i <url>` interactively again:
    // 1. Wait 600ms without events (verifying idle poll doesn't spam headers),
    // 2. Trigger one resize (90x28),
    // 3. Toggle item 1 (`one`) -> triggers Reinstall prompt,
    // 4. Press 'n' (cancel prompt), then 'r' (Repair), then 'y' (confirm Repair / Reinstall).
    let (code_re, pty_out) = run_in_pty_with_resizes(
        env!("CARGO_BIN_EXE_egotop"),
        &["-i", &url],
        &sb.base,
        &[(" ", 700), ("n", 850), ("r", 1000), ("y", 1150)],
        &[(90, 28, 350)],
    );
    assert_eq!(code_re, 0, "PTY output:\n{pty_out}");
    assert!(
        pty_out.contains("(already installed"),
        "Expected (already installed) marker in PTY output:\n{pty_out}"
    );
    assert!(
        pty_out.contains("Do you want to reinstall the same package?"),
        "Expected reinstall confirmation prompt in PTY output:\n{pty_out}"
    );
    let header_count = pty_out
        .matches("We found multiple Egotop packages in this repository.")
        .count();
    // Initial + 1 resize + 4 key events = at most 6 event-driven renders inside alternate screen.
    assert!(
        header_count <= 6,
        "Expected event-driven redraws only (got {header_count}):\n{pty_out}"
    );
    // Verify alternate screen was entered so resizing never leaks stacked headers into scrollback
    assert!(
        pty_out.contains("\x1b[?1049h") && pty_out.contains("\x1b[?1049l"),
        "Expected alternate screen open/close sequences:\n{pty_out}"
    );

    // Repair restored clean upstream `one/egotop.lua`.
    let repaired_src = fs::read_to_string(&one_cfg).unwrap();
    assert_eq!(repaired_src, "egotop.config({ name = 'one' })\n");
}

#[cfg(unix)]
fn run_in_pty(
    bin: &str,
    args: &[&str],
    sandbox_base: &Path,
    keys: &[(&str, u64)],
) -> (i32, String) {
    run_in_pty_with_resizes(bin, args, sandbox_base, keys, &[])
}

#[cfg(unix)]
fn run_in_pty_with_resizes(
    bin: &str,
    args: &[&str],
    sandbox_base: &Path,
    keys: &[(&str, u64)],
    resizes: &[(u16, u16, u64)],
) -> (i32, String) {
    unsafe {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let ws = libc::winsize {
            ws_row: 30,
            ws_col: 100,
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
        let mut resize_idx = 0usize;
        let deadline = Instant::now() + Duration::from_secs(10);
        let start = Instant::now();
        let mut buf = [0u8; 4096];

        loop {
            let n = libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
            if n > 0 {
                output.extend_from_slice(&buf[..n as usize]);
            }

            if resize_idx < resizes.len()
                && !output.is_empty()
                && start.elapsed() >= Duration::from_millis(resizes[resize_idx].2)
            {
                let (cols, rows, _) = resizes[resize_idx];
                let new_ws = libc::winsize {
                    ws_row: rows,
                    ws_col: cols,
                    ws_xpixel: 0,
                    ws_ypixel: 0,
                };
                libc::ioctl(master, libc::TIOCSWINSZ as _, &new_ws);
                libc::kill(pid, libc::SIGWINCH);
                resize_idx += 1;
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
