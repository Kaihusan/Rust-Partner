use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId};

use crate::render::{RenderStatus, Renderer};

#[derive(Default)]
pub struct App {
    window: Option<std::sync::Arc<Window>>,
    renderer: Option<Renderer>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title("RustPartner")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
            .with_position(winit::dpi::LogicalPosition::new(200.0, 160.0))
            .with_inner_size(winit::dpi::LogicalSize::new(320.0, 320.0));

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

        match pollster::block_on(Renderer::new(window.clone())) {
            Ok(renderer) => {
                self.renderer = Some(renderer);
                self.window = Some(window);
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
            }
            WindowEvent::RedrawRequested => {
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

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
