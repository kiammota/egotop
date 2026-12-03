//! Compiled SSA expression graph and deterministic parallel register VM (`Kernel`).
//!
//! Lua scripts construct typed symbolic DAG expressions once via `egotop.kernel.compile`,
//! which type-checks operands, enforces node (`MAX_KERNEL_NODES`) and loop (`MAX_LOOP_ITERS`)
//! bounds, folds constants, strips dead code, lowers to flat register instructions, and
//! executes in parallel across `Surface` pixel rows using `libm` + `rayon`.

use crate::render::budget::{RenderCaps, WorkBudget};
use crate::render::color::{Oklab, Rgba, linear_to_srgb, srgb_to_linear};
use crate::render::field::{Field, FieldSnapshot};
use crate::render::math::{
    Vec2, Vec3, Vec4, acos, asin, atan, atan2, ceil, clamp, cos, exp, floor, fract, log, mix, pow,
    sin, smoothstep, sqrt, step, tan,
};
use crate::render::noise::{
    curl_2d, curl_3d, fbm_3d, gradient_noise_3d, hash_01, hash_u32_3d, simplex_noise_2d,
    simplex_noise_3d, value_noise_3d,
};
use crate::render::surface::Surface;
use crate::render::volume::{RaymarchParams, VolumeMarchParams, raymarch_sdf, volume_march_3d};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValType {
    Scalar,
    Vec2,
    Vec3,
    Vec4,
    Mat3,
    Mat4,
}

