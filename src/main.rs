mod app;
mod autonomy;
mod i18n;
mod partner;
mod perch;
mod platform;
mod render;

fn main() -> anyhow::Result<()> {
    let level = match std::env::var("RP_LOG").as_deref() {
        Ok("trace") => tracing::Level::TRACE,
        Ok("debug") => tracing::Level::DEBUG,
        Ok("warn") => tracing::Level::WARN,
        Ok("error") => tracing::Level::ERROR,
        _ => tracing::Level::INFO,
    };
    tracing_subscriber::fmt().with_max_level(level).init();

    let event_loop = winit::event_loop::EventLoop::new()?;
    // The redraw cadence is controlled by `App::about_to_wait` (about 30 FPS).
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait);

    let mut app = app::App::default();
    event_loop.run_app(&mut app)?;

    Ok(())
}
