use std::path::PathBuf;
use std::time::Instant;

use glam::Vec2;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState, NamedKey};
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId};

use crate::autonomy::{
    ACTION_CHEER, ACTION_DANCE, ACTION_IDLE, ACTION_LOOK, ACTION_SHY, ACTION_STRETCH, ACTION_TALK,
    ACTION_WALK, ACTION_WAVE, Autonomy, Context as AutonomyContext, Decision,
};
use crate::autostart;
use crate::config::Config;
use crate::i18n::Language;
use crate::partner::{Context as PartnerContext, Partner};
use crate::perch;
use crate::platform;
use crate::render::{Expression, RenderStatus, Renderer, ui};
use crate::tray::{self, Tray};
use crate::vision;

#[derive(Clone, Copy, Debug, PartialEq)]
enum UiMode {
    None,
    Menu {
        anchor: Vec2,
        hover: Option<ui::MenuItem>,
    },
    Settings {
        hover: Option<ui::SettingsItem>,
    },
    Chat,
}

/// What a background screen capture is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VisionJobKind {
    /// Pre-capture when chat opens, so sending does not block on GDI/JPEG.
    Chat,
    /// A sparse proactive observation.
    Observe,
}

pub struct App {
    window: Option<std::sync::Arc<Window>>,
    renderer: Option<Renderer>,
    dragging: bool,
    pressed_on_character: bool,
    press_position: Option<(f64, f64)>,
    press_screen: Option<(f64, f64)>,
    drag_screen: Option<(f64, f64)>,
    last_cursor: Option<PhysicalPosition<f64>>,
    modifiers: ModifiersState,
    pointer_client: Option<(f64, f64)>,
    last_pointer: Option<Vec2>,
    gaze_override: Option<Vec2>,
    animation_started: Option<Instant>,
    last_tick: Option<f32>,
    current_action: u32,
    talking_auto: bool,
    manual_action: bool,
    ui: UiMode,
    chat_text: String,
    last_character_click: Option<(f32, f64, f64)>,
    partner: Partner,
    speech_override: Option<String>,
    expression_override: bool,
    walk_until: f32,
    walk_direction: i32,
    walk_accum: f64,
    click_through: bool,
    own_hwnd: Option<isize>,
    autonomy: Autonomy,
    foreground: Option<platform::ForegroundWindow>,
    idle_seconds: Option<f64>,
    fullscreen_active: bool,
    keep_on_fullscreen: bool,
    debug_context: bool,
    last_context_poll: f32,
    last_context_label: Option<String>,
    capture_dir: Option<PathBuf>,
    next_capture_at: f32,
    capture_index: u32,
    perch_enabled: bool,
    perch_scale: f32,
    perch_position: Option<(f64, f64)>,
    perch_target: Option<perch::Placement>,
    perch_hwnd: Option<isize>,
    perch_geometry: Option<platform::ForegroundGeometry>,
    perch_hotkey_down: bool,
    free_position: Option<PhysicalPosition<i32>>,
    exit_after: Option<f32>,
    config: Config,
    autostart_enabled: bool,
    tray: Option<Tray>,
    window_visible: bool,
    cursor_active_until: f32,
    prev_cursor_client: Option<(f64, f64)>,
    vision_enabled: bool,
    vision_available: bool,
    /// The current run was started with `RP_VISION`; keep that diagnostic
    /// override out of the persisted config.
    vision_override: bool,
    vision_next_at: f32,
    vision_region: Option<platform::WindowRect>,
    vision_monitor: Option<platform::WindowRect>,
    vision_job: Option<(
        VisionJobKind,
        std::sync::mpsc::Receiver<Result<vision::Frame, String>>,
    )>,
    chat_vision: Option<String>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            window: None,
            renderer: None,
            dragging: false,
            pressed_on_character: false,
            press_position: None,
            press_screen: None,
            drag_screen: None,
            last_cursor: None,
            modifiers: ModifiersState::default(),
            pointer_client: None,
            last_pointer: None,
            gaze_override: None,
            animation_started: None,
            last_tick: None,
            current_action: ACTION_IDLE,
            talking_auto: false,
            manual_action: false,
            ui: UiMode::None,
            chat_text: String::new(),
            last_character_click: None,
            partner: Partner::new(0.0),
            speech_override: None,
            expression_override: false,
            walk_until: 0.0,
            walk_direction: 0,
            walk_accum: 0.0,
            click_through: false,
            own_hwnd: None,
            autonomy: Autonomy::new(false, false),
            foreground: None,
            idle_seconds: None,
            fullscreen_active: false,
            keep_on_fullscreen: false,
            debug_context: false,
            last_context_poll: -1.0,
            last_context_label: None,
            capture_dir: None,
            next_capture_at: 1.2,
            capture_index: 0,
            perch_enabled: false,
            perch_scale: 1.0,
            perch_position: None,
            perch_target: None,
            perch_hwnd: None,
            perch_geometry: None,
            perch_hotkey_down: false,
            free_position: None,
            exit_after: None,
            config: Config::default(),
            autostart_enabled: false,
            tray: None,
            window_visible: true,
            cursor_active_until: 0.0,
            prev_cursor_client: None,
            vision_enabled: false,
            vision_available: false,
            vision_override: false,
            vision_next_at: f32::INFINITY,
            vision_region: None,
            vision_monitor: None,
            vision_job: None,
            chat_vision: None,
        }
    }
}

fn adaptive_frame_interval_ms(visible: bool, high_fps: bool) -> u64 {
    if !visible {
        // Overlay is hidden (tray or fullscreen app): skip rendering completely
        // and only wake 4x/sec to poll tray events and fullscreen exit.
        250
    } else if high_fps {
        // ~60 FPS while animating, interacting, dragging, speaking, or tracking cursor.
        16
    } else {
        // ~30 FPS during calm idle to keep integrated GPU & battery usage low.
        33
    }
}

fn in_character_area(x: f64, y: f64, width: f64, height: f64, scale: f32) -> bool {
    // The character is centered horizontally and anchored by the soles near the
    // bottom of the overlay. Scale the hit box with the perch scale so empty
    // space around a shrunken character stays click-through.
    let cx = width * 0.5;
    let feet = height * (581.0 / 640.0);
    let half_width = width * 0.22 * scale as f64;
    let top = feet - height * 0.80 * scale as f64;
    let bottom = feet + height * 0.03;
    x >= cx - half_width && x <= cx + half_width && y >= top && y <= bottom
}

fn normalized_pointer(x: f64, y: f64, width: f64, height: f64) -> Option<Vec2> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(Vec2::new(
        (x / width * 2.0 - 1.0).clamp(-1.0, 1.0) as f32,
        (y / height * 2.0 - 1.0).clamp(-1.0, 1.0) as f32,
    ))
}

fn parse_gaze(value: &str) -> Option<Vec2> {
    let (x, y) = value.split_once(',')?;
    let x = x.trim().parse::<f32>().ok()?;
    let y = y.trim().parse::<f32>().ok()?;
    Some(Vec2::new(x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0)))
}

