//! Anime/VTuber actions, facial expression definitions, and GPU morph target weights.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Idle,
    Wave,
    Dance,
    LookAround,
    Walk,
    Talk,
    Cheer,
    Stretch,
    Shy,
}

impl Action {
    /// Native Blender-baked clip name inside `aemeath_v2.glb`.
    pub fn clip_name(self) -> &'static str {
        match self {
            Self::Idle => "Anime_Idle",
            Self::Wave => "Anime_Wave",
            Self::Dance => "Anime_Dance",
            Self::LookAround => "Anime_LookAround",
            Self::Walk => "Anime_Walk",
            Self::Talk => "Anime_Talk",
            Self::Cheer => "Anime_Cheer",
            Self::Stretch => "Anime_Stretch",
            Self::Shy => "Anime_Shy",
        }
    }
}

/// Facial expressions combine native 3D glTF morph targets (eyelids, lashes,
/// brows), subtle facial-bone accents, mouth decals, cheek blush, eye sparkle,
/// and gentle head tilt targets fed into the single spring-damper head controller.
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
    Wink,
    Sleepy,
    Shy,
    Excited,
}

/// Continuous shader + morph-target parameters driven by the blended expression state.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExpressionVisuals {
    /// 3D morph target weights matching `aemeath_v2.glb`:
    /// [0]=blink_L, [1]=blink_R, [2]=happy_L, [3]=happy_R,
    /// [4]=wide_eyes, [5]=angry_eyes, [6]=sad_eyes, [7]=unused.
    pub morphs: [f32; 8],
    /// Extra luminous sparkle & twinkle in the eyes (0..1).
    pub eye_sparkle: f32,
    /// Rosy anime cheek blush & hatch intensity (0..1).
    pub cheek_blush: f32,
    /// Subtle upper-face / brow shadow for moody expressions (0..1).
    pub face_gloom: f32,
    /// Gentle head accent target in radians: [pitch (+down), yaw, roll (+right)].
    /// Fed through the single damped head controller so rotations never stack wildly.
    pub head_accent: [f32; 3],
}

impl Expression {
    /// Layer index in `assets/ui/face_decals.png` (0..6).
    pub fn decal_layer(self) -> f32 {
        match self {
            Self::Neutral => 0.0,
            Self::Smile | Self::Wink => 1.0,
            Self::Surprise | Self::Excited => 2.0,
            Self::Sad | Self::Sleepy => 3.0,
            Self::Angry => 4.0,
            Self::Affection | Self::Shy => 5.0,
            Self::Thinking => 6.0,
        }
    }

    /// How strongly the mouth decal should show for this expression.
    pub fn decal_strength(self) -> f32 {
        match self {
            Self::Neutral => 0.0,
            Self::Sleepy => 0.50,
            Self::Shy => 0.68,
            Self::Excited => 0.85,
            _ => 0.92,
        }
    }

    pub fn visuals(self) -> ExpressionVisuals {
        match self {
            Self::Neutral => ExpressionVisuals::default(),
            Self::Smile => ExpressionVisuals {
                morphs: [0.0; 8],
                eye_sparkle: 0.42,
                cheek_blush: 0.30,
                head_accent: [0.0, 0.0, 0.045],
                ..Default::default()
            },
            Self::Surprise => ExpressionVisuals {
                morphs: [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
                eye_sparkle: 0.30,
                cheek_blush: 0.14,
                head_accent: [-0.045, 0.0, 0.0],
                ..Default::default()
            },
            Self::Sad => ExpressionVisuals {
                morphs: [0.16, 0.16, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                face_gloom: 0.50,
                head_accent: [0.085, 0.0, -0.050],
                ..Default::default()
            },
            Self::Angry => ExpressionVisuals {
                morphs: [0.12, 0.12, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                cheek_blush: 0.22,
                face_gloom: 0.40,
                head_accent: [0.045, -0.055, 0.0],
                ..Default::default()
            },
            Self::Affection => ExpressionVisuals {
                // Full happy curved (^_^) anime eyes via 3D eyelid/lash morph targets!
                morphs: [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                eye_sparkle: 0.60,
                cheek_blush: 0.88,
                head_accent: [0.025, 0.0, 0.085],
                ..Default::default()
            },
            Self::Thinking => ExpressionVisuals {
                morphs: [0.18, 0.0, 0.0, 0.0, 0.15, 0.0, 0.20, 0.0],
                head_accent: [-0.020, 0.070, 0.095],
                ..Default::default()
            },
            Self::Wink => ExpressionVisuals {
                // Playful smiling wink on character's right eye (viewer's left) using happy_R!
                morphs: [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                eye_sparkle: 0.85,
                cheek_blush: 0.52,
                head_accent: [0.015, -0.050, -0.095],
                ..Default::default()
            },
            Self::Sleepy => ExpressionVisuals {
                // True half-lidded eyes via 3D upper eyelid morph!
                morphs: [0.58, 0.58, 0.0, 0.0, 0.0, 0.0, 0.35, 0.0],
                cheek_blush: 0.16,
                face_gloom: 0.24,
                head_accent: [0.080, 0.0, 0.060],
                ..Default::default()
            },
            Self::Shy => ExpressionVisuals {
                morphs: [0.14, 0.14, 0.0, 0.0, 0.0, 0.0, 0.45, 0.0],
                eye_sparkle: 0.48,
                cheek_blush: 1.0,
                head_accent: [0.075, 0.085, 0.070],
                ..Default::default()
            },
            Self::Excited => ExpressionVisuals {
                morphs: [0.0, 0.0, 0.0, 0.0, 0.45, 0.0, 0.0, 0.0],
                eye_sparkle: 1.0,
                cheek_blush: 0.56,
                head_accent: [-0.025, 0.0, 0.040],
                ..Default::default()
            },
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "neutral" | "idle" => Self::Neutral,
            "smile" | "happy" => Self::Smile,
            "surprise" | "surprised" | "shock" => Self::Surprise,
            "sad" => Self::Sad,
            "angry" | "mad" | "pout" => Self::Angry,
            "affection" | "love" => Self::Affection,
            "thinking" | "think" => Self::Thinking,
            "wink" | "playful" => Self::Wink,
            "sleepy" | "tired" | "drowsy" => Self::Sleepy,
            "shy" | "blush" | "embarrassed" => Self::Shy,
            "excited" | "sparkle" | "starry" | "yay" => Self::Excited,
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
