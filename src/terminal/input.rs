use crossterm::event::{self, Event, KeyEvent, KeyEventKind, MouseEvent};
use std::time::{Duration, Instant};

/// Maximum number of queued terminal events drained in a single non-blocking pass.
/// Prevents an adversarial input storm from starving rendering while preserving FIFO order.
const MAX_DRAIN_PER_PASS: usize = 256;

#[derive(Debug, Clone)]
pub enum InputEvent {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
}

/// Polls for a single input event up to `timeout`.
pub fn poll_event(timeout: Duration) -> std::io::Result<Option<InputEvent>> {
    if !event::poll(timeout)? {
        return Ok(None);
    }
    read_single_filtered_event()
}

fn read_single_filtered_event() -> std::io::Result<Option<InputEvent>> {
    match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Ok(Some(InputEvent::Key(key))),
        Event::Mouse(mouse) => Ok(Some(InputEvent::Mouse(mouse))),
        Event::Resize(w, h) => Ok(Some(InputEvent::Resize(w, h))),
        _ => Ok(None),
    }
}

/// Waits up to `wait` using OS-level `poll(2)`/`select(2)` (zero busy-waiting), then drains
/// all immediately available terminal events into `out` in strict FIFO order.
///
/// Unlike a naive `while let Some(ev) = poll_event(ZERO)` loop, ignored crossterm events
/// (such as `KeyEventKind::Release` or `FocusGained`) never abort draining early, preventing
/// real key or mouse events behind them from being delayed until the next frame.
pub fn poll_and_drain_events(wait: Duration, out: &mut Vec<InputEvent>) -> std::io::Result<usize> {
    let start_len = out.len();
    if !event::poll(wait)? {
        return Ok(0);
    }

    let mut raw_read = 0usize;
    loop {
        if let Some(ev) = read_single_filtered_event()? {
            out.push(ev);
        }
        raw_read += 1;
        if raw_read >= MAX_DRAIN_PER_PASS {
            break;
        }
        if !event::poll(Duration::ZERO)? {
            break;
        }
    }

    Ok(out.len() - start_len)
}

/// Decouples immediate keyboard/mouse input handling from the Lua-configured render FPS.
///
/// Design invariants:
/// - Visual animation stepping (`should_step_animations`) runs strictly on `target_fps`.
/// - Input events are processed immediately on arrival and may trigger an immediate UI redraw
///   (`dirty_ui = true`) without advancing or distorting the animation FPS clock.
/// - Dynamic FPS changes take effect immediately without stalling the scheduler.
/// - Idle periods sleep cleanly until the earliest deadline (render tick, metrics refresh,
///   or hot-reload poll) with zero busy-waiting.
#[derive(Debug, Clone)]
pub struct InputRenderScheduler {
    target_fps: u32,
    frame_budget: Duration,
    last_anim_tick: Instant,
    next_anim_tick: Instant,
    dirty_ui: bool,
}

impl InputRenderScheduler {
    pub fn new(now: Instant, target_fps: u32) -> Self {
        let clamped = target_fps.clamp(1, 120);
        let frame_budget = Duration::from_secs_f64(1.0 / (clamped as f64));
        Self {
            target_fps: clamped,
            frame_budget,
            last_anim_tick: now,
            next_anim_tick: now,
            dirty_ui: true,
        }
    }

    pub fn target_fps(&self) -> u32 {
        self.target_fps
    }

    pub fn frame_budget(&self) -> Duration {
        self.frame_budget
    }

    /// Updates the visual target FPS dynamically. If the new FPS is faster than the previous
    /// deadline, `next_anim_tick` is pulled forward immediately so FPS increases take effect at once.
    pub fn sync_fps(&mut self, now: Instant, target_fps: u32) {
        let clamped = target_fps.clamp(1, 120);
        if clamped == self.target_fps {
            return;
        }
        self.target_fps = clamped;
        self.frame_budget = Duration::from_secs_f64(1.0 / (clamped as f64));
        let max_next = now + self.frame_budget;
        if self.next_anim_tick > max_next {
            self.next_anim_tick = max_next;
        }
    }

    /// Marks that an input event mutated UI state and requires an immediate redraw,
    /// without altering the visual animation tick schedule.
    pub fn mark_ui_dirty(&mut self) {
        self.dirty_ui = true;
    }

    /// Returns `true` only when it is time to advance visual animations according to `target_fps`.
    pub fn should_step_animations(&self, now: Instant) -> bool {
        now >= self.next_anim_tick
    }

    /// Returns `true` when either an animation tick is due OR an input event dirtied the UI.
    pub fn should_draw(&self, now: Instant) -> bool {
        self.dirty_ui || now >= self.next_anim_tick
    }

    /// Advances the animation clock when an animation tick executes, returning the elapsed
    /// delta in seconds (clamped for stability) and milliseconds.
    pub fn consume_animation_tick(&mut self, now: Instant) -> (f32, u64) {
        let elapsed = now.duration_since(self.last_anim_tick);
        let dt_secs = elapsed.as_secs_f32().clamp(0.001, 0.25);
        let dt_ms = elapsed.as_millis() as u64;
        self.last_anim_tick = now;

        // Schedule next tick without drift; if we fell behind by > 1 frame, re-anchor at `now`.
        let candidate = self.next_anim_tick + self.frame_budget;
        self.next_anim_tick = if candidate <= now {
            now + self.frame_budget
        } else {
            candidate
        };
        (dt_secs, dt_ms)
    }

    /// Clears the UI dirty flag after a frame has been drawn.
    pub fn mark_drawn(&mut self) {
        self.dirty_ui = false;
    }

    /// Computes the exact OS `poll(2)` sleep duration until the earliest background deadline.
    /// Returns `Duration::ZERO` immediately if a draw or animation tick is already due.
    pub fn poll_timeout(
        &self,
        now: Instant,
        next_sys_refresh: Instant,
        hot_reload_cap: Duration,
    ) -> Duration {
        if self.dirty_ui || now >= self.next_anim_tick {
            return Duration::ZERO;
        }
        let until_anim = self.next_anim_tick.saturating_duration_since(now);
        let until_sys = next_sys_refresh.saturating_duration_since(now);
        until_anim.min(until_sys).min(hot_reload_cap)
    }
}
