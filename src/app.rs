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

use crate::autonomy::{Autonomy, Context as AutonomyContext};
use crate::perch;
use crate::platform;
use crate::render::{RenderStatus, Renderer};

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
    current_action: u32,
    menu_open: bool,
    menu_hover: Option<usize>,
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
            current_action: 0,
            menu_open: false,
            menu_hover: None,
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
        }
    }
}

const MENU_BUTTONS: [&str; 5] = ["Idle", "Wave", "Dance", "Look around", "Walk"];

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

fn menu_button_at(x: f64, y: f64) -> Option<usize> {
    // Match the rectangles drawn by the renderer exactly: 190 px wide, 43 px
    // tall, with 6 px gaps, starting at (18, 18).
    if !(18.0..208.0).contains(&x) {
        return None;
    }
    let local = y - 18.0;
    if !(0.0..(MENU_BUTTONS.len() as f64 * 49.0)).contains(&local) {
        return None;
    }
    let index = (local / 49.0) as usize;
    (local % 49.0 < 43.0).then_some(index)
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

    fn open_menu(&mut self) {
        // The menu is drawn at the overlay's top-left. A perched overlay can be
        // partially above the screen, so return to the free position first.
        if self.perch_enabled {
            self.disable_perch(true);
        }
        self.menu_open = true;
        self.menu_hover = None;
        self.click_through = false;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_action_menu(true, None);
        }
        tracing::debug!("menu opened");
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
            let _ = window.set_outer_position(position);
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
            let _ = window.set_outer_position(free);
        }
        tracing::debug!("perch suspended");
    }

    fn toggle_perch(&mut self, now: f32) {
        if self.perch_enabled {
            self.disable_perch(true);
            return;
        }
        if self.menu_open {
            self.close_menu(now, true);
        }
        self.free_position = self
            .window
            .as_ref()
            .and_then(|window| window.outer_position().ok());
        self.perch_enabled = true;
        self.perch_position = None;
        self.perch_target = None;
        self.perch_hwnd = None;
        tracing::info!("perch enabled");
    }

    /// Follow the active window's top edge. Geometry is polled every tick so a
    /// window being dragged carries the character with it; the process/title
    /// query used by autonomy stays on its slower cadence.
    fn update_perch(&mut self, window: &Window, overlay: (f64, f64)) {
        if !self.perch_enabled || self.menu_open || self.dragging || self.pressed_on_character {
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
            let _ = window.set_outer_position(PhysicalPosition::new(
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
                let _ = window.set_outer_position(PhysicalPosition::new(x, y));
            }
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.set_perch(true, target.scale);
        }
        self.perch_scale = target.scale;
    }

    fn close_menu(&mut self, now: f32, defer: bool) {
        self.menu_open = false;
        self.menu_hover = None;
        if let Some(renderer) = &mut self.renderer {
            renderer.set_action_menu(false, None);
        }
        if defer {
            self.autonomy.defer(now, 3.0);
        }
    }

    fn select_action(&mut self, action: u32, now: f32) {
        if let Some(renderer) = &mut self.renderer {
            renderer.set_idle_time(now);
            renderer.set_action(action, now);
            renderer.set_action_menu(false, None);
        }
        self.current_action = action;
        self.menu_open = false;
        self.menu_hover = None;
        self.click_through = false;
        self.autonomy.user_action(now);
        tracing::debug!(action, "action selected");
    }

    /// Poll desktop state and drive gaze, click-through, and autonomy. Called
    /// from `about_to_wait` at roughly 30 Hz.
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

        // Global Ctrl+Alt+P toggle. The overlay rarely has keyboard focus, so
        // poll the keys and toggle only on the rising edge.
        let hotkey = platform::perch_hotkey_down();
        if hotkey && !self.perch_hotkey_down {
            self.toggle_perch(now);
        }
        self.perch_hotkey_down = hotkey;

        // Follow the active window before sampling the cursor: moving the
        // overlay changes the cursor's client coordinates.
        self.update_perch(&window, (width, height));

        let client = if platform::GLOBAL_CURSOR {
            platform::cursor_client_position(&window)
        } else {
            None
        };
        if let Some(position) = client {
            self.pointer_client = Some(position);
        }

        let pointer = if let Some(gaze) = self.gaze_override {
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

        // The whole window is interactive while the menu is open or the window
        // is being dragged. Otherwise only the character's bounding box is.
        let interactive = !platform::GLOBAL_CURSOR
            || self.menu_open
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

        // Window/process/idle queries are comparatively expensive, so poll
        // them twice per second instead of every frame.
        if self.last_context_poll < 0.0 || now - self.last_context_poll >= 0.5 {
            self.last_context_poll = now;
            self.idle_seconds = platform::idle_seconds();
            self.foreground = platform::foreground_window();
            let fullscreen = self.foreground.as_ref().is_some_and(|foreground| {
                foreground.fullscreen && Some(foreground.hwnd) != self.own_hwnd
            });
            if fullscreen != self.fullscreen_active {
                self.fullscreen_active = fullscreen;
                if !self.keep_on_fullscreen {
                    let _ = window.set_visible(!fullscreen);
                    if fullscreen {
                        self.last_cursor = None;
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

        let foreground = self
            .foreground
            .as_ref()
            .filter(|foreground| Some(foreground.hwnd) != self.own_hwnd);
        let decision = {
            let context = AutonomyContext {
                now,
                current_action: self.current_action,
                menu_open: self.menu_open,
                dragging: self.dragging,
                pointer,
                idle_seconds: self.idle_seconds,
                foreground,
                fullscreen: self.fullscreen_active,
            };
            self.autonomy.update(&context)
        };
        if let Some(action) = decision {
            if let Some(renderer) = &mut self.renderer {
                renderer.set_action(action, now);
            }
            self.current_action = action;
            tracing::debug!("autonomy action={action}");
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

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

        let model_path = std::env::var("RP_MODEL")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("assets/models/aemeath_idle_hq.glb")
            });

        match pollster::block_on(Renderer::new(window.clone(), &model_path)) {
            Ok(mut renderer) => {
                let action_env = std::env::var("RP_ACTION").ok();
                let mut initial_action = 0;
                if let Some(value) = &action_env
                    && let Ok(id) = value.parse::<u32>()
                    && id <= 4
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

                if std::env::var_os("RP_MENU").is_some() {
                    renderer.set_action_menu(true, None);
                    self.menu_open = true;
                }

                let capture_dir = std::env::var_os("RP_CAPTURE_DIR").map(PathBuf::from);
                let diagnostics =
                    action_env.is_some() || capture_dir.is_some() || gaze_override.is_some();
                let autonomy_enabled = match std::env::var("RP_AUTONOMY").as_deref() {
                    Ok("0") | Ok("off") => false,
                    Ok("1") | Ok("on") => true,
                    _ => !diagnostics,
                };
                let autonomy_fast = std::env::var_os("RP_AUTONOMY_FAST").is_some();
                self.autonomy = Autonomy::new(autonomy_enabled, autonomy_fast);
                self.keep_on_fullscreen = std::env::var_os("RP_NO_HIDE_FULLSCREEN").is_some();
                self.debug_context = std::env::var_os("RP_DEBUG_CONTEXT").is_some();
                self.perch_enabled =
                    matches!(std::env::var("RP_PERCH").as_deref(), Ok("1") | Ok("on"));
                self.free_position = window.outer_position().ok();
                self.own_hwnd = platform::hwnd(&window);
                self.current_action = initial_action;
                self.gaze_override = gaze_override;
                self.capture_dir = capture_dir;
                self.animation_started = Some(Instant::now());
                self.next_capture_at = 1.2;
                self.capture_index = 0;
                self.last_context_poll = -1.0;
                self.last_context_label = None;
                self.renderer = Some(renderer);
                self.window = Some(window);
                tracing::info!(
                    autonomy = self.autonomy.enabled(),
                    perch = self.perch_enabled,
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
            WindowEvent::CloseRequested => event_loop.exit(),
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
                match &event.logical_key {
                    Key::Named(NamedKey::F12) => {
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        if let Some(renderer) = &mut self.renderer {
                            renderer.request_screenshot(
                                PathBuf::from("screenshots")
                                    .join(format!("rustpartner_{stamp}.bmp")),
                            );
                        }
                    }
                    Key::Named(NamedKey::Escape) => event_loop.exit(),
                    Key::Character(text) if text.as_str().eq_ignore_ascii_case("p") => {
                        // Ctrl+Alt+P is handled globally in `tick`; ignore the
                        // local event so the toggle does not fire twice.
                        if !self.modifiers.control_key() && !self.modifiers.alt_key() {
                            let now = self.elapsed().unwrap_or(0.0);
                            self.toggle_perch(now);
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_client = Some((position.x, position.y));
                let screen = self.screen_position(position);
                if self.menu_open {
                    self.menu_hover = menu_button_at(position.x, position.y);
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_action_menu(true, self.menu_hover);
                    }
                } else if self.gaze_override.is_none() {
                    if let Some(window) = &self.window {
                        let size = window.inner_size();
                        if let Some(pointer) = normalized_pointer(
                            position.x,
                            position.y,
                            size.width as f64,
                            size.height as f64,
                        ) {
                            self.last_pointer = Some(pointer);
                            if let Some(renderer) = &mut self.renderer {
                                renderer.set_pointer(Some(pointer));
                            }
                        }
                    }
                }

                if self.pressed_on_character
                    && !self.dragging
                    && !self.menu_open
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
                        if let Some(now) = self.elapsed() {
                            self.autonomy.defer(now, 5.0);
                        }
                        tracing::debug!("drag started");
                    }
                }

                if self.dragging
                    && !self.menu_open
                    && let (Some(window), Some(current)) = (&self.window, screen)
                {
                    let last = self.drag_screen.unwrap_or(current);
                    let dx = current.0 - last.0;
                    let dy = current.1 - last.1;
                    if dx != 0.0 || dy != 0.0 {
                        if let Ok(position) = window.outer_position() {
                            window.set_outer_position(winit::dpi::PhysicalPosition::new(
                                position.x + dx as i32,
                                position.y + dy as i32,
                            ));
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
                if self.menu_open {
                    self.menu_hover = None;
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_action_menu(true, None);
                    }
                }
                if !platform::GLOBAL_CURSOR {
                    self.last_pointer = None;
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_pointer(None);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let now = self.elapsed().unwrap_or(0.0);
                if state == ElementState::Pressed {
                    let Some(position) = self.cursor_position() else {
                        return;
                    };
                    if self.menu_open {
                        if let Some(index) = menu_button_at(position.0, position.1) {
                            self.select_action(index as u32, now);
                        } else {
                            self.close_menu(now, true);
                        }
                        self.pressed_on_character = false;
                        self.press_position = None;
                        self.press_screen = None;
                        self.drag_screen = None;
                        self.dragging = false;
                        self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                    } else if let Some(size) =
                        self.window.as_ref().map(|window| window.inner_size())
                        && in_character_area(
                            position.0,
                            position.1,
                            size.width as f64,
                            size.height as f64,
                            self.perch_scale,
                        )
                    {
                        self.pressed_on_character = true;
                        self.press_position = Some(position);
                        self.press_screen =
                            self.screen_position(PhysicalPosition::new(position.0, position.1));
                        self.drag_screen = None;
                        self.dragging = false;
                        self.last_cursor = Some(PhysicalPosition::new(position.0, position.1));
                    }
                } else {
                    if self.pressed_on_character {
                        if self.dragging {
                            self.autonomy.defer(now, 4.0);
                            // Remember the dragged spot as the free position so
                            // toggling perch off later returns here.
                            self.free_position = self
                                .window
                                .as_ref()
                                .and_then(|window| window.outer_position().ok());
                        } else {
                            self.open_menu();
                        }
                    }
                    self.pressed_on_character = false;
                    self.press_position = None;
                    self.press_screen = None;
                    self.drag_screen = None;
                    self.dragging = false;
                    self.last_cursor = None;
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
                    RenderStatus::Failed => event_loop.exit(),
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        self.tick();
        // 30 FPS is enough for gentle idle motion while avoiding an unthrottled GPU loop.
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            Instant::now() + std::time::Duration::from_millis(33),
        ));
    }
}
