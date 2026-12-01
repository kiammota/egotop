pub mod archive;
pub mod discovery;
pub mod identity;
pub mod manifest;
pub mod manager;
pub mod runtime_switch;
pub mod security;

pub use archive::{
    InstallOutcome, InstallResolution, PublishOutcome, PublishProgress, PublishedPackageSummary,
    install_configuration, list_published_archives, publish_configuration, validate_archive_rel_path,
};
pub use discovery::{DiscoveredResources, discover_configuration_resources};
pub use identity::{
    compute_file_hashes, compute_identity_hash, compute_package_integrity_hash, config_dir_name,
    normalize_lua_content, normalize_metadata, sha256_bytes, short_identity,
};
pub use manager::{
    ActiveProfileContext, DoctorCheck, DoctorReport, DoctorStatus, PackagePaths, ProfileResolution,
    activate_configuration, deactivate_to_original, diagnose_configuration, list_installed_configs,
    remove_configuration, resolve_active_profile, resolve_installed_config,
};
pub use manifest::{
    ConfigRegistry, DependenciesSection, EgotopSection, IdentitySection, InstalledConfigRecord,
    IntegritySection, PackageManifest, PackageSection, UserPublisherManifest,
    check_egotop_compatibility, validate_package_name, validate_semver,
};
pub use runtime_switch::{
    RuntimeProfileState, restore_original_runtime_profile, switch_runtime_profile,
};
pub use security::{
    SecurityAuditReport, SecurityCategory, SecurityViolation, audit_lua_bytes,
    audit_package_directory,
};
