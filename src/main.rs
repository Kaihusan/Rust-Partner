mod app;
mod autonomy;
mod autostart;
mod config;
mod i18n;
mod instance;
mod partner;
mod perch;
mod platform;
mod render;
mod tray;
mod vision;

fn main() -> anyhow::Result<()> {
    let level = match std::env::var("RP_LOG").as_deref() {
        Ok("trace") => tracing::Level::TRACE,
        Ok("debug") => tracing::Level::DEBUG,
        Ok("warn") => tracing::Level::WARN,
        Ok("error") => tracing::Level::ERROR,
        _ => tracing::Level::INFO,
    };
    tracing_subscriber::fmt().with_max_level(level).init();

    // Hold the lock for the whole process lifetime. A second copy exits quietly
    // instead of drawing two overlapping partners.
    let lock_path = config::instance_path();
    let Some(_instance) = instance::InstanceGuard::acquire(&lock_path)? else {
        tracing::warn!(
            path = %lock_path.display(),
            "another RustPartner instance is already running"
        );
        return Ok(());
    };

    let event_loop = winit::event_loop::EventLoop::new()?;
    // The redraw cadence is controlled by `App::about_to_wait` (about 30 FPS).
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait);

    let mut app = app::App::default();
    event_loop.run_app(&mut app)?;

    Ok(())
}
