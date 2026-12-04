//! Time-scheduled gestures layered over the model's base skeletal clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Idle,
    Wave,
    Dance,
    LookAround,
    Walk,
}

/// Facial expressions are procedural bone poses, not clips. The renderer
/// crossfades between them so the face never snaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Expression {
    #[default]
    Neutral,
    Smile,
    Surprise,
    Sad,
    Angry,
    Affection,
    Thinking,
}

impl Expression {
    /// Layer index in `assets/ui/face_decals.png`.
    pub fn decal_layer(self) -> f32 {
        match self {
            Self::Neutral => 0.0,
            Self::Smile => 1.0,
            Self::Surprise => 2.0,
            Self::Sad => 3.0,
            Self::Angry => 4.0,
            Self::Affection => 5.0,
            Self::Thinking => 6.0,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "neutral" | "idle" => Self::Neutral,
            "smile" | "happy" => Self::Smile,
            "surprise" | "surprised" | "shock" => Self::Surprise,
            "sad" => Self::Sad,
            "angry" | "mad" => Self::Angry,
            "affection" | "love" | "blush" => Self::Affection,
            "thinking" | "think" => Self::Thinking,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ActionState {
    pub action: Action,
    pub phase: f32,
}

impl ActionState {
    /// Keep idle as the default; autonomy and partner reactions choose gestures.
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
