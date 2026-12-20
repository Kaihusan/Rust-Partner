//! Rule-based autonomy: small, predictable decisions that make the character
//! feel alive without letting an LLM drive the desktop.
//!
//! The scheduler only starts gestures while the character is idle. A gesture
//! has a fixed duration and then returns to idle, so an autonomous wave cannot
//! loop forever. Walking is a special decision because the app moves the
//! overlay window while the walk clip plays in place.

use std::time::{SystemTime, UNIX_EPOCH};

use glam::Vec2;

use crate::platform::ForegroundWindow;

pub const ACTION_IDLE: u32 = 0;
pub const ACTION_WAVE: u32 = 1;
pub const ACTION_DANCE: u32 = 2;
pub const ACTION_LOOK: u32 = 3;
pub const ACTION_WALK: u32 = 4;
pub const ACTION_TALK: u32 = 5;
pub const ACTION_CHEER: u32 = 6;
pub const ACTION_STRETCH: u32 = 7;
pub const ACTION_SHY: u32 = 8;

pub enum Decision {
    /// Play a one-shot gesture (wave, dance, look around).
    Action(u32),
    /// Walk in place for a while; the caller moves the overlay window.
    Walk { duration: f32 },
    /// The current gesture finished.
    Idle,
}

pub struct Context<'a> {
    pub now: f32,
    pub current_action: u32,
    /// Chat, settings, or context menu is open.
    pub ui_open: bool,
    pub dragging: bool,
    /// False while perched on a window or when the user disabled autonomy.
    pub can_walk: bool,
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
        let next_decision = if fast { 1.2 } else { rng.range(6.5, 13.0) };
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

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.acting = None;
        }
    }

    /// Push the next autonomous decision back, e.g. after dragging or chatting.
    pub fn defer(&mut self, now: f32, seconds: f32) {
        self.next_decision = self.next_decision.max(now + seconds);
        self.foreground_react_at = None;
        self.cursor_near_since = None;
    }

    pub fn update(&mut self, ctx: &Context<'_>) -> Option<Decision> {
        if !self.enabled {
            return None;
        }
        if ctx.ui_open || ctx.dragging || ctx.fullscreen {
            self.foreground_react_at = None;
            return None;
        }

        if let Some(acting) = &self.acting {
            if ctx.now >= acting.until {
                self.acting = None;
                self.next_decision = ctx.now + self.interval();
                return Some(Decision::Idle);
            }
            return None;
        }

        // Greet the user when they come back after a real break.
        if let Some(idle) = ctx.idle_seconds {
            let idle = idle as f32;
            if self.was_system_idle && idle < 2.0 {
                self.was_system_idle = false;
                if ctx.current_action == ACTION_IDLE && ctx.now - self.last_greeting > 45.0 {
                    self.last_greeting = ctx.now;
                    return self.start_action(ACTION_WAVE, ctx.now);
                }
            }
            self.was_system_idle = idle >= 120.0;
        }

        if ctx.current_action != ACTION_IDLE {
            self.foreground_react_at = None;
            self.cursor_near_since = None;
            return None;
        }

        // Hovering near the character for a moment earns a cute reaction.
        if let Some(pointer) = ctx.pointer {
            if pointer.length() < 0.42 {
                let since = *self.cursor_near_since.get_or_insert(ctx.now);
                if ctx.now - since > 1.1 && ctx.now - self.last_cursor_reaction > 20.0 {
                    self.last_cursor_reaction = ctx.now;
                    self.cursor_near_since = None;
                    let roll = self.rng.range(0.0, 1.0);
                    let action = if roll < 0.38 {
                        ACTION_WAVE
                    } else if roll < 0.70 {
                        ACTION_SHY
                    } else {
                        ACTION_LOOK
                    };
                    return self.start_action(action, ctx.now);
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
                return self.start_action(ACTION_LOOK, ctx.now);
            }
        }

        if ctx.now >= self.next_decision {
            let roll = self.rng.range(0.0, 1.0);
            if ctx.can_walk && roll >= 0.80 {
                let duration = self.rng.range(3.5, 6.0);
                self.acting = Some(Acting {
                    until: ctx.now + duration,
                });
                self.cursor_near_since = None;
                return Some(Decision::Walk { duration });
            }
            let action = if roll < 0.18 {
                ACTION_LOOK
            } else if roll < 0.36 {
                ACTION_WAVE
            } else if roll < 0.52 {
                ACTION_DANCE
            } else if roll < 0.66 {
                ACTION_CHEER
            } else if roll < 0.82 {
                ACTION_STRETCH
            } else {
                ACTION_SHY
            };
            return self.start_action(action, ctx.now);
        }

        None
    }

    fn start_action(&mut self, action: u32, now: f32) -> Option<Decision> {
        let duration = match action {
            ACTION_WAVE => 3.2,
            ACTION_DANCE => 5.6,
            ACTION_LOOK => 4.2,
            ACTION_CHEER => 3.0,
            ACTION_STRETCH => 4.2,
            ACTION_SHY => 3.6,
            _ => return Some(Decision::Idle),
        };
        self.acting = Some(Acting {
            until: now + duration,
        });
        self.cursor_near_since = None;
        Some(Decision::Action(action))
    }

    /// Trigger a short reactive gesture (e.g. Cheer or Shy after being petted)
    /// that automatically returns to idle when done.
    pub fn trigger_reaction(&mut self, action: u32, now: f32) -> Option<Decision> {
        self.start_action(action, now)
    }

    fn interval(&mut self) -> f32 {
        if self.fast {
            self.rng.range(2.0, 4.0)
        } else {
            self.rng.range(9.0, 19.0)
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
            ui_open: false,
            dragging: false,
            can_walk: false,
            pointer: Some(Vec2::new(1.0, 1.0)),
            idle_seconds: Some(0.0),
            foreground: None,
            fullscreen: false,
        }
    }

    #[test]
    fn disabled_does_nothing() {
        let mut autonomy = Autonomy::new(false, true);
        assert!(autonomy.update(&context(100.0)).is_none());
    }

    #[test]
    fn menu_and_drag_pause_decisions() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(100.0);
        ctx.ui_open = true;
        assert!(autonomy.update(&ctx).is_none());
        ctx.ui_open = false;
        ctx.dragging = true;
        assert!(autonomy.update(&ctx).is_none());
    }

    #[test]
    fn selected_action_is_not_overridden() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(100.0);
        ctx.current_action = ACTION_DANCE;
        assert!(autonomy.update(&ctx).is_none());
    }

    #[test]
    fn scheduled_gesture_returns_to_idle() {
        let mut autonomy = Autonomy::new(true, true);
        let started = autonomy
            .update(&context(2.0))
            .expect("a scheduled gesture should start");
        let action = match started {
            Decision::Action(action) => action,
            _ => panic!("expected an action"),
        };
        assert_ne!(action, ACTION_IDLE);

        let mut ctx = context(3.0);
        ctx.current_action = action;
        assert!(autonomy.update(&ctx).is_none());

        let mut ctx = context(30.0);
        ctx.current_action = action;
        assert!(matches!(autonomy.update(&ctx), Some(Decision::Idle)));
    }

    #[test]
    fn walking_requires_permission() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(2.0);
        ctx.can_walk = false;
        let decision = autonomy.update(&ctx);
        assert!(!matches!(decision, Some(Decision::Walk { .. })));
    }

    #[test]
    fn greets_after_system_idle() {
        let mut autonomy = Autonomy::new(true, true);
        let mut ctx = context(0.5);
        ctx.idle_seconds = Some(200.0);
        assert!(autonomy.update(&ctx).is_none());

        let mut ctx = context(1.0);
        ctx.idle_seconds = Some(0.2);
        assert!(matches!(
            autonomy.update(&ctx),
            Some(Decision::Action(ACTION_WAVE))
        ));
    }
}
