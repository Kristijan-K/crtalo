mod ai;
mod app;
mod canvas_api;
mod import;
mod ink;
#[cfg(target_os = "linux")]
mod linux_backend;
mod mcp;
mod persistence;
mod render;
mod replay;
mod scene;
mod service;
mod view;

use rune::AppSpec;

fn main() {
    if std::env::args().any(|a| a == "--serve") {
        if let Err(e) = service::run() {
            eprintln!("OpenDraw service: {e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--smoke-ai") {
        if let Err(e) = ai::smoke() {
            eprintln!("OpenDraw live AI check: {e}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os = "linux")]
    linux_backend::prefer_tablet_backend();
    rune::set_app_id("opendraw");
    let spec = AppSpec {
        min_size: Some((900.0, 600.0)),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        ..AppSpec::new("OpenDraw", (1200.0, 800.0), app::AppState::new, view::view)
    };
    rune::App::new(spec).on_close(app::close).run();
}
