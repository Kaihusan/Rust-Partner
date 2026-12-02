//! Rule-based autonomy: small, predictable decisions that make the character
//! feel alive without letting an LLM drive the desktop.
//!
//! The scheduler only starts gestures while the character is idle. A gesture
//! has a fixed duration and then returns to idle, so an autonomous wave cannot
//! loop forever. User-selected actions always win: autonomy waits until the
//! character is idle again.

use std::time::{SystemTime, UNIX_EPOCH};

use glam::Vec2;

use crate::platform::ForegroundWindow;

pub const ACTION_IDLE: u32 = 0;
pub const ACTION_WAVE: u32 = 1;
pub const ACTION_DANCE: u32 = 2;
pub const ACTION_LOOK: u32 = 3;

pub struct Context<'a> {
    pub now: f32,
    pub current_action: u32,
    pub menu_open: bool,
    pub dragging: bool,
    pub pointer: Option<Vec2>,
    pub idle_seconds: Option<f64>,
    pub foreground: Option<&'a ForegroundWindow>,
    pub fullscreen: bool,
}

struct Acting {
    until: f32,
}

pub struct Autonomy {
    enabled: bool,
    fast: bool,
    rng: Rng,
    next_decision: f32,
    acting: Option<Acting>,
    cursor_near_since: Option<f32>,
    last_cursor_reaction: f32,
    was_system_idle: bool,
    last_greeting: f32,
    last_foreground: Option<String>,
    foreground_initialized: bool,
    foreground_react_at: Option<f32>,
}

impl Autonomy {
    pub fn new(enabled: bool, fast: bool) -> Self {
        let mut rng = Rng::new();
        let next_decision = if fast { 1.2 } else { rng.range(8.0, 16.0) };
        Self {
            enabled,
            fast,
            rng,
            next_decision,
            acting: None,
            cursor_near_since: None,
            last_cursor_reaction: -1000.0,
            was_system_idle: false,
            last_greeting: -1000.0,
            last_foreground: None,
            foreground_initialized: false,
            foreground_react_at: None,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Called when the user picks an action from the menu. Autonomy stops
    /// immediately and waits before making its next suggestion.
    pub fn user_action(&mut self, now: f32) {
        self.acting = None;
        self.foreground_react_at = None;
        self.cursor_near_since = None;
        self.next_decision = now + 15.0;
    }

    /// Push the next autonomous decision back, e.g. after dragging the window.
    pub fn defer(&mut self, now: f32, seconds: f32) {
        self.next_decision = self.next_decision.max(now + seconds);
        self.foreground_react_at = None;
        self.cursor_near_since = None;
    }

    /// Returns an action id to play, `Some(0)` when an autonomous gesture has
    /// finished, or `None` when nothing should change.
    pub fn update(&mut self, ctx: &Context<'_>) -> Option<u32> {
        if !self.enabled {
            return None;
        }
        if ctx.menu_open || ctx.dragging || ctx.fullscreen {
            self.foreground_react_at = None;
            return None;
        }

        if let Some(acting) = &self.acting {
            if ctx.now >= acting.until {
                self.acting = None;
                self.next_decision = ctx.now + self.interval();
                return Some(ACTION_IDLE);
            }
            return None;
        }

        // Greet the user when they come back after a real break. This is
        // checked even when another action is selected, but only fires while
        // the character is idle.
        if let Some(idle) = ctx.idle_seconds {
            let idle = idle as f32;
            if self.was_system_idle && idle < 2.0 {
                self.was_system_idle = false;
                if ctx.current_action == ACTION_IDLE && ctx.now - self.last_greeting > 45.0 {
                    self.last_greeting = ctx.now;
                    return self.start(ACTION_WAVE, ctx.now);
                }
            }
            self.was_system_idle = idle >= 120.0;
        }

        if ctx.current_action != ACTION_IDLE {
            self.foreground_react_at = None;
            self.cursor_near_since = None;
            return None;
        }

        // Hovering near the character for a moment earns a small reaction.
        if let Some(pointer) = ctx.pointer {
            if pointer.length() < 0.42 {
                let since = *self.cursor_near_since.get_or_insert(ctx.now);
                if ctx.now - since > 1.2 && ctx.now - self.last_cursor_reaction > 28.0 {
                    self.last_cursor_reaction = ctx.now;
                    self.cursor_near_since = None;
                    let action = if self.rng.chance(0.4) {
                        ACTION_WAVE
                    } else {
                        ACTION_LOOK
                    };
                    return self.start(action, ctx.now);
                }
            } else {
                self.cursor_near_since = None;
            }
        }

        // A new foreground app is a natural moment for a glance. Skip the
        // first observation so startup does not trigger a reaction.
        if let Some(foreground) = ctx.foreground {
            if !self.foreground_initialized {
                self.foreground_initialized = true;
                self.last_foreground = Some(foreground.process.clone());
            } else if self.last_foreground.as_deref() != Some(foreground.process.as_str()) {
                self.last_foreground = Some(foreground.process.clone());
                if !foreground.process.is_empty() && self.rng.chance(0.3) {
                    self.foreground_react_at = Some(ctx.now + self.rng.range(0.5, 1.5));
                }
            }
        }
        if let Some(at) = self.foreground_react_at {
            if ctx.now >= at {
                self.foreground_react_at = None;
                return self.start(ACTION_LOOK, ctx.now);
            }
        }

        if ctx.now >= self.next_decision {
            let roll = self.rng.range(0.0, 1.0);
            let action = if roll < 0.5 {
                ACTION_LOOK
            } else if roll < 0.82 {
                ACTION_WAVE
            } else {
                ACTION_DANCE
            };
            return self.start(action, ctx.now);
        }

        None
    }

    fn start(&mut self, action: u32, now: f32) -> Option<u32> {
        let duration = match action {
            ACTION_WAVE => 3.2,
            ACTION_DANCE => 6.0,
            ACTION_LOOK => 4.2,
            _ => return Some(ACTION_IDLE),
        };
        self.acting = Some(Acting {
            until: now + duration,
        });
        self.cursor_near_since = None;
        Some(action)
    }

    fn interval(&mut self) -> f32 {
        if self.fast {
            self.rng.range(2.0, 4.0)
        } else {
            self.rng.range(12.0, 26.0)
        }
    }
}

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        Self(nanos ^ 0x9e37_79b9_7f4a_7c15)
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        let unit = self.next_u32() as f32 / u32::MAX as f32;
        low + unit * (high - low)
    }

