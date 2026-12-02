//! Runtime-owned keyboard & mouse interaction state machine.
//!
//! Enforces the approved specification in `docs/specs/interaction.md`:
//! - At most one container focused at any time (`focused: Option<String>`).
//! - No overlays or pop-ups: containers never overlap; multi-view UIs use stateful pages
//!   inside a single container's Canvas (`ctx.state.view`).
//! - Explicit capture mode (`None | Text`) that isolates typing from `:` / global shortcuts.
//! - Pointer capture on `down` -> `drag` / `up` until release or terminal `FocusLost`.
//! - Multi-click detection (400 ms window, Chebyshev distance <= 1 cell, up to 3 clicks).
//! - Per-container error circuit-breaker (5 consecutive errors -> disable handler & force capture=None).

use crate::ui::container::{ComponentKind, ContainerConfig};
use ratatui::layout::Rect;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

pub const MULTI_CLICK_WINDOW_MS: u64 = 400;
pub const CIRCUIT_BREAKER_THRESHOLD: u8 = 5;
pub const MAX_FOCUS_REENTRY_DEPTH: u8 = 4;

/// Explicit input capture state for the currently focused container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureMode {
    #[default]
    None,
    Text,
}

impl CaptureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Text => "text",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "" => Ok(Self::None),
            "text" => Ok(Self::Text),
            other => Err(format!(
                "Invalid capture mode '{other}'; expected 'none' or 'text'"
            )),
        }
    }
}

/// Cardinal directions for `Alt+Arrow` spatial focus navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Layout candidate used for deterministic focus ordering and spatial navigation.
#[derive(Debug, Clone)]
pub struct FocusCandidate {
    pub id: String,
    pub focus_order: Option<i32>,
    pub layout_index: usize,
    pub outer_rect: Rect,
    pub inner_rect: Rect,
}

#[derive(Debug, Clone)]
struct LastClick {
    container_id: String,
    button: &'static str,
    x: i32,
    y: i32,
    at: Instant,
    count: u8,
}

/// Focus lifecycle transition emitted when focus moves between containers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusTransition {
    pub blurred: Option<String>,
    pub focused: Option<String>,
}

/// Runtime-owned interaction & focus state (no overlays, no focus stack).
#[derive(Debug, Default)]
pub struct InteractionState {
    focused: Option<String>,
    capture: CaptureMode,
    pointer_owner: Option<String>,
    last_click: Option<LastClick>,
    consecutive_errors: HashMap<String, u8>,
    disabled_handlers: HashSet<String>,
}

