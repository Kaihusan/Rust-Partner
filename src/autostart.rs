//! Start-at-login integration.
//!
//! Windows uses the per-user `Run` registry key; Linux writes a freedesktop
//! `.desktop` file under `~/.config/autostart`. Other platforms are a no-op.
//! The operating system owns the state, so the settings panel always reads it
//! back instead of keeping a second copy in our config.

use std::path::Path;

#[allow(dead_code)]
fn launch_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

#[cfg(windows)]
mod platform {
    use anyhow::{Context, Result, bail};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
        REG_SAM_FLAGS, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "RustPartner";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_run(access: REG_SAM_FLAGS) -> Result<HKEY> {
        let subkey = wide(RUN_KEY);
        let mut key: HKEY = 0;
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut key) };
        if status != ERROR_SUCCESS {
            bail!("open Run registry key failed with code {status}");
        }
        Ok(key)
    }

    /// Open the per-user `Run` key or create it. A fresh Windows profile does
    /// not necessarily create this key until an app writes to it.
    fn create_run() -> Result<HKEY> {
        let subkey = wide(RUN_KEY);
        let mut key: HKEY = 0;
        let mut disposition = 0u32;
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                std::ptr::null(),
                &mut key,
                &mut disposition,
            )
        };
        if status != ERROR_SUCCESS {
            bail!("create Run registry key failed with code {status}");
        }
        Ok(key)
    }

    fn value_exists(name: &str) -> bool {
        let Ok(key) = open_run(KEY_QUERY_VALUE) else {
            return false;
        };
        let name = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let status = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        unsafe {
            RegCloseKey(key);
        }
        status == ERROR_SUCCESS && kind == REG_SZ && size > 0
    }

    /// Write or remove one value in the per-user `Run` key, creating the key
    /// when needed.
    fn write_value(name: &str, command: Option<&str>) -> Result<()> {
        let key = create_run()?;
        let name = wide(name);
        let status = unsafe {
            match command {
                Some(command) => {
                    let data = wide(command);
                    RegSetValueExW(
                        key,
                        name.as_ptr(),
                        0,
                        REG_SZ,
                        data.as_ptr().cast::<u8>(),
                        (data.len() * std::mem::size_of::<u16>()) as u32,
                    )
                }
                None => RegDeleteValueW(key, name.as_ptr()),
            }
        };
        unsafe {
            RegCloseKey(key);
        }
        if status == ERROR_SUCCESS || (command.is_none() && status == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else if command.is_some() {
            bail!("write Run registry value failed with code {status}");
        } else {
            bail!("delete Run registry value failed with code {status}");
        }
    }

    pub fn is_enabled() -> bool {
        value_exists(VALUE_NAME)
    }

    pub fn set_enabled(enabled: bool) -> Result<()> {
        if enabled {
            let exe = std::env::current_exe().context("locate current executable")?;
            write_value(VALUE_NAME, Some(&super::launch_command(&exe)))
        } else {
            write_value(VALUE_NAME, None)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registry_value_round_trip() {
            // Use a throwaway value name so the test never touches the real
            // RustPartner startup entry.
            let name = format!("RustPartnerTest-{}", std::process::id());
            let _ = write_value(&name, None);
            assert!(!value_exists(&name));
            write_value(&name, Some("\"C:\\test\\rustpartner.exe\"")).expect("write test value");
            assert!(value_exists(&name));
            write_value(&name, None).expect("delete test value");
            assert!(!value_exists(&name));
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};

    const FILE_NAME: &str = "rustpartner.desktop";

    fn desktop_entry(exe: &Path) -> String {
        // The Exec key needs its own quoting rules; backslashes and quotes in a
        // path must be escaped.
        let exec = exe
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=RustPartner\n\
             Comment=Desktop virtual partner\n\
             Exec=\"{exec}\"\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n"
        )
    }

    fn autostart_dir() -> PathBuf {
        if let Some(base) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(base).join("autostart");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("autostart");
        }
        std::env::temp_dir().join("rustpartner-autostart")
    }

    fn entry_path() -> PathBuf {
        autostart_dir().join(FILE_NAME)
    }

    pub fn is_enabled() -> bool {
        entry_path().is_file()
    }

    pub fn set_enabled(enabled: bool) -> Result<()> {
        let path = entry_path();
        if enabled {
            let exe = std::env::current_exe().context("locate current executable")?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("create autostart dir {}", parent.display()))?;
            }
            fs::write(&path, desktop_entry(&exe))
                .with_context(|| format!("write autostart entry {}", path.display()))?;
        } else if let Err(err) = fs::remove_file(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err).with_context(|| format!("remove autostart entry {}", path.display()));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn desktop_entry_has_quoted_exec() {
            let entry = desktop_entry(Path::new("/home/nao/Rust Partner/rustpartner"));
            assert!(entry.contains("[Desktop Entry]"));
            assert!(entry.contains("Name=RustPartner"));
            assert!(entry.contains("Exec=\"/home/nao/Rust Partner/rustpartner\""));
        }
    }
}

pub use platform::{is_enabled, set_enabled};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_executable_for_run_key() {
        let command = launch_command(Path::new(r"C:\Program Files\RustPartner\rustpartner.exe"));
        assert_eq!(command, r#""C:\Program Files\RustPartner\rustpartner.exe""#);
    }
}
