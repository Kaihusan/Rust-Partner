//! Time-scheduled gestures layered over the model's base skeletal clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Idle,
    Wave,
    Dance,
    LookAround,
    Walk,
}

#[derive(Clone, Copy, Debug)]
pub struct ActionState {
    pub action: Action,
    pub phase: f32,
}

impl ActionState {
    /// Keep idle as the default; the user can trigger gestures from the menu.
    pub fn idle(t: f32) -> Self {
        Self {
            action: Action::Idle,
            phase: t.max(0.0),
        }
    }

    pub fn selected(action: Action, elapsed: f32) -> Self {
        Self {
            action,
            phase: elapsed.max(0.0),
        }
    }
}