impl ValType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scalar => "Scalar",
            Self::Vec2 => "Vec2",
            Self::Vec3 => "Vec3",
            Self::Vec4 => "Vec4",
            Self::Mat3 => "Mat3",
            Self::Mat4 => "Mat4",
        }
    }

    pub fn lanes(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 => 4,
            Self::Mat3 => 9,
            Self::Mat4 => 16,
        }
    }

    pub fn parse_uniform(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "float" | "scalar" | "number" | "int" => Ok(Self::Scalar),
            "vec2" => Ok(Self::Vec2),
            "vec3" => Ok(Self::Vec3),
            "vec4" => Ok(Self::Vec4),
            "mat3" => Ok(Self::Mat3),
            "mat4" => Ok(Self::Mat4),
            other => Err(format!(
                "Invalid uniform type '{other}' (expected float, int, vec2, vec3, vec4, mat3, or mat4)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UniformVal {
    Scalar(f32),
    Vec2(Vec2),
    Vec3(Vec3),
    Vec4(Vec4),
    Mat3([f32; 9]),
    Mat4([f32; 16]),
}

impl UniformVal {
    pub fn val_type(&self) -> ValType {
        match self {
            Self::Scalar(_) => ValType::Scalar,
            Self::Vec2(_) => ValType::Vec2,
            Self::Vec3(_) => ValType::Vec3,
            Self::Vec4(_) => ValType::Vec4,
            Self::Mat3(_) => ValType::Mat3,
            Self::Mat4(_) => ValType::Mat4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinInput {
    Uv,          // Vec2
    Xy,          // Vec2
    Pos,         // Vec3
    Size,        // Vec2
    Aspect,      // Scalar
    PixelAspect, // Vec2: ((u - 0.5)*aspect, v - 0.5)
    Cell,        // Vec2
    Normal,      // Vec3
    Depth,       // Scalar
    Emissive,    // Vec3
    Color,       // Vec4
    Vel,         // Vec3
    Life,        // Scalar
    Seed,        // Scalar
    Id,          // Scalar
}

impl BuiltinInput {
    pub fn val_type(self) -> ValType {
        match self {
            Self::Uv | Self::Xy | Self::Size | Self::PixelAspect | Self::Cell => ValType::Vec2,
            Self::Pos | Self::Normal | Self::Emissive | Self::Vel => ValType::Vec3,
            Self::Color => ValType::Vec4,
            Self::Aspect | Self::Depth | Self::Life | Self::Seed | Self::Id => ValType::Scalar,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Exp,
    Log,
    Sqrt,
    Abs,
    Floor,
    Ceil,
    Fract,
    Sign,
    Saturate,
    SrgbToLinear,
    LinearToSrgb,
    OklabToLinear,
    LinearToOklab,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Mod,
    Min,
    Max,
    Atan2,
    Step,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceSampleChannel {
    Rgba,
    Depth,
    Normal,
    Emissive,
    Id,
    Custom0,
}

#[derive(Debug, Clone)]
pub enum DagNodeKind {
    ConstScalar(f32),
    ConstVec2([f32; 2]),
    ConstVec3([f32; 3]),
    ConstVec4([f32; 4]),
    ConstMat3([f32; 9]),
    ConstMat4([f32; 16]),
    Builtin(BuiltinInput),
    Uniform {
        slot: usize,
        name: String,
    },
    MakeVec2(usize, usize),
    MakeVec3(usize, usize, usize),
    MakeVec4(usize, usize, usize, usize),
    Swizzle {
        src: usize,
        lanes: [u8; 4],
        len: u8,
    },
    Unary {
        op: UnaryOp,
        arg: usize,
    },
    Binary {
        op: BinaryOp,
        lhs: usize,
        rhs: usize,
    },
    TernaryMix(usize, usize, usize),
    Clamp(usize, usize, usize),
    Smoothstep(usize, usize, usize),
    Select(usize, usize, usize),
    Dot(usize, usize),
    Cross(usize, usize),
    Length(usize),
    Distance(usize, usize),
    Normalize(usize),
    Luma(usize),
    Reflect(usize, usize),
    Hash(usize),
    NoiseValue {
        pos: usize,
        seed: usize,
    },
    NoiseGradient {
        pos: usize,
        seed: usize,
    },
    NoiseSimplex {
        pos: usize,
        seed: usize,
    },
    NoiseFbm {
        pos: usize,
        octaves: usize,
        lacunarity: usize,
        gain: usize,
        seed: usize,
    },
    NoiseCurl2 {
        pos: usize,
        eps: usize,
        seed: usize,
    },
    NoiseCurl3 {
        pos: usize,
        eps: usize,
        seed: usize,
    },
    SampleSurface {
        channel: SurfaceSampleChannel,
        uv: usize,
    },
    OffsetSurface {
        channel: SurfaceSampleChannel,
        dx: usize,
        dy: usize,
    },
    SampleField {
        slot: usize,
        pos: usize,
    },
    OffsetField {
        slot: usize,
        offset: usize,
    },
    Raymarch {
        ro: usize,
        rd: usize,
        light_dir: usize,
        steps: u32,
        max_dist: f32,
        eps: f32,
        k_shadow: f32,
        compute_normal: bool,
        compute_shadow: bool,
        compute_ao: bool,
        sdf: Arc<CompiledKernel>,
    },
    RaymarchVec3 {
        src: usize,
        is_normal: bool,
    },
    VolumeMarch {
        ro: usize,
        rd: usize,
        light_dir: usize,
        field_slot: usize,
        steps: u32,
        light_steps: u32,
        max_dist: f32,
        absorption: f32,
        scatter: f32,
        phase_g: f32,
        density_scale: f32,
        light_color: [f32; 3],
        ambient_color: [f32; 3],
        bounds_min: [f32; 3],
        bounds_max: [f32; 3],
    },
    LoopPlaceholderAcc(usize),
    LoopPlaceholderIter(usize),
    Loop {
        loop_id: usize,
        count: usize,
        init: usize,
        result: usize,
        body_nodes: Vec<usize>,
    },
}

#[derive(Debug, Clone)]
pub struct DagNode {
    pub ty: ValType,
    pub kind: DagNodeKind,
}

#[derive(Debug, Clone)]
pub struct UniformDecl {
    pub name: String,
    pub ty: ValType,
}

/// Trace-time symbolic DAG builder enforcing type checks & node caps eagerly.
#[derive(Debug, Clone)]
pub struct KernelBuilder {
    pub nodes: Vec<DagNode>,
    pub uniforms: Vec<UniformDecl>,
    uniform_by_name: HashMap<String, usize>,
    pub field_names: Vec<String>,
    field_by_name: HashMap<String, usize>,
    pub max_nodes: usize,
    pub max_loop_iters: usize,
    active_loops: Vec<usize>,
    next_loop_id: usize,
    subkernel_depth: u8,
}

impl Default for KernelBuilder {
    fn default() -> Self {
        let caps = RenderCaps::default();
        Self {
            nodes: Vec::with_capacity(64),
            uniforms: Vec::new(),
            uniform_by_name: HashMap::new(),
            field_names: Vec::new(),
            field_by_name: HashMap::new(),
            max_nodes: caps.max_kernel_nodes,
            max_loop_iters: caps.max_loop_iters,
            active_loops: Vec::new(),
            next_loop_id: 0,
            subkernel_depth: 0,
        }
    }
}

impl KernelBuilder {
    fn push_node(&mut self, ty: ValType, kind: DagNodeKind) -> Result<usize, String> {
        if self.nodes.len() >= self.max_nodes {
            return Err(format!(
                "[SECURITY] Kernel exceeds max node limit ({})",
                self.max_nodes
            ));
        }
        let id = self.nodes.len();
        self.nodes.push(DagNode { ty, kind });
        Ok(id)
    }

    pub fn ty(&self, id: usize) -> ValType {
        self.nodes[id].ty
    }

    pub fn const_scalar(&mut self, v: f32) -> Result<usize, String> {
        if !v.is_finite() {
            return Err("Kernel constant must be finite (no NaN/Inf)".to_string());
        }
        self.push_node(ValType::Scalar, DagNodeKind::ConstScalar(v))
    }

    pub fn const_vec2(&mut self, v: Vec2) -> Result<usize, String> {
        self.push_node(ValType::Vec2, DagNodeKind::ConstVec2([v.x, v.y]))
    }

    pub fn const_vec3(&mut self, v: Vec3) -> Result<usize, String> {
        self.push_node(ValType::Vec3, DagNodeKind::ConstVec3([v.x, v.y, v.z]))
    }

    pub fn const_vec4(&mut self, v: Vec4) -> Result<usize, String> {
        self.push_node(ValType::Vec4, DagNodeKind::ConstVec4([v.x, v.y, v.z, v.w]))
    }

    pub fn const_mat3(&mut self, m: [f32; 9]) -> Result<usize, String> {
        self.push_node(ValType::Mat3, DagNodeKind::ConstMat3(m))
    }

    pub fn const_mat4(&mut self, m: [f32; 16]) -> Result<usize, String> {
        self.push_node(ValType::Mat4, DagNodeKind::ConstMat4(m))
    }

    pub fn builtin(&mut self, b: BuiltinInput) -> Result<usize, String> {
        self.push_node(b.val_type(), DagNodeKind::Builtin(b))
    }

    pub fn uniform(&mut self, name: &str, ty: ValType) -> Result<usize, String> {
        if let Some(&slot) = self.uniform_by_name.get(name) {
            if self.uniforms[slot].ty != ty {
                return Err(format!(
                    "uniform '{name}': expected {}, got {}",
                    self.uniforms[slot].ty.label(),
                    ty.label()
                ));
            }
            return self.push_node(
                ty,
                DagNodeKind::Uniform {
                    slot,
                    name: name.to_string(),
                },
            );
        }
        let slot = self.uniforms.len();
        self.uniforms.push(UniformDecl {
            name: name.to_string(),
            ty,
        });
        self.uniform_by_name.insert(name.to_string(), slot);
        self.push_node(
            ty,
            DagNodeKind::Uniform {
                slot,
                name: name.to_string(),
            },
        )
    }

    pub fn make_vec2(&mut self, x: usize, y: usize) -> Result<usize, String> {
        if self.ty(x) != ValType::Scalar || self.ty(y) != ValType::Scalar {
            return Err(format!(
                "vec2: expected (Scalar, Scalar), got ({}, {})",
                self.ty(x).label(),
                self.ty(y).label()
            ));
        }
        if let (DagNodeKind::ConstScalar(a), DagNodeKind::ConstScalar(b)) =
            (&self.nodes[x].kind, &self.nodes[y].kind)
        {
            return self.const_vec2(Vec2::new(*a, *b));
        }
        self.push_node(ValType::Vec2, DagNodeKind::MakeVec2(x, y))
    }

    pub fn make_vec3(&mut self, x: usize, y: usize, z: usize) -> Result<usize, String> {
        if self.ty(x) != ValType::Scalar
            || self.ty(y) != ValType::Scalar
            || self.ty(z) != ValType::Scalar
        {
            return Err(format!(
                "vec3: expected (Scalar, Scalar, Scalar), got ({}, {}, {})",
                self.ty(x).label(),
                self.ty(y).label(),
                self.ty(z).label()
            ));
        }
        if let (
            DagNodeKind::ConstScalar(a),
            DagNodeKind::ConstScalar(b),
            DagNodeKind::ConstScalar(c),
        ) = (
            &self.nodes[x].kind,
            &self.nodes[y].kind,
            &self.nodes[z].kind,
        ) {
            return self.const_vec3(Vec3::new(*a, *b, *c));
        }
        self.push_node(ValType::Vec3, DagNodeKind::MakeVec3(x, y, z))
    }

    pub fn make_vec4(&mut self, x: usize, y: usize, z: usize, w: usize) -> Result<usize, String> {
        if self.ty(x) != ValType::Scalar
            || self.ty(y) != ValType::Scalar
            || self.ty(z) != ValType::Scalar
            || self.ty(w) != ValType::Scalar
        {
            return Err(format!(
                "vec4: expected scalars, got ({}, {}, {}, {})",
                self.ty(x).label(),
                self.ty(y).label(),
                self.ty(z).label(),
                self.ty(w).label()
            ));
        }
        if let (
            DagNodeKind::ConstScalar(a),
            DagNodeKind::ConstScalar(b),
            DagNodeKind::ConstScalar(c),
            DagNodeKind::ConstScalar(d),
        ) = (
            &self.nodes[x].kind,
            &self.nodes[y].kind,
            &self.nodes[z].kind,
            &self.nodes[w].kind,
        ) {
            return self.const_vec4(Vec4::new(*a, *b, *c, *d));
        }
        self.push_node(ValType::Vec4, DagNodeKind::MakeVec4(x, y, z, w))
    }

    pub fn swizzle(&mut self, src: usize, spec: &str) -> Result<usize, String> {
        let sty = self.ty(src);
        let max_comp = match sty {
            ValType::Scalar => 1,
            ValType::Vec2 => 2,
            ValType::Vec3 => 3,
            ValType::Vec4 => 4,
            other => {
                return Err(format!(
                    "swizzle '.{spec}': expected Scalar..Vec4, got {}",
                    other.label()
                ));
            }
        };
        let len = spec.len();
        if !(1..=4).contains(&len) {
            return Err(format!("swizzle '.{spec}': invalid length {len}"));
        }
        let mut lanes = [0u8; 4];
        for (i, ch) in spec.bytes().enumerate() {
            let lane = match ch {
                b'x' | b'r' => 0,
                b'y' | b'g' => 1,
                b'z' | b'b' => 2,
                b'w' | b'a' => 3,
                _ => {
                    return Err(format!("swizzle '.{spec}': invalid component"));
                }
            };
            if lane >= max_comp {
                return Err(format!(
                    "swizzle '.{spec}': component out of range for {}",
                    sty.label()
                ));
            }
            lanes[i] = lane;
        }
        let out_ty = match len {
            1 => ValType::Scalar,
            2 => ValType::Vec2,
            3 => ValType::Vec3,
            _ => ValType::Vec4,
        };
        if len == 1
            && let Some(vals) = self.try_const_vec(src)
        {
            return self.const_scalar(vals[lanes[0] as usize]);
        }
        self.push_node(
            out_ty,
            DagNodeKind::Swizzle {
                src,
                lanes,
                len: len as u8,
            },
        )
    }

    fn try_const_vec(&self, id: usize) -> Option<[f32; 4]> {
        match self.nodes[id].kind {
            DagNodeKind::ConstScalar(x) => Some([x, 0.0, 0.0, 0.0]),
            DagNodeKind::ConstVec2([x, y]) => Some([x, y, 0.0, 0.0]),
            DagNodeKind::ConstVec3([x, y, z]) => Some([x, y, z, 0.0]),
            DagNodeKind::ConstVec4(v) => Some(v),
            _ => None,
        }
    }

    fn const_from_lanes(&mut self, ty: ValType, v: [f32; 4]) -> Result<usize, String> {
        match ty {
            ValType::Scalar => self.const_scalar(v[0]),
            ValType::Vec2 => self.const_vec2(Vec2::new(v[0], v[1])),
            ValType::Vec3 => self.const_vec3(Vec3::new(v[0], v[1], v[2])),
            ValType::Vec4 => self.const_vec4(Vec4::new(v[0], v[1], v[2], v[3])),
            _ => Err("Invalid vector constant fold".to_string()),
        }
    }

    pub fn unary(&mut self, op: UnaryOp, arg: usize, ctx: &str) -> Result<usize, String> {
        let ty = self.ty(arg);
        match op {
            UnaryOp::OklabToLinear | UnaryOp::LinearToOklab => {
                if ty != ValType::Vec3 {
                    return Err(format!("{ctx}: expected Vec3, got {}", ty.label()));
                }
            }
            UnaryOp::Not => {
                if ty != ValType::Scalar {
                    return Err(format!("{ctx}: expected Scalar, got {}", ty.label()));
                }
            }
            _ => {
                if matches!(ty, ValType::Mat3 | ValType::Mat4) {
                    return Err(format!("{ctx}: expected Scalar or Vec, got {}", ty.label()));
                }
            }
        }
        if let Some(c) = self.try_const_vec(arg) {
            let folded = apply_unary_vec(op, ty, c);
            return self.const_from_lanes(ty, folded);
        }
        self.push_node(ty, DagNodeKind::Unary { op, arg })
    }

    pub fn binary(
        &mut self,
        op: BinaryOp,
        lhs: usize,
        rhs: usize,
        ctx: &str,
    ) -> Result<usize, String> {
        let lt = self.ty(lhs);
        let rt = self.ty(rhs);

        if op == BinaryOp::Mul {
            let out_ty = match (lt, rt) {
                (ValType::Mat3, ValType::Vec3) => Some(ValType::Vec3),
                (ValType::Mat4, ValType::Vec4) => Some(ValType::Vec4),
                (ValType::Mat3, ValType::Mat3) => Some(ValType::Mat3),
                (ValType::Mat4, ValType::Mat4) => Some(ValType::Mat4),
                _ => None,
            };
            if let Some(ty) = out_ty {
                return self.push_node(ty, DagNodeKind::Binary { op, lhs, rhs });
            }
        }

        if matches!(
            op,
            BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::Eq
                | BinaryOp::And
                | BinaryOp::Or
        ) {
            if lt != ValType::Scalar || rt != ValType::Scalar {
                return Err(format!(
                    "{ctx}: expected (Scalar, Scalar), got ({}, {})",
                    lt.label(),
                    rt.label()
                ));
            }
            if let (Some(a), Some(b)) = (self.try_const_vec(lhs), self.try_const_vec(rhs)) {
                let res = apply_binary_vec(op, ValType::Scalar, a, ValType::Scalar, b);
                return self.const_scalar(res[0]);
            }
            return self.push_node(ValType::Scalar, DagNodeKind::Binary { op, lhs, rhs });
        }

        let out_ty = match (lt, rt) {
            (ValType::Scalar, ValType::Scalar) => ValType::Scalar,
            (a, b) if a == b && !matches!(a, ValType::Mat3 | ValType::Mat4) => a,
            (v, ValType::Scalar) | (ValType::Scalar, v)
                if !matches!(v, ValType::Mat3 | ValType::Mat4) =>
            {
                v
            }
            _ => {
                return Err(format!(
                    "{ctx}: incompatible operand types {} and {}",
                    lt.label(),
                    rt.label()
                ));
            }
        };

        // Simple algebraic identity / constant folding
        if let (Some(a), Some(b)) = (self.try_const_vec(lhs), self.try_const_vec(rhs)) {
            let res = apply_binary_vec(op, lt, a, rt, b);
            return self.const_from_lanes(out_ty, res);
        }
        if matches!(op, BinaryOp::Add | BinaryOp::Sub)
            && let Some(b) = self.try_const_vec(rhs)
            && b == [0.0, 0.0, 0.0, 0.0]
            && lt == out_ty
        {
            return Ok(lhs);
        }
        if op == BinaryOp::Mul {
            if let Some(b) = self.try_const_vec(rhs)
                && rt == ValType::Scalar
                && (b[0] - 1.0).abs() < 1e-7
                && lt == out_ty
            {
                return Ok(lhs);
            }
            if let Some(a) = self.try_const_vec(lhs)
                && lt == ValType::Scalar
                && (a[0] - 1.0).abs() < 1e-7
                && rt == out_ty
            {
                return Ok(rhs);
            }
        }

        self.push_node(out_ty, DagNodeKind::Binary { op, lhs, rhs })
    }

    pub fn mix(&mut self, a: usize, b: usize, t: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        let tb = self.ty(b);
        let tt = self.ty(t);
        if ta != tb || matches!(ta, ValType::Mat3 | ValType::Mat4) {
            return Err(format!(
                "mix: expected matching vector/scalar args, got ({}, {})",
                ta.label(),
                tb.label()
            ));
        }
        if tt != ValType::Scalar && tt != ta {
            return Err(format!(
                "mix: expected factor Scalar or {}, got {}",
                ta.label(),
                tt.label()
            ));
        }
        self.push_node(ta, DagNodeKind::TernaryMix(a, b, t))
    }

    pub fn clamp(&mut self, x: usize, lo: usize, hi: usize) -> Result<usize, String> {
        let tx = self.ty(x);
        if matches!(tx, ValType::Mat3 | ValType::Mat4) {
            return Err(format!("clamp: unsupported type {}", tx.label()));
        }
        for (idx, lbl) in [(lo, "lo"), (hi, "hi")] {
            let ti = self.ty(idx);
            if ti != ValType::Scalar && ti != tx {
                return Err(format!(
                    "clamp({lbl}): expected Scalar or {}, got {}",
                    tx.label(),
                    ti.label()
                ));
            }
        }
        self.push_node(tx, DagNodeKind::Clamp(x, lo, hi))
    }

    pub fn smoothstep(&mut self, e0: usize, e1: usize, x: usize) -> Result<usize, String> {
        let tx = self.ty(x);
        if matches!(tx, ValType::Mat3 | ValType::Mat4) {
            return Err(format!("smoothstep: unsupported type {}", tx.label()));
        }
        for (idx, lbl) in [(e0, "edge0"), (e1, "edge1")] {
            let ti = self.ty(idx);
            if ti != ValType::Scalar && ti != tx {
                return Err(format!(
                    "smoothstep({lbl}): expected Scalar or {}, got {}",
                    tx.label(),
                    ti.label()
                ));
            }
        }
        self.push_node(tx, DagNodeKind::Smoothstep(e0, e1, x))
    }

    pub fn select(&mut self, cond: usize, a: usize, b: usize) -> Result<usize, String> {
        if self.ty(cond) != ValType::Scalar {
            return Err(format!(
                "select: expected Scalar condition, got {}",
                self.ty(cond).label()
            ));
        }
        let ta = self.ty(a);
        let tb = self.ty(b);
        if ta != tb {
            return Err(format!(
                "select: branch types must match (got {} vs {})",
                ta.label(),
                tb.label()
            ));
        }
        self.push_node(ta, DagNodeKind::Select(cond, a, b))
    }

    pub fn dot(&mut self, a: usize, b: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        let tb = self.ty(b);
        if ta != tb || matches!(ta, ValType::Mat3 | ValType::Mat4) {
            return Err(format!(
                "dot: expected matching Scalar/Vec types, got ({}, {})",
                ta.label(),
                tb.label()
            ));
        }
        self.push_node(ValType::Scalar, DagNodeKind::Dot(a, b))
    }

    pub fn cross(&mut self, a: usize, b: usize) -> Result<usize, String> {
        if self.ty(a) != ValType::Vec3 || self.ty(b) != ValType::Vec3 {
            return Err(format!(
                "cross: expected (Vec3, Vec3), got ({}, {})",
                self.ty(a).label(),
                self.ty(b).label()
            ));
        }
        self.push_node(ValType::Vec3, DagNodeKind::Cross(a, b))
    }

    pub fn length(&mut self, a: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        if matches!(ta, ValType::Mat3 | ValType::Mat4) {
            return Err(format!("length: expected vector, got {}", ta.label()));
        }
        self.push_node(ValType::Scalar, DagNodeKind::Length(a))
    }

    pub fn distance(&mut self, a: usize, b: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        let tb = self.ty(b);
        if ta != tb || matches!(ta, ValType::Mat3 | ValType::Mat4) {
            return Err(format!(
                "distance: expected matching vectors, got ({}, {})",
                ta.label(),
                tb.label()
            ));
        }
        self.push_node(ValType::Scalar, DagNodeKind::Distance(a, b))
    }

    pub fn normalize(&mut self, a: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        if !matches!(ta, ValType::Vec2 | ValType::Vec3 | ValType::Vec4) {
            return Err(format!("normalize: expected Vec, got {}", ta.label()));
        }
        self.push_node(ta, DagNodeKind::Normalize(a))
    }

    pub fn luma(&mut self, a: usize) -> Result<usize, String> {
        let ta = self.ty(a);
        if !matches!(ta, ValType::Vec3 | ValType::Vec4) {
            return Err(format!("luma: expected Vec3 or Vec4, got {}", ta.label()));
        }
        self.push_node(ValType::Scalar, DagNodeKind::Luma(a))
    }

    pub fn reflect(&mut self, i: usize, n: usize) -> Result<usize, String> {
        let ti = self.ty(i);
        let tn = self.ty(n);
        if ti != tn || !matches!(ti, ValType::Vec2 | ValType::Vec3) {
            return Err(format!(
                "reflect: expected matching Vec2/Vec3, got ({}, {})",
                ti.label(),
                tn.label()
            ));
        }
        self.push_node(ti, DagNodeKind::Reflect(i, n))
    }

    pub fn hash(&mut self, p: usize) -> Result<usize, String> {
        let tp = self.ty(p);
        if !matches!(tp, ValType::Scalar | ValType::Vec2 | ValType::Vec3) {
            return Err(format!(
                "hash: expected Scalar/Vec2/Vec3, got {}",
                tp.label()
            ));
        }
        self.push_node(ValType::Scalar, DagNodeKind::Hash(p))
    }

    pub fn check_pos_seed(&self, pos: usize, seed: usize, fn_name: &str) -> Result<(), String> {
        let tp = self.ty(pos);
        if !matches!(tp, ValType::Scalar | ValType::Vec2 | ValType::Vec3) {
            return Err(format!(
                "{fn_name}: expected pos Scalar/Vec2/Vec3, got {}",
                tp.label()
            ));
        }
        if self.ty(seed) != ValType::Scalar {
            return Err(format!(
                "{fn_name}: expected Scalar seed, got {}",
                self.ty(seed).label()
            ));
        }
        Ok(())
    }

    pub fn noise_value(&mut self, pos: usize, seed: usize) -> Result<usize, String> {
        self.check_pos_seed(pos, seed, "value_noise")?;
        self.push_node(ValType::Scalar, DagNodeKind::NoiseValue { pos, seed })
    }

    pub fn noise_gradient(&mut self, pos: usize, seed: usize) -> Result<usize, String> {
        self.check_pos_seed(pos, seed, "gradient_noise")?;
        self.push_node(ValType::Scalar, DagNodeKind::NoiseGradient { pos, seed })
    }

    pub fn noise_simplex(&mut self, pos: usize, seed: usize) -> Result<usize, String> {
        self.check_pos_seed(pos, seed, "simplex")?;
        self.push_node(ValType::Scalar, DagNodeKind::NoiseSimplex { pos, seed })
    }

    pub fn noise_fbm(
        &mut self,
        pos: usize,
        octaves: usize,
        lacunarity: usize,
        gain: usize,
        seed: usize,
    ) -> Result<usize, String> {
        self.check_pos_seed(pos, seed, "fbm")?;
        for (id, name) in [
            (octaves, "octaves"),
            (lacunarity, "lacunarity"),
            (gain, "gain"),
        ] {
            if self.ty(id) != ValType::Scalar {
                return Err(format!(
                    "fbm({name}): expected Scalar, got {}",
                    self.ty(id).label()
                ));
            }
        }
        self.push_node(
            ValType::Scalar,
            DagNodeKind::NoiseFbm {
                pos,
                octaves,
                lacunarity,
                gain,
                seed,
            },
        )
    }

    pub fn noise_curl2(&mut self, pos: usize, eps: usize, seed: usize) -> Result<usize, String> {
        if self.ty(pos) != ValType::Vec2 {
            return Err(format!(
                "curl2: expected Vec2 pos, got {}",
                self.ty(pos).label()
            ));
        }
        if self.ty(eps) != ValType::Scalar || self.ty(seed) != ValType::Scalar {
            return Err("curl2: expected Scalar eps and seed".to_string());
        }
        self.push_node(ValType::Vec2, DagNodeKind::NoiseCurl2 { pos, eps, seed })
    }

    pub fn noise_curl3(&mut self, pos: usize, eps: usize, seed: usize) -> Result<usize, String> {
        if self.ty(pos) != ValType::Vec3 {
            return Err(format!(
                "curl3: expected Vec3 pos, got {}",
                self.ty(pos).label()
            ));
        }
        if self.ty(eps) != ValType::Scalar || self.ty(seed) != ValType::Scalar {
            return Err("curl3: expected Scalar eps and seed".to_string());
        }
        self.push_node(ValType::Vec3, DagNodeKind::NoiseCurl3 { pos, eps, seed })
    }

    pub fn sample_surface(
        &mut self,
        channel: SurfaceSampleChannel,
        uv: usize,
    ) -> Result<usize, String> {
        if self.ty(uv) != ValType::Vec2 {
            return Err(format!(
                "surface:sample: expected Vec2 uv, got {}",
                self.ty(uv).label()
            ));
        }
        let out_ty = match channel {
            SurfaceSampleChannel::Rgba => ValType::Vec4,
            SurfaceSampleChannel::Depth
            | SurfaceSampleChannel::Id
            | SurfaceSampleChannel::Custom0 => ValType::Scalar,
            SurfaceSampleChannel::Normal | SurfaceSampleChannel::Emissive => ValType::Vec3,
        };
        self.push_node(out_ty, DagNodeKind::SampleSurface { channel, uv })
    }

    pub fn offset_surface(
        &mut self,
        channel: SurfaceSampleChannel,
        dx: usize,
        dy: usize,
    ) -> Result<usize, String> {
        if self.ty(dx) != ValType::Scalar || self.ty(dy) != ValType::Scalar {
            return Err(format!(
                "surface:offset: expected (Scalar, Scalar), got ({}, {})",
                self.ty(dx).label(),
                self.ty(dy).label()
            ));
        }
        let out_ty = match channel {
            SurfaceSampleChannel::Rgba => ValType::Vec4,
            SurfaceSampleChannel::Depth
            | SurfaceSampleChannel::Id
            | SurfaceSampleChannel::Custom0 => ValType::Scalar,
            SurfaceSampleChannel::Normal | SurfaceSampleChannel::Emissive => ValType::Vec3,
        };
        self.push_node(out_ty, DagNodeKind::OffsetSurface { channel, dx, dy })
    }

    pub fn field_slot(&mut self, name: &str) -> usize {
        if let Some(&slot) = self.field_by_name.get(name) {
            slot
        } else {
            let slot = self.field_names.len();
            self.field_names.push(name.to_string());
            self.field_by_name.insert(name.to_string(), slot);
            slot
        }
    }

    pub fn sample_field(&mut self, name: &str, pos: usize) -> Result<usize, String> {
        let tp = self.ty(pos);
        if !matches!(tp, ValType::Vec2 | ValType::Vec3) {
            return Err(format!(
                "field('{name}'):sample: expected Vec2 or Vec3, got {}",
                tp.label()
            ));
        }
        let slot = self.field_slot(name);
        self.push_node(ValType::Vec4, DagNodeKind::SampleField { slot, pos })
    }

    pub fn offset_field(&mut self, name: &str, offset: usize) -> Result<usize, String> {
        let to = self.ty(offset);
        if !matches!(to, ValType::Vec2 | ValType::Vec3) {
            return Err(format!(
                "field('{name}'):offset: expected Vec2 or Vec3 offset, got {}",
                to.label()
            ));
        }
        let slot = self.field_slot(name);
        self.push_node(ValType::Vec4, DagNodeKind::OffsetField { slot, offset })
    }

    pub fn fork_for_subkernel(&self) -> Result<Self, String> {
        if self.subkernel_depth >= 1 {
            return Err(
                "[SECURITY] Nested K.raymarch inside SDF subkernel is not supported".to_string(),
            );
        }
        Ok(Self {
            nodes: Vec::with_capacity(64),
            uniforms: self.uniforms.clone(),
            uniform_by_name: self.uniform_by_name.clone(),
            field_names: self.field_names.clone(),
            field_by_name: self.field_by_name.clone(),
            max_nodes: self.max_nodes,
            max_loop_iters: self.max_loop_iters,
            active_loops: Vec::new(),
            next_loop_id: 0,
            subkernel_depth: self.subkernel_depth + 1,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn raymarch(
        &mut self,
        ro: usize,
        rd: usize,
        light_dir: usize,
        steps: u32,
        max_dist: f32,
        eps: f32,
        k_shadow: f32,
        compute_normal: bool,
        compute_shadow: bool,
        compute_ao: bool,
        sdf: Arc<CompiledKernel>,
    ) -> Result<usize, String> {
        if self.subkernel_depth >= 1 {
            return Err(
                "[SECURITY] Nested K.raymarch inside SDF subkernel is not supported".to_string(),
            );
        }
        if self.ty(ro) != ValType::Vec3 || self.ty(rd) != ValType::Vec3 {
            return Err(format!(
                "raymarch: expected (Vec3 ro, Vec3 rd), got ({}, {})",
                self.ty(ro).label(),
                self.ty(rd).label()
            ));
        }
        if self.ty(light_dir) != ValType::Vec3 {
            return Err(format!(
                "raymarch: expected Vec3 light_dir, got {}",
                self.ty(light_dir).label()
            ));
        }
        for u in &sdf.uniforms {
            if let Some(&slot) = self.uniform_by_name.get(&u.name) {
                if self.uniforms[slot].ty != u.ty {
                    return Err(format!(
                        "raymarch subkernel uniform '{}' type mismatch ({} vs {})",
                        u.name,
                        u.ty.label(),
                        self.uniforms[slot].ty.label()
                    ));
                }
            } else {
                let _ = self.uniform(&u.name, u.ty)?;
            }
        }
        for fname in &sdf.field_names {
            self.field_slot(fname);
        }
        self.push_node(
            ValType::Vec4,
            DagNodeKind::Raymarch {
                ro,
                rd,
                light_dir,
                steps: steps.clamp(1, 128),
                max_dist: max_dist.clamp(0.1, 256.0),
                eps: eps.clamp(1e-5, 0.05),
                k_shadow: k_shadow.clamp(1.0, 64.0),
                compute_normal,
                compute_shadow,
                compute_ao,
                sdf,
            },
        )
    }

    pub fn raymarch_vec3(&mut self, src: usize, is_normal: bool) -> Result<usize, String> {
        self.push_node(ValType::Vec3, DagNodeKind::RaymarchVec3 { src, is_normal })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn volume_march(
        &mut self,
        ro: usize,
        rd: usize,
        light_dir: usize,
        field_name: &str,
        params: VolumeMarchParams,
    ) -> Result<usize, String> {
        if self.ty(ro) != ValType::Vec3 || self.ty(rd) != ValType::Vec3 {
            return Err(format!(
                "volume_march: expected (Vec3 ro, Vec3 rd), got ({}, {})",
                self.ty(ro).label(),
                self.ty(rd).label()
            ));
        }
        if self.ty(light_dir) != ValType::Vec3 {
            return Err(format!(
                "volume_march: expected Vec3 light_dir, got {}",
                self.ty(light_dir).label()
            ));
        }
        let field_slot = self.field_slot(field_name);
        self.push_node(
            ValType::Vec4,
            DagNodeKind::VolumeMarch {
                ro,
                rd,
                light_dir,
                field_slot,
                steps: params.steps.clamp(1, 128),
                light_steps: params.light_steps.clamp(0, 16),
                max_dist: params.max_dist.clamp(0.1, 256.0),
                absorption: params.absorption.max(0.0),
                scatter: params.scatter.max(0.0),
                phase_g: params.phase_g.clamp(-0.95, 0.95),
                density_scale: params.density_scale.max(0.0),
                light_color: [
                    params.light_color.x,
                    params.light_color.y,
                    params.light_color.z,
                ],
                ambient_color: [
                    params.ambient_color.x,
                    params.ambient_color.y,
                    params.ambient_color.z,
                ],
                bounds_min: [
                    params.bounds_min.x,
                    params.bounds_min.y,
                    params.bounds_min.z,
                ],
                bounds_max: [
                    params.bounds_max.x,
                    params.bounds_max.y,
                    params.bounds_max.z,
                ],
            },
        )
    }

    /// Starts a bounded `repeat(count, init, fn)` loop tracing scope.
    /// Returns `(loop_id, acc_node_id, iter_node_id, body_start_node_idx)`.
    pub fn begin_repeat(
        &mut self,
        count: i64,
        init: usize,
    ) -> Result<(usize, usize, usize, usize), String> {
        if count < 0 || (count as usize) > self.max_loop_iters {
            return Err(format!(
                "[SECURITY] repeat count {count} out of range (expected 0..={})",
                self.max_loop_iters
            ));
        }
        if self.active_loops.len() >= 4 {
            return Err("[SECURITY] Loop nesting depth exceeds maximum (4)".to_string());
        }
        let loop_id = self.next_loop_id;
        self.next_loop_id += 1;
        let ty = self.ty(init);
        let acc = self.push_node(ty, DagNodeKind::LoopPlaceholderAcc(loop_id))?;
        let iter = self.push_node(ValType::Scalar, DagNodeKind::LoopPlaceholderIter(loop_id))?;
        let start_idx = self.nodes.len();
        self.active_loops.push(loop_id);
        Ok((loop_id, acc, iter, start_idx))
    }

    pub fn end_repeat(
        &mut self,
        loop_id: usize,
        count: usize,
        init: usize,
        result: usize,
        body_start_idx: usize,
    ) -> Result<usize, String> {
        self.active_loops.pop();
        let init_ty = self.ty(init);
        let res_ty = self.ty(result);
        if init_ty != res_ty {
            return Err(format!(
                "repeat: step return type {} does not match init type {}",
                res_ty.label(),
                init_ty.label()
            ));
        }
        let body_nodes: Vec<usize> = (body_start_idx..self.nodes.len()).collect();
        self.push_node(
            init_ty,
            DagNodeKind::Loop {
                loop_id,
                count,
                init,
                result,
                body_nodes,
            },
        )
    }

    pub fn compile(
        &self,
        out_color: usize,
        out_depth: Option<usize>,
        out_normal: Option<usize>,
        out_emissive: Option<usize>,
        out_id: Option<usize>,
        out_custom0: Option<usize>,
    ) -> Result<CompiledKernel, String> {
        let ct = self.ty(out_color);
        if !matches!(
            ct,
            ValType::Scalar | ValType::Vec2 | ValType::Vec3 | ValType::Vec4
        ) {
            return Err(format!(
                "kernel return: expected Scalar..Vec4, got {}",
                ct.label()
            ));
        }
        if let Some(d) = out_depth
            && self.ty(d) != ValType::Scalar
        {
            return Err(format!(
                "kernel depth output: expected Scalar, got {}",
                self.ty(d).label()
            ));
        }
        if let Some(n) = out_normal
            && self.ty(n) != ValType::Vec3
        {
            return Err(format!(
                "kernel normal output: expected Vec3, got {}",
                self.ty(n).label()
            ));
        }
        if let Some(e) = out_emissive
            && self.ty(e) != ValType::Vec3
        {
            return Err(format!(
                "kernel emissive output: expected Vec3, got {}",
                self.ty(e).label()
            ));
        }

        // Dead code elimination: mark only DAG nodes reachable from kernel outputs
        let mut live = HashSet::new();
        let mut stack = vec![out_color];
        for opt in [out_depth, out_normal, out_emissive, out_id, out_custom0]
            .into_iter()
            .flatten()
        {
            stack.push(opt);
        }
        let mut inside_loop_body: HashSet<usize> = HashSet::new();
        while let Some(id) = stack.pop() {
            if !live.insert(id) {
                continue;
            }
            push_children(&self.nodes[id].kind, &mut stack);
            if let DagNodeKind::Loop { body_nodes, .. } = &self.nodes[id].kind {
                for &bn in body_nodes {
                    inside_loop_body.insert(bn);
                }
            }
        }
        if live.len() > self.max_nodes {
            return Err(format!(
                "[SECURITY] Kernel live node count {} exceeds max ({})",
                live.len(),
                self.max_nodes
            ));
        }

        // Topological register assignment & instruction lowering
        let mut reg4_map: HashMap<usize, u16> = HashMap::new();
        let mut mat_map: HashMap<usize, u16> = HashMap::new();
        let mut loop_acc_regs: HashMap<usize, u16> = HashMap::new();
        let mut loop_iter_regs: HashMap<usize, u16> = HashMap::new();
        let mut next_r4 = 0u16;
        let mut next_mat = 0u16;

        let mut alloc_node_reg = |id: usize, ty: ValType| -> u16 {
            match ty {
                ValType::Mat3 | ValType::Mat4 => {
                    let r = next_mat;
                    next_mat += 1;
                    mat_map.insert(id, r);
                    r
                }
                _ => {
                    let r = next_r4;
                    next_r4 += 1;
                    reg4_map.insert(id, r);
                    r
                }
            }
        };

        // Pre-assign registers to loop placeholders cleanly
        for (id, node) in self.nodes.iter().enumerate() {
            match node.kind {
                DagNodeKind::LoopPlaceholderAcc(lid) if live.contains(&id) => {
                    let r = alloc_node_reg(id, node.ty);
                    loop_acc_regs.insert(lid, r);
                }
                DagNodeKind::LoopPlaceholderIter(lid) if live.contains(&id) => {
                    let r = alloc_node_reg(id, ValType::Scalar);
                    loop_iter_regs.insert(lid, r);
                }
                _ => {}
            }
        }

        let mut prelude = Vec::with_capacity(live.len() / 3);
        let mut code = Vec::with_capacity(live.len());
        let mut subkernels: Vec<Arc<CompiledKernel>> = Vec::new();
        let mut needs_surface_snapshot = false;
        let mut op_cost_est = 1u64;
        let mut emitted: HashSet<usize> = HashSet::new();

        #[allow(clippy::too_many_arguments)]
        fn emit_dag_item(
            nodes: &[DagNode],
            id: usize,
            live: &HashSet<usize>,
            emitted: &mut HashSet<usize>,
            prelude: &mut Vec<Instr>,
            code: &mut Vec<Instr>,
            subkernels: &mut Vec<Arc<CompiledKernel>>,
            reg4_map: &mut HashMap<usize, u16>,
            mat_map: &mut HashMap<usize, u16>,
            loop_acc_regs: &mut HashMap<usize, u16>,
            loop_iter_regs: &mut HashMap<usize, u16>,
            next_r4: &mut u16,
            next_mat: &mut u16,
            needs_snap: &mut bool,
            cost: &mut u64,
        ) {
            if !live.contains(&id) || !emitted.insert(id) {
                return;
            }
            let node = &nodes[id];
            match &node.kind {
                DagNodeKind::LoopPlaceholderAcc(_) | DagNodeKind::LoopPlaceholderIter(_) => {}
                DagNodeKind::Raymarch {
                    ro,
                    rd,
                    light_dir,
                    steps,
                    max_dist,
                    eps,
                    k_shadow,
                    compute_normal,
                    compute_shadow,
                    compute_ao,
                    sdf,
                } => {
                    let base = *next_r4;
                    *next_r4 += 3;
                    reg4_map.insert(id, base);
                    let sub_idx = subkernels.len() as u16;
                    subkernels.push(Arc::clone(sdf));
                    *cost = cost.saturating_add(u64::from(*steps).saturating_mul(8));
                    code.push(Instr::Raymarch {
                        dst: base,
                        sub_idx,
                        ro: reg4_map[ro],
                        rd: reg4_map[rd],
                        light_dir: reg4_map[light_dir],
                        steps: *steps,
                        max_dist: *max_dist,
                        eps: *eps,
                        k_shadow: *k_shadow,
                        compute_normal: *compute_normal,
                        compute_shadow: *compute_shadow,
                        compute_ao: *compute_ao,
                    });
                }
                DagNodeKind::Loop {
                    loop_id,
                    count,
                    init,
                    result,
                    body_nodes,
                } => {
                    let acc_r = loop_acc_regs.get(loop_id).copied().unwrap_or_else(|| {
                        let r = *next_r4;
                        *next_r4 += 1;
                        r
                    });
                    let iter_r = loop_iter_regs.get(loop_id).copied().unwrap_or_else(|| {
                        let r = *next_r4;
                        *next_r4 += 1;
                        r
                    });
                    let init_r = reg4_map[init];
                    code.push(Instr::Copy4 {
                        dst: acc_r,
                        src: init_r,
                    });
                    let loop_start_pc = code.len();
                    code.push(Instr::LoopBegin {
                        count: *count as u16,
                        iter_reg: iter_r,
                        jump_end: 0,
                    });
                    let mut body_cost = 1u64;
                    for &bn in body_nodes {
                        emit_dag_item(
                            nodes,
                            bn,
                            live,
                            emitted,
                            prelude,
                            code,
                            subkernels,
                            reg4_map,
                            mat_map,
                            loop_acc_regs,
                            loop_iter_regs,
                            next_r4,
                            next_mat,
                            needs_snap,
                            &mut body_cost,
                        );
                    }
                    let res_r = reg4_map[result];
                    code.push(Instr::Copy4 {
                        dst: acc_r,
                        src: res_r,
                    });
                    let loop_end_pc = code.len();
                    code.push(Instr::LoopEnd {
                        count: *count as u16,
                        iter_reg: iter_r,
                        jump_back: loop_start_pc + 1,
                    });
                    if let Instr::LoopBegin { jump_end, .. } = &mut code[loop_start_pc] {
                        *jump_end = loop_end_pc + 1;
                    }
                    let out_r = *next_r4;
                    *next_r4 += 1;
                    reg4_map.insert(id, out_r);
                    code.push(Instr::Copy4 {
                        dst: out_r,
                        src: acc_r,
                    });
                    *cost = cost.saturating_add(body_cost.saturating_mul((*count as u64).max(1)));
                }
                _ => {
                    let r = match node.ty {
                        ValType::Mat3 | ValType::Mat4 => {
                            let m = *next_mat;
                            *next_mat += 1;
                            mat_map.insert(id, m);
                            m
                        }
                        _ => {
                            let r = *next_r4;
                            *next_r4 += 1;
                            reg4_map.insert(id, r);
                            r
                        }
                    };
                    if let Some(inst) =
                        lower_node_with_dag(nodes, id, r, reg4_map, mat_map, needs_snap, cost)
                    {
                        match &inst {
                            Instr::LoadConst4 { .. }
                            | Instr::LoadConstMat { .. }
                            | Instr::LoadUniform4 { .. }
                            | Instr::LoadUniformMat { .. } => prelude.push(inst),
                            _ => code.push(inst),
                        }
                    }
                }
            }
        }

        for id in 0..self.nodes.len() {
            if !live.contains(&id) || emitted.contains(&id) || inside_loop_body.contains(&id) {
                continue;
            }
            emit_dag_item(
                &self.nodes,
                id,
                &live,
                &mut emitted,
                &mut prelude,
                &mut code,
                &mut subkernels,
                &mut reg4_map,
                &mut mat_map,
                &mut loop_acc_regs,
                &mut loop_iter_regs,
                &mut next_r4,
                &mut next_mat,
                &mut needs_surface_snapshot,
                &mut op_cost_est,
            );
        }

        let color_reg = reg4_map[&out_color];
        let depth_reg = out_depth.map(|d| reg4_map[&d]);
        let normal_reg = out_normal.map(|n| reg4_map[&n]);
        let emissive_reg = out_emissive.map(|e| reg4_map[&e]);
        let id_reg = out_id.map(|i| reg4_map[&i]);
        let custom0_reg = out_custom0.map(|c| reg4_map[&c]);

        Ok(CompiledKernel {
            uniforms: self.uniforms.clone(),
            field_names: self.field_names.clone(),
            prelude,
            code,
            subkernels,
            num_regs4: next_r4 as usize,
            num_mats: next_mat as usize,
            color_reg,
            out_ty: ct,
            depth_reg,
            normal_reg,
            emissive_reg,
            id_reg,
            custom0_reg,
            needs_surface_snapshot,
            op_cost_est,
        })
    }
}

fn push_children(kind: &DagNodeKind, out: &mut Vec<usize>) {
    match kind {
        DagNodeKind::ConstScalar(_)
        | DagNodeKind::ConstVec2(_)
        | DagNodeKind::ConstVec3(_)
        | DagNodeKind::ConstVec4(_)
        | DagNodeKind::ConstMat3(_)
        | DagNodeKind::ConstMat4(_)
        | DagNodeKind::Builtin(_)
        | DagNodeKind::Uniform { .. }
        | DagNodeKind::LoopPlaceholderAcc(_)
        | DagNodeKind::LoopPlaceholderIter(_) => {}
        DagNodeKind::MakeVec2(a, b) => out.extend([*a, *b]),
        DagNodeKind::MakeVec3(a, b, c) => out.extend([*a, *b, *c]),
        DagNodeKind::MakeVec4(a, b, c, d) => out.extend([*a, *b, *c, *d]),
        DagNodeKind::Swizzle { src, .. }
        | DagNodeKind::Unary { arg: src, .. }
        | DagNodeKind::Length(src)
        | DagNodeKind::Normalize(src)
        | DagNodeKind::Luma(src)
        | DagNodeKind::Hash(src)
        | DagNodeKind::SampleSurface { uv: src, .. }
        | DagNodeKind::SampleField { pos: src, .. }
        | DagNodeKind::OffsetField { offset: src, .. } => out.push(*src),
        DagNodeKind::Binary { lhs, rhs, .. }
        | DagNodeKind::Dot(lhs, rhs)
        | DagNodeKind::Cross(lhs, rhs)
        | DagNodeKind::Distance(lhs, rhs)
        | DagNodeKind::Reflect(lhs, rhs)
        | DagNodeKind::NoiseValue {
            pos: lhs,
            seed: rhs,
        }
        | DagNodeKind::NoiseGradient {
            pos: lhs,
            seed: rhs,
        }
        | DagNodeKind::NoiseSimplex {
            pos: lhs,
            seed: rhs,
        }
        | DagNodeKind::OffsetSurface {
            dx: lhs, dy: rhs, ..
        } => out.extend([*lhs, *rhs]),
        DagNodeKind::TernaryMix(a, b, c)
        | DagNodeKind::Clamp(a, b, c)
        | DagNodeKind::Smoothstep(a, b, c)
        | DagNodeKind::Select(a, b, c)
        | DagNodeKind::NoiseCurl2 {
            pos: a,
            eps: b,
            seed: c,
        }
        | DagNodeKind::NoiseCurl3 {
            pos: a,
            eps: b,
            seed: c,
        } => out.extend([*a, *b, *c]),
        DagNodeKind::NoiseFbm {
            pos,
            octaves,
            lacunarity,
            gain,
            seed,
        } => out.extend([*pos, *octaves, *lacunarity, *gain, *seed]),
        DagNodeKind::Loop { init, result, .. } => out.extend([*init, *result]),
        DagNodeKind::Raymarch {
            ro, rd, light_dir, ..
        }
        | DagNodeKind::VolumeMarch {
            ro, rd, light_dir, ..
        } => out.extend([*ro, *rd, *light_dir]),
        DagNodeKind::RaymarchVec3 { src, .. } => out.push(*src),
    }
}

#[derive(Debug, Clone)]
enum Instr {
    LoadConst4 {
        dst: u16,
        val: [f32; 4],
    },
    LoadConstMat {
        dst: u16,
        val: [f32; 16],
    },
    LoadBuiltin {
        dst: u16,
        b: BuiltinInput,
    },
    LoadUniform4 {
        dst: u16,
        slot: u16,
    },
    LoadUniformMat {
        dst: u16,
        slot: u16,
    },
    Copy4 {
        dst: u16,
        src: u16,
    },
    MakeVec {
        dst: u16,
        regs: [u16; 4],
        len: u8,
    },
    Swizzle {
        dst: u16,
        src: u16,
        lanes: [u8; 4],
        len: u8,
    },
    Unary {
        dst: u16,
        op: UnaryOp,
        arg: u16,
        ty: ValType,
    },
    Binary {
        dst: u16,
        op: BinaryOp,
        lhs: u16,
        l_ty: ValType,
        rhs: u16,
        r_ty: ValType,
    },
    MatMulVec3 {
        dst: u16,
        mat: u16,
        vec: u16,
    },
    MatMulVec4 {
        dst: u16,
        mat: u16,
        vec: u16,
    },
    MatMulMat {
        dst: u16,
        a: u16,
        b: u16,
        is_mat4: bool,
    },
    Mix {
        dst: u16,
        a: u16,
        b: u16,
        t: u16,
        t_is_scalar: bool,
        ty: ValType,
    },
    Clamp {
        dst: u16,
        x: u16,
        lo: u16,
        hi: u16,
        lo_s: bool,
        hi_s: bool,
        ty: ValType,
    },
    Smoothstep {
        dst: u16,
        e0: u16,
        e1: u16,
        x: u16,
        e0_s: bool,
        e1_s: bool,
        ty: ValType,
    },
    Select {
        dst: u16,
        cond: u16,
        a: u16,
        b: u16,
    },
    Dot {
        dst: u16,
        a: u16,
        b: u16,
        ty: ValType,
    },
    Cross {
        dst: u16,
        a: u16,
        b: u16,
    },
    Length {
        dst: u16,
        a: u16,
        ty: ValType,
    },
    Distance {
        dst: u16,
        a: u16,
        b: u16,
        ty: ValType,
    },
    Normalize {
        dst: u16,
        a: u16,
        ty: ValType,
    },
    Luma {
        dst: u16,
        a: u16,
    },
    Reflect {
        dst: u16,
        i: u16,
        n: u16,
        ty: ValType,
    },
    Hash {
        dst: u16,
        pos: u16,
        ty: ValType,
    },
    NoiseValue {
        dst: u16,
        pos: u16,
        ty: ValType,
        seed: u16,
    },
    NoiseGradient {
        dst: u16,
        pos: u16,
        ty: ValType,
        seed: u16,
    },
    NoiseSimplex {
        dst: u16,
        pos: u16,
        ty: ValType,
        seed: u16,
    },
    NoiseFbm {
        dst: u16,
        pos: u16,
        oct: u16,
        lac: u16,
        gain: u16,
        seed: u16,
    },
    NoiseCurl2 {
        dst: u16,
        pos: u16,
        eps: u16,
        seed: u16,
    },
    NoiseCurl3 {
        dst: u16,
        pos: u16,
        eps: u16,
        seed: u16,
    },
    SampleSurface {
        dst: u16,
        channel: SurfaceSampleChannel,
        uv: u16,
    },
    OffsetSurface {
        dst: u16,
        channel: SurfaceSampleChannel,
        dx: u16,
        dy: u16,
    },
    SampleField {
        dst: u16,
        slot: u16,
        pos: u16,
        is_vec3: bool,
    },
    OffsetField {
        dst: u16,
        slot: u16,
        offset: u16,
        is_vec3: bool,
    },
    Raymarch {
        dst: u16,
        sub_idx: u16,
        ro: u16,
        rd: u16,
        light_dir: u16,
        steps: u32,
        max_dist: f32,
        eps: f32,
        k_shadow: f32,
        compute_normal: bool,
        compute_shadow: bool,
        compute_ao: bool,
    },
    VolumeMarch {
        dst: u16,
        ro: u16,
        rd: u16,
        light_dir: u16,
        field_slot: u16,
        steps: u32,
        light_steps: u32,
        max_dist: f32,
        absorption: f32,
        scatter: f32,
        phase_g: f32,
        density_scale: f32,
        light_color: [f32; 3],
        ambient_color: [f32; 3],
        bounds_min: [f32; 3],
        bounds_max: [f32; 3],
    },
    LoopBegin {
        count: u16,
        iter_reg: u16,
        jump_end: usize,
    },
    LoopEnd {
        count: u16,
        iter_reg: u16,
        jump_back: usize,
    },
}

/// Compiled executable register-VM bytecode paired with declared uniform slots.
#[derive(Debug, Clone)]
pub struct CompiledKernel {
    pub uniforms: Vec<UniformDecl>,
    pub field_names: Vec<String>,
    prelude: Vec<Instr>,
    code: Vec<Instr>,
    subkernels: Vec<Arc<CompiledKernel>>,
    num_regs4: usize,
    num_mats: usize,
    color_reg: u16,
    out_ty: ValType,
    depth_reg: Option<u16>,
    normal_reg: Option<u16>,
    emissive_reg: Option<u16>,
    id_reg: Option<u16>,
    custom0_reg: Option<u16>,
    pub needs_surface_snapshot: bool,
    pub op_cost_est: u64,
}

impl CompiledKernel {
    pub fn instruction_count(&self) -> usize {
        self.prelude.len() + self.code.len()
    }

    pub fn prepare(&self, uniforms: &[UniformVal], scratch: &mut KernelVmScratch) {
        let regs = &mut scratch.regs4;
        let mats = &mut scratch.mats;
        for inst in &self.prelude {
            match inst {
                Instr::LoadConst4 { dst, val } => regs[*dst as usize] = *val,
                Instr::LoadConstMat { dst, val } => mats[*dst as usize] = *val,
                Instr::LoadUniform4 { dst, slot } => {
                    regs[*dst as usize] = match uniforms[*slot as usize] {
                        UniformVal::Scalar(s) => [s, 0.0, 0.0, 0.0],
                        UniformVal::Vec2(v) => [v.x, v.y, 0.0, 0.0],
                        UniformVal::Vec3(v) => [v.x, v.y, v.z, 0.0],
                        UniformVal::Vec4(v) => [v.x, v.y, v.z, v.w],
                        _ => [0.0; 4],
                    };
                }
                Instr::LoadUniformMat { dst, slot } => {
                    mats[*dst as usize] = match uniforms[*slot as usize] {
                        UniformVal::Mat3(m) => {
                            let mut a = [0.0f32; 16];
                            a[..9].copy_from_slice(&m);
                            a
                        }
                        UniformVal::Mat4(m) => m,
                        _ => [0.0; 16],
                    };
                }
                _ => {}
            }
        }
        for (sk, sub_scratch) in self.subkernels.iter().zip(scratch.sub_scratches.iter_mut()) {
            sk.prepare(uniforms, sub_scratch);
        }
    }

    pub fn bind_uniforms(
        &self,
        values: &HashMap<String, UniformVal>,
    ) -> Result<Vec<UniformVal>, String> {
        let mut bound = Vec::with_capacity(self.uniforms.len());
        for decl in &self.uniforms {
            let v = values.get(&decl.name).ok_or_else(|| {
                format!(
                    "Missing required uniform '{}' ({})",
                    decl.name,
                    decl.ty.label()
                )
            })?;
            if v.val_type() != decl.ty {
                return Err(format!(
                    "uniform '{}': expected {}, got {}",
                    decl.name,
                    decl.ty.label(),
                    v.val_type().label()
                ));
            }
            bound.push(*v);
        }
        Ok(bound)
    }

    pub fn bind_fields(
        &self,
        map: &HashMap<String, FieldSnapshot>,
    ) -> Result<Vec<FieldSnapshot>, String> {
        let mut out = Vec::with_capacity(self.field_names.len());
        for name in &self.field_names {
            let snap = map
                .get(name)
                .ok_or_else(|| format!("Missing required field input '{name}' for kernel"))?;
            out.push(snap.clone());
        }
        Ok(out)
    }
}

/// Immutable per-pixel input context evaluated by `CompiledKernel::eval_point`.
#[derive(Debug, Clone, Copy)]
pub struct KernelContext<'a> {
    pub uv: [f32; 2],
    pub xy: [f32; 2],
    pub pos: [f32; 3],
    pub size: [f32; 2],
    pub aspect: f32,
    pub cell: [f32; 2],
    pub normal: [f32; 3],
    pub depth: f32,
    pub emissive: [f32; 3],
    pub color: [f32; 4],
    pub vel: [f32; 3],
    pub life: f32,
    pub seed: f32,
    pub id: f32,
    pub uniforms: &'a [UniformVal],
    pub src_surface: Option<&'a SurfaceSnapshot>,
    pub fields: &'a [FieldSnapshot],
}

/// Lightweight immutable surface snapshot for safe parallel `p.surface:sample(uv)` / `:offset(dx, dy)`.
#[derive(Debug, Clone)]
pub struct SurfaceSnapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<Rgba>,
    pub depth: Option<Vec<f32>>,
    pub normal: Option<Vec<[f32; 3]>>,
    pub emissive: Option<Vec<[f32; 3]>>,
    pub id: Option<Vec<u32>>,
    pub custom0: Option<Vec<f32>>,
}

impl SurfaceSnapshot {
    pub fn from_surface(s: &Surface) -> Self {
        Self {
            width: s.width,
            height: s.height,
            rgba: s.rgba.clone(),
            depth: s.depth.clone(),
            normal: s.normal.clone(),
            emissive: s.emissive.clone(),
            id: s.id.clone(),
            custom0: s.custom.first().cloned(),
        }
    }

    pub fn sample_channel(
        &self,
        ch: SurfaceSampleChannel,
        uv: [f32; 2],
        px_fallback: [f32; 2],
    ) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0; 4];
        }
        let u = uv[0].clamp(0.0, 1.0);
        let v = uv[1].clamp(0.0, 1.0);
        match ch {
            SurfaceSampleChannel::Rgba => {
                let fx = u * (self.width as f32) - 0.5;
                let fy = v * (self.height as f32) - 0.5;
                let x0 = floor(fx) as i32;
                let y0 = floor(fy) as i32;
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let mw = (self.width - 1) as i32;
                let mh = (self.height - 1) as i32;
                let s = self.width as usize;
                let p00 = self.rgba[(y0.clamp(0, mh) as usize) * s + x0.clamp(0, mw) as usize];
                let p10 =
                    self.rgba[(y0.clamp(0, mh) as usize) * s + (x0 + 1).clamp(0, mw) as usize];
                let p01 =
                    self.rgba[((y0 + 1).clamp(0, mh) as usize) * s + x0.clamp(0, mw) as usize];
                let p11 = self.rgba
                    [((y0 + 1).clamp(0, mh) as usize) * s + (x0 + 1).clamp(0, mw) as usize];
                let c = p00
                    .lerp_linear(p10, tx)
                    .lerp_linear(p01.lerp_linear(p11, tx), ty);
                [c.r, c.g, c.b, c.a]
            }
            SurfaceSampleChannel::Depth => {
                let idx = self.nearest_idx(u, v, px_fallback);
                let d = self
                    .depth
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .unwrap_or(1.0);
                [d, 0.0, 0.0, 0.0]
            }
            SurfaceSampleChannel::Normal => {
                let idx = self.nearest_idx(u, v, px_fallback);
                let n = self
                    .normal
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .unwrap_or([0.0, 0.0, 1.0]);
                [n[0], n[1], n[2], 0.0]
            }
            SurfaceSampleChannel::Emissive => {
                let idx = self.nearest_idx(u, v, px_fallback);
                let e = self
                    .emissive
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .unwrap_or([0.0; 3]);
                [e[0], e[1], e[2], 0.0]
            }
            SurfaceSampleChannel::Id => {
                let idx = self.nearest_idx(u, v, px_fallback);
                let i = self
                    .id
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .unwrap_or(0);
                [i as f32, 0.0, 0.0, 0.0]
            }
            SurfaceSampleChannel::Custom0 => {
                let idx = self.nearest_idx(u, v, px_fallback);
                let val = self
                    .custom0
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .unwrap_or(0.0);
                [val, 0.0, 0.0, 0.0]
            }
        }
    }

    #[inline]
    fn nearest_idx(&self, u: f32, v: f32, _px_fallback: [f32; 2]) -> usize {
        let px = ((u * (self.width as f32)) as i32).clamp(0, self.width as i32 - 1) as usize;
        let py = ((v * (self.height as f32)) as i32).clamp(0, self.height as i32 - 1) as usize;
        py * (self.width as usize) + px
    }
}

pub struct KernelVmScratch {
    regs4: Vec<[f32; 4]>,
    mats: Vec<[f32; 16]>,
    loop_left: Vec<u16>,
    sub_scratches: Vec<KernelVmScratch>,
}

impl KernelVmScratch {
    pub fn for_kernel(k: &CompiledKernel) -> Self {
        Self {
            regs4: vec![[0.0; 4]; k.num_regs4.max(1)],
            mats: vec![[0.0; 16]; k.num_mats],
            loop_left: vec![0; 16],
            sub_scratches: k.subkernels.iter().map(|sk| Self::for_kernel(sk)).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KernelOutput {
    pub color: Rgba,
    pub raw: [f32; 4],
    pub depth: Option<f32>,
    pub normal: Option<[f32; 3]>,
    pub emissive: Option<[f32; 3]>,
    pub id: Option<u32>,
    pub custom0: Option<f32>,
}

impl CompiledKernel {
    #[inline(always)]
    pub fn eval(&self, ctx: &KernelContext<'_>, scratch: &mut KernelVmScratch) -> KernelOutput {
        self.prepare(ctx.uniforms, scratch);
        self.eval_dynamic(ctx, scratch)
    }

    #[inline(always)]
    pub fn eval_dynamic(
        &self,
        ctx: &KernelContext<'_>,
        scratch: &mut KernelVmScratch,
    ) -> KernelOutput {
        let KernelVmScratch {
            regs4: regs,
            mats,
            loop_left,
            sub_scratches,
        } = scratch;
        let mut pc = 0usize;
        let mut loop_depth = 0usize;

        while pc < self.code.len() {
            match &self.code[pc] {
                Instr::LoadConst4 { dst, val } => regs[*dst as usize] = *val,
                Instr::LoadConstMat { dst, val, .. } => mats[*dst as usize] = *val,
                Instr::LoadBuiltin { dst, b } => {
                    regs[*dst as usize] = match b {
                        BuiltinInput::Uv => [ctx.uv[0], ctx.uv[1], 0.0, 0.0],
                        BuiltinInput::Xy => [ctx.xy[0], ctx.xy[1], 0.0, 0.0],
                        BuiltinInput::Pos => [ctx.pos[0], ctx.pos[1], ctx.pos[2], 0.0],
                        BuiltinInput::Size => [ctx.size[0], ctx.size[1], 0.0, 0.0],
                        BuiltinInput::Aspect => [ctx.aspect, 0.0, 0.0, 0.0],
                        BuiltinInput::PixelAspect => {
                            [(ctx.uv[0] - 0.5) * ctx.aspect, ctx.uv[1] - 0.5, 0.0, 0.0]
                        }
                        BuiltinInput::Cell => [ctx.cell[0], ctx.cell[1], 0.0, 0.0],
                        BuiltinInput::Normal => [ctx.normal[0], ctx.normal[1], ctx.normal[2], 0.0],
                        BuiltinInput::Depth => [ctx.depth, 0.0, 0.0, 0.0],
                        BuiltinInput::Emissive => {
                            [ctx.emissive[0], ctx.emissive[1], ctx.emissive[2], 0.0]
                        }
                        BuiltinInput::Color => ctx.color,
                        BuiltinInput::Vel => [ctx.vel[0], ctx.vel[1], ctx.vel[2], 0.0],
                        BuiltinInput::Life => [ctx.life, 0.0, 0.0, 0.0],
                        BuiltinInput::Seed => [ctx.seed, 0.0, 0.0, 0.0],
                        BuiltinInput::Id => [ctx.id, 0.0, 0.0, 0.0],
                    };
                }
                Instr::LoadUniform4 { dst, slot } => {
                    regs[*dst as usize] = match ctx.uniforms[*slot as usize] {
                        UniformVal::Scalar(s) => [s, 0.0, 0.0, 0.0],
                        UniformVal::Vec2(v) => [v.x, v.y, 0.0, 0.0],
                        UniformVal::Vec3(v) => [v.x, v.y, v.z, 0.0],
                        UniformVal::Vec4(v) => [v.x, v.y, v.z, v.w],
                        _ => [0.0; 4],
                    };
                }
                Instr::LoadUniformMat { dst, slot } => {
                    mats[*dst as usize] = match ctx.uniforms[*slot as usize] {
                        UniformVal::Mat3(m) => {
                            let mut a = [0.0f32; 16];
                            a[..9].copy_from_slice(&m);
                            a
                        }
                        UniformVal::Mat4(m) => m,
                        _ => [0.0; 16],
                    };
                }
                Instr::Copy4 { dst, src } => regs[*dst as usize] = regs[*src as usize],
                Instr::MakeVec { dst, regs: r, len } => {
                    let mut v = [0.0f32; 4];
                    for i in 0..(*len as usize) {
                        v[i] = regs[r[i] as usize][0];
                    }
                    regs[*dst as usize] = v;
                }
                Instr::Swizzle {
                    dst,
                    src,
                    lanes,
                    len,
                } => {
                    let s = regs[*src as usize];
                    let mut v = [0.0f32; 4];
                    for i in 0..(*len as usize) {
                        v[i] = s[lanes[i] as usize];
                    }
                    regs[*dst as usize] = v;
                }
                Instr::Unary { dst, op, arg, ty } => {
                    regs[*dst as usize] = apply_unary_vec(*op, *ty, regs[*arg as usize]);
                }
                Instr::Binary {
                    dst,
                    op,
                    lhs,
                    l_ty,
                    rhs,
                    r_ty,
                    ..
                } => {
                    regs[*dst as usize] = apply_binary_vec(
                        *op,
                        *l_ty,
                        regs[*lhs as usize],
                        *r_ty,
                        regs[*rhs as usize],
                    );
                }
                Instr::MatMulVec3 { dst, mat, vec } => {
                    let m = &mats[*mat as usize];
                    let v = regs[*vec as usize];
                    // Column-major: m[col * 3 + row]
                    regs[*dst as usize] = [
                        m[0] * v[0] + m[3] * v[1] + m[6] * v[2],
                        m[1] * v[0] + m[4] * v[1] + m[7] * v[2],
                        m[2] * v[0] + m[5] * v[1] + m[8] * v[2],
                        0.0,
                    ];
                }
                Instr::MatMulVec4 { dst, mat, vec } => {
                    let m = &mats[*mat as usize];
                    let v = regs[*vec as usize];
                    // Column-major: m[col * 4 + row]
                    regs[*dst as usize] = [
                        m[0] * v[0] + m[4] * v[1] + m[8] * v[2] + m[12] * v[3],
                        m[1] * v[0] + m[5] * v[1] + m[9] * v[2] + m[13] * v[3],
                        m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14] * v[3],
                        m[3] * v[0] + m[7] * v[1] + m[11] * v[2] + m[15] * v[3],
                    ];
                }
                Instr::MatMulMat { dst, a, b, is_mat4 } => {
                    let ma = mats[*a as usize];
                    let mb = mats[*b as usize];
                    let mut out = [0.0f32; 16];
                    let n = if *is_mat4 { 4 } else { 3 };
                    for c in 0..n {
                        for r in 0..n {
                            let mut s = 0.0;
                            for k in 0..n {
                                s += ma[k * n + r] * mb[c * n + k];
                            }
                            out[c * n + r] = s;
                        }
                    }
                    mats[*dst as usize] = out;
                }
                Instr::Mix {
                    dst,
                    a,
                    b,
                    t,
                    t_is_scalar,
                    ty,
                } => {
                    let va = regs[*a as usize];
                    let vb = regs[*b as usize];
                    let vt = regs[*t as usize];
                    let mut out = [0.0f32; 4];
                    for i in 0..ty.lanes() {
                        let k = if *t_is_scalar { vt[0] } else { vt[i] };
                        out[i] = mix(va[i], vb[i], k);
                    }
                    regs[*dst as usize] = out;
                }
                Instr::Clamp {
                    dst,
                    x,
                    lo,
                    hi,
                    lo_s,
                    hi_s,
                    ty,
                } => {
                    let vx = regs[*x as usize];
                    let vl = regs[*lo as usize];
                    let vh = regs[*hi as usize];
                    let mut out = [0.0f32; 4];
                    for i in 0..ty.lanes() {
                        let l = if *lo_s { vl[0] } else { vl[i] };
                        let h = if *hi_s { vh[0] } else { vh[i] };
                        out[i] = clamp(vx[i], l, h);
                    }
                    regs[*dst as usize] = out;
                }
                Instr::Smoothstep {
                    dst,
                    e0,
                    e1,
                    x,
                    e0_s,
                    e1_s,
                    ty,
                } => {
                    let ve0 = regs[*e0 as usize];
                    let ve1 = regs[*e1 as usize];
                    let vx = regs[*x as usize];
                    let mut out = [0.0f32; 4];
                    for i in 0..ty.lanes() {
                        let a = if *e0_s { ve0[0] } else { ve0[i] };
                        let b = if *e1_s { ve1[0] } else { ve1[i] };
                        out[i] = smoothstep(a, b, vx[i]);
                    }
                    regs[*dst as usize] = out;
                }
                Instr::Select { dst, cond, a, b } => {
                    let c = regs[*cond as usize][0];
                    regs[*dst as usize] = if c > 0.0 {
                        regs[*a as usize]
                    } else {
                        regs[*b as usize]
                    };
                }
                Instr::Dot { dst, a, b, ty } => {
                    let va = regs[*a as usize];
                    let vb = regs[*b as usize];
                    let mut s = 0.0;
                    for i in 0..ty.lanes() {
                        s += va[i] * vb[i];
                    }
                    regs[*dst as usize] = [s, 0.0, 0.0, 0.0];
                }
                Instr::Cross { dst, a, b } => {
                    let va = Vec3::new(
                        regs[*a as usize][0],
                        regs[*a as usize][1],
                        regs[*a as usize][2],
                    );
                    let vb = Vec3::new(
                        regs[*b as usize][0],
                        regs[*b as usize][1],
                        regs[*b as usize][2],
                    );
                    let c = va.cross(vb);
                    regs[*dst as usize] = [c.x, c.y, c.z, 0.0];
                }
                Instr::Length { dst, a, ty } => {
                    let va = regs[*a as usize];
                    let mut s = 0.0;
                    for &c in va.iter().take(ty.lanes()) {
                        s += c * c;
                    }
                    regs[*dst as usize] = [sqrt(s), 0.0, 0.0, 0.0];
                }
                Instr::Distance { dst, a, b, ty } => {
                    let va = regs[*a as usize];
                    let vb = regs[*b as usize];
                    let mut s = 0.0;
                    for i in 0..ty.lanes() {
                        let d = va[i] - vb[i];
                        s += d * d;
                    }
                    regs[*dst as usize] = [sqrt(s), 0.0, 0.0, 0.0];
                }
                Instr::Normalize { dst, a, ty } => {
                    let va = regs[*a as usize];
                    let n = ty.lanes();
                    let mut s = 0.0;
                    for &c in va.iter().take(n) {
                        s += c * c;
                    }
                    let inv = if s > 1e-12 { 1.0 / sqrt(s) } else { 0.0 };
                    let mut out = [0.0f32; 4];
                    for i in 0..n {
                        out[i] = va[i] * inv;
                    }
                    regs[*dst as usize] = out;
                }
                Instr::Luma { dst, a } => {
                    let c = regs[*a as usize];
                    regs[*dst as usize] = [
                        (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(0.0),
                        0.0,
                        0.0,
                        0.0,
                    ];
                }
                Instr::Reflect { dst, i, n, ty } => {
                    let vi = regs[*i as usize];
                    let vn = regs[*n as usize];
                    let lanes = ty.lanes();
                    let mut d = 0.0;
                    for k in 0..lanes {
                        d += vi[k] * vn[k];
                    }
                    let mut out = [0.0f32; 4];
                    for k in 0..lanes {
                        out[k] = vi[k] - 2.0 * d * vn[k];
                    }
                    regs[*dst as usize] = out;
                }
                Instr::Hash { dst, pos, ty } => {
                    let p = regs[*pos as usize];
                    let h = match ty {
                        ValType::Scalar => hash_01(floor(p[0]) as i32, 0, 0, 0),
                        ValType::Vec2 => hash_01(floor(p[0]) as i32, floor(p[1]) as i32, 0, 0),
                        _ => hash_01(
                            floor(p[0]) as i32,
                            floor(p[1]) as i32,
                            floor(p[2]) as i32,
                            0,
                        ),
                    };
                    regs[*dst as usize] = [h, 0.0, 0.0, 0.0];
                }
                Instr::NoiseValue { dst, pos, ty, seed } => {
                    let p = regs[*pos as usize];
                    let s = regs[*seed as usize][0] as u32;
                    let val = match ty {
                        ValType::Scalar => value_noise_3d(p[0], 0.0, 0.0, s),
                        ValType::Vec2 => value_noise_3d(p[0], p[1], 0.0, s),
                        _ => value_noise_3d(p[0], p[1], p[2], s),
                    };
                    regs[*dst as usize] = [val, 0.0, 0.0, 0.0];
                }
                Instr::NoiseGradient { dst, pos, ty, seed } => {
                    let p = regs[*pos as usize];
                    let s = regs[*seed as usize][0] as u32;
                    let val = match ty {
                        ValType::Scalar => gradient_noise_3d(p[0], 0.0, 0.0, s),
                        ValType::Vec2 => gradient_noise_3d(p[0], p[1], 0.0, s),
                        _ => gradient_noise_3d(p[0], p[1], p[2], s),
                    };
                    regs[*dst as usize] = [val, 0.0, 0.0, 0.0];
                }
                Instr::NoiseSimplex { dst, pos, ty, seed } => {
                    let p = regs[*pos as usize];
                    let s = regs[*seed as usize][0] as u32;
                    let val = match ty {
                        ValType::Scalar => simplex_noise_2d(p[0], 0.0, s),
                        ValType::Vec2 => simplex_noise_2d(p[0], p[1], s),
                        _ => simplex_noise_3d(p[0], p[1], p[2], s),
                    };
                    regs[*dst as usize] = [val, 0.0, 0.0, 0.0];
                }
                Instr::NoiseFbm {
                    dst,
                    pos,
                    oct,
                    lac,
                    gain,
                    seed,
                } => {
                    let p = regs[*pos as usize];
                    let val = fbm_3d(
                        p[0],
                        p[1],
                        p[2],
                        regs[*oct as usize][0].max(1.0) as u32,
                        regs[*lac as usize][0],
                        regs[*gain as usize][0],
                        regs[*seed as usize][0] as u32,
                    );
                    regs[*dst as usize] = [val, 0.0, 0.0, 0.0];
                }
                Instr::NoiseCurl2 {
                    dst,
                    pos,
                    eps,
                    seed,
                } => {
                    let p = regs[*pos as usize];
                    let c = curl_2d(
                        p[0],
                        p[1],
                        regs[*eps as usize][0],
                        regs[*seed as usize][0] as u32,
                    );
                    regs[*dst as usize] = [c.x, c.y, 0.0, 0.0];
                }
                Instr::NoiseCurl3 {
                    dst,
                    pos,
                    eps,
                    seed,
                } => {
                    let p = regs[*pos as usize];
                    let c = curl_3d(
                        p[0],
                        p[1],
                        p[2],
                        regs[*eps as usize][0],
                        regs[*seed as usize][0] as u32,
                    );
                    regs[*dst as usize] = [c.x, c.y, c.z, 0.0];
                }
                Instr::SampleSurface { dst, channel, uv } => {
                    regs[*dst as usize] = if let Some(snap) = ctx.src_surface {
                        snap.sample_channel(
                            *channel,
                            [regs[*uv as usize][0], regs[*uv as usize][1]],
                            ctx.xy,
                        )
                    } else {
                        [0.0; 4]
                    };
                }
                Instr::OffsetSurface {
                    dst,
                    channel,
                    dx,
                    dy,
                } => {
                    regs[*dst as usize] = if let Some(snap) = ctx.src_surface {
                        let inv_w = 1.0 / (snap.width.max(1) as f32);
                        let inv_h = 1.0 / (snap.height.max(1) as f32);
                        let u = ctx.uv[0] + regs[*dx as usize][0] * inv_w;
                        let v = ctx.uv[1] + regs[*dy as usize][0] * inv_h;
                        snap.sample_channel(*channel, [u, v], ctx.xy)
                    } else {
                        [0.0; 4]
                    };
                }
                Instr::SampleField {
                    dst,
                    slot,
                    pos,
                    is_vec3,
                } => {
                    regs[*dst as usize] = if let Some(f) = ctx.fields.get(*slot as usize) {
                        let p = regs[*pos as usize];
                        let w = if *is_vec3 { p[2] } else { ctx.pos[2] };
                        f.sample_uv(p[0], p[1], w)
                    } else {
                        [0.0; 4]
                    };
                }
                Instr::OffsetField {
                    dst,
                    slot,
                    offset,
                    is_vec3,
                } => {
                    regs[*dst as usize] = if let Some(f) = ctx.fields.get(*slot as usize) {
                        let o = regs[*offset as usize];
                        let inv_w = 1.0 / (f.width.max(1) as f32);
                        let inv_h = 1.0 / (f.height.max(1) as f32);
                        let inv_d = 1.0 / (f.depth.max(1) as f32);
                        let u = ctx.uv[0] + o[0] * inv_w;
                        let v = ctx.uv[1] + o[1] * inv_h;
                        let w = if *is_vec3 {
                            ctx.pos[2] + o[2] * inv_d
                        } else {
                            ctx.pos[2]
                        };
                        f.sample_uv(u, v, w)
                    } else {
                        [0.0; 4]
                    };
                }
                Instr::Raymarch {
                    dst,
                    sub_idx,
                    ro,
                    rd,
                    light_dir,
                    steps,
                    max_dist,
                    eps,
                    k_shadow,
                    compute_normal,
                    compute_shadow,
                    compute_ao,
                } => {
                    let ro_a = regs[*ro as usize];
                    let rd_a = regs[*rd as usize];
                    let ld_a = regs[*light_dir as usize];
                    let params = RaymarchParams {
                        steps: *steps,
                        max_dist: *max_dist,
                        eps: *eps,
                        k_shadow: *k_shadow,
                        light_dir: Vec3::new(ld_a[0], ld_a[1], ld_a[2]),
                        compute_normal: *compute_normal,
                        compute_shadow: *compute_shadow,
                        compute_ao: *compute_ao,
                    };
                    let res = raymarch_sdf(
                        Vec3::new(ro_a[0], ro_a[1], ro_a[2]),
                        Vec3::new(rd_a[0], rd_a[1], rd_a[2]),
                        &self.subkernels[*sub_idx as usize],
                        ctx.uniforms,
                        ctx.fields,
                        params,
                        &mut sub_scratches[*sub_idx as usize],
                    );
                    let d = *dst as usize;
                    regs[d] = res.meta;
                    regs[d + 1] = res.pos;
                    regs[d + 2] = res.normal;
                }
                Instr::VolumeMarch {
                    dst,
                    ro,
                    rd,
                    light_dir,
                    field_slot,
                    steps,
                    light_steps,
                    max_dist,
                    absorption,
                    scatter,
                    phase_g,
                    density_scale,
                    light_color,
                    ambient_color,
                    bounds_min,
                    bounds_max,
                } => {
                    regs[*dst as usize] = if let Some(field) = ctx.fields.get(*field_slot as usize)
                    {
                        let ro_a = regs[*ro as usize];
                        let rd_a = regs[*rd as usize];
                        let ld_a = regs[*light_dir as usize];
                        let ld = Vec3::new(ld_a[0], ld_a[1], ld_a[2]);
                        let ld = if ld.length_sq() > 1e-12 {
                            ld.normalize()
                        } else {
                            Vec3::new(0.4, 0.8, 0.4).normalize()
                        };
                        let params = VolumeMarchParams {
                            steps: *steps,
                            light_steps: *light_steps,
                            max_dist: *max_dist,
                            absorption: *absorption,
                            scatter: *scatter,
                            phase_g: *phase_g,
                            density_scale: *density_scale,
                            light_dir: ld,
                            light_color: Vec3::new(light_color[0], light_color[1], light_color[2]),
                            ambient_color: Vec3::new(
                                ambient_color[0],
                                ambient_color[1],
                                ambient_color[2],
                            ),
                            bounds_min: Vec3::new(bounds_min[0], bounds_min[1], bounds_min[2]),
                            bounds_max: Vec3::new(bounds_max[0], bounds_max[1], bounds_max[2]),
                        };
                        let jitter =
                            hash_u32_3d(ctx.xy[0] as i32, ctx.xy[1] as i32, 0, ctx.seed as u32)
                                as f32
                                / (u32::MAX as f32);
                        volume_march_3d(
                            Vec3::new(ro_a[0], ro_a[1], ro_a[2]),
                            Vec3::new(rd_a[0], rd_a[1], rd_a[2]),
                            field,
                            params,
                            jitter,
                        )
                    } else {
                        [0.0; 4]
                    };
                }
                Instr::LoopBegin {
                    count,
                    iter_reg,
                    jump_end,
                } => {
                    if *count == 0 {
                        pc = *jump_end;
                        continue;
                    }
                    loop_left[loop_depth] = *count;
                    loop_depth += 1;
                    regs[*iter_reg as usize] = [0.0, 0.0, 0.0, 0.0];
                }
                Instr::LoopEnd {
                    count,
                    iter_reg,
                    jump_back,
                } => {
                    let slot = loop_depth - 1;
                    loop_left[slot] -= 1;
                    if loop_left[slot] > 0 {
                        let next_iter = (*count - loop_left[slot]) as f32;
                        regs[*iter_reg as usize] = [next_iter, 0.0, 0.0, 0.0];
                        pc = *jump_back;
                        continue;
                    }
                    loop_depth -= 1;
                }
            }
            pc += 1;
        }

        let cr = regs[self.color_reg as usize];
        let color = match self.out_ty {
            ValType::Scalar => Rgba::new(cr[0], cr[0], cr[0], 1.0),
            ValType::Vec2 => Rgba::new(cr[0], cr[1], 0.0, 1.0),
            ValType::Vec3 => Rgba::new(cr[0], cr[1], cr[2], 1.0),
            _ => Rgba::new(cr[0], cr[1], cr[2], cr[3]),
        };
        KernelOutput {
            color,
            raw: cr,
            depth: self.depth_reg.map(|r| regs[r as usize][0]),
            normal: self.normal_reg.map(|r| {
                let n = regs[r as usize];
                [n[0], n[1], n[2]]
            }),
            emissive: self.emissive_reg.map(|r| {
                let e = regs[r as usize];
                [e[0], e[1], e[2]]
            }),
            id: self.id_reg.map(|r| regs[r as usize][0].max(0.0) as u32),
            custom0: self.custom0_reg.map(|r| regs[r as usize][0]),
        }
    }

    /// Evaluates the compiled kernel in parallel across the active clip rect of `surface`.
    pub fn run_on_surface(
        &self,
        surface: &mut Surface,
        uniforms: &[UniformVal],
        fields: &[FieldSnapshot],
        source_override: Option<&Surface>,
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let clip = surface.active_clip();
        if clip.x1 <= clip.x0 || clip.y1 <= clip.y0 {
            return Ok(());
        }
        let area = ((clip.x1 - clip.x0) as u64) * ((clip.y1 - clip.y0) as u64);
        if let Some(b) = budget {
            b.charge(area.saturating_mul(self.op_cost_est), "kernel:run")
                .map_err(|e| e.to_string())?;
        }

        let snapshot = if let Some(src) = source_override {
            Some(SurfaceSnapshot::from_surface(src))
        } else if self.needs_surface_snapshot {
            Some(SurfaceSnapshot::from_surface(surface))
        } else {
            None
        };

        let w = surface.width;
        let h = surface.height;
        let fw = w.max(1) as f32;
        let fh = h.max(1) as f32;
        let inv_w = 1.0 / fw;
        let inv_h = 1.0 / fh;
        let aspect = fw * inv_h;
        let snap_ref = snapshot.as_ref();

        // Output rgba row parallel; aux channels collected cleanly per row if needed
        let has_aux = self.depth_reg.is_some()
            || self.normal_reg.is_some()
            || self.emissive_reg.is_some()
            || self.id_reg.is_some()
            || self.custom0_reg.is_some();

        if !has_aux {
            surface
                .rgba
                .par_chunks_mut(w as usize)
                .enumerate()
                .filter(|(py, _)| (*py as i32) >= clip.y0 && (*py as i32) < clip.y1)
                .for_each_init(
                    || {
                        let mut sc = KernelVmScratch::for_kernel(self);
                        self.prepare(uniforms, &mut sc);
                        sc
                    },
                    |scratch, (py, row)| {
                        let y = (py as f32) + 0.5;
                        let v = y * inv_h;
                        for px in clip.x0..clip.x1 {
                            let x = (px as f32) + 0.5;
                            let u = x * inv_w;
                            let ctx = KernelContext {
                                uv: [u, v],
                                xy: [x, y],
                                pos: [u, v, 0.0],
                                size: [fw, fh],
                                aspect,
                                cell: [0.0, 0.0],
                                normal: [0.0, 0.0, 1.0],
                                depth: 1.0,
                                emissive: [0.0; 3],
                                color: [0.0; 4],
                                vel: [0.0; 3],
                                life: 1.0,
                                seed: 0.0,
                                id: 0.0,
                                uniforms,
                                src_surface: snap_ref,
                                fields,
                            };
                            row[px as usize] = self.eval_dynamic(&ctx, scratch).color;
                        }
                    },
                );
        } else {
            let mut out_rows: Vec<(usize, Vec<(i32, KernelOutput)>)> = (clip.y0..clip.y1)
                .into_par_iter()
                .map_init(
                    || {
                        let mut sc = KernelVmScratch::for_kernel(self);
                        self.prepare(uniforms, &mut sc);
                        sc
                    },
                    |scratch, py| {
                        let y = (py as f32) + 0.5;
                        let v = y * inv_h;
                        let mut cols = Vec::with_capacity((clip.x1 - clip.x0) as usize);
                        for px in clip.x0..clip.x1 {
                            let x = (px as f32) + 0.5;
                            let u = x * inv_w;
                            let ctx = KernelContext {
                                uv: [u, v],
                                xy: [x, y],
                                pos: [u, v, 0.0],
                                size: [fw, fh],
                                aspect,
                                cell: [0.0, 0.0],
                                normal: [0.0, 0.0, 1.0],
                                depth: 1.0,
                                emissive: [0.0; 3],
                                color: [0.0; 4],
                                vel: [0.0; 3],
                                life: 1.0,
                                seed: 0.0,
                                id: 0.0,
                                uniforms,
                                src_surface: snap_ref,
                                fields,
                            };
                            cols.push((px, self.eval_dynamic(&ctx, scratch)));
                        }
                        (py as usize, cols)
                    },
                )
                .collect();

            for (py, cols) in out_rows.drain(..) {
                let row_off = py * (w as usize);
                for (px, kout) in cols {
                    let idx = row_off + (px as usize);
                    surface.rgba[idx] = kout.color;
                    if let (Some(d), Some(buf)) = (kout.depth, surface.depth.as_mut()) {
                        buf[idx] = d;
                    }
                    if let (Some(n), Some(buf)) = (kout.normal, surface.normal.as_mut()) {
                        buf[idx] = n;
                    }
                    if let (Some(e), Some(buf)) = (kout.emissive, surface.emissive.as_mut()) {
                        buf[idx] = e;
                    }
                    if let (Some(idv), Some(buf)) = (kout.id, surface.id.as_mut()) {
                        buf[idx] = idv;
                    }
                    if let (Some(c0), Some(buf)) = (kout.custom0, surface.custom.first_mut()) {
                        buf[idx] = c0;
                    }
                }
            }
        }
        Ok(())
    }

    /// Evaluates the compiled kernel in parallel across every texel of a 2D or 3D `Field`.
    pub fn run_on_field(
        &self,
        field: &mut Field,
        uniforms: &[UniformVal],
        fields: &[FieldSnapshot],
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let total = field.cell_count() as u64;
        if let Some(b) = budget {
            b.charge(total.saturating_mul(self.op_cost_est), "field:run")
                .map_err(|e| e.to_string())?;
        }
        let w = field.width;
        let h = field.height;
        let d = field.depth;
        let ch = field.channels;
        let fw = w.max(1) as f32;
        let fh = h.max(1) as f32;
        let fd = d.max(1) as f32;
        let inv_w = 1.0 / fw;
        let inv_h = 1.0 / fh;
        let inv_d = 1.0 / fd;
        let aspect = fw * inv_h;
        let stride = (w as usize) * ch;

        field.data.par_chunks_mut(stride).enumerate().for_each_init(
            || {
                let mut sc = KernelVmScratch::for_kernel(self);
                self.prepare(uniforms, &mut sc);
                sc
            },
            |scratch, (row_idx, row)| {
                let pz = row_idx / (h as usize);
                let py = row_idx % (h as usize);
                let z = (pz as f32) + 0.5;
                let y = (py as f32) + 0.5;
                let pw = z * inv_d;
                let pv = y * inv_h;
                for px in 0..(w as usize) {
                    let x = (px as f32) + 0.5;
                    let pu = x * inv_w;
                    let off = px * ch;
                    let mut cur = [0.0f32; 4];
                    cur[..ch].copy_from_slice(&row[off..(off + ch)]);
                    let ctx = KernelContext {
                        uv: [pu, pv],
                        xy: [x, y],
                        pos: [pu, pv, pw],
                        size: [fw, fh],
                        aspect,
                        cell: [0.0, 0.0],
                        normal: [0.0, 0.0, 1.0],
                        depth: 1.0,
                        emissive: [0.0; 3],
                        color: cur,
                        vel: [0.0; 3],
                        life: 1.0,
                        seed: 0.0,
                        id: 0.0,
                        uniforms,
                        src_surface: None,
                        fields,
                    };
                    let out = self.eval_dynamic(&ctx, scratch).raw;
                    row[off..(off + ch)].copy_from_slice(&out[..ch]);
                }
            },
        );
        Ok(())
    }
}

#[inline(always)]
fn apply_unary_vec(op: UnaryOp, ty: ValType, v: [f32; 4]) -> [f32; 4] {
    if op == UnaryOp::OklabToLinear {
        let c = Oklab::new(v[0], v[1], v[2], 1.0).to_linear();
        return [c.r, c.g, c.b, 0.0];
    }
    if op == UnaryOp::LinearToOklab {
        let l = Oklab::from_linear(Rgba::new(v[0], v[1], v[2], 1.0));
        return [l.l, l.a, l.b, 0.0];
    }
    let mut out = [0.0f32; 4];
    for i in 0..ty.lanes() {
        let x = v[i];
        out[i] = match op {
            UnaryOp::Neg => -x,
            UnaryOp::Sin => sin(x),
            UnaryOp::Cos => cos(x),
            UnaryOp::Tan => tan(x),
            UnaryOp::Asin => asin(clamp(x, -1.0, 1.0)),
            UnaryOp::Acos => acos(clamp(x, -1.0, 1.0)),
            UnaryOp::Atan => atan(x),
            UnaryOp::Exp => exp(clamp(x, -80.0, 80.0)),
            UnaryOp::Log => log(x.max(1e-7)),
            UnaryOp::Sqrt => sqrt(x.max(0.0)),
            UnaryOp::Abs => x.abs(),
            UnaryOp::Floor => floor(x),
            UnaryOp::Ceil => ceil(x),
            UnaryOp::Fract => fract(x),
            UnaryOp::Sign => {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            UnaryOp::Saturate => clamp(x, 0.0, 1.0),
            UnaryOp::SrgbToLinear => srgb_to_linear(x),
            UnaryOp::LinearToSrgb => linear_to_srgb(x),
            UnaryOp::Not => {
                if x <= 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            UnaryOp::OklabToLinear | UnaryOp::LinearToOklab => x,
        };
    }
    out
}

#[inline(always)]
fn scalar_bin_op(op: BinaryOp, x: f32, y: f32) -> f32 {
    match op {
        BinaryOp::Add => x + y,
        BinaryOp::Sub => x - y,
        BinaryOp::Mul => x * y,
        BinaryOp::Div => {
            if y.abs() > 1e-12 {
                x / y
            } else {
                0.0
            }
        }
        BinaryOp::Pow => pow(x.max(0.0), clamp(y, -32.0, 32.0)),
        BinaryOp::Mod => {
            if y.abs() > 1e-12 {
                x - y * floor(x / y)
            } else {
                0.0
            }
        }
        BinaryOp::Min => x.min(y),
        BinaryOp::Max => x.max(y),
        BinaryOp::Atan2 => atan2(x, y),
        BinaryOp::Step => step(x, y),
        BinaryOp::Lt => f32::from(u8::from(x < y)),
        BinaryOp::Le => f32::from(u8::from(x <= y)),
        BinaryOp::Gt => f32::from(u8::from(x > y)),
        BinaryOp::Ge => f32::from(u8::from(x >= y)),
        BinaryOp::Eq => f32::from(u8::from((x - y).abs() < 1e-6)),
        BinaryOp::And => f32::from(u8::from(x > 0.0 && y > 0.0)),
        BinaryOp::Or => f32::from(u8::from(x > 0.0 || y > 0.0)),
    }
}

#[inline(always)]
fn apply_binary_vec(
    op: BinaryOp,
    l_ty: ValType,
    a: [f32; 4],
    r_ty: ValType,
    b: [f32; 4],
) -> [f32; 4] {
    if l_ty == ValType::Scalar && r_ty == ValType::Scalar {
        return [scalar_bin_op(op, a[0], b[0]), 0.0, 0.0, 0.0];
    }
    let lanes = l_ty.lanes().max(r_ty.lanes()).min(4);
    let ls = l_ty == ValType::Scalar;
    let rs = r_ty == ValType::Scalar;
    let mut out = [0.0f32; 4];
    for i in 0..lanes {
        let x = if ls { a[0] } else { a[i] };
        let y = if rs { b[0] } else { b[i] };
        out[i] = scalar_bin_op(op, x, y);
    }
    out
}

fn lower_node_with_dag(
    nodes: &[DagNode],
    id: usize,
    dst: u16,
    r4: &HashMap<usize, u16>,
    mats: &HashMap<usize, u16>,
    needs_snap: &mut bool,
    cost: &mut u64,
) -> Option<Instr> {
    let node = &nodes[id];
    *cost = cost.saturating_add(1);
    Some(match &node.kind {
        DagNodeKind::ConstScalar(v) => Instr::LoadConst4 {
            dst,
            val: [*v, 0.0, 0.0, 0.0],
        },
        DagNodeKind::ConstVec2(v) => Instr::LoadConst4 {
            dst,
            val: [v[0], v[1], 0.0, 0.0],
        },
        DagNodeKind::ConstVec3(v) => Instr::LoadConst4 {
            dst,
            val: [v[0], v[1], v[2], 0.0],
        },
        DagNodeKind::ConstVec4(v) => Instr::LoadConst4 { dst, val: *v },
        DagNodeKind::ConstMat3(m) => {
            let mut m16 = [0.0f32; 16];
            m16[..9].copy_from_slice(m);
            Instr::LoadConstMat { dst, val: m16 }
        }
        DagNodeKind::ConstMat4(m) => Instr::LoadConstMat { dst, val: *m },
        DagNodeKind::Builtin(b) => Instr::LoadBuiltin { dst, b: *b },
        DagNodeKind::Uniform { slot, .. } => match node.ty {
            ValType::Mat3 | ValType::Mat4 => Instr::LoadUniformMat {
                dst,
                slot: *slot as u16,
            },
            _ => Instr::LoadUniform4 {
                dst,
                slot: *slot as u16,
            },
        },
        DagNodeKind::MakeVec2(a, b) => Instr::MakeVec {
            dst,
            regs: [r4[a], r4[b], 0, 0],
            len: 2,
        },
        DagNodeKind::MakeVec3(a, b, c) => Instr::MakeVec {
            dst,
            regs: [r4[a], r4[b], r4[c], 0],
            len: 3,
        },
        DagNodeKind::MakeVec4(a, b, c, d) => Instr::MakeVec {
            dst,
            regs: [r4[a], r4[b], r4[c], r4[d]],
            len: 4,
        },
        DagNodeKind::Swizzle { src, lanes, len } => Instr::Swizzle {
            dst,
            src: r4[src],
            lanes: *lanes,
            len: *len,
        },
        DagNodeKind::Unary { op, arg } => Instr::Unary {
            dst,
            op: *op,
            arg: r4[arg],
            ty: node.ty,
        },
        DagNodeKind::Binary { op, lhs, rhs } => {
            let l_ty = nodes[*lhs].ty;
            let r_ty = nodes[*rhs].ty;
            if *op == BinaryOp::Mul {
                if l_ty == ValType::Mat3 && r_ty == ValType::Vec3 {
                    return Some(Instr::MatMulVec3 {
                        dst,
                        mat: mats[lhs],
                        vec: r4[rhs],
                    });
                }
                if l_ty == ValType::Mat4 && r_ty == ValType::Vec4 {
                    return Some(Instr::MatMulVec4 {
                        dst,
                        mat: mats[lhs],
                        vec: r4[rhs],
                    });
                }
                if matches!(l_ty, ValType::Mat3 | ValType::Mat4) && l_ty == r_ty {
                    return Some(Instr::MatMulMat {
                        dst,
                        a: mats[lhs],
                        b: mats[rhs],
                        is_mat4: node.ty == ValType::Mat4,
                    });
                }
            }
            Instr::Binary {
                dst,
                op: *op,
                lhs: r4[lhs],
                l_ty,
                rhs: r4[rhs],
                r_ty,
            }
        }
        DagNodeKind::TernaryMix(a, b, t) => Instr::Mix {
            dst,
            a: r4[a],
            b: r4[b],
            t: r4[t],
            t_is_scalar: nodes[*t].ty == ValType::Scalar,
            ty: node.ty,
        },
        DagNodeKind::Clamp(x, lo, hi) => Instr::Clamp {
            dst,
            x: r4[x],
            lo: r4[lo],
            hi: r4[hi],
            lo_s: nodes[*lo].ty == ValType::Scalar,
            hi_s: nodes[*hi].ty == ValType::Scalar,
            ty: node.ty,
        },
        DagNodeKind::Smoothstep(e0, e1, x) => Instr::Smoothstep {
            dst,
            e0: r4[e0],
            e1: r4[e1],
            x: r4[x],
            e0_s: nodes[*e0].ty == ValType::Scalar,
            e1_s: nodes[*e1].ty == ValType::Scalar,
            ty: node.ty,
        },
        DagNodeKind::Select(cond, a, b) => Instr::Select {
            dst,
            cond: r4[cond],
            a: r4[a],
            b: r4[b],
        },
        DagNodeKind::Dot(a, b) => Instr::Dot {
            dst,
            a: r4[a],
            b: r4[b],
            ty: nodes[*a].ty,
        },
        DagNodeKind::Cross(a, b) => Instr::Cross {
            dst,
            a: r4[a],
            b: r4[b],
        },
        DagNodeKind::Length(a) => Instr::Length {
            dst,
            a: r4[a],
            ty: nodes[*a].ty,
        },
        DagNodeKind::Distance(a, b) => Instr::Distance {
            dst,
            a: r4[a],
            b: r4[b],
            ty: nodes[*a].ty,
        },
        DagNodeKind::Normalize(a) => Instr::Normalize {
            dst,
            a: r4[a],
            ty: node.ty,
        },
        DagNodeKind::Luma(a) => Instr::Luma { dst, a: r4[a] },
        DagNodeKind::Reflect(i, n) => Instr::Reflect {
            dst,
            i: r4[i],
            n: r4[n],
            ty: node.ty,
        },
        DagNodeKind::Hash(p) => Instr::Hash {
            dst,
            pos: r4[p],
            ty: nodes[*p].ty,
        },
        DagNodeKind::NoiseValue { pos, seed } => {
            *cost = cost.saturating_add(4);
            Instr::NoiseValue {
                dst,
                pos: r4[pos],
                ty: nodes[*pos].ty,
                seed: r4[seed],
            }
        }
        DagNodeKind::NoiseGradient { pos, seed } => {
            *cost = cost.saturating_add(6);
            Instr::NoiseGradient {
                dst,
                pos: r4[pos],
                ty: nodes[*pos].ty,
                seed: r4[seed],
            }
        }
        DagNodeKind::NoiseSimplex { pos, seed } => {
            *cost = cost.saturating_add(5);
            Instr::NoiseSimplex {
                dst,
                pos: r4[pos],
                ty: nodes[*pos].ty,
                seed: r4[seed],
            }
        }
        DagNodeKind::NoiseFbm {
            pos,
            octaves,
            lacunarity,
            gain,
            seed,
        } => {
            *cost = cost.saturating_add(24);
            Instr::NoiseFbm {
                dst,
                pos: r4[pos],
                oct: r4[octaves],
                lac: r4[lacunarity],
                gain: r4[gain],
                seed: r4[seed],
            }
        }
        DagNodeKind::NoiseCurl2 { pos, eps, seed } => {
            *cost = cost.saturating_add(16);
            Instr::NoiseCurl2 {
                dst,
                pos: r4[pos],
                eps: r4[eps],
                seed: r4[seed],
            }
        }
        DagNodeKind::NoiseCurl3 { pos, eps, seed } => {
            *cost = cost.saturating_add(28);
            Instr::NoiseCurl3 {
                dst,
                pos: r4[pos],
                eps: r4[eps],
                seed: r4[seed],
            }
        }
        DagNodeKind::SampleSurface { channel, uv } => {
            *needs_snap = true;
            *cost = cost.saturating_add(3);
            Instr::SampleSurface {
                dst,
                channel: *channel,
                uv: r4[uv],
            }
        }
        DagNodeKind::OffsetSurface { channel, dx, dy } => {
            *needs_snap = true;
            *cost = cost.saturating_add(3);
            Instr::OffsetSurface {
                dst,
                channel: *channel,
                dx: r4[dx],
                dy: r4[dy],
            }
        }
        DagNodeKind::SampleField { slot, pos } => {
            *cost = cost.saturating_add(4);
            Instr::SampleField {
                dst,
                slot: *slot as u16,
                pos: r4[pos],
                is_vec3: nodes[*pos].ty == ValType::Vec3,
            }
        }
        DagNodeKind::OffsetField { slot, offset } => {
            *cost = cost.saturating_add(4);
            Instr::OffsetField {
                dst,
                slot: *slot as u16,
                offset: r4[offset],
                is_vec3: nodes[*offset].ty == ValType::Vec3,
            }
        }
        DagNodeKind::RaymarchVec3 { src, is_normal } => Instr::Copy4 {
            dst,
            src: if *is_normal { r4[src] + 2 } else { r4[src] + 1 },
        },
        DagNodeKind::VolumeMarch {
            ro,
            rd,
            light_dir,
            field_slot,
            steps,
            light_steps,
            max_dist,
            absorption,
            scatter,
            phase_g,
            density_scale,
            light_color,
            ambient_color,
            bounds_min,
            bounds_max,
        } => {
            *cost = cost.saturating_add(
                u64::from(*steps).saturating_mul(u64::from(*light_steps).max(1) * 4),
            );
            Instr::VolumeMarch {
                dst,
                ro: r4[ro],
                rd: r4[rd],
                light_dir: r4[light_dir],
                field_slot: *field_slot as u16,
                steps: *steps,
                light_steps: *light_steps,
                max_dist: *max_dist,
                absorption: *absorption,
                scatter: *scatter,
                phase_g: *phase_g,
                density_scale: *density_scale,
                light_color: *light_color,
                ambient_color: *ambient_color,
                bounds_min: *bounds_min,
                bounds_max: *bounds_max,
            }
        }
        _ => return None,
    })
}
