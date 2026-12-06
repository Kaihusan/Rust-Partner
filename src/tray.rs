//! System tray icon. Windows builds get a real tray icon with Show/Hide,
//! Settings, and Quit; other platforms fall back to the in-app context menu.

use crate::i18n::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Settings,
    Quit,
}

pub struct Tray {
    #[cfg(windows)]
    inner: windows_impl::TrayInner,
}

impl Tray {
    pub fn new(language: Language) -> Option<Self> {
        #[cfg(windows)]
        {
            match windows_impl::TrayInner::new(language) {
                Ok(inner) => Some(Self { inner }),
                Err(err) => {
                    tracing::warn!("tray icon unavailable: {err:#}");
                    None
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = language;
            None
        }
    }

    pub fn set_language(&self, language: Language) {
        #[cfg(windows)]
        self.inner.set_language(language);
        #[cfg(not(windows))]
        let _ = language;
    }

    /// Non-blocking poll, called once per frame from the event loop.
    pub fn poll(&self) -> Option<Command> {
        #[cfg(windows)]
        {
            self.inner.poll()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

#[cfg(windows)]
mod windows_impl {
    use anyhow::Result;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    use super::Command;
    use crate::i18n::Language;

    const ID_TOGGLE: &str = "rustpartner.toggle";
    const ID_SETTINGS: &str = "rustpartner.settings";
    const ID_QUIT: &str = "rustpartner.quit";

    pub struct TrayInner {
        _icon: TrayIcon,
        toggle: MenuItem,
        settings: MenuItem,
        quit: MenuItem,
    }

    impl TrayInner {
        pub fn new(language: Language) -> Result<Self> {
            let toggle = MenuItem::with_id(ID_TOGGLE, label_toggle(language), true, None);
            let settings = MenuItem::with_id(ID_SETTINGS, label_settings(language), true, None);
            let quit = MenuItem::with_id(ID_QUIT, label_quit(language), true, None);
            let menu = Menu::new();
            let separator = PredefinedMenuItem::separator();
            menu.append_items(&[&toggle, &settings, &separator, &quit])?;

            let icon = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip("RustPartner")
                .with_icon(face_icon()?)
                .build()?;
            tracing::info!("tray icon ready");

            Ok(Self {
                _icon: icon,
                toggle,
                settings,
                quit,
            })
        }

        pub fn set_language(&self, language: Language) {
            self.toggle.set_text(label_toggle(language));
            self.settings.set_text(label_settings(language));
            self.quit.set_text(label_quit(language));
        }

        pub fn poll(&self) -> Option<Command> {
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                match event.id.0.as_str() {
                    ID_TOGGLE => return Some(Command::Toggle),
                    ID_SETTINGS => return Some(Command::Settings),
                    ID_QUIT => return Some(Command::Quit),
                    _ => {}
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    return Some(Command::Toggle);
                }
            }
            None
        }
    }

    fn label_toggle(language: Language) -> &'static str {
        language.pick("Tampilkan / sembunyikan", "Show / hide")
    }

    fn label_settings(language: Language) -> &'static str {
        language.pick("Pengaturan", "Settings")
    }

    fn label_quit(language: Language) -> &'static str {
        language.pick("Keluar", "Quit")
    }

    /// A tiny round face drawn in code so the tray needs no asset file.
    fn face_icon() -> Result<Icon> {
        const SIZE: u32 = 32;
        let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let dx = px - 16.0;
                let dy = py - 16.0;
                let distance = (dx * dx + dy * dy).sqrt();
                if distance > 14.5 {
                    continue;
                }
                let index = ((y * SIZE + x) * 4) as usize;
                let shade = (1.0 - distance / 30.0).clamp(0.0, 1.0);
                rgba[index] = (70.0 + 60.0 * shade) as u8;
                rgba[index + 1] = (140.0 + 55.0 * shade) as u8;
                rgba[index + 2] = (220.0 + 35.0 * shade) as u8;
                rgba[index + 3] = 255;

                let eye = |ex: f32| {
                    let dx = px - ex;
                    let dy = py - 12.5;
                    dx * dx + dy * dy < 5.0
                };
                if eye(11.0) || eye(21.0) {
                    rgba[index] = 24;
                    rgba[index + 1] = 34;
                    rgba[index + 2] = 50;
                }
                let smile_y = 19.0 + (px - 16.0).powi(2) * 0.055;
                if px > 10.0 && px < 22.0 && py > 18.0 && (py - smile_y).abs() < 1.2 {
                    rgba[index] = 24;
                    rgba[index + 1] = 34;
                    rgba[index + 2] = 50;
                }
            }
        }
        Icon::from_rgba(rgba, SIZE, SIZE).map_err(Into::into)
    }
}
