use egotop::lua::load_lua_config_str;
use egotop::packages::{
    ConfigRegistry, DEFAULT_SECURITY_LIMITS, InstallResolution, PackageManifest, PackagePaths,
    PackageSecurityLimits, SecurityCategory, activate_configuration, audit_lua_bytes,
    audit_package_directory, compute_package_hash_dir, compute_package_hash_memory,
    diagnose_configuration, extract_and_verify_zip, extract_and_verify_zip_with_limits,
    format_hash_file_contents, inspect_local_modifications, install_configuration,
    install_from_zip_path, parse_hash_file_bytes, read_and_parse_hash_file,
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
) -> (PackageManifest, String) {
    let manifest = PackageManifest {
        package: egotop::packages::PackageSection {
            name: name.into(),
            version: version.into(),
            authors: vec![author.into()],
            description: "Test package".into(),
            license: "MIT".into(),
        },
        egotop: Default::default(),
        dependencies: Default::default(),
    };
    let manifest_toml = manifest.to_toml_string().unwrap();

    let mut hash_entries = BTreeMap::new();
    hash_entries.insert(
        "manifest.toml".to_string(),
        manifest_toml.as_bytes().to_vec(),
    );
    for (rel, bytes) in files {
        hash_entries.insert((*rel).to_string(), bytes.to_vec());
    }
    let package_hash = compute_package_hash_memory(&hash_entries).unwrap();
    let hash_file = format_hash_file_contents(&package_hash);

    let file = File::create(zip_path).unwrap();
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file(format!("{name}/manifest.toml"), opts)
        .unwrap();
    writer.write_all(manifest_toml.as_bytes()).unwrap();
    writer
        .start_file(format!("{name}/hash.egotop"), opts)
        .unwrap();
    writer.write_all(hash_file.as_bytes()).unwrap();
    for (rel, bytes) in files {
        writer.start_file(format!("{name}/{rel}"), opts).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
    (manifest, package_hash)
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

    // Install unmodified -> NOT EDITED
    let InstallResolution::Installed(inst) = install_from_zip_path(&paths, &zip_path).unwrap()
    else {
        panic!("expected Installed");
    };
    let st0 = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(!st0.is_edited);
    assert_eq!(st0.baseline_hash, st0.current_hash);
    assert!(!st0.hash_file_mismatch);
    let ctx0 = activate_configuration(&paths, "demo").unwrap();
    assert!(!ctx0.display_label().contains("[EDITED]"));

    // Touch mtime & change permissions only -> NOT EDITED!
    let lua_path = inst.install_dir.join("egotop.lua");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let orig_perm = fs::metadata(&lua_path).unwrap().permissions();
        let mut rw = orig_perm.clone();
        rw.set_mode(0o640);
        fs::set_permissions(&lua_path, rw).unwrap();
        let st_perm = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
        assert!(!st_perm.is_edited, "chmod alone must never mark EDITED");
        fs::set_permissions(&lua_path, orig_perm).unwrap();
    }
    let f = fs::OpenOptions::new().write(true).open(&lua_path).unwrap();
    let _ = f.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
    );
    drop(f);
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited,
        "mtime change alone must never mark EDITED"
    );

    // Dotfiles in installed directory are excluded from hash calculation identically
    let hidden_ds = inst.install_dir.join(".DS_Store");
    fs::write(&hidden_ds, b"finder").unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );
    fs::remove_file(&hidden_ds).unwrap();

    // Modify a Lua file -> EDITED, still selectable without error!
    fs::write(&lua_path, b"egotop.config({ name = \"demo_custom\" })\n").unwrap();
    let st_mod = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(st_mod.is_edited);
    assert_ne!(st_mod.baseline_hash, st_mod.current_hash);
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

    // Alter root `hash.egotop` -> EDITED even though managed files match baseline
    let hash_file = inst.install_dir.join("hash.egotop");
    let orig_hash_bytes = fs::read(&hash_file).unwrap();
    fs::write(&hash_file, format!("sha256:{}\n", "f".repeat(64))).unwrap();
    let st_hf = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(st_hf.is_edited);
    assert!(st_hf.hash_file_mismatch);
    fs::write(&hash_file, orig_hash_bytes).unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    // Add a new managed file -> EDITED
    let extra = inst.install_dir.join("extra.txt");
    fs::write(&extra, b"user added note").unwrap();
    assert!(
        inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );
    fs::remove_file(&extra).unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    // Remove an original file -> EDITED
    let note_path = inst.install_dir.join("notes.txt");
    fs::remove_file(&note_path).unwrap();
    assert!(
        inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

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

// ── 2. Strict manifest.toml & hash.egotop Validation ──────────────────────────

#[test]
fn manifest_validation_rejects_missing_invalid_oversized_unknown_and_legacy_sections() {
    let tmp = fresh_tmp("manifest_checks");

    // Invalid TOML syntax
    assert!(PackageManifest::from_toml_str("not valid toml = [[[").is_err());

    // Missing required fields
    assert!(
        PackageManifest::from_toml_str("[package]\nname = \"x\"\n")
            .unwrap_err()
            .contains("[SECURITY]")
    );

    // Old manifest format ([identity] and [integrity]) MUST be rejected with unknown section name
    let legacy_manifest = format!(
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\nauthors = [\"a\"]\ndescription = \"d\"\nlicense = \"MIT\"\n[egotop]\nmin_version = \"0.1.0\"\n[identity]\nalgorithm = \"sha256\"\nhash = \"{}\"\n[integrity]\nalgorithm = \"sha256\"\n",
        "0".repeat(64)
    );
    let leg_err = PackageManifest::from_toml_str(&legacy_manifest).unwrap_err();
    assert!(
        leg_err.contains("identity"),
        "expected error pointing to legacy 'identity' section, got: {leg_err}"
    );

    let legacy_integrity = "[package]\nname = \"demo\"\nversion = \"1.0.0\"\nauthors = [\"a\"]\ndescription = \"d\"\nlicense = \"MIT\"\n[egotop]\nmin_version = \"0.1.0\"\n[integrity]\nalgorithm = \"sha256\"\n";
    let int_err = PackageManifest::from_toml_str(legacy_integrity).unwrap_err();
    assert!(
        int_err.contains("integrity"),
        "expected error pointing to legacy 'integrity' section, got: {int_err}"
    );

    // Unknown extra field rejected by deny_unknown_fields
    let unknown_field = "[package]\nname = \"demo\"\nversion = \"1.0.0\"\nauthors = [\"a\"]\ndescription = \"d\"\nlicense = \"MIT\"\nsneaky_extra = true\n[egotop]\nmin_version = \"0.1.0\"\n";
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

    // ZIP missing hash.egotop -> non-[SECURITY] missing hash error
    let no_hash_zip = tmp.join("no_hash.zip");
    {
        let (m, _) = build_valid_package_zip(
            &tmp.join("ref_valid.zip"),
            "demo",
            "1.0.0",
            "Tester",
            &[("egotop.lua", b"egotop.config({ name = \"demo\" })")],
        );
        let f = File::create(&no_hash_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("demo/manifest.toml", opts).unwrap();
        w.write_all(m.to_toml_string().unwrap().as_bytes()).unwrap();
        w.start_file("demo/egotop.lua", opts).unwrap();
        w.write_all(b"egotop.config({ name = \"demo\" })").unwrap();
        w.finish().unwrap();
    }
    let err_missing_h = extract_and_verify_zip(&no_hash_zip, &tmp.join("s_nohash")).unwrap_err();
    assert_eq!(err_missing_h, "egotop: package has no hash.egotop");

    // ZIP tampered against hash.egotop -> non-[SECURITY] hash mismatch error
    let tampered_zip = tmp.join("tampered.zip");
    let (m, orig_hash) = build_valid_package_zip(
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
        w.start_file("demo/hash.egotop", opts).unwrap();
        w.write_all(format_hash_file_contents(&orig_hash).as_bytes())
            .unwrap();
        w.start_file("demo/egotop.lua", opts).unwrap();
        w.write_all(b"egotop.config({ name = \"TAMPERED\" })")
            .unwrap();
        w.finish().unwrap();
    }
    let err = extract_and_verify_zip(&tampered_zip, &tmp.join("s2")).unwrap_err();
    assert!(
        !err.contains("[SECURITY]"),
        "hash mismatch is not [SECURITY], got: {err}"
    );
    assert!(
        err.contains("egotop: package is corrupted or incomplete (hash mismatch)"),
        "got: {err}"
    );
    assert!(err.contains(&format!("expected sha256:{orig_hash}")));
    assert!(err.contains("computed sha256:"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn golden_vector_hash_file_strictness_invariance_sensitivity_and_pipeline_order() {
    // 1. Fixed golden vector matching docs/security-and-packages.md
    let golden_lua = b"egotop.config({ name = \"golden\" })\n";
    let golden_manifest = b"[package]\nname = \"golden\"\nversion = \"1.0.0\"\nauthors = [\"Egotop\"]\ndescription = \"Golden test package\"\nlicense = \"MIT\"\n\n[egotop]\nmin_version = \"0.1.0\"\n\n[dependencies]\nofficial = []\n";
    let mut mem = BTreeMap::new();
    mem.insert("egotop.lua".to_string(), golden_lua.to_vec());
    mem.insert("manifest.toml".to_string(), golden_manifest.to_vec());
    let expected_golden = "6e2ce6d6957a33b86f6b603ee71e292254fa97b42432a3104f19d2cb7f9dbb24";
    assert_eq!(compute_package_hash_memory(&mem).unwrap(), expected_golden);

    let tmp = fresh_tmp("golden_and_pipeline");
    let golden_dir = tmp.join("golden_dir");
    fs::create_dir_all(&golden_dir).unwrap();
    fs::write(golden_dir.join("egotop.lua"), golden_lua).unwrap();
    fs::write(golden_dir.join("manifest.toml"), golden_manifest).unwrap();
    assert_eq!(
        compute_package_hash_dir(&golden_dir).unwrap(),
        expected_golden
    );

    // 2. Sensitivity: swap contents, add/remove/rename file, alter byte -> hash changes
    let mut mem_extra = mem.clone();
    mem_extra.insert("extra.txt".into(), b"hello".to_vec());
    let h_extra = compute_package_hash_memory(&mem_extra).unwrap();
    assert_ne!(h_extra, expected_golden);

    let mut two_a = mem.clone();
    two_a.insert("a.txt".into(), b"AAA".to_vec());
    two_a.insert("b.txt".into(), b"BBB".to_vec());
    let mut two_swapped = mem.clone();
    two_swapped.insert("a.txt".into(), b"BBB".to_vec());
    two_swapped.insert("b.txt".into(), b"AAA".to_vec());
    assert_ne!(
        compute_package_hash_memory(&two_a).unwrap(),
        compute_package_hash_memory(&two_swapped).unwrap()
    );
    let mut renamed = mem.clone();
    renamed.insert("c.txt".into(), b"AAA".to_vec());
    renamed.insert("b.txt".into(), b"BBB".to_vec());
    assert_ne!(
        compute_package_hash_memory(&two_a).unwrap(),
        compute_package_hash_memory(&renamed).unwrap()
    );

    // Non-ASCII relative path rejected
    let mut non_ascii = mem.clone();
    non_ascii.insert("téma.lua".into(), b"-- x".to_vec());
    assert!(compute_package_hash_memory(&non_ascii).is_err());

    // 3. hash.egotop strict format parser
    let valid_hex = expected_golden;
    assert_eq!(
        parse_hash_file_bytes(format!("sha256:{valid_hex}\n").as_bytes()).unwrap(),
        valid_hex
    );
    assert_eq!(
        parse_hash_file_bytes(format!("sha256:{valid_hex}").as_bytes()).unwrap(),
        valid_hex
    );
    let upper = valid_hex.to_ascii_uppercase();
    for bad in [
        format!("sha256:{upper}\n").into_bytes(),
        format!("sha256:{valid_hex}\r\n").into_bytes(),
        format!(" sha256:{valid_hex}\n").into_bytes(),
        format!("sha256:{valid_hex} \n").into_bytes(),
        format!("sha256: {valid_hex}\n").into_bytes(),
        format!("sha256:{valid_hex}\nsha256:{valid_hex}\n").into_bytes(),
        format!("sha256:{valid_hex}\ngarbage\n").into_bytes(),
        b"".to_vec(),
        format!("sha256:{valid_hex}{}\n", "x".repeat(70)).into_bytes(),
    ] {
        assert_eq!(
            parse_hash_file_bytes(&bad).unwrap_err(),
            "egotop: hash.egotop is malformed"
        );
    }
    // Directory or symlink hash.egotop rejected on disk
    let hf_dir = tmp.join("hash_dir");
    fs::create_dir_all(hf_dir.join("hash.egotop")).unwrap();
    assert_eq!(
        read_and_parse_hash_file(&hf_dir.join("hash.egotop")).unwrap_err(),
        "egotop: hash.egotop is malformed"
    );
    #[cfg(unix)]
    {
        let hf_sym = tmp.join("hash_sym");
        fs::create_dir_all(&hf_sym).unwrap();
        fs::write(tmp.join("real_hash"), format!("sha256:{valid_hex}\n")).unwrap();
        std::os::unix::fs::symlink(tmp.join("real_hash"), hf_sym.join("hash.egotop")).unwrap();
        assert_eq!(
            read_and_parse_hash_file(&hf_sym.join("hash.egotop")).unwrap_err(),
            "egotop: hash.egotop is malformed"
        );
    }

    // 4. ZIP invariance: creation order, mtime, permissions, and explicit directory entries
    let zip_order_a = tmp.join("order_a.zip");
    let zip_order_b = tmp.join("order_b.zip");
    {
        let f = File::create(&zip_order_a).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        w.start_file("golden/manifest.toml", opts).unwrap();
        w.write_all(golden_manifest).unwrap();
        w.start_file("golden/hash.egotop", opts).unwrap();
        w.write_all(format_hash_file_contents(expected_golden).as_bytes())
            .unwrap();
        w.start_file("golden/egotop.lua", opts).unwrap();
        w.write_all(golden_lua).unwrap();
        w.finish().unwrap();
    }
    {
        let f = File::create(&zip_order_b).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .unix_permissions(0o755)
            .last_modified_time(zip::DateTime::from_date_and_time(2025, 1, 2, 3, 4, 5).unwrap());
        w.add_directory("golden/", opts).unwrap();
        w.add_directory("golden/themes/", opts).unwrap();
        w.start_file("golden/egotop.lua", opts).unwrap();
        w.write_all(golden_lua).unwrap();
        w.start_file("golden/hash.egotop", opts).unwrap();
        w.write_all(format_hash_file_contents(expected_golden).as_bytes())
            .unwrap();
        w.start_file("golden/manifest.toml", opts).unwrap();
        w.write_all(golden_manifest).unwrap();
        w.finish().unwrap();
    }
    let (_, h_zip_a) = extract_and_verify_zip(&zip_order_a, &tmp.join("ext_a")).unwrap();
    let (_, h_zip_b) = extract_and_verify_zip(&zip_order_b, &tmp.join("ext_b")).unwrap();
    assert_eq!(h_zip_a, expected_golden);
    assert_eq!(h_zip_b, expected_golden);

    // 5. Subdirectory `sub/hash.egotop` and other `.egotop` files are rejected
    for bad_egotop in [
        "golden/sub/hash.egotop",
        "golden/other.egotop",
        "golden/HASH.EGOTOP",
    ] {
        let bz = tmp.join(format!("bad_{}.zip", bad_egotop.len()));
        let f = File::create(&bz).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("golden/manifest.toml", opts).unwrap();
        w.write_all(golden_manifest).unwrap();
        w.start_file("golden/egotop.lua", opts).unwrap();
        w.write_all(golden_lua).unwrap();
        w.start_file(bad_egotop, opts).unwrap();
        w.write_all(b"sha256:0000\n").unwrap();
        w.finish().unwrap();
        assert!(extract_and_verify_zip(&bz, &tmp.join("ext_bad_eg")).is_err());
    }

    // 6. Pipeline order guarantee:
    // A ZIP containing malicious Lua (`os.execute`) AND a mismatched `hash.egotop` MUST fail
    // at Step 4 (hash mismatch) BEFORE static audit (Step 5) or Lua sandbox (Step 6),
    // and leave zero quarantine directories in `configs/`.
    let paths = PackagePaths::from_roots(tmp.join("pipe_root"), tmp.join("pipe_pub"));
    fs::create_dir_all(&paths.packages_dir).unwrap();
    let evil_mismatch_zip = tmp.join("evil_mismatch.zip");
    {
        let f = File::create(&evil_mismatch_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("golden/manifest.toml", opts).unwrap();
        w.write_all(golden_manifest).unwrap();
        w.start_file("golden/hash.egotop", opts).unwrap();
        w.write_all(format_hash_file_contents(&"0".repeat(64)).as_bytes())
            .unwrap();
        w.start_file("golden/egotop.lua", opts).unwrap();
        w.write_all(b"os.execute('id')\n").unwrap();
        w.finish().unwrap();
    }
    let pipe_err = install_from_zip_path(&paths, &evil_mismatch_zip).unwrap_err();
    assert!(
        pipe_err.contains("hash mismatch"),
        "Step 4 must reject before Step 5 static audit, got: {pipe_err}"
    );
    assert!(!pipe_err.contains("[SECURITY]"), "must not reach Step 5");
    assert!(fs::read_dir(&paths.packages_dir).unwrap().next().is_none());

    // 7. Legacy registry.toml is ignored conservatively (warning on stderr, NOT deleted!)
    let legacy_reg_path = tmp.join("legacy_registry.toml");
    let legacy_reg_text =
        "active_identity = \"abc\"\n[[configs]]\nname = \"x\"\ninstalled_files = {}\n";
    fs::write(&legacy_reg_path, legacy_reg_text).unwrap();
    assert!(ConfigRegistry::load_strict(&legacy_reg_path).is_err());
    let loaded = ConfigRegistry::load_or_default(&legacy_reg_path).unwrap();
    assert!(loaded.active_package.is_none());
    assert!(loaded.configs.is_empty());
    assert_eq!(
        fs::read_to_string(&legacy_reg_path).unwrap(),
        legacy_reg_text
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn documentation_contains_no_removed_hash_or_manifest_terms() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let forbidden = [
        "[identity]",
        "[integrity]",
        "integrity.files",
        "installed_files",
        "published SHA-256",
    ];
    let mut files = Vec::new();
    for fixed in [
        "README.md",
        "AGENT.md",
        "CONTRIBUTING.md",
        "tests/README.md",
    ] {
        let p = repo_root.join(fixed);
        if p.is_file() {
            files.push(p);
        }
    }
    for dir in ["docs", ".github", "docker", "packages", "lua"] {
        collect_files_rec(&repo_root.join(dir), &mut files);
    }
    let mut hits = Vec::new();
    for f in files {
        let Ok(txt) = fs::read_to_string(&f) else {
            continue;
        };
        let rel = f.strip_prefix(repo_root).unwrap_or(&f);
        for (i, line) in txt.lines().enumerate() {
            for term in forbidden {
                if line.contains(term) {
                    hits.push(format!("{}:{}: contains '{}'", rel.display(), i + 1, term));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "Legacy package/doc terms remain:\n{}",
        hits.join("\n")
    );
}

fn collect_files_rec(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_files_rec(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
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
    fs::create_dir_all(&paths.packages_dir).unwrap();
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
    let leftovers: Vec<_> = fs::read_dir(&paths.packages_dir)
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

fn sakura_package_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("packages/sakura");
    if local.is_dir() {
        local
    } else {
        manifest
            .parent()
            .expect("workspace parent")
            .join("egotop-official-packages/packages/sakura")
    }
}

#[test]
fn sakura_package_passes_security_audit_and_installs_into_configs_with_sha256_dir() {
    let sakura_src = sakura_package_dir();
    let report = audit_package_directory(&sakura_src).unwrap();
    assert!(
        report.is_clean(),
        "packages/sakura must pass security audit cleanly, got: {:?}",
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

    assert!(outcome.install_dir.starts_with(&paths.packages_dir));
    assert!(
        outcome.record.dir_name.starts_with("sakura-"),
        "installed dir must follow <name>-<sha256> format"
    );
    assert_eq!(outcome.record.package_hash.len(), 64);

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
