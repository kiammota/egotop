//! Render Core v2 structural size caps, container-scoped native memory accounting,
//! per-frame native work-unit budgets, auto-quality hysteresis, and photosensitive flash guard.

use std::sync::{Arc, Mutex};

/// Hard structural limits enforced prior to any native allocation or dispatch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderCaps {
    pub max_surface_dim: u32,
    pub max_surface_pixels: usize,
    pub max_aux_channels: usize,
    pub max_field_2d_cells: usize,
    pub max_field_3d_cells: usize,
    pub max_points: usize,
    pub max_kernel_nodes: usize,
    pub max_loop_iters: usize,
    pub max_vertices: usize,
    pub max_triangles: usize,
    pub max_lights: usize,
    pub max_blur_radius: u32,
    pub max_native_bytes_per_container: usize,
    pub max_frame_work_units: u64,
}

impl Default for RenderCaps {
    fn default() -> Self {
        Self {
            max_surface_dim: 2048,
            max_surface_pixels: 2_097_152,
            max_aux_channels: 4,
            max_field_2d_cells: 1_048_576,
            max_field_3d_cells: 2_097_152,
            max_points: 100_000,
            max_kernel_nodes: 4096,
            max_loop_iters: 128,
            max_vertices: 200_000,
            max_triangles: 200_000,
            max_lights: 16,
            max_blur_radius: 32,
            max_native_bytes_per_container: 64 * 1024 * 1024, // 64 MiB per container
            max_frame_work_units: 24_000_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QualityLevel {
    Low,
    Medium,
    High,
    #[default]
    Auto,
}

impl QualityLevel {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "medium" | "med" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "auto" => Ok(Self::Auto),
            other => Err(format!(
                "Invalid quality level '{other}' (expected 'low', 'medium', 'high', or 'auto')"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Auto => "auto",
        }
    }

    pub fn default_scale(self) -> f32 {
        match self {
            Self::Low => 0.5,
            Self::Medium => 0.75,
            Self::High | Self::Auto => 1.0,
        }
    }

    pub fn budget_multiplier(self) -> f64 {
        match self {
            Self::Low => 0.45,
            Self::Medium => 0.75,
            Self::High | Self::Auto => 1.0,
        }
    }
}

/// Adaptive auto-quality controller using frame-time EMA + hysteresis windows.
#[derive(Debug, Clone)]
pub struct AutoQualityController {
    pub mode: QualityLevel,
    pub scale: f32,
    pub iter_scale: f32,
    ema_frame_ms: f64,
    high_load_streak: u32,
    headroom_streak: u32,
}

impl Default for AutoQualityController {
    fn default() -> Self {
        Self::new(QualityLevel::Auto)
    }
}

impl AutoQualityController {
    pub fn new(mode: QualityLevel) -> Self {
        let scale = mode.default_scale();
        let iter_scale = match mode {
            QualityLevel::Low => 0.5,
            QualityLevel::Medium => 0.75,
            QualityLevel::High | QualityLevel::Auto => 1.0,
        };
        Self {
            mode,
            scale,
            iter_scale,
            ema_frame_ms: 8.0,
            high_load_streak: 0,
            headroom_streak: 0,
        }
    }

    pub fn set_mode(&mut self, mode: QualityLevel) {
        self.mode = mode;
        if mode != QualityLevel::Auto {
            self.scale = mode.default_scale();
            self.iter_scale = match mode {
                QualityLevel::Low => 0.5,
                QualityLevel::Medium => 0.75,
                QualityLevel::High | QualityLevel::Auto => 1.0,
            };
        }
    }

    /// Feeds measured frame CPU duration (`frame_ms`) against target budget (`target_ms`, e.g. `16.67` for 60 fps).
    pub fn record_frame(&mut self, frame_ms: f64, target_ms: f64) {
        let tgt = target_ms.max(1.0);
        self.ema_frame_ms = self.ema_frame_ms * 0.8 + frame_ms * 0.2;
        if self.mode != QualityLevel::Auto {
            return;
        }
        // Hysteresis deadband: degrade after 3 consecutive frames > 105% target;
        // recover slowly after 18 consecutive frames < 60% target.
        if self.ema_frame_ms > tgt * 1.05 {
            self.high_load_streak = self.high_load_streak.saturating_add(1);
            self.headroom_streak = 0;
            if self.high_load_streak >= 3 {
                self.scale = (self.scale - 0.125).clamp(0.25, 1.0);
                self.iter_scale = (self.iter_scale - 0.15).clamp(0.4, 1.0);
                self.high_load_streak = 0;
            }
        } else if self.ema_frame_ms < tgt * 0.60 {
            self.headroom_streak = self.headroom_streak.saturating_add(1);
            self.high_load_streak = 0;
            if self.headroom_streak >= 18 {
                self.scale = (self.scale + 0.125).clamp(0.25, 1.0);
                self.iter_scale = (self.iter_scale + 0.10).clamp(0.4, 1.0);
                self.headroom_streak = 0;
            }
        } else {
            self.high_load_streak = 0;
        }
    }
}

#[derive(Debug, Clone)]
pub struct BudgetExceeded {
    pub spent: u64,
    pub requested: u64,
    pub limit: u64,
    pub diagnostic: String,
}

impl std::fmt::Display for BudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} (requested {} + spent {} > limit {})",
            self.diagnostic, self.requested, self.spent, self.limit
        )
    }
}

