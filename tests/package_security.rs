use egotop::lua::load_lua_config_str;
use egotop::packages::{
    DEFAULT_SECURITY_LIMITS, InstallResolution, PackageManifest, PackagePaths,
    PackageSecurityLimits, SecurityCategory, activate_configuration, audit_lua_bytes,
    audit_package_directory, compute_identity_hash, compute_package_integrity_hash,
    diagnose_configuration, extract_and_verify_zip, extract_and_verify_zip_with_limits,
    inspect_local_modifications, install_configuration, install_from_zip_path, sha256_bytes,
    update_installed_configuration,
};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn fresh_tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("egotop_pkg_sec_{}_{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_valid_package_zip(
    zip_path: &Path,
    name: &str,
    version: &str,
    author: &str,
    files: &[(&str, &[u8])],
) -> PackageManifest {
    let lua_src = files
        .iter()
        .find(|(rel, _)| *rel == "egotop.lua")
        .map(|(_, b)| std::str::from_utf8(b).unwrap())
        .unwrap_or("egotop.config({ name = \"sample\" })");
    let identity_hash = compute_identity_hash(name, version, author, lua_src);
    let mut file_hashes = BTreeMap::new();
    for (rel, bytes) in files {
        file_hashes.insert((*rel).to_string(), sha256_bytes(bytes));
    }
    let integrity_hash = compute_package_integrity_hash(&file_hashes);
    let manifest = PackageManifest {
        package: egotop::packages::PackageSection {
            name: name.into(),
            version: version.into(),
            author: author.into(),
            description: "Test package".into(),
            license: "MIT".into(),
        },
        egotop: Default::default(),
        identity: egotop::packages::IdentitySection {
            algorithm: "sha256".into(),
            hash: identity_hash,
        },
        integrity: egotop::packages::IntegritySection {
            algorithm: "sha256".into(),
            hash: integrity_hash,
            files: file_hashes,
        },
        dependencies: Default::default(),
    };
    let manifest_toml = manifest.to_toml_string().unwrap();

    let file = File::create(zip_path).unwrap();
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file(format!("{name}/manifest.toml"), opts)
        .unwrap();
    writer.write_all(manifest_toml.as_bytes()).unwrap();
    for (rel, bytes) in files {
        writer.start_file(format!("{name}/{rel}"), opts).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
    manifest
}

// ── 1. EDITED Local Modification Detection ────────────────────────────────────

#[test]
fn edited_lifecycle_modify_add_remove_restore_activate_and_protect_on_update() {
    let tmp = fresh_tmp("edited_lifecycle");
    let paths = PackagePaths::from_roots(tmp.join("egotop"), tmp.join("publishes"));
    fs::create_dir_all(&paths.root_dir).unwrap();
    fs::create_dir_all(&paths.publishes_dir).unwrap();

    let zip_path = tmp.join("demo-1.0.0.zip");
    let orig_lua = br#"egotop.config({ name = "demo" })"#;
    let orig_note = b"original extra file\n";
    build_valid_package_zip(
        &zip_path,
        "demo",
        "1.0.0",
        "Tester",
        &[("egotop.lua", orig_lua), ("notes.txt", orig_note)],
    );

    // Install unmodified
    let InstallResolution::Installed(inst) = install_from_zip_path(&paths, &zip_path).unwrap()
    else {
        panic!("expected Installed");
    };
    let st0 = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(!st0.is_edited);
    assert_eq!(st0.installed_integrity_hash, st0.current_integrity_hash);
    let ctx0 = activate_configuration(&paths, "demo").unwrap();
    assert!(!ctx0.display_label().contains("[EDITED]"));

    // Modify a Lua file -> EDITED, still usable without SHA error!
    let lua_path = inst.install_dir.join("egotop.lua");
    fs::write(&lua_path, b"egotop.config({ name = \"demo_custom\" })\n").unwrap();
    let st_mod = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(st_mod.is_edited);
    assert_eq!(st_mod.modified_files, vec!["egotop.lua"]);
    assert_ne!(
        st_mod.installed_integrity_hash,
        st_mod.current_integrity_hash
    );
    let ctx_mod = activate_configuration(&paths, "demo").unwrap();
    assert!(ctx_mod.display_label().contains("[EDITED]"));
    let doc = diagnose_configuration(&paths, Some("demo"));
    assert_eq!(doc.failure_count(), 0);
    assert!(doc.warning_count() > 0);

    // Attempt update without --force -> must refuse and preserve local edit!
    let err = update_installed_configuration(&paths, &zip_path, false).unwrap_err();
    assert!(
        err.contains("EDITED"),
        "expected EDITED refusal, got: {err}"
    );
    assert!(
        fs::read_to_string(&lua_path)
            .unwrap()
            .contains("demo_custom"),
        "local edit must be preserved"
    );

    // Restore exact original Lua file -> EDITED disappears automatically
    fs::write(&lua_path, orig_lua).unwrap();
    let st_restored = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(!st_restored.is_edited);

    // Add a new managed file -> EDITED
    let extra = inst.install_dir.join("extra.txt");
    fs::write(&extra, b"user added note").unwrap();
    let st_add = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(st_add.is_edited);
    assert_eq!(st_add.added_files, vec!["extra.txt"]);
    fs::remove_file(&extra).unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    // Remove an original file -> EDITED
    let note_path = inst.install_dir.join("notes.txt");
    fs::remove_file(&note_path).unwrap();
    let st_rm = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(st_rm.is_edited);
    assert_eq!(st_rm.removed_files, vec!["notes.txt"]);

    // Explicit force update overwrites EDITED state cleanly
    update_installed_configuration(&paths, &zip_path, true).unwrap();
    assert!(note_path.is_file());
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    let _ = fs::remove_dir_all(&tmp);
}

// ── 2. Strict manifest.toml Validation ────────────────────────────────────────

#[test]
fn manifest_validation_rejects_missing_invalid_oversized_unknown_and_mismatched_hashes() {
    let tmp = fresh_tmp("manifest_checks");

    // Invalid TOML syntax
    assert!(PackageManifest::from_toml_str("not valid toml = [[[").is_err());

    // Missing required fields
    assert!(
        PackageManifest::from_toml_str("[package]\nname = \"x\"\n")
            .unwrap_err()
            .contains("[SECURITY]")
    );

    // Wrong field type (version as integer)
    let bad_type = r#"
[package]
name = "demo"
version = 123
author = "a"
description = "d"
license = "MIT"
[egotop]
min_version = "0.1.0"
[identity]
algorithm = "sha256"
hash = "0000000000000000000000000000000000000000000000000000000000000000"
[integrity]
algorithm = "sha256"
"#;
    assert!(PackageManifest::from_toml_str(bad_type).is_err());

    // Unknown extra field rejected by deny_unknown_fields
    let unknown_field = r#"
[package]
name = "demo"
version = "1.0.0"
author = "a"
description = "d"
license = "MIT"
sneaky_extra = true
[egotop]
min_version = "0.1.0"
[identity]
algorithm = "sha256"
hash = "0000000000000000000000000000000000000000000000000000000000000000"
[integrity]
algorithm = "sha256"
"#;
    assert!(PackageManifest::from_toml_str(unknown_field).is_err());

    // Manifest exceeding max_manifest_bytes
    let huge = "a".repeat((DEFAULT_SECURITY_LIMITS.max_manifest_bytes as usize) + 64);
    let err = PackageManifest::from_toml_bytes(huge.as_bytes()).unwrap_err();
    assert!(err.contains("[SECURITY]"));

    // ZIP missing manifest.toml
    let no_manifest_zip = tmp.join("no_manifest.zip");
    {
        let f = File::create(&no_manifest_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("demo/egotop.lua", opts).unwrap();
        w.write_all(b"egotop.config({ name = \"demo\" })").unwrap();
        w.finish().unwrap();
    }
    assert!(extract_and_verify_zip(&no_manifest_zip, &tmp.join("s1")).is_err());

    // ZIP with declared file missing AND tampered remote SHA-256 -> hard integrity rejection
    let tampered_zip = tmp.join("tampered.zip");
    let m = build_valid_package_zip(
        &tmp.join("valid_ref.zip"),
        "demo",
        "1.0.0",
        "Tester",
        &[("egotop.lua", b"egotop.config({ name = \"demo\" })")],
    );
    {
        let f = File::create(&tampered_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("demo/manifest.toml", opts).unwrap();
        w.write_all(m.to_toml_string().unwrap().as_bytes()).unwrap();
        w.start_file("demo/egotop.lua", opts).unwrap();
        w.write_all(b"egotop.config({ name = \"TAMPERED\" })")
            .unwrap();
        w.finish().unwrap();
    }
    let err = extract_and_verify_zip(&tampered_zip, &tmp.join("s2")).unwrap_err();
    assert!(
        err.contains("[SECURITY] Integrity verification failed"),
        "got: {err}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

// ── 3. Archive Limits, ZIP Bomb, Path Traversal, Symlinks, Collisions, Rollback ──

#[test]
fn archive_security_blocks_zip_bomb_oversized_paths_symlinks_duplicates_and_executables() {
    let tmp = fresh_tmp("archive_sec");
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // A. Simulated ZIP bomb (highly compressible 256 KiB of zeros compressed to < 1 KiB -> ratio > 100x)
    let bomb_zip = tmp.join("bomb.zip");
    {
        let f = File::create(&bomb_zip).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file("bomb/egotop.lua", opts).unwrap();
        let zeros = vec![b' '; 256 * 1024];
        w.write_all(&zeros).unwrap();
        w.finish().unwrap();
    }
    let err = extract_and_verify_zip_with_limits(
        &bomb_zip,
        &tmp.join("s_bomb"),
        &DEFAULT_SECURITY_LIMITS,
    )
    .unwrap_err();
    assert!(
        err.contains("ZIP bomb") || err.contains("ratio"),
        "got: {err}"
    );

    // B. Compressed archive size exceeding custom limit
    let tight = PackageSecurityLimits {
        max_archive_bytes: 32,
        ..DEFAULT_SECURITY_LIMITS
    };
    let err =
        extract_and_verify_zip_with_limits(&bomb_zip, &tmp.join("s_tight"), &tight).unwrap_err();
    assert!(err.contains("maximum allowed size"), "got: {err}");

    // C. Path traversal (`../`) and absolute path (`/etc/evil.lua`)
    for bad_path in ["../escape.lua", "/etc/evil.lua"] {
        let z = tmp.join(format!("bad_{}.zip", bad_path.len()));
        let f = File::create(&z).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file(bad_path, opts).unwrap();
        w.write_all(b"-- bad").unwrap();
        w.finish().unwrap();
        let err = extract_and_verify_zip(&z, &tmp.join("s_path")).unwrap_err();
        assert!(err.contains("Path traversal"), "got: {err}");
        assert!(!tmp.join("escape.lua").exists());
    }

    // D. Symlink inside ZIP (Unix S_IFLNK = 0o120777)
    let sym_zip = tmp.join("symlink.zip");
    {
        let f = File::create(&sym_zip).unwrap();
        let mut w = ZipWriter::new(f);
        w.add_symlink("demo/link.lua", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        w.finish().unwrap();
    }
    let err = extract_and_verify_zip(&sym_zip, &tmp.join("s_sym")).unwrap_err();
    assert!(err.contains("symbolic link"), "got: {err}");

    // E. Duplicate / case-insensitive collision
    let dup_zip = tmp.join("dup.zip");
    {
        let f = File::create(&dup_zip).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file("demo/Themes/A.lua", opts).unwrap();
        w.write_all(b"return {}").unwrap();
        w.start_file("demo/themes/a.lua", opts).unwrap();
        w.write_all(b"return {}").unwrap();
        w.finish().unwrap();
    }
    let err = extract_and_verify_zip(&dup_zip, &tmp.join("s_dup")).unwrap_err();
    assert!(
        err.contains("collision") || err.contains("Duplicate"),
        "got: {err}"
    );

    // F. Forbidden executable & unsupported extensions (.sh, .bin, nested .zip)
    for bad_name in ["demo/install.sh", "demo/payload.bin", "demo/nested.zip"] {
        let z = tmp.join(format!("ext_{}.zip", bad_name.len()));
        let f = File::create(&z).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file(bad_name, opts).unwrap();
        w.write_all(b"data").unwrap();
        w.finish().unwrap();
        let err = extract_and_verify_zip(&z, &tmp.join("s_ext")).unwrap_err();
        assert!(err.contains("[SECURITY]"), "got: {err}");
    }

    // G. Atomic rollback: failed install leaves zero partial files in configs/
    let paths = PackagePaths::from_roots(tmp.join("atomic_egotop"), tmp.join("atomic_pub"));
    fs::create_dir_all(&paths.configs_dir).unwrap();
    let bad_lua_zip = tmp.join("malicious_install.zip");
    build_valid_package_zip(
        &bad_lua_zip,
        "evilpkg",
        "1.0.0",
        "Attacker",
        &[(
            "egotop.lua",
            b"os.execute(\"echo nope\")\negotop.config({ name = \"evilpkg\" })",
        )],
    );
    assert!(install_from_zip_path(&paths, &bad_lua_zip).is_err());
    let leftovers: Vec<_> = fs::read_dir(&paths.configs_dir)
        .unwrap()
        .flatten()
        .collect();
    assert!(
        leftovers.is_empty(),
        "failed install must leave zero partial files, found: {:?}",
        leftovers
    );

    let _ = fs::remove_dir_all(&tmp);
}

// ── 4. Static Lua Lexer/Token Analyzer (Zero Execution) ───────────────────────

#[test]
fn static_security_auditor_blocks_shell_network_ssh_credentials_loops_obfuscation_and_escapes() {
    let malicious_samples: &[(&str, SecurityCategory)] = &[
        (
            r#"os.execute("rm -rf /")"#,
            SecurityCategory::CommandExecution,
        ),
        (
            r#"io.popen("uname -a")"#,
            SecurityCategory::CommandExecution,
        ),
        (
            r#"local b = ":(){:|:&};:""#,
            SecurityCategory::CommandExecution,
        ),
        (r#"posix.fork()"#, SecurityCategory::CommandExecution),
        (
            r#"local f = io.open("/etc/passwd", "r")"#,
            SecurityCategory::FilesystemAndCredentials,
        ),
        (
            r#"local url = "https://evil.example/exfil""#,
            SecurityCategory::NetworkAndSsh,
        ),
        (
            r#"local key = "~/.ssh/id_ed25519""#,
            SecurityCategory::NetworkAndSsh,
        ),
        (
            r#"local net = require("socket")"#,
            SecurityCategory::NetworkAndSsh,
        ),
        (
            r#"local r = debug.getregistry()"#,
            SecurityCategory::SandboxEscape,
        ),
        (
            r#"local lib = package.loadlib("evil.so", "init")"#,
            SecurityCategory::SandboxEscape,
        ),
        (
            r#"local fn = load("return 1")"#,
            SecurityCategory::SandboxEscape,
        ),
        (
            r#"local f = os["exe" .. "cute"]"#,
            SecurityCategory::SandboxEscape,
        ),
        (
            r#"while true do local x = 1 end"#,
            SecurityCategory::ResourceExhaustion,
        ),
        (
            r#"repeat local x = 1 until false"#,
            SecurityCategory::ResourceExhaustion,
        ),
        (
            r#"function boom(n) return boom(n + 1) end"#,
            SecurityCategory::ResourceExhaustion,
        ),
        (
            r#"local s = string.rep("A", 5000000)"#,
            SecurityCategory::ResourceExhaustion,
        ),
        (
            r#"local s = string.char(1,2,3,4,5,6,7,8,9,10,11,12,13,14)"#,
            SecurityCategory::Obfuscation,
        ),
    ];

    for (code, expected_cat) in malicious_samples {
        let violations = audit_lua_bytes("egotop.lua", code.as_bytes());
        assert!(
            !violations.is_empty(),
            "expected security violation for malicious payload: {code}"
        );
        assert!(
            violations.iter().any(|v| v.category == *expected_cat),
            "expected category {:?} for payload: {code}, got {:?}",
            expected_cat,
            violations
        );
    }

    // Comments and benign UI labels must NOT trigger false positives
    let benign = r#"
-- os.execute("commented out")
local label = "CPU Load"
egotop.config({ name = "safe_ui" })
"#;
    assert!(audit_lua_bytes("egotop.lua", benign.as_bytes()).is_empty());

    // Compiled Lua bytecode (\x1bLua) and ELF binaries must be rejected
    assert!(!audit_lua_bytes("evil.lua", b"\x1bLuaQ\x00\x01").is_empty());
    assert!(!audit_lua_bytes("evil.lua", b"\x7fELF\x02\x01\x01\x00").is_empty());
}

// ── 5. Runtime Lua 5.4 VM Sandbox (Capabilities + Instruction Limit) ──────────

#[test]
fn lua_vm_runtime_sandbox_blocks_obfuscated_os_and_aborts_infinite_loops() {
    let obfuscated = r#"
local key = "exe" .. "cute"
assert(io == nil, "io must be removed from Lua VM")
assert(debug == nil, "debug must be removed from Lua VM")
assert(dofile == nil, "dofile must be removed from Lua VM")
assert(loadfile == nil, "loadfile must be removed from Lua VM")
assert(load == nil, "load must be removed from Lua VM")
assert(os[key] == nil, "os.execute must be removed from Lua VM")
assert(os.remove == nil, "os.remove must be removed from Lua VM")
assert(os.getenv == nil, "os.getenv must be removed from Lua VM")
assert(type(os.time) == "function", "safe os.time remains available")
egotop.config({ name = "sandbox_verified" })
"#;
    let bundle = load_lua_config_str(obfuscated, "sandbox_test.lua", None).unwrap();
    assert_eq!(bundle.config.general.name, "sandbox_verified");

    // Infinite loop MUST be aborted cleanly by the VM instruction/time limit hook
    let infinite = "while true do local x = 1 end";
    let err = load_lua_config_str(infinite, "infinite_test.lua", None).unwrap_err();
    assert!(
        err.contains("[SECURITY]") || err.contains("limit exceeded"),
        "expected instruction/time limit abort, got: {err}"
    );
}

// ── 6. Sakura Package End-to-End Audit & Install ──────────────────────────────

#[test]
fn sakura_package_passes_security_audit_and_installs_into_configs_with_sha256_dir() {
    let sakura_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("configs/sakura");
    let report = audit_package_directory(&sakura_src).unwrap();
    assert!(
        report.is_clean(),
        "configs/sakura must pass security audit cleanly, got: {:?}",
        report.violations
    );

    let tmp = fresh_tmp("sakura_install");
    let paths = PackagePaths::from_roots(tmp.join("egotop"), tmp.join("publishes"));
    fs::create_dir_all(&paths.root_dir).unwrap();

    let InstallResolution::Installed(outcome) =
        install_configuration(&paths, sakura_src.to_str().unwrap()).unwrap()
    else {
        panic!("expected sakura to install cleanly from directory");
    };

    assert!(outcome.install_dir.starts_with(&paths.configs_dir));
    assert!(
        outcome.record.dir_name.starts_with("sakura-"),
        "installed dir must follow <name>-<sha256> format"
    );
    assert_eq!(outcome.record.identity_hash.len(), 64);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn static_security_auditor_allows_safe_interaction_apis_and_blocks_unsafe_handlers() {
    use egotop::packages::security::audit_lua_bytes;

    let safe_interactive = r##"
local M = {}
function M.init(ctx)
    ctx.state.ed = egotop.line_editor({ id = "q" })
    ctx.state.pv = egotop.processes({ fields = { "pid", "name", "cpu" } })
end
function M.on_event(ev, ctx)
    if ev.type == "text" and ev.text == "/" then
        ctx.set_capture("text")
        return true
    end
    if ev.type == "mouse" and ev.region == "theme_btn" then
        ctx.run_command(":colorscheme nord")
        return true
    end
    return false
end
function M.render(canvas, ctx)
    local hits = egotop.fuzzy("foo", { "foobar", "baz" })
    canvas:text_region("theme_btn", 0, 0, tostring(#hits), "#FFFFFF", nil)
end
return M
"##;
    let findings = audit_lua_bytes("panels/interactive.lua", safe_interactive.as_bytes());
    assert!(
        findings.is_empty(),
        "Safe public interaction APIs must pass static security audit, got: {findings:?}"
    );
}
