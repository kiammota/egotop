//! Render Core v2 — Low-level, deterministic CPU graphics and simulation engine.
//!
//! All scalar transcendental math routes through `libm` so identical seeds,
//! times, and dimensions yield bit-identical outputs across Linux and macOS.

pub mod budget;
pub mod color;
pub mod math;
pub mod noise;

pub const RENDER_API_VERSION: u32 = 2;

pub use budget::{
    BudgetExceeded, PhotosensitiveGuard, QualityLevel, RenderCaps, ResourceTracker,
    TrackedAllocation, WorkBudget,
};
pub use color::{ColorRamp, Oklab, Oklch, Rgba};
pub use math::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
pub use noise::Pcg32;
