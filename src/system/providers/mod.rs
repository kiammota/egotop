//! Native OS providers implementing `SystemProvider`.
//!
//! Platform selection happens once here via conditional compilation so the rest of
//! Egotop remains completely platform-agnostic.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

use crate::system::contract::SystemProvider;

/// Instantiates the native `SystemProvider` for the current compilation target.
pub fn create_platform_provider() -> Box<dyn SystemProvider> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxProvider::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsProvider::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Box::new(FallbackProvider)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
struct FallbackProvider;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl SystemProvider for FallbackProvider {
    fn platform_id(&self) -> &'static str {
        std::env::consts::OS
    }
    fn collect_static_os(&self) -> crate::system::OsInfo {
        crate::system::OsInfo::default()
    }
    fn collect_hardware(&mut self) -> crate::system::HardwareInfo {
        crate::system::HardwareInfo::default()
    }
    fn collect_session(&self, cols: u16, rows: u16) -> crate::system::SessionInfo {
        crate::system::session::collect_session_info(cols, rows)
    }
    fn collect_activity(&self) -> crate::system::ActivityInfo {
        crate::system::ActivityInfo::default()
    }
    fn collect_network(&mut self) -> crate::system::NetworkSnapshot {
        crate::system::NetworkSnapshot::default()
    }
}
