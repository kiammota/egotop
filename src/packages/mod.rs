pub mod archive;
pub mod discovery;
pub mod identity;
pub mod limits;
pub mod manager;
pub mod manifest;
pub mod remote;
pub mod runtime_switch;
pub mod security;
pub mod update;

pub use archive::{
    InstallOutcome, InstallResolution, PublishOutcome, PublishProgress, PublishedPackageSummary,
    SilentProgress, ensure_not_publishing_fork, extract_and_verify_zip,
    extract_and_verify_zip_with_limits, inspect_zip_manifest, inspect_zip_manifest_with_limits,
    install_configuration, install_from_directory, install_from_directory_with_origin,
    install_from_zip_path, install_from_zip_path_with_origin, list_published_archives,
    publish_configuration, update_installed_configuration, validate_archive_rel_path,
};
pub use discovery::{
    DiscoveredResources, discover_configuration_resources, extract_candidate_resource_paths,
};
pub use identity::{
    FORK_DIR_PREFIX, HASH_FILE_MAX_BYTES, HASH_FILE_PREFIX, PackageHashSource,
    compute_package_hash, compute_package_hash_dir, compute_package_hash_dir_with_deadline,
    compute_package_hash_memory, config_dir_name, extract_hash_from_dir_name,
    extract_hash_from_fork_dir_name, fork_dir_name, format_hash_file_contents,
    hash_malformed_error, hash_mismatch_error, hash_missing_error, is_fork_dir_name,
    is_hidden_rel_path, is_managed_rel_path, normalize_metadata, parse_hash_file_bytes,
    read_and_parse_hash_file, sanitize_package_slug, sha256_bytes, short_identity,
    validate_package_rel_path,
};
pub use limits::{
    ALLOWED_PACKAGE_EXTENSIONS, DEFAULT_SECURITY_LIMITS, FORBIDDEN_EXECUTABLE_EXTENSIONS,
    HASH_FILE_NAME, NESTED_ARCHIVE_EXTENSIONS, PackageSecurityLimits, is_allowed_package_rel_path,
    security_reject,
};
pub use manager::{
    ActiveProfileContext, DoctorCheck, DoctorReport, DoctorStatus, LocalEditStatus, PackagePaths,
    ProfileResolution, activate_configuration, deactivate_to_original, diagnose_configuration,
    inspect_local_modifications, list_installed_configs, remove_configuration,
    resolve_active_profile, resolve_installed_config, verify_installed_directory,
    verify_installed_directory_with_status,
};
pub use manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, DependenciesSection, EgotopSection, ForkMetadata,
    InstalledConfigRecord, ORIGIN_FILE_NAME, OriginKind, PackageManifest, PackageOrigin,
    PackageSection, UserPublisherManifest, VersionPin, check_egotop_compatibility, format_authors,
    is_valid_sha256_hex, load_origin_metadata, save_origin_metadata, validate_package_name,
    validate_semver,
};
pub use remote::{
    DiscoveredPackage, FetchedPayload, FetchedRemoteSource, ParsedRemoteSource, RemoteStagingDir,
    discover_packages_in_dir, fetch_remote_source, is_remote_target, normalize_repo_url,
    parse_remote_source, validate_remote_arg,
};
pub use runtime_switch::{
    RuntimeProfileState, restore_original_runtime_profile, switch_runtime_profile,
};
pub use security::{
    SecurityAuditReport, SecurityCategory, SecurityViolation, audit_lua_bytes,
    audit_package_directory, audit_package_directory_with_limits,
};
pub use update::{
    BatchExecutionReport, BatchUpdatePolicy, ConflictResolution, ForkCreationOutcome,
    GitChangeSummary, LocalChangeSummary, PreparedRemoteUpdate, PreparedUpdateBatch, UpdateResult,
    create_local_fork, execute_update_batch, prepare_update_batch, select_update_targets,
    update_installed_remote_record,
};
