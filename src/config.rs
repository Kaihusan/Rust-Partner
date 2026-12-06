//! Persisted user state: language, autonomy, perch, free window position, and
//! the partner's long-term memory.
//!
//! The file lives under the platform config directory and is written atomically
//! (temp file + rename) so a crash never leaves a half-written JSON document.
//! `RP_CONFIG` overrides the path for diagnostics and tests.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::i18n::Language;
use crate::partner::PartnerSnapshot;

const CONFIG_FILE: &str = "config.json";
const CONFIG_ENV: &str = "RP_CONFIG";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    pub autonomy: bool,
    pub perch: bool,
    /// Share a downscaled active-window capture with the vision-capable LLM.
    pub vision: bool,
    /// Top-left corner of the free (non-perched) overlay position.
    pub window: Option<[i32; 2]>,
    pub partner: PartnerSnapshot,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Language::default(),
            autonomy: true,
            perch: false,
            vision: false,
            window: None,
            partner: PartnerSnapshot::default(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        tracing::debug!(path = %path.display(), "loading config");
        Self::load_from(&path)
    }

    /// Read a config file. A missing or corrupt file falls back to defaults so
    /// a bad edit never prevents the desktop partner from starting.
    pub fn load_from(path: &Path) -> Self {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "could not read config");
                return Self::default();
            }
        };
        match Self::from_json(&text) {
            Ok(config) => config,
            Err(err) => {
                tracing::warn!(path = %path.display(), err = %format!("{err:#}"), "ignoring invalid config");
                Self::default()
            }
        }
    }

    pub fn from_json(text: &str) -> Result<Self> {
        // Notepad and PowerShell may prepend a UTF-8 BOM when saving by hand.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let config: Self = serde_json::from_str(text).context("parse config")?;
        Ok(config)
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("create config dir {}", parent.display()))?;
        }
        let json = self.to_json()?;
        let temp = path.with_extension("json.tmp");
        {
            let mut file = File::create(&temp)
                .with_context(|| format!("create config temp {}", temp.display()))?;
            file.write_all(json.as_bytes())
                .with_context(|| format!("write config temp {}", temp.display()))?;
            file.sync_all()
                .with_context(|| format!("sync config temp {}", temp.display()))?;
        }
        fs::rename(&temp, path).with_context(|| format!("replace config {}", path.display()))?;
        Ok(())
    }
}

/// Config file path, honouring `RP_CONFIG` for tests and diagnostics.
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os(CONFIG_ENV) {
        return PathBuf::from(path);
    }
    data_dir().join(CONFIG_FILE)
}

/// Single-instance lock file. It sits next to the config file so two builds
/// with different `RP_CONFIG` paths can run side by side for smoke tests.
pub fn instance_path() -> PathBuf {
    if let Some(path) = std::env::var_os(CONFIG_ENV) {
        return PathBuf::from(path).with_file_name("instance.lock");
    }
    data_dir().join("instance.lock")
}

pub fn data_dir() -> PathBuf {
    let folder = if cfg!(windows) {
        "RustPartner"
    } else {
        "rustpartner"
    };
    config_root().join(folder)
}

fn config_root() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("APPDATA") {
            return PathBuf::from(base);
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(home).join("AppData").join("Roaming");
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(base);
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config");
        }
    }
    std::env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partner::{Mood, PartnerSnapshot};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rustpartner-config-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample() -> Config {
        Config {
            language: Language::English,
            autonomy: false,
            perch: true,
            vision: true,
            window: Some([-120, 80]),
            partner: PartnerSnapshot {
                user_name: Some("Nao".to_owned()),
                affection: 0.72,
                mood: Mood::Happy,
                history: vec![(true, "halo".to_owned()), (false, "hai!".to_owned())],
            },
        }
    }

    #[test]
    fn round_trips_settings_and_memory() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(CONFIG_FILE);
        sample().save_to(&path).expect("save");

        let loaded = Config::load_from(&path);
        assert_eq!(loaded.language, Language::English);
        assert!(!loaded.autonomy);
        assert!(loaded.perch);
        assert!(loaded.vision);
        assert_eq!(loaded.window, Some([-120, 80]));
        assert_eq!(loaded.partner.user_name.as_deref(), Some("Nao"));
        assert!((loaded.partner.affection - 0.72).abs() < f32::EPSILON);
        assert_eq!(loaded.partner.mood, Mood::Happy);
        assert_eq!(loaded.partner.history.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_uses_defaults() {
        let loaded = Config::load_from(Path::new("definitely-not-a-config-file.json"));
        assert_eq!(loaded.language, Language::Indonesian);
        assert!(loaded.autonomy);
        assert!(!loaded.perch);
        assert!(!loaded.vision);
        assert!(loaded.window.is_none());
    }

    #[test]
    fn corrupt_file_uses_defaults() {
        let dir = temp_dir("corrupt");
        let path = dir.join(CONFIG_FILE);
        fs::write(&path, "{ not json").expect("write corrupt config");
        let loaded = Config::load_from(&path);
        assert!(loaded.autonomy);
        assert!(loaded.partner.history.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_fields_keep_defaults() {
        let loaded = Config::from_json(r#"{"autonomy": false}"#).expect("parse partial");
        assert!(!loaded.autonomy);
        assert_eq!(loaded.language, Language::Indonesian);
        assert!(!loaded.perch);
        assert!(!loaded.vision);
        assert!((loaded.partner.affection - 0.35).abs() < 1e-6);
    }

    #[test]
    fn accepts_utf8_bom() {
        let json = format!("\u{feff}{}", sample().to_json().expect("serialize"));
        let loaded = Config::from_json(&json).expect("parse BOM config");
        assert_eq!(loaded.language, Language::English);
        assert_eq!(loaded.partner.user_name.as_deref(), Some("Nao"));
    }
}