/// Tracks native CPU compute work units spent during a single rendered frame.
#[derive(Debug, Clone)]
pub struct WorkBudget {
    pub limit: u64,
    pub spent: u64,
    pub degraded: bool,
    pub aborted: bool,
    pub last_diagnostic: Option<String>,
}

impl Default for WorkBudget {
    fn default() -> Self {
        Self::new(RenderCaps::default().max_frame_work_units)
    }
}

impl WorkBudget {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            spent: 0,
            degraded: false,
            aborted: false,
            last_diagnostic: None,
        }
    }

    pub fn begin_frame(&mut self, limit: u64) {
        self.limit = limit;
        self.spent = 0;
        self.degraded = false;
        self.aborted = false;
        self.last_diagnostic = None;
    }

    /// Charges `units` work against the current frame's budget. Never panics.
    pub fn charge(&mut self, units: u64, op_name: &str) -> Result<(), BudgetExceeded> {
        let next = self.spent.saturating_add(units);
        if next > self.limit {
            self.aborted = true;
            let diag = format!(
                "[BUDGET] Native render frame aborted at '{op_name}': frame work budget exceeded"
            );
            self.last_diagnostic = Some(diag.clone());
            return Err(BudgetExceeded {
                spent: self.spent,
                requested: units,
                limit: self.limit,
                diagnostic: diag,
            });
        }
        self.spent = next;
        if self.spent > (self.limit * 4) / 5 {
            self.degraded = true;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct ResourceLedger {
    owner: String,
    allocated_bytes: usize,
    limit_bytes: usize,
    active_handles: usize,
}

/// Container/slot-scoped native memory quota tracker.
/// Every `Surface`, `Field`, `Points`, and `Mesh` buffer holds a [`TrackedAllocation`]
/// guard that decrements the owner's native byte counter on drop or resize.
#[derive(Debug, Clone)]
pub struct ResourceTracker {
    ledger: Arc<Mutex<ResourceLedger>>,
}

impl ResourceTracker {
    pub fn new(owner: impl Into<String>, limit_bytes: usize) -> Self {
        Self {
            ledger: Arc::new(Mutex::new(ResourceLedger {
                owner: owner.into(),
                allocated_bytes: 0,
                limit_bytes,
                active_handles: 0,
            })),
        }
    }

    pub fn for_container(owner: impl Into<String>) -> Self {
        Self::new(owner, RenderCaps::default().max_native_bytes_per_container)
    }

    pub fn try_alloc(
        &self,
        bytes: usize,
        resource_kind: &str,
    ) -> Result<TrackedAllocation, String> {
        let mut g = self.ledger.lock().unwrap();
        let next = g.allocated_bytes.saturating_add(bytes);
        if next > g.limit_bytes {
            return Err(format!(
                "[SECURITY] Container '{}' native memory limit exceeded allocating {} ({} + {} > {} bytes)",
                g.owner, resource_kind, g.allocated_bytes, bytes, g.limit_bytes
            ));
        }
        g.allocated_bytes = next;
        g.active_handles += 1;
        Ok(TrackedAllocation {
            tracker: self.clone(),
            bytes,
        })
    }

    pub fn allocated_bytes(&self) -> usize {
        self.ledger.lock().unwrap().allocated_bytes
    }

    pub fn active_handles(&self) -> usize {
        self.ledger.lock().unwrap().active_handles
    }

    pub fn limit_bytes(&self) -> usize {
        self.ledger.lock().unwrap().limit_bytes
    }
}

/// RAII allocation token owned by a native buffer (`Surface`, `Field`, `Points`, `Mesh`).
/// Automatically releases tracked native memory back to [`ResourceTracker`] on drop.
#[derive(Debug)]
pub struct TrackedAllocation {
    tracker: ResourceTracker,
    bytes: usize,
}

impl TrackedAllocation {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn resize(&mut self, new_bytes: usize, resource_kind: &str) -> Result<(), String> {
        if new_bytes == self.bytes {
            return Ok(());
        }
        let mut g = self.tracker.ledger.lock().unwrap();
        let without_old = g.allocated_bytes.saturating_sub(self.bytes);
        let next = without_old.saturating_add(new_bytes);
        if next > g.limit_bytes {
            return Err(format!(
                "[SECURITY] Container '{}' native memory limit exceeded resizing {} ({} > {} bytes)",
                g.owner, resource_kind, next, g.limit_bytes
            ));
        }
        g.allocated_bytes = next;
        self.bytes = new_bytes;
        Ok(())
    }
}

impl Drop for TrackedAllocation {
    fn drop(&mut self) {
        let mut g = self.tracker.ledger.lock().unwrap();
        g.allocated_bytes = g.allocated_bytes.saturating_sub(self.bytes);
        g.active_handles = g.active_handles.saturating_sub(1);
    }
}

/// Photosensitive seizure-prevention governor (WCAG 2.1 / Harding-inspired thresholds):
/// restricts sustained high-luminance delta spikes to at most 3 flashes within any trailing 1.0s window
/// and disables high-frequency flashes when `reduce_motion` is enabled.
#[derive(Debug, Clone)]
pub struct PhotosensitiveGuard {
    pub reduce_motion: bool,
    pub max_flashes_per_sec: usize,
    pub max_luma_jump: f32,
    prev_luma: Option<f32>,
    flash_timestamps: Vec<f64>,
    pub suppressed_frames: u64,
}

impl Default for PhotosensitiveGuard {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            max_flashes_per_sec: 3,
            max_luma_jump: 0.25,
            prev_luma: None,
            flash_timestamps: Vec::new(),
            suppressed_frames: 0,
        }
    }
}