/// Keep a saved position only when the overlay still overlaps a monitor, so
/// unplugging a display cannot strand the partner off-screen.
fn position_on_screen(window: &Window, position: PhysicalPosition<i32>) -> bool {
    let size = window.outer_size();
    let left = position.x;
    let top = position.y;
    let right = left + size.width as i32;
    let bottom = top + size.height as i32;
    window.available_monitors().any(|monitor| {
        let origin = monitor.position();
        let size = monitor.size();
        let m_left = origin.x;
        let m_top = origin.y;
        let m_right = m_left + size.width as i32;
        let m_bottom = m_top + size.height as i32;
        left < m_right && right > m_left && top < m_bottom && bottom > m_top
    })
}

/// Monitor currently holding the overlay, used as the vision capture fallback
/// before the first foreground-window poll.
fn overlay_monitor(window: &Window) -> Option<platform::WindowRect> {
    let monitor = window.current_monitor()?;
    let origin = monitor.position();
    let size = monitor.size();
    Some(platform::WindowRect {
        left: origin.x,
        top: origin.y,
        right: origin.x + size.width as i32,
        bottom: origin.y + size.height as i32,
    })
}

impl App {
    fn elapsed(&self) -> Option<f32> {
        self.animation_started
            .map(|started| started.elapsed().as_secs_f32())
    }

    fn cursor_position(&self) -> Option<(f64, f64)> {
        self.last_cursor
            .map(|position| (position.x, position.y))
            .or(self.pointer_client)
    }

    /// Cursor position in desktop coordinates. Client coordinates alone feed
    /// back into the drag delta when the window itself moves, so dragging uses
    /// the stable screen position instead.
    fn screen_position(&self, position: PhysicalPosition<f64>) -> Option<(f64, f64)> {
        let window = self.window.as_ref()?;
        let outer = window.outer_position().ok()?;
        Some((outer.x as f64 + position.x, outer.y as f64 + position.y))
    }

    fn ui_open(&self) -> bool {
        !matches!(self.ui, UiMode::None)
    }

    fn overlay_is_visible(&self) -> bool {
        self.window_visible && !(self.fullscreen_active && !self.keep_on_fullscreen)
    }

    fn stop_following(&mut self) {
        // The menu, settings, and chat are drawn at the overlay's normal size;
        // return from a scaled perch first so their hit boxes stay on screen.
        if self.perch_enabled {
            self.disable_perch(true);
        }
    }

    fn open_menu(&mut self, anchor: Vec2, now: f32) {
        self.stop_following();
        self.finish_walk(now);
        self.ui = UiMode::Menu {
            anchor,
            hover: None,
        };
        self.chat_text.clear();
        self.autonomy.defer(now, 3.0);
        self.click_through = false;
        tracing::debug!("context menu opened");
        self.push_ui(now);
    }

    fn open_settings(&mut self, now: f32) {
        self.stop_following();
        self.finish_walk(now);
        self.ui = UiMode::Settings { hover: None };
        self.chat_text.clear();
        self.autonomy.defer(now, 3.0);
        self.click_through = false;
        tracing::debug!("settings opened");
        self.push_ui(now);
    }

    fn open_chat(&mut self, now: f32) {
        self.stop_following();
        self.finish_walk(now);
        self.ui = UiMode::Chat;
        self.chat_text.clear();
        self.autonomy.defer(now, 3.0);
        self.click_through = false;
        if let Some(window) = &self.window {
            window.focus_window();
        }
        if self.vision_enabled && self.vision_available && self.partner.online() {
            // Capture while the user types; the send path stays non-blocking.
            self.begin_vision_capture(VisionJobKind::Chat);
        }
        tracing::debug!("chat opened");
        self.push_ui(now);
    }

    fn close_ui(&mut self, now: f32) {
        self.ui = UiMode::None;
        self.chat_text.clear();
        if matches!(self.vision_job, Some((VisionJobKind::Chat, _))) {
            self.vision_job = None;
        }
        self.chat_vision = None;
        self.autonomy.defer(now, 2.0);
        tracing::debug!("ui closed");
        self.push_ui(now);
    }

    fn activate_setting(&mut self, item: ui::SettingsItem, now: f32) {
        tracing::debug!(?item, "setting activated");
        match item {
            ui::SettingsItem::Language => {
                self.partner.toggle_language();
                self.partner.language_changed(now);
                if let Some(tray) = &self.tray {
                    tray.set_language(self.partner.language);
                }
                self.save_config();
            }
            ui::SettingsItem::Autonomy => {
                let enabled = !self.autonomy.enabled();
                self.autonomy.set_enabled(enabled);
                if !enabled {
                    self.finish_walk(now);
                }
                self.save_config();
            }
            ui::SettingsItem::Perch => self.toggle_perch(now),
            ui::SettingsItem::Vision => {
                if self.vision_available {
                    self.vision_enabled = !self.vision_enabled;
                    if self.vision_enabled {
                        // Let the user settle before the first observation.
                        self.vision_next_at = now + 30.0;
                    } else {
                        self.vision_job = None;
                        self.chat_vision = None;
                    }
                    self.save_config();
                    tracing::info!(enabled = self.vision_enabled, "screen vision changed");
                } else {
                    tracing::debug!("screen vision is not available on this platform");
                }
            }
            ui::SettingsItem::Autostart => {
                let desired = !self.autostart_enabled;
                match autostart::set_enabled(desired) {
                    Ok(()) => {
                        self.autostart_enabled = autostart::is_enabled();
                        tracing::info!(enabled = self.autostart_enabled, "autostart changed");
                    }
                    Err(err) => {
                        self.autostart_enabled = autostart::is_enabled();
                        tracing::warn!("failed to change autostart: {err:#}");
                    }
                }
            }
            ui::SettingsItem::Close => self.close_ui(now),
        }
        self.push_ui(now);
    }

    fn send_chat(&mut self, now: f32) {
        let text = std::mem::take(&mut self.chat_text);
        if text.trim().is_empty() {
            return;
        }
        tracing::debug!(chars = text.chars().count(), "chat sent");
        let vision_ready = self.vision_enabled && self.vision_available && self.partner.online();
        let screen = if vision_ready {
            if let Some(screen) = self.chat_vision.take() {
                Some(screen)
            } else {
                // The pre-capture is still running or failed; fall back to one
                // synchronous capture so the question still gets screen context.
                if matches!(self.vision_job, Some((VisionJobKind::Chat, _))) {
                    self.vision_job = None;
                }
                self.capture_screen()
            }
        } else {
            None
        };
        match screen {
            Some(screen) => self.partner.chat_with_screen(now, &text, Some(&screen)),
            None => self.partner.chat(now, &text),
        }
        if vision_ready && matches!(self.ui, UiMode::Chat) {
            // Prepare a fresh frame for the next question in this chat.
            self.begin_vision_capture(VisionJobKind::Chat);
        }
        self.autonomy.defer(now, 4.0);
    }

