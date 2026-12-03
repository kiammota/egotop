//! Render Core v2 — Low-level, deterministic CPU graphics and simulation engine.
//!
//! All scalar transcendental math routes through `libm` so identical seeds,
//! times, and dimensions yield bit-identical outputs across Linux and macOS.

pub mod budget;
pub mod cells;
pub mod color;
pub mod dump;
pub mod encoder;
pub mod field;
pub mod kernel;
pub mod math;
pub mod mesh;
pub mod noise;
pub mod points;
pub mod post;
pub mod scene3d;
pub mod surface;
pub mod volume;

pub const RENDER_API_VERSION: u32 = 2;

pub use budget::{
    BudgetExceeded, PhotosensitiveGuard, QualityLevel, RenderCaps, ResourceTracker,
    TrackedAllocation, WorkBudget,
};
pub use cells::{CellBlend, CellEntry, CellLayer, GlyphSet};
pub use color::{ColorRamp, Oklab, Oklch, Rgba};
pub use encoder::{
    ColorMode, DitherMode, EncodeMetrics, EncodeMode, Encoder, EncoderOptions, PixelEncoder,
};
pub use field::{Field, FieldAddress, FieldFilter, FieldReduceOp, FieldSnapshot};
pub use kernel::{CompiledKernel, KernelBuilder, KernelContext, KernelOutput, UniformVal, ValType};
pub use math::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
pub use mesh::{Mesh, Vertex};
pub use noise::Pcg32;
pub use points::{
    BoundsMode, PointCoordSpace, PointEmitSpec, PointShape, Points, PointsRenderOpts,
    PointsStepOpts,
};
pub use post::{ColorGradeOpts, EdgeSource, PostDitherMode, ToneMapMode};
pub use scene3d::{
    Camera3D, DrawCall3D, FogSpec, Light3D, LightKind, Material3D, ReflectionPlane, Scene3D,
};
pub use surface::{BlendMode, ClipRect, GradientFillKind, Surface, SurfaceChannelsSpec};
pub use volume::{RaymarchParams, RaymarchResult, VolumeMarchParams};