impl InteractionState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focused(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    pub fn capture(&self) -> CaptureMode {
        self.capture
    }

    pub fn set_capture(&mut self, mode: CaptureMode) {
        if self.focused.is_none() {
            self.capture = CaptureMode::None;
        } else {
            self.capture = mode;
        }
    }

    pub fn pointer_owner(&self) -> Option<&str> {
        self.pointer_owner.as_deref()
    }

    pub fn set_pointer_owner(&mut self, owner: Option<String>) {
        self.pointer_owner = owner;
    }

    pub fn clear_pointer_owner(&mut self) {
        self.pointer_owner = None;
    }

    /// Returns whether `cont` is eligible to receive focus:
    /// `focusable = false` by default for `header` and `footer`; `true` otherwise.
    pub fn is_container_focusable(cont: &ContainerConfig) -> bool {
        if !cont.visible {
            return false;
        }
        cont.focusable.unwrap_or(
            !matches!(cont.kind, ComponentKind::Header)
                && !cont.name.eq_ignore_ascii_case("header")
                && !cont.name.eq_ignore_ascii_case("footer"),
        )
    }

    /// Moves focus to `target`, resetting `capture` to `None` on blur and returning the exact
    /// `(blurred, focused)` transition so the caller delivers `blur` BEFORE `focus`.
    pub fn set_focus(&mut self, target: Option<String>) -> FocusTransition {
        if self.focused == target {
            return FocusTransition {
                blurred: None,
                focused: None,
            };
        }
        let prev = self.focused.take();
        if prev.is_some() {
            self.capture = CaptureMode::None;
        }
        self.focused = target.clone();
        FocusTransition {
            blurred: prev,
            focused: target,
        }
    }

    /// Cycles focus forward (`Tab`) or backward (`Shift+Tab`) ordered by `(focus_order, layout_index)`.
    pub fn cycle_focus(&mut self, candidates: &[FocusCandidate], forward: bool) -> FocusTransition {
        if candidates.is_empty() {
            return self.set_focus(None);
        }
        let mut sorted: Vec<&FocusCandidate> = candidates.iter().collect();
        sorted.sort_by_key(|c| (c.focus_order.unwrap_or(i32::MAX), c.layout_index));

        let next_id = match self.focused.as_deref() {
            None => {
                if forward {
                    sorted[0].id.clone()
                } else {
                    sorted[sorted.len() - 1].id.clone()
                }
            }
            Some(cur) => match sorted.iter().position(|c| c.id == cur) {
                None => sorted[0].id.clone(),
                Some(idx) => {
                    let next_idx = if forward {
                        (idx + 1) % sorted.len()
                    } else {
                        (idx + sorted.len() - 1) % sorted.len()
                    };
                    sorted[next_idx].id.clone()
                }
            },
        };
        self.set_focus(Some(next_id))
    }

    /// Moves focus spatially in `direction` (`Alt+Arrow`) to the nearest focusable container.
    pub fn focus_directional(
        &mut self,
        candidates: &[FocusCandidate],
        direction: FocusDirection,
    ) -> FocusTransition {
        if candidates.is_empty() {
            return FocusTransition {
                blurred: None,
                focused: None,
            };
        }
        let Some(cur_id) = self.focused.as_deref() else {
            return self.cycle_focus(candidates, true);
        };
        let Some(cur) = candidates.iter().find(|c| c.id == cur_id) else {
            return self.cycle_focus(candidates, true);
        };
        let cx = cur.outer_rect.x as f64 + (cur.outer_rect.width as f64 / 2.0);
        let cy = cur.outer_rect.y as f64 + (cur.outer_rect.height as f64 / 2.0);

        let mut best: Option<(&str, f64)> = None;
        for cand in candidates {
            if cand.id == cur_id {
                continue;
            }
            let tx = cand.outer_rect.x as f64 + (cand.outer_rect.width as f64 / 2.0);
            let ty = cand.outer_rect.y as f64 + (cand.outer_rect.height as f64 / 2.0);
            let dx = tx - cx;
            let dy = ty - cy;
            let in_dir = match direction {
                FocusDirection::Left => dx < -0.5,
                FocusDirection::Right => dx > 0.5,
                FocusDirection::Up => dy < -0.5,
                FocusDirection::Down => dy > 0.5,
            };
            if !in_dir {
                continue;
            }
            let score = match direction {
                FocusDirection::Left | FocusDirection::Right => dx.abs() + dy.abs() * 2.5,
                FocusDirection::Up | FocusDirection::Down => dy.abs() + dx.abs() * 2.5,
            };
            if best.is_none_or(|(_, best_s)| score < best_s) {
                best = Some((cand.id.as_str(), score));
            }
        }

        if let Some((next_id, _)) = best {
            self.set_focus(Some(next_id.to_string()))
        } else {
            FocusTransition {
                blurred: None,
                focused: None,
            }
        }
    }

    /// Records a mouse button press and returns the multi-click count (`1`, `2`, or `3`).
    pub fn record_click(
        &mut self,
        container_id: &str,
        button: &'static str,
        x: i32,
        y: i32,
        now: Instant,
    ) -> u8 {
        let count = match &self.last_click {
            Some(prev)
                if prev.container_id == container_id
                    && prev.button == button
                    && (prev.x - x).abs().max((prev.y - y).abs()) <= 1
                    && now.duration_since(prev.at)
                        <= Duration::from_millis(MULTI_CLICK_WINDOW_MS) =>
            {
                (prev.count + 1).min(3)
            }
            _ => 1,
        };
        self.last_click = Some(LastClick {
            container_id: container_id.to_string(),
            button,
            x,
            y,
            at: now,
            count,
        });
        count
    }

    /// Records a handler error. Returns `true` on the 5th consecutive error, disabling the handler
    /// and forcing `capture = CaptureMode::None`.
    pub fn record_handler_error(&mut self, container_id: &str) -> bool {
        let count = self
            .consecutive_errors
            .entry(container_id.to_string())
            .or_insert(0);
        *count = count.saturating_add(1);
        if *count >= CIRCUIT_BREAKER_THRESHOLD {
            self.disabled_handlers.insert(container_id.to_string());
            if self.focused.as_deref() == Some(container_id) {
                self.capture = CaptureMode::None;
            }
            return true;
        }
        false
    }

    pub fn record_handler_success(&mut self, container_id: &str) {
        self.consecutive_errors.remove(container_id);
    }

    pub fn is_handler_disabled(&self, container_id: &str) -> bool {
        self.disabled_handlers.contains(container_id)
    }

    /// Reconciles interaction state after a successful hot-reload.
    pub fn reconcile_after_reload(&mut self, active_focusable: &[String]) -> FocusTransition {
        self.consecutive_errors.clear();
        self.disabled_handlers.clear();
        self.capture = CaptureMode::None;
        self.pointer_owner = None;

        let current_valid = self
            .focused
            .as_ref()
            .is_some_and(|id| active_focusable.iter().any(|a| a == id));
        if current_valid {
            FocusTransition {
                blurred: None,
                focused: None,
            }
        } else {
            self.set_focus(active_focusable.first().cloned())
        }
    }
}