    fn chance(&mut self, probability: f32) -> bool {
        self.range(0.0, 1.0) < probability
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(now: f32) -> Context<'static> {
        Context {
            now,
            current_action: ACTION_IDLE,
            menu_open: false,
            dragging: false,
            pointer: Some(Vec2::new(1.0, 1.0)),
            idle_seconds: Some(0.0),
            foreground: None,
            fullscreen: false,
        }
    }

    #[test]
    fn disabled_does_nothing() {
        let mut autonomy = Autonomy::new(false, true);
        assert_eq!(autonomy.update(&context(100.0)), None);
    }

    #[test]
    fn menu_and_drag_pause_decisions() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(100.0);
        ctx.menu_open = true;
        assert_eq!(autonomy.update(&ctx), None);
        ctx.menu_open = false;
        ctx.dragging = true;
        assert_eq!(autonomy.update(&ctx), None);
    }

    #[test]
    fn user_action_is_not_overridden() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(100.0);
        ctx.current_action = ACTION_DANCE;
        assert_eq!(autonomy.update(&ctx), None);
    }

    #[test]
    fn scheduled_gesture_returns_to_idle() {
        let mut autonomy = Autonomy::new(true, true);
        let started = autonomy
            .update(&context(2.0))
            .expect("a scheduled gesture should start");
        assert_ne!(started, ACTION_IDLE);

        let mut ctx = context(3.0);
        ctx.current_action = started;
        assert_eq!(autonomy.update(&ctx), None);

        let mut ctx = context(30.0);
        ctx.current_action = started;
        assert_eq!(autonomy.update(&ctx), Some(ACTION_IDLE));
    }

    #[test]
    fn greets_after_system_idle() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(0.5);
        ctx.idle_seconds = Some(200.0);
        assert_eq!(autonomy.update(&ctx), None);

        let mut ctx = context(1.0);
        ctx.idle_seconds = Some(0.2);
        assert_eq!(autonomy.update(&ctx), Some(ACTION_WAVE));
    }
}
