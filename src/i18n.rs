//! Tiny bilingual string helper. The partner speaks Indonesian by default and
//! can switch to English from the settings panel.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Indonesian,
    English,
}

impl Language {
    pub fn from_env() -> Self {
        Self::env_override().unwrap_or_default()
    }

    /// Explicit `RP_LANG` diagnostic override, if one was provided.
    pub fn env_override() -> Option<Self> {
        match std::env::var("RP_LANG").as_deref() {
            Ok("en") | Ok("EN") | Ok("english") => Some(Self::English),
            Ok("id") | Ok("ID") | Ok("indonesian") => Some(Self::Indonesian),
            _ => None,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Indonesian => Self::English,
            Self::English => Self::Indonesian,
        }
    }

    pub fn pick(self, indonesian: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::Indonesian => indonesian,
            Self::English => english,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Indonesian => "Indonesia",
            Self::English => "English",
        }
    }
}
