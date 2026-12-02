//! Platform-agnostic hardware, OS, and telemetry contracts for Egotop.
//!
//! This module contains ZERO OS-specific APIs. Both Linux and macOS providers normalize
//! their native measurements into these shared types so the engine and Lua API behave
//! identically across platforms without fabricating zeros for unavailable metrics.

use crate::system::NetworkSnapshot;
use crate::system::hardware::HardwareInfo;
use crate::system::os::OsInfo;
use crate::system::session::SessionInfo;
use crate::system::uptime::ActivityInfo;

/// Explicit availability state for any hardware or system metric.
///
/// Distinguishes real measurements (`Available`) from unsupported hardware/OS features,
/// transient unavailability, permission restrictions, and collection errors so the UI
/// and Lua scripts never mistake missing metrics for literal `0` readings.
#[derive(Debug, Clone, PartialEq)]
pub enum MetricValue<T> {
    Available(T),
    Unsupported,
    TemporarilyUnavailable,
    PermissionRequired(String),
    CollectionError(String),
}

impl<T> Default for MetricValue<T> {
    fn default() -> Self {
        Self::Unsupported
    }
}

impl<T> MetricValue<T> {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available(_))
    }

    pub fn as_option(&self) -> Option<&T> {
        match self {
            Self::Available(v) => Some(v),
            _ => None,
        }
    }

    pub fn into_option(self) -> Option<T> {
        match self {
            Self::Available(v) => Some(v),
            _ => None,
        }
    }

    pub fn status_label(&self) -> &'static str {
        match self {
            Self::Available(_) => "available",
            Self::Unsupported => "unsupported",
            Self::TemporarilyUnavailable => "temporarily_unavailable",
            Self::PermissionRequired(_) => "permission_required",
            Self::CollectionError(_) => "collection_error",
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::PermissionRequired(msg) | Self::CollectionError(msg) => Some(msg.as_str()),
            _ => None,
        }
    }

    pub fn from_option(opt: Option<T>, fallback: Self) -> Self {
        match opt {
            Some(v) => Self::Available(v),
            None => fallback,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CpuArchitecture {
    X86_64,
    Arm64,
    #[default]
    Unknown,
    Other(String),
}

impl CpuArchitecture {
    pub fn as_str(&self) -> &str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Arm64 => "arm64",
            Self::Unknown => "unknown",
            Self::Other(s) => s.as_str(),
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "x86_64" | "amd64" => Self::X86_64,
            "aarch64" | "arm64" => Self::Arm64,
            "" => Self::Unknown,
            other => Self::Other(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CpuVendor {
    Intel,
    Amd,
    Apple,
    Arm,
    #[default]
    Unknown,
}

impl CpuVendor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intel => "Intel",
            Self::Amd => "AMD",
            Self::Apple => "Apple",
            Self::Arm => "ARM",
            Self::Unknown => "Unknown",
        }
    }

    pub fn detect_from_brand(brand: &str) -> Self {
        let lower = brand.to_ascii_lowercase();
        if lower.contains("apple")
            || lower.contains("m1")
            || lower.contains("m2")
            || lower.contains("m3")
            || lower.contains("m4")
        {
            Self::Apple
        } else if lower.contains("amd")
            || lower.contains("ryzen")
            || lower.contains("epyc")
            || lower.contains("athlon")
        {
            Self::Amd
        } else if lower.contains("intel") || lower.contains("xeon") || lower.contains("core(tm)") {
            Self::Intel
        } else if lower.contains("arm") || lower.contains("cortex") || lower.contains("neoverse") {
            Self::Arm
        } else {
            Self::Unknown
        }
    }
}

/// Normalized processor topology supporting homogeneous and hybrid (P-core / E-core) CPUs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CpuTopology {
    pub architecture: CpuArchitecture,
    pub vendor: CpuVendor,
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    pub performance_cores: Option<usize>,
    pub efficiency_cores: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThermalSensor {
    pub label: String,
    pub temp_celsius: MetricValue<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FanInfo {
    pub label: String,
    pub rpm: MetricValue<u32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BatteryInfo {
    pub percent: MetricValue<f32>,
    pub charging: MetricValue<bool>,
    pub power_watts: MetricValue<f32>,
    pub time_remaining_secs: MetricValue<u64>,
    pub health_percent: MetricValue<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SensorSnapshot {
    pub cpu_temp: MetricValue<f32>,
    pub thermals: Vec<ThermalSensor>,
    pub fans: Vec<FanInfo>,
    pub battery: Option<BatteryInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskIoStats {
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_bps: u64,
    pub write_bps: u64,
}

/// Unified platform provider contract implemented natively by `LinuxProvider` and `MacOsProvider`.
pub trait SystemProvider: Send {
    fn platform_id(&self) -> &'static str;
    fn collect_static_os(&self) -> OsInfo;
    fn collect_hardware(&mut self) -> HardwareInfo;
    fn collect_session(&self, terminal_cols: u16, terminal_rows: u16) -> SessionInfo;
    fn collect_activity(&self) -> ActivityInfo;
    fn collect_network(&mut self) -> NetworkSnapshot;
}

// ── Unit Normalization Helpers ─────────────────────────────────────────────────

pub fn khz_to_ghz(khz: f64) -> f32 {
    (khz / 1_000_000.0) as f32
}

pub fn mhz_to_ghz(mhz: f64) -> f32 {
    (mhz / 1_000.0) as f32
}

pub fn hz_to_ghz(hz: f64) -> f32 {
    (hz / 1_000_000_000.0) as f32
}

pub fn millicelsius_to_celsius(mc: f64) -> f32 {
    (mc / 1_000.0) as f32
}

pub fn current_cpu_architecture() -> CpuArchitecture {
    CpuArchitecture::from_raw(std::env::consts::ARCH)
}