    fn push_ui(&mut self, now: f32) {
        let language = self.partner.language;
        let speech = if let Some(text) = &self.speech_override {
            Some((text.clone(), 1.0))
        } else {
            self.partner
                .speech(now)
                .map(|speech| (speech.text, speech.alpha))
        };
        let speaking = speech.is_some();
        // Automatically animate VTuber talking gestures whenever she speaks while idle.
        if !self.manual_action {
            if speaking && self.current_action == ACTION_IDLE && !self.talking_auto {
                self.talking_auto = true;
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_action(ACTION_TALK, now);
                }
            } else if (!speaking || self.current_action != ACTION_IDLE) && self.talking_auto {
                self.talking_auto = false;
                if self.current_action == ACTION_IDLE
                    && let Some(renderer) = &mut self.renderer
                {
                    renderer.set_action(ACTION_IDLE, now);
                }
            }
        }

        let action_expression = match self.current_action {
            ACTION_WAVE => Some(Expression::Wink),
            ACTION_DANCE => Some(Expression::Excited),
            ACTION_LOOK => Some(Expression::Thinking),
            ACTION_CHEER => Some(Expression::Excited),
            ACTION_STRETCH => Some(Expression::Sleepy),
            ACTION_SHY => Some(Expression::Shy),
            _ => None,
        };
        let expression = (!self.expression_override).then(|| {
            if self.partner.has_active_expression_hold(now) {
                self.partner.expression(now)
            } else {
                action_expression.unwrap_or_else(|| self.partner.expression(now))
            }
        });
        let (menu, menu_hover, settings, settings_hover, chat_open) = match self.ui {
            UiMode::None => (None, None, false, None, false),
            UiMode::Menu { anchor, hover } => (Some(anchor), hover, false, None, false),
            UiMode::Settings { hover } => (None, None, true, hover, false),
            UiMode::Chat => (None, None, false, None, true),
        };
        let caret = ((now * 1.8) as i32) % 2 == 0;
        let chat_text = chat_open.then(|| self.chat_text.clone());
        let autonomy = self.autonomy.enabled();
        let perch = self.perch_enabled;
        let online = self.partner.online();

