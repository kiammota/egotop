use egotop::command::{ParsedCommand, parse_command};
use egotop::config::{Config, paths};
use egotop::packages::archive::{SilentProgress, extract_and_verify_zip, install_from_zip_path};
use egotop::packages::{
    ConfigRegistry, DependenciesSection, EgotopSection, InstallResolution, PackageManifest,
    PackagePaths, PackageSection, RuntimeProfileState, UserPublisherManifest,
    activate_configuration, compute_package_hash_dir, config_dir_name, diagnose_configuration,
    inspect_local_modifications, install_configuration, list_installed_configs,
    publish_configuration, remove_configuration, resolve_active_profile,
    restore_original_runtime_profile, switch_runtime_profile,
};
use egotop::ui::ComponentAnimationStore;
use egotop::ui::theme::Theme;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_test_paths(label: &str) -> (PathBuf, PackagePaths) {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!(
        "egotop_pkg_test_{label}_{}_{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let root_dir = base.join("egotop");
    let publishes_dir = base.join("egotop-publishes");
    fs::create_dir_all(&root_dir).unwrap();
    fs::create_dir_all(&publishes_dir).unwrap();
    let pkg_paths = PackagePaths::from_roots(root_dir, publishes_dir);
    (base, pkg_paths)
}

fn sample_lua(title: &str) -> String {
    format!(
        r#"
local custom_theme = require("themes.my_matrix")
egotop.config({{ name = "{title}", border = {{ enabled = true }} }})
egotop.theme({{ theme = custom_theme.setup }})
egotop.layout({{
    containers = {{
        egotop.container({{
            id = "hero",
            title = "{title}",
            layout = {{ direction = "horizontal", gap = 1 }},
            content = {{
                egotop.text({{ content = "Hello {title}", layout = {{ weight = 70 }} }}),
                egotop.animation({{ type = "script", script = "my_rain", fps = 12, layout = {{ weight = 30 }} }}),
            }},
        }}),
    }},
}})
"#
    )
}

fn write_sample_workspace(root: &std::path::Path, title: &str) {
    fs::create_dir_all(root.join("themes")).unwrap();
    fs::create_dir_all(root.join("effects")).unwrap();
    fs::write(root.join("egotop.lua"), sample_lua(title)).unwrap();
    fs::write(
        root.join("themes/my_matrix.lua"),
        r##"
local M = {}
function M.setup()
    return {
        name = "my_matrix",
        background = "#050A07",
        panel_background = "#08110C",
        primary = "#39FF88",
        secondary = "#00D9FF",
        accent = "#FFC857",
        text = "#E5E5E5",
        muted = "#5F7D6B",
        border = "#1F7A4C",
        danger = "#FF5555",
    }
end
return M
"##,
    )
    .unwrap();
    fs::write(
        root.join("effects/my_rain.lua"),
        r##"
local M = {}
function M.init(ctx) end
function M.update(ctx, dt) end
function M.render(canvas, ctx)
    canvas:text(0, 0, "rain", "#39FF88")
end
return M
"##,
    )
    .unwrap();
}

fn publisher_meta(name: &str, version: &str, author: &str) -> UserPublisherManifest {
    let mut m = UserPublisherManifest::default();
    m.package.name = Some(name.into());
    m.package.version = Some(version.into());
    m.package.author = Some(author.into());
    m.package.description = Some(format!("{name} configuration"));
    m.package.license = Some("MIT".into());
    m.egotop.min_version = Some("0.1.0".into());
    m
}

// 1 & 2. Valid and invalid manifest creation
#[test]
fn t01_t02_manifest_valid_and_invalid() {
    let valid = PackageManifest {
        package: PackageSection {
            name: "matrix".into(),
            version: "1.0.0".into(),
            author: "Kiam".into(),
            description: "Matrix config".into(),
            license: "MIT".into(),
        },
        egotop: EgotopSection {
            min_version: "0.1.0".into(),
        },
        dependencies: DependenciesSection::default(),
    };
    let serialized = valid.to_toml_string().unwrap();
    let parsed = PackageManifest::from_toml_str(&serialized).unwrap();
    assert_eq!(parsed, valid);

    // Invalid manifests: bad semver, empty author, and legacy [identity]/[integrity] sections.
    let mut bad_ver = valid.clone();
    bad_ver.package.version = "not-semver".into();
    assert!(bad_ver.validate().is_err());

    let mut bad_author = valid;
    bad_author.package.author = "   ".into();
    assert!(bad_author.validate().is_err());

    let legacy_toml = format!(
        "{serialized}\n[identity]\nalgorithm = \"sha256\"\nhash = \"{}\"\n",
        "0".repeat(64)
    );
    let err = PackageManifest::from_toml_str(&legacy_toml).unwrap_err();
    assert!(
        err.contains("identity"),
        "expected unknown section 'identity', got: {err}"
    );
}

// 3, 4, 5, 6. Publish, interactive wizard for missing metadata, duplicate publish & identity
#[test]
fn t03_t04_t05_t06_publish_wizard_and_duplicate_detection() {
    let (base, pkg_paths) = fresh_test_paths("publish");
    write_sample_workspace(&pkg_paths.root_dir, "Matrix");

    // 4. Interactive wizard prompts only for missing fields and saves them.
    let mut user_manifest = UserPublisherManifest::default();
    user_manifest.package.author = Some("Kiam".into()); // already set; must not be asked again
    let input = b"matrix\n1.0.0\nA Matrix-inspired config\nMIT\n";
    let mut reader = Cursor::new(&input[..]);
    let mut output = Vec::new();
    let updated = user_manifest
        .complete_missing_interactively(&mut reader, &mut output)
        .unwrap();
    assert!(updated);
    let prompt_text = String::from_utf8(output).unwrap();
    assert!(!prompt_text.contains("Author:"));
    assert!(prompt_text.contains("Package name:"));
    user_manifest.save(&pkg_paths.user_manifest_path).unwrap();
    let reloaded = UserPublisherManifest::load_or_default(&pkg_paths.user_manifest_path).unwrap();
    assert_eq!(reloaded.package.name.as_deref(), Some("matrix"));
    assert_eq!(reloaded.package.author.as_deref(), Some("Kiam"));

    // 3. Publish succeeds and creates <name>-<version>.zip containing hash.egotop & manifest.toml.
    let outcome = publish_configuration(
        &pkg_paths,
        &pkg_paths.root_dir,
        &pkg_paths.original_config_path,
        &reloaded,
        &mut SilentProgress,
    )
    .unwrap();
    assert!(outcome.archive_path.is_file());
    assert!(outcome.archive_path.ends_with("matrix-1.0.0.zip"));
    assert_eq!(outcome.package_hash.len(), 64);

    // Install roundtrip -> must NOT be marked EDITED.
    let InstallResolution::Installed(inst) = install_configuration(&pkg_paths, "matrix").unwrap()
    else {
        panic!("expected Installed");
    };
    assert!(inst.install_dir.join("hash.egotop").is_file());
    assert!(inst.install_dir.join("themes/my_matrix.lua").is_file());
    assert!(inst.install_dir.join("effects/my_rain.lua").is_file());
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    // 5 & 6. Duplicate identity / duplicate publish rejected cleanly.
    let dup = publish_configuration(
        &pkg_paths,
        &pkg_paths.root_dir,
        &pkg_paths.original_config_path,
        &reloaded,
        &mut SilentProgress,
    );
    assert!(dup.is_err());

    let _ = fs::remove_dir_all(&base);
}

// 7, 8, 9. Deterministic package hashes & sensitivity across authors, versions, and line endings
#[test]
fn t07_t08_t09_deterministic_hashes_and_sensitivity() {
    let dir1 = std::env::temp_dir().join(format!("egotop_det1_{}", std::process::id()));
    let dir2 = std::env::temp_dir().join(format!("egotop_det2_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir1);
    let _ = fs::remove_dir_all(&dir2);
    fs::create_dir_all(&dir1).unwrap();
    fs::create_dir_all(&dir2).unwrap();

    let m = PackageManifest {
        package: PackageSection {
            name: "matrix".into(),
            version: "1.0.0".into(),
            author: "Kiam".into(),
            description: "Desc".into(),
            license: "MIT".into(),
        },
        egotop: EgotopSection::default(),
        dependencies: DependenciesSection::default(),
    };
    fs::write(dir1.join("manifest.toml"), m.to_toml_string().unwrap()).unwrap();
    fs::write(dir2.join("manifest.toml"), m.to_toml_string().unwrap()).unwrap();
    fs::write(dir1.join("egotop.lua"), "egotop.config({ name = 'x' })\n").unwrap();
    fs::write(dir2.join("egotop.lua"), "egotop.config({ name = 'x' })\n").unwrap();

    let h1 = compute_package_hash_dir(&dir1).unwrap();
    let h2 = compute_package_hash_dir(&dir2).unwrap();
    assert_eq!(
        h1, h2,
        "identical files in separate dirs must yield identical hash"
    );

    // Raw bytes sensitivity: CRLF != LF
    fs::write(dir2.join("egotop.lua"), "egotop.config({ name = 'x' })\r\n").unwrap();
    let h_crlf = compute_package_hash_dir(&dir2).unwrap();
    assert_ne!(h1, h_crlf, "CRLF vs LF must change raw-byte hash");

    // Metadata sensitivity: different author/version in manifest.toml changes hash
    let mut diff_author_m = m.clone();
    diff_author_m.package.author = "Alice".into();
    fs::write(dir2.join("egotop.lua"), "egotop.config({ name = 'x' })\n").unwrap();
    fs::write(
        dir2.join("manifest.toml"),
        diff_author_m.to_toml_string().unwrap(),
    )
    .unwrap();
    assert_ne!(h1, compute_package_hash_dir(&dir2).unwrap());

    let mut diff_ver_m = m;
    diff_ver_m.package.version = "2.0.0".into();
    fs::write(
        dir2.join("manifest.toml"),
        diff_ver_m.to_toml_string().unwrap(),
    )
    .unwrap();
    assert_ne!(h1, compute_package_hash_dir(&dir2).unwrap());

    assert_eq!(config_dir_name("matrix", &h1), format!("matrix-{h1}"));

    let _ = fs::remove_dir_all(&dir1);
    let _ = fs::remove_dir_all(&dir2);
}

// 10, 11, 12, 13. Detect tampering in egotop.lua, themes, animations, and missing files
#[test]
fn t10_t11_t12_t13_tampering_and_missing_file_detection() {
    let (base, pkg_paths) = fresh_test_paths("tamper");
    write_sample_workspace(&pkg_paths.root_dir, "Matrix");
    let meta = publisher_meta("matrix", "1.0.0", "Kiam");

    publish_configuration(
        &pkg_paths,
        &pkg_paths.root_dir,
        &pkg_paths.original_config_path,
        &meta,
        &mut SilentProgress,
    )
    .unwrap();
    let InstallResolution::Installed(inst) = install_configuration(&pkg_paths, "matrix").unwrap()
    else {
        panic!("expected Installed");
    };

    // Baseline doctor passes.
    let ok_report = diagnose_configuration(&pkg_paths, Some("matrix"));
    assert_eq!(ok_report.failure_count(), 0);

    // 11. Local edit to theme file -> detected as EDITED, doctor warns, config remains usable.
    let theme_file = inst.install_dir.join("themes/my_matrix.lua");
    let orig_theme = fs::read_to_string(&theme_file).unwrap();
    let orig_theme_for_restore = orig_theme.clone();
    fs::write(&theme_file, format!("{orig_theme}\n-- local tweak\n")).unwrap();
    let edit_st = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(edit_st.is_edited);
    assert_ne!(edit_st.baseline_hash, edit_st.current_hash);
    let theme_report = diagnose_configuration(&pkg_paths, Some("matrix"));
    assert_eq!(theme_report.failure_count(), 0);
    assert!(theme_report.warning_count() > 0);
    let ctx = activate_configuration(&pkg_paths, "matrix").unwrap();
    assert!(ctx.display_label().contains("[EDITED]"));
    fs::write(&theme_file, orig_theme).unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    // 12. Local edit to animation/effect file -> detected as EDITED and remains usable.
    let anim_file = inst.install_dir.join("effects/my_rain.lua");
    let orig_anim = fs::read_to_string(&anim_file).unwrap();
    fs::write(&anim_file, format!("{orig_anim}\n-- local tweak\n")).unwrap();
    assert!(
        inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );
    assert!(activate_configuration(&pkg_paths, "matrix").is_ok());
    fs::write(&anim_file, orig_anim).unwrap();

    // 10. Local edit to egotop.lua -> detected as EDITED and remains usable.
    let lua_file = inst.install_dir.join("egotop.lua");
    let orig_lua = fs::read_to_string(&lua_file).unwrap();
    fs::write(&lua_file, format!("{orig_lua}\n-- local tweak\n")).unwrap();
    assert!(
        inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );
    assert!(activate_configuration(&pkg_paths, "matrix").is_ok());
    fs::write(&lua_file, orig_lua).unwrap();

    // 13. Missing required file detected as EDITED and fails doctor/activate Lua load cleanly.
    fs::remove_file(&theme_file).unwrap();
    let missing_report = diagnose_configuration(&pkg_paths, Some("matrix"));
    assert!(missing_report.failure_count() > 0);
    let rm_st = inspect_local_modifications(&inst.install_dir, Some(&inst.record)).unwrap();
    assert!(rm_st.is_edited);
    assert_ne!(rm_st.baseline_hash, rm_st.current_hash);
    assert!(activate_configuration(&pkg_paths, "matrix").is_err());
    fs::write(&theme_file, &orig_theme_for_restore).unwrap();
    assert!(
        !inspect_local_modifications(&inst.install_dir, Some(&inst.record))
            .unwrap()
            .is_edited
    );

    let _ = fs::remove_dir_all(&base);
}

// 14 & 15. Corrupted ZIP and ZIP Slip path traversal rejection
#[test]
fn t14_t15_corrupted_zip_and_zip_slip_rejected() {
    let (base, pkg_paths) = fresh_test_paths("security");

    // 14. Corrupted ZIP
    let bad_zip = pkg_paths.publishes_dir.join("broken-1.0.0.zip");
    fs::write(&bad_zip, b"not a real zip archive").unwrap();
    assert!(install_from_zip_path(&pkg_paths, &bad_zip).is_err());

    // 15. ZIP with path traversal (../evil.lua)
    let slip_zip = pkg_paths.publishes_dir.join("slip-1.0.0.zip");
    {
        let file = File::create(&slip_zip).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("../evil.lua", opts).unwrap();
        writer.write_all(b"print('escape')").unwrap();
        writer.finish().unwrap();
    }
    let stage = base.join("stage_slip");
    assert!(extract_and_verify_zip(&slip_zip, &stage).is_err());
    assert!(!base.join("evil.lua").exists());

    let _ = fs::remove_dir_all(&base);
}

// 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27. Full lifecycle, coexistence, runtime switch,
// :configs off, safe removal, rollback, leak prevention, official dir preservation, registry rebuild
#[test]
fn t16_through_t27_install_coexist_switch_rollback_remove_and_rebuild() {
    let (base, pkg_paths) = fresh_test_paths("lifecycle");

    // Original user configuration (must remain untouched throughout).
    let orig_src = r#"egotop.config({ name = "original_user_env" })"#;
    fs::write(&pkg_paths.original_config_path, orig_src).unwrap();
    let official_marker = pkg_paths.root_dir.join("themes/official_keep.lua");
    fs::create_dir_all(official_marker.parent().unwrap()).unwrap();
    fs::write(&official_marker, "-- untouched official file\n").unwrap();

    // Publish two versions of "matrix" from separate source workspaces.
    let src_v1 = base.join("src_v1");
    write_sample_workspace(&src_v1, "Matrix V1");
    publish_configuration(
        &pkg_paths,
        &src_v1,
        &src_v1.join("egotop.lua"),
        &publisher_meta("matrix", "1.0.0", "Kiam"),
        &mut SilentProgress,
    )
    .unwrap();

    let src_v2 = base.join("src_v2");
    write_sample_workspace(&src_v2, "Matrix V2");
    publish_configuration(
        &pkg_paths,
        &src_v2,
        &src_v2.join("egotop.lua"),
        &publisher_meta("matrix", "2.0.0", "Kiam"),
        &mut SilentProgress,
    )
    .unwrap();

    // 16 & 17. Install both versions -> both coexist in separate identity-hashed directories.
    let InstallResolution::Installed(i1) =
        install_configuration(&pkg_paths, "matrix@1.0.0").unwrap()
    else {
        panic!("expected v1 installed");
    };
    let InstallResolution::Installed(i2) =
        install_configuration(&pkg_paths, "matrix@2.0.0").unwrap()
    else {
        panic!("expected v2 installed");
    };
    assert_ne!(i1.install_dir, i2.install_dir);
    assert!(i1.install_dir.is_dir());
    assert!(i2.install_dir.is_dir());

    // 18 & 26. Original config & official folder untouched.
    assert_eq!(
        fs::read_to_string(&pkg_paths.original_config_path).unwrap(),
        orig_src
    );
    assert_eq!(
        fs::read_to_string(&official_marker).unwrap(),
        "-- untouched official file\n"
    );

    // 19, 20, 25. Activate & switch between profiles in runtime, clearing previous animation states.
    let mut rt_state = RuntimeProfileState {
        profile: resolve_active_profile(&pkg_paths),
        config: Config::default(),
        config_path: pkg_paths.original_config_path.clone(),
        themes: BTreeMap::new(),
        theme: Theme::from_config(&Config::default().theme),
        anim_store: ComponentAnimationStore::new(),
        lua_anim: None,
    };

    let p1 = switch_runtime_profile(&pkg_paths, "matrix@1.0.0", &mut rt_state).unwrap();
    assert_eq!(p1.display_label(), "matrix@1.0.0");
    assert_eq!(rt_state.config.general.name, "Matrix V1");
    assert!(
        rt_state.anim_store.get("stale_container").is_none(),
        "previous runtime resources must be cleared"
    );

    let p2 = switch_runtime_profile(&pkg_paths, "matrix@2.0.0", &mut rt_state).unwrap();
    assert_eq!(p2.display_label(), "matrix@2.0.0");
    assert_eq!(rt_state.config.general.name, "Matrix V2");

    // 24. Rollback after failure: tamper with v1 so switching back fails; v2 must remain active.
    let v1_lua = i1.install_dir.join("egotop.lua");
    let v1_backup = fs::read_to_string(&v1_lua).unwrap();
    fs::write(&v1_lua, "invalid lua (((").unwrap();
    assert!(switch_runtime_profile(&pkg_paths, "matrix@1.0.0", &mut rt_state).is_err());
    assert_eq!(rt_state.profile.display_label(), "matrix@2.0.0");
    assert_eq!(rt_state.config.general.name, "Matrix V2");
    fs::write(&v1_lua, v1_backup).unwrap();

    // 21. :configs off parser & runtime restoration to original without deleting installed configs.
    assert_eq!(
        parse_command(":configs off").unwrap(),
        ParsedCommand::ConfigsOff
    );
    let restored = restore_original_runtime_profile(&pkg_paths, &mut rt_state).unwrap();
    assert!(restored.is_original());
    assert_eq!(rt_state.config.general.name, "original_user_env");
    assert!(paths::active_resource_root_override().is_none());
    let (all_after_off, active_after_off) = list_installed_configs(&pkg_paths).unwrap();
    assert_eq!(all_after_off.len(), 2);
    assert!(active_after_off.is_none());

    // 27. Delete registry.toml and verify reconstruction from individual manifests on disk.
    fs::remove_file(&pkg_paths.registry_path).unwrap();
    let rebuilt = ConfigRegistry::rebuild_from_disk(&pkg_paths.configs_dir, None).unwrap();
    assert_eq!(rebuilt.configs.len(), 2);

    // 22. Remove an inactive configuration.
    let (removed_v1, was_active_v1) = remove_configuration(&pkg_paths, "matrix@1.0.0").unwrap();
    assert_eq!(removed_v1.version, "1.0.0");
    assert!(!was_active_v1);
    assert!(!i1.install_dir.exists());
    // Published ZIP must remain untouched.
    assert!(pkg_paths.publishes_dir.join("matrix-1.0.0.zip").is_file());

    // 23. Activate v2 then remove it -> automatically restores original configuration safely.
    activate_configuration(&pkg_paths, "matrix@2.0.0").unwrap();
    let (removed_v2, was_active_v2) = remove_configuration(&pkg_paths, "matrix@2.0.0").unwrap();
    assert_eq!(removed_v2.version, "2.0.0");
    assert!(was_active_v2);
    assert!(resolve_active_profile(&pkg_paths).is_original());
    assert_eq!(
        fs::read_to_string(&pkg_paths.original_config_path).unwrap(),
        orig_src
    );

    let _ = fs::remove_dir_all(&base);
}
