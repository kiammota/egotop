use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use std::time::{Duration, Instant};

/// Maximum number of queued terminal events drained in a single non-blocking pass.
/// Prevents an adversarial input storm from starving rendering while preserving FIFO order.
const MAX_DRAIN_PER_PASS: usize = 256;

/// Maximum UTF-8 bytes accepted in a single bracketed paste event (64 KiB).
pub const MAX_PASTE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub enum InputEvent {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste(String),
    FocusLost,
    Resize(u16, u16),
}

/// Modifier flags exposed uniformly to Lua key/mouse events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NormalizedMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

impl NormalizedMods {
    pub fn from_crossterm(m: KeyModifiers) -> Self {
        Self {
            ctrl: m.contains(KeyModifiers::CONTROL),
            alt: m.contains(KeyModifiers::ALT),
            shift: m.contains(KeyModifiers::SHIFT),
            super_key: m.contains(KeyModifiers::SUPER),
        }
    }

    pub fn has_command_mod(self) -> bool {
        self.ctrl || self.alt || self.super_key
    }
}

/// Strictly context-independent normalized keyboard/paste event:
/// - Any printable `KeyCode::Char(ch)` without ctrl/alt/super ALWAYS produces `Text`.
/// - Structural keys and keys with ctrl/alt/super ALWAYS produce `Key`.
/// - A single keypress NEVER produces both `Text` and `Key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizedKeyInput {
    Text(String),
    Key {
        key: String,
        mods: NormalizedMods,
        repeat: bool,
    },
}

/// Normalizes a crossterm `KeyEvent` according to the context-independent spec rule.
pub fn normalize_key_event(ev: &KeyEvent) -> Option<NormalizedKeyInput> {
    let mods = NormalizedMods::from_crossterm(ev.modifiers);
    let repeat = ev.kind == KeyEventKind::Repeat;

    match ev.code {
        KeyCode::Char(ch) if !mods.has_command_mod() && !ch.is_control() => {
            Some(NormalizedKeyInput::Text(ch.to_string()))
        }
        KeyCode::Char(' ') => Some(NormalizedKeyInput::Key {
            key: "space".to_string(),
            mods,
            repeat,
        }),
        KeyCode::Char(ch) => Some(NormalizedKeyInput::Key {
            key: ch.to_lowercase().to_string(),
            mods,
            repeat,
        }),
        KeyCode::Enter => Some(NormalizedKeyInput::Key {
            key: "enter".into(),
            mods,
            repeat,
        }),
        KeyCode::Esc => Some(NormalizedKeyInput::Key {
            key: "esc".into(),
            mods,
            repeat,
        }),
        KeyCode::Tab => Some(NormalizedKeyInput::Key {
            key: "tab".into(),
            mods,
            repeat,
        }),
        KeyCode::BackTab => Some(NormalizedKeyInput::Key {
            key: "backtab".into(),
            mods: NormalizedMods {
                shift: true,
                ..mods
            },
            repeat,
        }),
        KeyCode::Backspace => Some(NormalizedKeyInput::Key {
            key: "backspace".into(),
            mods,
            repeat,
        }),
        KeyCode::Delete => Some(NormalizedKeyInput::Key {
            key: "delete".into(),
            mods,
            repeat,
        }),
        KeyCode::Insert => Some(NormalizedKeyInput::Key {
            key: "insert".into(),
            mods,
            repeat,
        }),
        KeyCode::Left => Some(NormalizedKeyInput::Key {
            key: "left".into(),
            mods,
            repeat,
        }),
        KeyCode::Right => Some(NormalizedKeyInput::Key {
            key: "right".into(),
            mods,
            repeat,
        }),
        KeyCode::Up => Some(NormalizedKeyInput::Key {
            key: "up".into(),
            mods,
            repeat,
        }),
        KeyCode::Down => Some(NormalizedKeyInput::Key {
            key: "down".into(),
            mods,
            repeat,
        }),
        KeyCode::Home => Some(NormalizedKeyInput::Key {
            key: "home".into(),
            mods,
            repeat,
        }),
        KeyCode::End => Some(NormalizedKeyInput::Key {
            key: "end".into(),
            mods,
            repeat,
        }),
        KeyCode::PageUp => Some(NormalizedKeyInput::Key {
            key: "pageup".into(),
            mods,
            repeat,
        }),
        KeyCode::PageDown => Some(NormalizedKeyInput::Key {
            key: "pagedown".into(),
            mods,
            repeat,
        }),
        KeyCode::F(n) => Some(NormalizedKeyInput::Key {
            key: format!("f{n}"),
            mods,
            repeat,
        }),
        _ => None,
    }
}

/// Truncates a pasted string cleanly on a UTF-8 char boundary to at most `MAX_PASTE_BYTES`.
pub fn clamp_paste_payload(raw: String) -> String {
    if raw.len() <= MAX_PASTE_BYTES {
        return raw;
    }
    let mut end = MAX_PASTE_BYTES;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    raw[..end].to_string()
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
        Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
            Ok(Some(InputEvent::Key(key)))
        }
        Event::Mouse(mouse) => Ok(Some(InputEvent::Mouse(mouse))),
        Event::Paste(text) => Ok(Some(InputEvent::Paste(clamp_paste_payload(text)))),
        Event::FocusLost => Ok(Some(InputEvent::FocusLost)),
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
        self.next_anim_tick = now + self.frame_budget;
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