        let Some(renderer) = &mut self.renderer else {
            return;
        };
        renderer.set_language(language);
        match speech {
            Some((text, alpha)) => renderer.set_speech(Some(text), alpha),
            None => renderer.set_speech(None, 0.0),
        }
        if let Some(expression) = expression {
            renderer.set_expression(expression, 1.0);
        }
        renderer.set_menu(menu, menu_hover);
        renderer.set_settings(settings, settings_hover);
        renderer.set_chat(chat_text, caret);
        renderer.set_ui_status(
            autonomy,
            perch,
            self.vision_enabled,
            self.vision_available,
            self.autostart_enabled,
            online,
        );
    }

    fn save_config(&mut self) {
        self.config.language = self.partner.language;
        self.config.autonomy = self.autonomy.enabled();
        self.config.perch = self.perch_enabled;
        if !self.vision_override {
            self.config.vision = self.vision_enabled;
        }
        self.config.partner = self.partner.snapshot();
        if let Some(position) = self.free_position {
            self.config.window = Some([position.x, position.y]);
        }
        if let Err(err) = self.config.save() {
            tracing::warn!("failed to save config: {err:#}");
        }
    }

    fn quit(&mut self, event_loop: &ActiveEventLoop) {
        self.save_config();
        event_loop.exit();
    }

    /// Region and monitor to capture: the last real work window, falling back
    /// to the overlay's monitor before the first foreground poll.
    fn screen_capture_region(
        &self,
    ) -> (Option<platform::WindowRect>, Option<platform::WindowRect>) {
        let monitor = self.vision_monitor.or_else(|| {
            self.window
                .as_ref()
                .and_then(|window| overlay_monitor(window))
        });
        (self.vision_region, monitor)
    }

    fn begin_vision_capture(&mut self, kind: VisionJobKind) {
        if !self.vision_available {
            return;
        }
        if kind == VisionJobKind::Chat {
            self.chat_vision = None;
        }
        let (region, monitor) = self.screen_capture_region();
        self.vision_job = Some((kind, vision::capture_async(region, monitor)));
    }

    /// Capture the active work window synchronously. Only used as a fallback
    /// when the pre-chat capture is not ready.
    fn capture_screen(&self) -> Option<String> {
        if !self.vision_available {
            return None;
        }
        let (region, monitor) = self.screen_capture_region();
        match vision::capture(region, monitor) {
            Ok(frame) => {
                tracing::debug!(
                    width = frame.width,
                    height = frame.height,
                    bytes = frame.data_url.len(),
                    "screen attached to LLM request"
                );
                Some(frame.data_url)
            }
            Err(err) => {
                tracing::warn!("screen capture failed: {err}");
                None
            }
        }
    }

    fn poll_vision_capture(&mut self, now: f32) {
        let received = self
            .vision_job
            .as_ref()
            .map(|(_, receiver)| receiver.try_recv());
        let Some(received) = received else {
            return;
        };
        match received {
            Ok(Ok(frame)) => {
                let Some((kind, _)) = self.vision_job.take() else {
                    return;
                };
                match kind {
                    VisionJobKind::Chat => {
                        if matches!(self.ui, UiMode::Chat) {
                            tracing::debug!(
                                width = frame.width,
                                height = frame.height,
                                bytes = frame.data_url.len(),
                                "screen pre-captured for chat"
                            );
                            self.chat_vision = Some(frame.data_url);
                        }
                    }
                    VisionJobKind::Observe => {
                        let idle_too_long = self.idle_seconds.is_some_and(|idle| idle > 120.0);
                        if self.vision_enabled
                            && self.partner.can_observe()
                            && !self.ui_open()
                            && !self.dragging
                            && !self.fullscreen_active
                            && self.window_visible
                            && self.partner.speech(now).is_none()
                            && !idle_too_long
                            && self.partner.observe_screen(now, &frame.data_url)
                        {
                            tracing::info!("partner is observing the screen");
                        }
                    }
                }
            }
            Ok(Err(err)) => {
                self.vision_job = None;
                tracing::warn!("screen capture failed: {err}");
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.vision_job = None;
            }
        }
    }

    /// Occasionally let the partner look at the active window and comment.
    /// Kept sparse and opt-in: at most once every four minutes, only while the
    /// user is present and the overlay is idle.
    fn maybe_observe_screen(&mut self, now: f32) {
        if !self.vision_enabled
            || !self.vision_available
            || !self.partner.can_observe()
            || self.vision_job.is_some()
            || now < self.vision_next_at
            || self.ui_open()
            || self.dragging
            || self.fullscreen_active
            || !self.window_visible
            || self.partner.speech(now).is_some()
            || self.idle_seconds.is_some_and(|idle| idle > 120.0)
        {
            return;
        }
        self.vision_next_at = now + 240.0;
        self.begin_vision_capture(VisionJobKind::Observe);
    }

    fn set_window_visible(&mut self, visible: bool, now: f32) {
        if self.window_visible == visible {
            return;
        }
        if !visible {
            self.finish_walk(now);
            if self.ui_open() {
                self.close_ui(now);
            }
            self.vision_job = None;
            self.chat_vision = None;
        }
        if let Some(window) = &self.window {
            window.set_visible(visible);
        }
        self.window_visible = visible;
        if visible {
            if let Some(renderer) = &mut self.renderer {
                renderer.on_resumed_visibility();
            }
        } else {
            self.last_cursor = None;
            self.pointer_client = None;
        }
        tracing::info!(visible, "overlay visibility changed from tray");
    }

    /// Poll the tray once per frame. Returns `true` when the app should exit.
    fn poll_tray(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(command) = self.tray.as_ref().and_then(Tray::poll) else {
            return false;
        };
        let now = self.elapsed().unwrap_or(0.0);
        match command {
            tray::Command::Toggle => self.set_window_visible(!self.window_visible, now),
            tray::Command::Settings => {
                self.set_window_visible(true, now);
                self.open_settings(now);
            }
            tray::Command::Quit => {
                self.quit(event_loop);
                return true;
            }
        }
        false
    }

    /// Stop following the active window. `restore_free` puts the overlay back
    /// where it was before perch mode started; dragging uses `false` because the
    /// user is already moving it.
    fn disable_perch(&mut self, restore_free: bool) {
        let was_enabled = self.perch_enabled;
        self.perch_enabled = false;
        self.perch_target = None;
        self.perch_position = None;
        self.perch_hwnd = None;
        self.perch_geometry = None;
        self.perch_scale = 1.0;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_perch(false, 1.0);
        }
        if restore_free && let (Some(window), Some(position)) = (&self.window, self.free_position) {
            window.set_outer_position(position);
        }
        if was_enabled {
            tracing::info!(restore_free, "perch disabled");
        }
    }

    /// Leave the perch but keep perch mode enabled, returning to the free spot.
    /// Used when the active window is maximized, minimized, or too close to the
    /// top of its monitor.
    fn suspend_perch(&mut self, window: &Window) {
        if self.perch_target.take().is_none() {
            return;
        }
        self.perch_position = None;
        self.perch_hwnd = None;
        self.perch_scale = 1.0;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_perch(false, 1.0);
        }
        if let Some(free) = self.free_position {
            window.set_outer_position(free);
        }
        tracing::debug!("perch suspended");
    }

    fn toggle_perch(&mut self, now: f32) {
        if self.perch_enabled {
            self.disable_perch(true);
            self.save_config();
            self.push_ui(now);
            return;
        }
        self.finish_walk(now);
        self.free_position = self
            .window
            .as_ref()
            .and_then(|window| window.outer_position().ok());
        self.perch_enabled = true;
        self.perch_position = None;
        self.perch_target = None;
        self.perch_hwnd = None;
        tracing::info!("perch enabled");
        self.save_config();
        self.push_ui(now);
    }

    /// Follow the active window's top edge. Geometry is polled every tick so a
    /// window being dragged carries the character with it; the process/title
    /// query used by autonomy stays on its slower cadence.
    fn update_perch(&mut self, window: &Window, overlay: (f64, f64)) {
        if !self.perch_enabled
            || self.ui_open()
            || self.dragging
            || self.pressed_on_character
            || self.current_action == ACTION_WALK
        {
            return;
        }
        if overlay.0 <= 0.0 || overlay.1 <= 0.0 {
            return;
        }

        self.perch_geometry = platform::foreground_geometry();
        let Some(geometry) = self.perch_geometry.as_ref().map(|geometry| {
            (
                geometry.hwnd,
                geometry.shell,
                geometry.popup,
                geometry.fullscreen,
                geometry.rect,
                geometry.monitor,
            )
        }) else {
            return;
        };
        let (hwnd, shell, popup, fullscreen, rect, monitor) = geometry;
        // Clicking the character makes our own window foreground, and a
        // fullscreen app hides the overlay entirely; in both cases keep the
        // current perch.
        if Some(hwnd) == self.own_hwnd || fullscreen {
            return;
        }
        if shell || popup {
            // Menus and the taskbar briefly take focus. Keep the last perch,
            // but drop it if the perched window was minimized or closed while
            // the menu was open.
            if self
                .perch_hwnd
                .is_some_and(|perched| !platform::window_available(perched))
            {
                self.suspend_perch(window);
            }
            return;
        }
        let (Some(rect), Some(monitor)) = (rect, monitor) else {
            self.suspend_perch(window);
            return;
        };

        let Some(target) = perch::placement(rect, monitor, overlay) else {
            // Maximized or too close to the top: return to the free position,
            // but keep perch mode enabled so it resumes on the next window.
            self.suspend_perch(window);
            return;
        };
        self.perch_target = Some(target);

        if self.perch_hwnd != Some(hwnd) {
            // A new active window: snap instead of gliding across the desktop.
            self.perch_hwnd = Some(hwnd);
            self.perch_position = Some((target.x, target.y));
            window.set_outer_position(PhysicalPosition::new(
                target.x.round() as i32,
                target.y.round() as i32,
            ));
        } else {
            let current = self.perch_position.unwrap_or((target.x, target.y));
            // Time-based smoothing at roughly 30 Hz: a window drag carries the
            // character with a short, natural lag.
            let factor = 1.0 - (-10.0f64 / 30.0).exp();
            let next = (
                current.0 + (target.x - current.0) * factor,
                current.1 + (target.y - current.1) * factor,
            );
            self.perch_position = Some(next);
            let x = next.0.round() as i32;
            let y = next.1.round() as i32;
            let current_position = window
                .outer_position()
                .ok()
                .map(|position| (position.x, position.y));
            if current_position != Some((x, y)) {
                window.set_outer_position(PhysicalPosition::new(x, y));
            }
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.set_perch(true, target.scale);
        }
        self.perch_scale = target.scale;
    }

    fn walk_bounds(window: &Window) -> Option<(i32, i32)> {
        let monitor = window.current_monitor()?;
        let origin = monitor.position();
        let size = monitor.size();
        let overlay = window.outer_size();
        let min = origin.x;
        let max = origin.x + size.width as i32 - overlay.width as i32;
        Some((min, max.max(min)))
    }

    fn begin_walk(&mut self, duration: f32, now: f32) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some((min, max)) = Self::walk_bounds(&window) else {
            return;
        };
        if max <= min {
            return;
        }
        let position = window
            .outer_position()
            .unwrap_or(PhysicalPosition::new(min, 0));
        let left_space = position.x - min;
        let right_space = max - position.x;
        self.walk_direction = if left_space > right_space { -1 } else { 1 };
        self.walk_accum = 0.0;
        self.walk_until = now + duration.max(0.5);
        self.current_action = ACTION_WALK;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_action(ACTION_WALK, now);
            renderer.set_facing(self.walk_direction);
        }
        tracing::info!(
            direction = self.walk_direction,
            duration,
            x = position.x,
            min,
            max,
            "autonomous walk started"
        );
    }

    fn finish_walk(&mut self, now: f32) {
        if self.current_action == ACTION_WALK || self.walk_until > 0.0 {
            let x = self
                .window
                .as_ref()
                .and_then(|window| window.outer_position().ok())
                .map(|position| position.x);
            tracing::info!(x, "autonomous walk finished");
            self.current_action = ACTION_IDLE;
            self.walk_until = 0.0;
            self.walk_direction = 0;
            self.walk_accum = 0.0;
            if let Some(renderer) = &mut self.renderer {
                renderer.set_action(ACTION_IDLE, now);
                renderer.set_facing(0);
            }
            self.free_position = self
                .window
                .as_ref()
                .and_then(|window| window.outer_position().ok());
            self.save_config();
            self.autonomy.defer(now, 4.0);
        }
    }

    fn set_idle(&mut self, now: f32) {
        self.current_action = ACTION_IDLE;
        self.walk_until = 0.0;
        self.walk_direction = 0;
        self.walk_accum = 0.0;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_action(ACTION_IDLE, now);
            renderer.set_facing(0);
        }
        self.free_position = self
            .window
            .as_ref()
            .and_then(|window| window.outer_position().ok());
    }

    fn update_walk(&mut self, window: &Window, now: f32, dt: f64) {
        if self.current_action != ACTION_WALK {
            return;
        }
        if self.manual_action {
            return;
        }
        if now >= self.walk_until || self.ui_open() || self.dragging {
            self.finish_walk(now);
            return;
        }
        let Some((min, max)) = Self::walk_bounds(window) else {
            self.finish_walk(now);
            return;
        };
        if max <= min {
            self.finish_walk(now);
            return;
        }
        let Ok(position) = window.outer_position() else {
            self.finish_walk(now);
            return;
        };
        self.walk_accum += self.walk_direction as f64 * 108.0 * dt;
        let whole = self.walk_accum.trunc();
        if whole == 0.0 {
            return;
        }
        self.walk_accum -= whole;
        let next = (position.x as f64 + whole).round() as i32;
        let clamped = next.clamp(min, max);
        if clamped != position.x {
            window.set_outer_position(PhysicalPosition::new(clamped, position.y));
        }
        if clamped <= min || clamped >= max {
            self.finish_walk(now);
        }
    }

    fn apply_decision(&mut self, decision: Decision, now: f32) {
        match decision {
            Decision::Action(action) => {
                self.walk_until = 0.0;
                self.walk_direction = 0;
                self.walk_accum = 0.0;
                self.current_action = action;
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_action(action, now);
                    renderer.set_facing(0);
                }
                tracing::debug!(action, "autonomy action");
            }
            Decision::Walk { duration } => self.begin_walk(duration, now),
            Decision::Idle => {
                // The scheduler's walk timer and the app's walk timer expire at
                // the same moment. Finish explicitly so the end position is
                // stored and the next walk can choose a fresh direction.
                if self.current_action == ACTION_WALK {
                    self.finish_walk(now);
                } else {
                    self.set_idle(now);
                }
            }
        }
    }

    /// Poll desktop state and drive gaze, click-through, autonomy, and the
    /// partner. Called from `about_to_wait` at roughly 30 Hz.
    fn tick(&mut self) {
        let Some(now) = self.elapsed() else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        let (width, height) = (size.width as f64, size.height as f64);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let dt = self
            .last_tick
            .map(|last| (now - last).clamp(0.0, 0.1) as f64)
            .unwrap_or(0.0);
        self.last_tick = Some(now);

        let visible = self.overlay_is_visible();

        // Global Ctrl+Alt+P toggle. The overlay rarely has keyboard focus, so
        // poll the keys and toggle only on the rising edge.
        let hotkey = platform::perch_hotkey_down();
        if hotkey && !self.perch_hotkey_down {
            self.toggle_perch(now);
        }
        self.perch_hotkey_down = hotkey;

        let mut pointer = None;
        if visible {
            // Follow the active window before sampling the cursor: moving the
            // overlay changes the cursor's client coordinates.
            self.update_perch(&window, (width, height));

            let client = if platform::GLOBAL_CURSOR {
                platform::cursor_client_position(&window)
            } else {
                None
            };
            if let Some(position) = client {
                if self
                    .prev_cursor_client
                    .is_none_or(|(px, py)| (position.0 - px).abs() + (position.1 - py).abs() > 1.5)
                {
                    self.cursor_active_until = now + 0.85;
                    self.prev_cursor_client = Some(position);
                }
                self.pointer_client = Some(position);
            }

            pointer = if let Some(gaze) = self.gaze_override {
                Some(gaze)
            } else if platform::GLOBAL_CURSOR {
                self.pointer_client
                    .and_then(|(x, y)| normalized_pointer(x, y, width, height))
            } else {
                self.last_pointer
            };

            if let Some(renderer) = &mut self.renderer {
                renderer.set_idle_time(now);
                if platform::GLOBAL_CURSOR || self.gaze_override.is_some() {
                    renderer.set_pointer(pointer);
                }
            }

            // The whole window is interactive while a panel is open or the window
            // is being dragged. Otherwise only the character's bounding box is.
            let interactive = !platform::GLOBAL_CURSOR
                || self.ui_open()
                || self.dragging
                || self.pressed_on_character
                || self
                    .pointer_client
                    .is_none_or(|(x, y)| in_character_area(x, y, width, height, self.perch_scale));
            let actual = platform::set_click_through(&window, !interactive);
            if actual != self.click_through {
                tracing::debug!("click-through={actual}");
                self.click_through = actual;
            }
        }

        // Window/process/idle queries are comparatively expensive, so poll
        // them twice per second instead of every frame.
        if self.last_context_poll < 0.0 || now - self.last_context_poll >= 0.5 {
            self.last_context_poll = now;
            self.idle_seconds = platform::idle_seconds();
            self.foreground = platform::foreground_window();
            if self.vision_enabled
                && self.vision_available
                && let Some(geometry) = platform::foreground_geometry()
                && Some(geometry.hwnd) != self.own_hwnd
                && !geometry.shell
                && !geometry.popup
            {
                // Remember the last real work window even while the overlay is
                // focused, so opening chat does not send a picture of itself.
                if geometry.rect.is_some() {
                    self.vision_region = geometry.rect;
                }
                if geometry.monitor.is_some() {
                    self.vision_monitor = geometry.monitor;
                }
            }
            let fullscreen = self.foreground.as_ref().is_some_and(|foreground| {
                foreground.fullscreen && Some(foreground.hwnd) != self.own_hwnd
            });
            if fullscreen != self.fullscreen_active {
                self.fullscreen_active = fullscreen;
                if !self.keep_on_fullscreen {
                    window.set_visible(!fullscreen);
                    if fullscreen {
                        self.last_cursor = None;
                    } else if let Some(renderer) = &mut self.renderer {
                        renderer.on_resumed_visibility();
                    }
                    tracing::info!(
                        fullscreen,
                        visible = !fullscreen,
                        "overlay visibility changed"
                    );
                }
            }
            if self.debug_context {
                let label = self.foreground.as_ref().map(|foreground| {
                    format!(
                        "{} | {} | fullscreen={}",
                        foreground.process, foreground.title, foreground.fullscreen
                    )
                });
                if label != self.last_context_label {
                    tracing::info!("foreground: {label:?}");
                    self.last_context_label = label;
                }
            }
        }

        let busy =
            self.ui_open() || self.dragging || self.fullscreen_active || !self.window_visible;
        self.poll_vision_capture(now);
        let foreground_process = self.foreground.as_ref().map(|f| f.process.clone());
        self.partner.tick(PartnerContext {
            now,
            idle_seconds: self.idle_seconds,
            foreground_process: foreground_process.as_deref(),
            busy,
        });
        self.maybe_observe_screen(now);
        self.push_ui(now);

        if !self.manual_action {
            let decision = {
                let foreground = self
                    .foreground
                    .as_ref()
                    .filter(|foreground| Some(foreground.hwnd) != self.own_hwnd);
                let context = AutonomyContext {
                    now,
                    current_action: self.current_action,
                    ui_open: self.ui_open(),
                    dragging: self.dragging,
                    can_walk: !self.perch_enabled
                        && !self.ui_open()
                        && !self.dragging
                        && self.window_visible,
                    pointer,
                    idle_seconds: self.idle_seconds,
                    foreground,
                    fullscreen: self.fullscreen_active,
                };
                self.autonomy.update(&context)
            };
            if let Some(decision) = decision {
                self.apply_decision(decision, now);
            }
            self.update_walk(&window, now, dt);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        // Read persisted state before the window appears. Env diagnostics still
        // win for the current run, but normal startup follows the config file.
        let config = Config::load();

        let attributes = Window::default_attributes()
            .with_title("RustPartner")
            .with_decorations(false)
            .with_resizable(true)
            .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
            .with_position(winit::dpi::LogicalPosition::new(200.0, 160.0))
            // Render the character at a larger physical size for sharper edges/details.
            .with_inner_size(winit::dpi::PhysicalSize::new(640, 640));

        // On Windows we use a DirectComposition-backed swapchain (see renderer).
        // For that to be transparent, the window must NOT use `with_transparent(true)`
        // (which adds an opaque DWM backdrop) and instead must drop the redirection
        // bitmap. On Linux, the compositor handles alpha via `with_transparent(true)`.
        #[cfg(target_os = "windows")]
        let attributes = attributes.with_no_redirection_bitmap(true);
        #[cfg(not(target_os = "windows"))]
        let attributes = attributes.with_transparent(true);

        let window = match event_loop.create_window(attributes) {
            Ok(window) => std::sync::Arc::new(window),
            Err(err) => {
                tracing::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };

        if let Some([x, y]) = config.window
            && position_on_screen(&window, PhysicalPosition::new(x, y))
        {
            window.set_outer_position(PhysicalPosition::new(x, y));
        }

        let model_path = std::env::var("RP_MODEL")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                let v2 = root.join("assets/models/aemeath_v2.glb");
                if v2.exists() {
                    v2
                } else {
                    root.join("assets/models/aemeath_idle_hq.glb")
                }
            });

        match pollster::block_on(Renderer::new(window.clone(), &model_path)) {
            Ok(mut renderer) => {
                let action_env = std::env::var("RP_ACTION").ok();
                let mut initial_action = ACTION_IDLE;
                if let Some(value) = &action_env
                    && let Ok(id) = value.parse::<u32>()
                    && id <= ACTION_SHY
                {
                    renderer.set_action(id, 0.0);
                    initial_action = id;
                }

                let gaze_override = std::env::var("RP_GAZE")
                    .ok()
                    .and_then(|value| parse_gaze(&value));
                if let Some(gaze) = gaze_override {
                    renderer.set_pointer(Some(gaze));
                }

                let capture_dir = std::env::var_os("RP_CAPTURE_DIR").map(PathBuf::from);
                let diagnostics = action_env.is_some()
                    || capture_dir.is_some()
                    || gaze_override.is_some()
                    || std::env::var_os("RP_EXPRESSION").is_some();
                let autonomy_enabled = match std::env::var("RP_AUTONOMY").as_deref() {
                    Ok("0") | Ok("off") => false,
                    Ok("1") | Ok("on") => true,
                    _ => !diagnostics && config.autonomy,
                };
                let autonomy_fast = std::env::var_os("RP_AUTONOMY_FAST").is_some();
                self.autonomy = Autonomy::new(autonomy_enabled, autonomy_fast);
                self.keep_on_fullscreen = std::env::var_os("RP_NO_HIDE_FULLSCREEN").is_some();
                self.debug_context = std::env::var_os("RP_DEBUG_CONTEXT").is_some();
                self.perch_enabled = match std::env::var("RP_PERCH").as_deref() {
                    Ok("0") | Ok("off") => false,
                    Ok("1") | Ok("on") => true,
                    _ => config.perch,
                };
                self.exit_after = std::env::var("RP_EXIT_AFTER")
                    .ok()
                    .and_then(|value| value.parse::<f32>().ok());
                self.free_position = window.outer_position().ok();
                self.own_hwnd = platform::hwnd(&window);
                self.current_action = initial_action;
                self.manual_action = action_env.is_some();
                self.gaze_override = gaze_override;
                self.capture_dir = capture_dir;
                self.speech_override = std::env::var("RP_SPEECH").ok();
                self.expression_override = std::env::var_os("RP_EXPRESSION").is_some();
                let language = Language::env_override().unwrap_or(config.language);
                self.partner = Partner::new_with_language(0.0, language);
                self.partner.restore(&config.partner, 0.0);
                self.vision_available = vision::SUPPORTED;
                let vision_env = std::env::var("RP_VISION");
                self.vision_override =
                    matches!(vision_env.as_deref(), Ok("0" | "off" | "1" | "on"));
                self.vision_enabled = match vision_env.as_deref() {
                    Ok("0") | Ok("off") => false,
                    Ok("1") | Ok("on") => self.vision_available,
                    _ => self.vision_available && config.vision,
                };
                self.vision_next_at = 75.0;
                self.vision_region = None;
                self.vision_monitor = None;
                self.vision_job = None;
                self.chat_vision = None;
                self.autostart_enabled = autostart::is_enabled();
                if self.autostart_enabled
                    && let Err(err) = autostart::set_enabled(true)
                {
                    // Refresh the command in case the executable moved.
                    tracing::warn!("failed to refresh autostart entry: {err:#}");
                }
                self.config = config;
                self.tray = Tray::new(self.partner.language);
                self.animation_started = Some(Instant::now());
                self.next_capture_at = 1.2;
                self.capture_index = 0;
                self.last_context_poll = -1.0;
                self.last_context_label = None;

                // Diagnostics can open a panel without simulating a click.
                if std::env::var_os("RP_MENU").is_some() {
                    self.ui = UiMode::Menu {
                        anchor: Vec2::new(420.0, 150.0),
                        hover: None,
                    };
                } else if std::env::var_os("RP_SETTINGS").is_some() {
                    self.ui = UiMode::Settings { hover: None };
                } else if std::env::var_os("RP_CHAT").is_some()
                    || std::env::var_os("RP_CHAT_TEXT").is_some()
                {
                    self.ui = UiMode::Chat;
                    self.chat_text = std::env::var("RP_CHAT_TEXT").unwrap_or_default();
                }

                self.renderer = Some(renderer);
                self.window = Some(window);
                tracing::info!(
                    autonomy = self.autonomy.enabled(),
                    perch = self.perch_enabled,
                    vision = self.vision_enabled,
                    llm = self.partner.online(),
                    "desktop integration ready"
                );
            }
            Err(err) => {
                tracing::error!("failed to init renderer: {err:?}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => self.quit(event_loop),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
                self.click_through = false;
                self.last_cursor = None;
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed || event.repeat {
                    return;
                }
                let now = self.elapsed().unwrap_or(0.0);
                if matches!(event.logical_key, Key::Named(NamedKey::F12)) {
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    if let Some(renderer) = &mut self.renderer {
                        renderer.request_screenshot(
                            PathBuf::from("screenshots").join(format!("rustpartner_{stamp}.bmp")),
                        );
                    }
                    return;
                }

                if matches!(self.ui, UiMode::Chat) {
                    match &event.logical_key {
                        Key::Named(NamedKey::Escape) => self.close_ui(now),
                        Key::Named(NamedKey::Enter) => self.send_chat(now),
                        Key::Named(NamedKey::Backspace) => {
                            self.chat_text.pop();
                        }
                        Key::Named(NamedKey::Space) => {
                            self.append_chat_char(' ');
                        }
                        Key::Character(text)
                            if !self.modifiers.control_key() && !self.modifiers.alt_key() =>
                        {
                            for c in text.chars() {
                                self.append_chat_char(c);
                            }
                        }
                        _ => {}
                    }
                    return;
                }

                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if self.ui_open() {
                            self.close_ui(now);
                        } else {
                            self.quit(event_loop);
                        }
                    }
                    Key::Named(NamedKey::Enter) if !self.ui_open() => {
                        self.open_chat(now);
                    }
                    Key::Character(text)
                        if !self.modifiers.control_key()
                            && !self.modifiers.alt_key()
                            && text.as_str().eq_ignore_ascii_case("p") =>
                    {
                        // Ctrl+Alt+P is handled globally in `tick`; ignore the
                        // local event so the toggle does not fire twice.
                        self.toggle_perch(now);
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_client = Some((position.x, position.y));
                let screen = self.screen_position(position);
                let window_size = self
                    .window
                    .as_ref()
                    .map(|window| window.inner_size())
                    .unwrap_or_default();
                if let UiMode::Menu { anchor, hover } = &mut self.ui {
                    *hover = ui::menu_item_at(
                        position.x as f32,
                        position.y as f32,
                        *anchor,
                        window_size.width,
                        window_size.height,
                    );
                }
                if let UiMode::Settings { hover } = &mut self.ui {
                    *hover = ui::settings_item_at(
                        position.x as f32,
                        position.y as f32,
                        window_size.width,
                        window_size.height,
                    );
                }
                if self.ui_open() {
                    self.last_cursor = Some(position);
                    return;
                }

                if self.gaze_override.is_none() {
                    if let Some(pointer) = normalized_pointer(
                        position.x,
                        position.y,
                        window_size.width as f64,
                        window_size.height as f64,
                    ) {
                        self.last_pointer = Some(pointer);
                        if let Some(renderer) = &mut self.renderer {
                            renderer.set_pointer(Some(pointer));
                        }
                    }
                }

                if self.pressed_on_character
                    && !self.dragging
                    && let Some((start_x, start_y)) = self.press_position
                {
                    let dx = position.x - start_x;
                    let dy = position.y - start_y;
                    if dx * dx + dy * dy > 25.0 {
                        self.dragging = true;
                        self.drag_screen = self.press_screen.or(screen);
                        // Grabbing the character takes manual control: stop
                        // following the active window, but do not snap back to
                        // the free position while the user is already dragging.
                        if self.perch_enabled {
                            self.disable_perch(false);
                        }
                        let now = self.elapsed().unwrap_or(0.0);
                        self.finish_walk(now);
                        self.partner.drag_start(now);
                        if let Some(renderer) = &mut self.renderer {
                            renderer.set_drag_state(true, Vec2::ZERO);
                        }
                        self.autonomy.defer(now, 5.0);
                        tracing::debug!("drag started");
                    }
                }

                if self.dragging
                    && let (Some(window), Some(current)) = (&self.window, screen)
                {
                    let last = self.drag_screen.unwrap_or(current);
                    let dx = current.0 - last.0;
                    let dy = current.1 - last.1;
                    if dx != 0.0 || dy != 0.0 {
                        if let Ok(current) = window.outer_position() {
                            window.set_outer_position(PhysicalPosition::new(
                                current.x + dx as i32,
                                current.y + dy as i32,
                            ));
                        }
                        if let Some(renderer) = &mut self.renderer {
                            renderer.set_drag_state(true, Vec2::new(dx as f32, dy as f32));
                        }
                        self.drag_screen = Some(current);
                    }
                }
                self.last_cursor = Some(position);
            }
            WindowEvent::CursorLeft { .. } => {
                if !self.dragging {
                    self.last_cursor = None;
                    self.pressed_on_character = false;
                    self.press_position = None;
                    self.press_screen = None;
                    self.drag_screen = None;
                }
                if let UiMode::Menu { hover, .. } = &mut self.ui {
                    *hover = None;
                }
                if let UiMode::Settings { hover } = &mut self.ui {
                    *hover = None;
                }
                if !platform::GLOBAL_CURSOR {
                    self.last_pointer = None;
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_pointer(None);
                    }
                }
            }
            WindowEvent::Focused(false) => {
                // Typing into a hidden overlay would be confusing; keep the
                // menu and settings open, but drop the chat input.
                if matches!(self.ui, UiMode::Chat) {
                    let now = self.elapsed().unwrap_or(0.0);
                    self.close_ui(now);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let now = self.elapsed().unwrap_or(0.0);
                if self.on_left_button(state == ElementState::Pressed, now) {
                    self.quit(event_loop);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                if state == ElementState::Pressed {
                    let now = self.elapsed().unwrap_or(0.0);
                    self.on_right_button(now);
                }
            }
            WindowEvent::RedrawRequested => {
                let elapsed = self.elapsed().unwrap_or(0.0);
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_idle_time(elapsed);
                }
                if let Some(dir) = self.capture_dir.clone()
                    && elapsed >= self.next_capture_at
                    && self.capture_index < 14
                {
                    if let Some(renderer) = &mut self.renderer {
                        renderer.request_screenshot(
                            dir.join(format!("frame_{:03}.bmp", self.capture_index)),
                        );
                    }
                    self.capture_index += 1;
                    self.next_capture_at += 0.12;
                }
                let Some(renderer) = &mut self.renderer else {
                    return;
                };
                match renderer.render() {
                    RenderStatus::Rendered | RenderStatus::Skipped => {}
                    RenderStatus::Reconfigure => {
                        if let Some(window) = &self.window {
                            let size = window.inner_size();
                            renderer.resize(size.width, size.height);
                        }
                    }
                    RenderStatus::Failed => self.quit(event_loop),
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        if let (Some(limit), Some(now)) = (self.exit_after, self.elapsed())
            && now >= limit
        {
            self.quit(event_loop);
            return;
        }
        if self.poll_tray(event_loop) {
            return;
        }
        self.tick();
        let now = self.elapsed().unwrap_or(0.0);
        let visible = self.overlay_is_visible();
        let motion_active = self
            .renderer
            .as_ref()
            .is_some_and(Renderer::is_motion_active);
        let high_fps = motion_active
            || self.ui_open()
            || self.dragging
            || self.capture_dir.is_some()
            || now < self.cursor_active_until;
        if visible && let Some(window) = &self.window {
            window.request_redraw();
        }
        let interval_ms = adaptive_frame_interval_ms(visible, high_fps);
        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            Instant::now() + std::time::Duration::from_millis(interval_ms),
        ));
    }
}

impl App {
    fn append_chat_char(&mut self, c: char) {
        if self.chat_text.chars().count() >= 180 {
            return;
        }
        if c.is_ascii_graphic() || c == ' ' || c == '\u{2665}' {
            self.chat_text.push(c);
        }
    }

    /// Returns true when the user chose Quit from the context menu.
    fn on_left_button(&mut self, pressed: bool, now: f32) -> bool {
        let Some(position) = self.cursor_position() else {
            return false;
        };
        let Some(window) = self.window.clone() else {
            return false;
        };
        let size = window.inner_size();
        let (width, height) = (size.width, size.height);

        if pressed {
            match self.ui {
                UiMode::Menu { anchor, .. } => {
                    if let Some(item) = ui::menu_item_at(
                        position.0 as f32,
                        position.1 as f32,
                        anchor,
                        width,
                        height,
                    ) {
                        match item {
                            ui::MenuItem::Chat => self.open_chat(now),
                            ui::MenuItem::Settings => self.open_settings(now),
                            ui::MenuItem::Quit => return true,
                        }
                    } else {
                        self.close_ui(now);
                    }
                    self.pressed_on_character = false;
                    self.press_position = None;
                    self.press_screen = None;
                    self.drag_screen = None;
                    self.dragging = false;
                    self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                }
                UiMode::Settings { .. } => {
                    if let Some(item) =
                        ui::settings_item_at(position.0 as f32, position.1 as f32, width, height)
                    {
                        self.activate_setting(item, now);
                    } else {
                        self.close_ui(now);
                    }
                    self.pressed_on_character = false;
                    self.press_position = None;
                    self.press_screen = None;
                    self.drag_screen = None;
                    self.dragging = false;
                    self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                }
                UiMode::Chat => {
                    let rect = ui::chat_rect(width, height);
                    if rect.contains(position.0 as f32, position.1 as f32) {
                        window.focus_window();
                    } else {
                        self.close_ui(now);
                    }
                    self.pressed_on_character = false;
                    self.press_position = None;
                    self.press_screen = None;
                    self.drag_screen = None;
                    self.dragging = false;
                    self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                }
                UiMode::None => {
                    if in_character_area(
                        position.0,
                        position.1,
                        width as f64,
                        height as f64,
                        self.perch_scale,
                    ) {
                        self.finish_walk(now);
                        self.pressed_on_character = true;
                        self.press_position = Some(position);
                        self.press_screen =
                            self.screen_position(PhysicalPosition::new(position.0, position.1));
                        self.drag_screen = None;
                        self.dragging = false;
                        self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                    }
                }
            }
        } else if self.pressed_on_character {
            if self.dragging {
                self.partner.drag_end(now);
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_drag_state(false, Vec2::ZERO);
                }
                self.autonomy.defer(now, 4.0);
                // Remember the dragged spot as the free position so toggling
                // perch off later returns here.
                self.free_position = window.outer_position().ok();
                self.save_config();
            } else {
                let double_click = self.last_character_click.is_some_and(|(last, x, y)| {
                    now - last < 0.38
                        && (position.0 - x).abs() < 8.0
                        && (position.1 - y).abs() < 8.0
                });
                if double_click {
                    self.last_character_click = None;
                    self.open_chat(now);
                } else {
                    self.last_character_click = Some((now, position.0, position.1));
                    tracing::debug!("character petted");
                    self.partner.pet(now);
                    if let Some(renderer) = &mut self.renderer {
                        renderer.trigger_pet();
                    }
                    if !self.manual_action {
                        let reaction = if self.partner.pet_streak() >= 3 {
                            ACTION_SHY
                        } else {
                            ACTION_CHEER
                        };
                        if let Some(decision) = self.autonomy.trigger_reaction(reaction, now) {
                            self.apply_decision(decision, now);
                        }
                    }
                    self.autonomy.defer(now, 3.5);
                }
            }
            self.pressed_on_character = false;
            self.press_position = None;
            self.press_screen = None;
            self.drag_screen = None;
            self.dragging = false;
            self.last_cursor = None;
        }
        false
    }

    fn on_right_button(&mut self, now: f32) {
        if self.ui_open() {
            self.close_ui(now);
            return;
        }
        let Some(position) = self.cursor_position() else {
            return;
        };
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.inner_size();
        if in_character_area(
            position.0,
            position.1,
            size.width as f64,
            size.height as f64,
            self.perch_scale,
        ) {
            self.open_menu(Vec2::new(position.0 as f32, position.1 as f32), now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::adaptive_frame_interval_ms;

    #[test]
    fn adaptive_frame_interval_matches_activity_modes() {
        assert_eq!(adaptive_frame_interval_ms(false, true), 250);
        assert_eq!(adaptive_frame_interval_ms(false, false), 250);
        assert_eq!(adaptive_frame_interval_ms(true, true), 16);
        assert_eq!(adaptive_frame_interval_ms(true, false), 33);
    }
}