// ── Per-Container Page Stack (No Overlays) ─────────────────────────────────────

/// Hard upper bound on stacked page frames per container (prevents unbounded cycles).
pub const MAX_PAGE_DEPTH: usize = 16;

/// Maximum serialized JSON byte size for `params` passed to `ctx.push` / `ctx.replace`.
/// ASSUMPTION: 8 KiB cap allows rich structured navigation parameters while protecting memory/reload snapshots.
pub const MAX_PAGE_PARAMS_BYTES: usize = 8 * 1024;

/// Maximum table nesting depth for `params` passed to `ctx.push` / `ctx.replace`.
/// ASSUMPTION: 8 levels prevents deeply nested payloads while covering practical records.
pub const MAX_PAGE_PARAMS_DEPTH: usize = 8;

/// A single frame inside a container's Rust-owned page stack.
/// Note: intentionally named `frame` (never `node`, which refers to `CanvasNode`).
#[derive(Debug, Clone, PartialEq)]
pub struct PageFrame {
    pub id: u64,
    pub page_name: String,
    pub params: Option<serde_json::Value>,
    pub scroll_offset: usize,
    pub max_scroll: usize,
}

/// Reload-persistent snapshot of a single stack frame (plain data + scroll offset).
#[derive(Debug, Clone, PartialEq)]
pub struct PageStackSnapshotFrame {
    pub page_name: String,
    pub params: Option<serde_json::Value>,
    pub scroll_offset: usize,
}

/// Rust-owned per-container navigation stack of page frames.
/// Invariant: `frames.len() >= 1` and `frames.len() <= MAX_PAGE_DEPTH`.
#[derive(Debug, Clone)]
pub struct PageStack {
    next_frame_id: u64,
    frames: Vec<PageFrame>,
    valid_pages: BTreeSet<String>,
    initial_page: String,
}

impl PageStack {
    pub fn new(initial_page: String, valid_pages: BTreeSet<String>) -> Self {
        let root = PageFrame {
            id: 1,
            page_name: initial_page.clone(),
            params: None,
            scroll_offset: 0,
            max_scroll: usize::MAX,
        };
        Self {
            next_frame_id: 2,
            frames: vec![root],
            valid_pages,
            initial_page,
        }
    }

