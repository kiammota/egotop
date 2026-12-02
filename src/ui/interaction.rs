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
use std::collections::{HashMap, HashSet};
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
