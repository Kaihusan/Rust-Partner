//! Tiny bilingual string helper. The partner speaks Indonesian by default and
//! can switch to English from the settings panel.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Indonesian,
    English,
}

impl Language {
    pub fn from_env() -> Self {
        match std::env::var("RP_LANG").as_deref() {
            Ok("en") | Ok("EN") | Ok("english") => Self::English,
            _ => Self::Indonesian,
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
