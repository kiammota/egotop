pub mod archive;
pub mod discovery;
pub mod identity;
pub mod limits;
pub mod manager;
pub mod manifest;
pub mod runtime_switch;
pub mod security;

pub use archive::{
    InstallOutcome, InstallResolution, PublishOutcome, PublishProgress, PublishedPackageSummary,
    SilentProgress, extract_and_verify_zip, extract_and_verify_zip_with_limits,
    inspect_zip_manifest, inspect_zip_manifest_with_limits, install_configuration,
    install_from_directory, install_from_zip_path, list_published_archives, publish_configuration,
    update_installed_configuration, validate_archive_rel_path,
};
pub use discovery::{DiscoveredResources, discover_configuration_resources};
pub use identity::{
    compute_file_hashes, compute_identity_hash, compute_package_integrity_hash, config_dir_name,
    normalize_lua_content, normalize_metadata, sha256_bytes, short_identity,
};
pub use limits::{
    ALLOWED_PACKAGE_EXTENSIONS, DEFAULT_SECURITY_LIMITS, FORBIDDEN_EXECUTABLE_EXTENSIONS,
    NESTED_ARCHIVE_EXTENSIONS, PackageSecurityLimits, security_integrity_reject, security_reject,
};
pub use manager::{
    ActiveProfileContext, DoctorCheck, DoctorReport, DoctorStatus, LocalEditStatus, PackagePaths,
    ProfileResolution, activate_configuration, deactivate_to_original, diagnose_configuration,
    inspect_local_modifications, list_installed_configs, remove_configuration,
    resolve_active_profile, resolve_installed_config, verify_installed_directory,
    verify_installed_directory_with_status,
};
pub use manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, DependenciesSection, EgotopSection, IdentitySection,
    InstalledConfigRecord, IntegritySection, PackageManifest, PackageSection,
    UserPublisherManifest, check_egotop_compatibility, validate_package_name, validate_semver,
};
pub use runtime_switch::{
    RuntimeProfileState, restore_original_runtime_profile, switch_runtime_profile,
};
pub use security::{
    SecurityAuditReport, SecurityCategory, SecurityViolation, audit_lua_bytes,
    audit_package_directory, audit_package_directory_with_limits,
};