    /// Reconstructs a page stack after hot-reload from a prior snapshot:
    /// - Preserves the full stack if all page names remain valid.
    /// - Truncates to the longest valid prefix if an upper page disappeared.
    /// - Resets to `initial_page` if the root page disappeared or the snapshot is empty.
    pub fn reconcile_from_snapshot(
        initial_page: String,
        valid_pages: BTreeSet<String>,
        snapshot: &[PageStackSnapshotFrame],
    ) -> Self {
        let mut restored = Vec::new();
        let mut next_id = 1u64;
        for snap in snapshot.iter().take(MAX_PAGE_DEPTH) {
            if !valid_pages.contains(&snap.page_name) {
                break;
            }
            restored.push(PageFrame {
                id: next_id,
                page_name: snap.page_name.clone(),
                params: snap.params.clone(),
                scroll_offset: snap.scroll_offset,
                max_scroll: usize::MAX,
            });
            next_id += 1;
        }
        if restored.is_empty() {
            return Self::new(initial_page, valid_pages);
        }
        Self {
            next_frame_id: next_id,
            frames: restored,
            valid_pages,
            initial_page,
        }
    }

    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    pub fn initial_page(&self) -> &str {
        &self.initial_page
    }

    pub fn valid_pages(&self) -> &BTreeSet<String> {
        &self.valid_pages
    }

    pub fn has_page(&self, name: &str) -> bool {
        self.valid_pages.contains(name)
    }

    pub fn frames(&self) -> &[PageFrame] {
        &self.frames
    }

    pub fn top(&self) -> &PageFrame {
        self.frames
            .last()
            .expect("PageStack invariant: at least one frame")
    }

    pub fn top_mut(&mut self) -> &mut PageFrame {
        self.frames
            .last_mut()
            .expect("PageStack invariant: at least one frame")
    }

    pub fn push(
        &mut self,
        page_name: &str,
        params: Option<serde_json::Value>,
    ) -> Result<u64, String> {
        if !self.valid_pages.contains(page_name) {
            return Err(format!("Unknown page '{page_name}'"));
        }
        if self.frames.len() >= MAX_PAGE_DEPTH {
            return Err(format!(
                "Page stack depth limit ({MAX_PAGE_DEPTH}) exceeded; push('{page_name}') ignored"
            ));
        }
        let id = self.next_frame_id;
        self.next_frame_id += 1;
        self.frames.push(PageFrame {
            id,
            page_name: page_name.to_string(),
            params,
            scroll_offset: 0,
            max_scroll: usize::MAX,
        });
        Ok(id)
    }

    /// Pops the top frame if depth > 1; returns `None` at depth 1 (root cannot be popped).
    pub fn pop(&mut self) -> Option<PageFrame> {
        if self.frames.len() <= 1 {
            return None;
        }
        self.frames.pop()
    }

    /// Replaces the top frame in place (preserving depth, allocating a fresh frame id and zero scroll).
    pub fn replace(
        &mut self,
        page_name: &str,
        params: Option<serde_json::Value>,
    ) -> Result<(u64, u64), String> {
        if !self.valid_pages.contains(page_name) {
            return Err(format!("Unknown page '{page_name}'"));
        }
        let id = self.next_frame_id;
        self.next_frame_id += 1;
        let old = self
            .frames
            .pop()
            .expect("PageStack invariant: at least one frame");
        self.frames.push(PageFrame {
            id,
            page_name: page_name.to_string(),
            params,
            scroll_offset: 0,
            max_scroll: usize::MAX,
        });
        Ok((old.id, id))
    }

    pub fn snapshot(&self) -> Vec<PageStackSnapshotFrame> {
        self.frames
            .iter()
            .map(|f| PageStackSnapshotFrame {
                page_name: f.page_name.clone(),
                params: f.params.clone(),
                scroll_offset: f.scroll_offset,
            })
            .collect()
    }
}