impl PhotosensitiveGuard {
    pub fn reset(&mut self) {
        self.prev_luma = None;
        self.flash_timestamps.clear();
        self.suppressed_frames = 0;
    }

    /// Evaluates candidate mean frame luminance `[0..1]` at `time_secs` and returns an attenuation
    /// factor `(0.0..=1.0]` plus corrected target mean luminance so rapid flashes are clamped safely.
    pub fn filter_frame_luma(&mut self, time_secs: f64, candidate_luma: f32) -> (f32, f32) {
        let cand = candidate_luma.clamp(0.0, 1.0);
        let Some(prev) = self.prev_luma else {
            self.prev_luma = Some(cand);
            return (1.0, cand);
        };

        let delta = (cand - prev).abs();
        // Prune timestamps outside the trailing 1.0 second window
        self.flash_timestamps.retain(|&ts| time_secs - ts <= 1.0);

        if delta <= self.max_luma_jump {
            self.prev_luma = Some(cand);
            return (1.0, cand);
        }

        if self.reduce_motion || self.flash_timestamps.len() >= self.max_flashes_per_sec {
            self.suppressed_frames = self.suppressed_frames.saturating_add(1);
            let clamped = if cand > prev {
                (prev + self.max_luma_jump * 0.25).min(cand)
            } else {
                (prev - self.max_luma_jump * 0.25).max(cand)
            };
            let factor = if cand > 1e-5 {
                (clamped / cand).clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.prev_luma = Some(clamped);
            return (factor, clamped);
        }

        self.flash_timestamps.push(time_secs);
        self.prev_luma = Some(cand);
        (1.0, cand)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_tracker_frees_bytes_on_drop_and_rejects_excess() {
        let tracker = ResourceTracker::new("test_panel", 1024);
        let mut alloc1 = tracker.try_alloc(600, "surface").unwrap();
        assert_eq!(tracker.allocated_bytes(), 600);
        assert!(tracker.try_alloc(500, "field").is_err());

        alloc1.resize(256, "surface").unwrap();
        assert_eq!(tracker.allocated_bytes(), 256);

        let alloc2 = tracker.try_alloc(700, "field").unwrap();
        assert_eq!(tracker.allocated_bytes(), 956);
        assert_eq!(tracker.active_handles(), 2);

        drop(alloc1);
        drop(alloc2);
        assert_eq!(tracker.allocated_bytes(), 0);
        assert_eq!(tracker.active_handles(), 0);
    }

    #[test]
    fn work_budget_aborts_gracefully_on_overflow() {
        let mut budget = WorkBudget::new(1_000);
        assert!(budget.charge(600, "pass1").is_ok());
        assert!(!budget.degraded);
        assert!(budget.charge(250, "pass2").is_ok());
        assert!(budget.degraded);
        let err = budget.charge(200, "hostile_blur").unwrap_err();
        assert!(err.diagnostic.contains("hostile_blur"));
        assert!(budget.aborted);
    }

    #[test]
    fn photosensitive_guard_caps_flashes_at_three_per_second() {
        let mut guard = PhotosensitiveGuard::default();
        let (_, l0) = guard.filter_frame_luma(0.00, 0.05);
        assert!((l0 - 0.05).abs() < 1e-5);

        // 3 permitted sharp transitions in 0.6s
        let _ = guard.filter_frame_luma(0.10, 0.90);
        let _ = guard.filter_frame_luma(0.25, 0.05);
        let _ = guard.filter_frame_luma(0.40, 0.90);
        assert_eq!(guard.suppressed_frames, 0);

        // 4th sharp flash within 1.0s must be clamped!
        let (scale4, l4) = guard.filter_frame_luma(0.55, 0.05);
        assert_eq!(guard.suppressed_frames, 1);
        assert!(l4 > 0.70, "fourth flash should be attenuated, got l4={l4}");
        let _ = scale4;
    }

    #[test]
    fn auto_quality_hysteresis_scales_down_and_recovers() {
        let mut aq = AutoQualityController::new(QualityLevel::Auto);
        assert_eq!(aq.scale, 1.0);
        for _ in 0..6 {
            aq.record_frame(28.0, 16.67);
        }
        assert!(aq.scale < 1.0);
        let degraded = aq.scale;
        for _ in 0..24 {
            aq.record_frame(4.0, 16.67);
        }
        assert!(aq.scale >= degraded);
    }
}
