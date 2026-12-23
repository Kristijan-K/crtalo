// A release build on Windows is a GUI app, so the Start menu opens no console window (see attach_parent_console).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod agents;
mod ai;
mod app;
mod architecture;
mod assets;
mod boolean_ops;
mod bridge;
mod camera;
mod canvas_api;
mod changelog;
// Phase 1 builds the core and its tests; phase 2 takes claims in the running app.
mod chart;
mod chart_source;
#[allow(dead_code)]
mod claims;
mod collab;
#[cfg(test)]
mod compat_tests;
pub mod components;
mod connect;
mod content;
mod contrast;
mod diagram;
mod display;
// Smart Import core, format readers, provenance, refresh planning and source retention.
#[allow(dead_code)]
mod doc_import;
// The element effects engine is pure and complete here; EF4–EF6 mount it in the editor,
// presentations and replays.
#[allow(dead_code)]
pub mod effects;
mod export;
mod file_lease;
// The flow engine is pure and complete here; CF2/CF3 mount it in the editor and replays.
#[allow(dead_code)]
mod flow;
mod geometry;
mod import;
mod ink;
mod install;
#[cfg(target_os = "linux")]
mod linux_backend;
mod links;
mod links_os;
mod mcp;
mod merge;
mod migrate;
mod objects;
mod packs;
mod paths;
mod persistence;
mod picture_fx;
mod ports;
mod process;
// The recipe library's public API awaits its editor picker (docs/features/recipes.md);
// the recipes subcommand below already uses run_cli, so nothing here is dead yet.
#[allow(dead_code)]
mod recipes;
mod render;
mod replay;
mod scene;
mod scene_frame;
mod scene_plan;
mod scenes;
mod selftest;
mod service;
mod service_manager;
mod setup_assistant;
mod icons;
mod shape;
mod shortcut_text;
mod source_element;
mod spatial;
mod stamps;
// The styles store and its compile (docs/next/styles.md): the service functions use it now; the palette and
// the style board window (section 5) call the rest, so it is unused by the binary until they land.
#[allow(dead_code)]
mod styles;
mod svg_colors;
mod tablet;
#[allow(dead_code)]
mod templates;
#[cfg(test)]
mod test_folders;
mod themes;
mod timeline;
mod timeline_source;
mod tutorial_demo;
pub mod tutorials;
mod uml;
mod version;
mod view;
#[allow(dead_code)]
mod web_protocol;
#[allow(dead_code)]
mod web_viewer;
// Voice engines, normalization, cache and cues (NV2) are complete here; NV3–NV5 mount them in the UI,
// export path and script API.
#[allow(dead_code)]
mod voice;

use rune::AppSpec;

/// Connects this GUI-subsystem build to the terminal it was started from, so command-line output (`--version`,
/// `install`, exports) still reaches that terminal. Started from the Start menu there is no parent console and
/// the call does nothing, so the app opens without a console window.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole takes a process id and no pointers; it fails harmlessly without a parent console.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    // Before any output, so that a terminal the program was started from receives it.
    #[cfg(windows)]
    attach_parent_console();
    // Answered before anything else, so neither flag starts Rune or needs a display.
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("crtalo {}", version::long());
            return;
        }
        // Hidden: the release tooling compares this digest to decide whether chats need `/reload`.
        Some("--mcp-tools-digest") => {
            println!("{}", version::tools_digest());
            return;
        }
        // Hidden: the render host re-enters this binary as its isolated helper process.
        Some(arg) if arg == doc_import::render_host::helper::HELPER_ARG => {
            std::process::exit(doc_import::render_host::helper::helper_main());
        }
        // Hidden: the sandbox self-check runs in this binary under the same confinement as a
        // Poppler child.
        Some(arg) if arg == doc_import::render_host::sandbox::canary::CANARY_ARG => {
            std::process::exit(doc_import::render_host::sandbox::canary::canary_main());
        }
        _ => {}
    }
    // Subcommands run before the window or the service starts, so they never need a display.
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A merge reads two drawings and writes one: it starts before any window or service.
    if let Some(code) = merge::cli::run(&args) {
        std::process::exit(code);
    }
    type Subcommand = fn(&[String]) -> Option<Result<(), String>>;
    let subcommands: [(&str, Subcommand); 9] = [
        ("install", install::run_cli),
        ("service", service_manager::run_cli),
        ("migrate", migrate::run_cli),
        ("mcp", bridge::run_cli),
        ("connect", connect::run_cli),
        ("selftest", selftest::run_cli),
        ("recipes", recipes::run_cli),
        ("share", collab::links::run_cli),
        ("pack", packs::run_cli),
    ];
    for (name, run) in subcommands {
        if let Some(result) = run(&args) {
            if let Err(e) = result {
                // Name the command that was typed: install's handler also runs update, rollback,
                // uninstall and doctor.
                let typed = args.first().map(String::as_str).unwrap_or(name);
                eprintln!("Crtalo {typed}: {e}");
                std::process::exit(1);
            }
            return;
        }
    }
    if std::env::args().any(|a| a == "--serve") {
        if let Err(e) = service::run() {
            eprintln!("Crtalo service: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(result) = canvas_api::segments::run(&args) {
        if let Err(e) = result {
            eprintln!("Crtalo video: {e}");
            std::process::exit(1);
        }
        return;
    }
    if export::mermaid::requested(&args) {
        export::mermaid::run_picture();
        return;
    }
    if args.first().map(String::as_str) == Some("annotate") {
        match app::annotate::read_input(args.get(1).map(String::as_str)) {
            Ok(bytes) => {
                let _ = app::annotate::PENDING.set(bytes);
            }
            Err(e) => {
                eprintln!("Crtalo: {e}");
                std::process::exit(2);
            }
        }
    }
    if let Some(result) = export::files::run(&args) {
        if let Err(e) = result {
            eprintln!("Crtalo export: {e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--smoke-ai") {
        if let Err(e) = ai::smoke() {
            eprintln!("Crtalo live AI check: {e}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os = "linux")]
    linux_backend::prefer_tablet_backend();
    // The stylus backend attaches when Rune creates the native window (see tablet::attach): it
    // scopes itself to that X11 window and activates only for a verified pen device.
    // A Windows update moves the old executable aside; remove those copies now that this one is running.
    #[cfg(windows)]
    install::swap::cleanup_stale(&paths::launcher_path());
    // Headless runs (snapshots, scripted runs) write no user files, so they do not upgrade them.
    if !rune::is_headless() {
        migrate::on_startup();
    }
    rune::set_app_id("crtalo");
    // A transparent picture needs a transparent surface. Bad flags are reported by the app state.
    let transparent = rune::is_headless()
        && app::headless::Headless::parse(&std::env::args().skip(1).collect::<Vec<_>>())
            .is_ok_and(|h| h.transparent());
    let spec = AppSpec {
        min_size: Some((900.0, 600.0)),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        // Code and tables use JetBrains Mono when it is installed, else the system's monospace.
        families: (
            "Inter",
            "JetBrains Mono, JetBrainsMono Nerd Font, JetBrainsMono NF, ui-monospace",
        ),
        ..AppSpec::new("Crtalo", (1200.0, 800.0), app::AppState::new, view::view)
    };
    let mut app = rune::App::new(spec)
        .on_close_request(app::close_request)
        .on_close(app::close)
        .on_window(|window| {
            tablet::attach(window);
            display::track_window(window);
        })
        .on_window_released(|_| {
            tablet::detach();
            display::release_window();
        });
    if transparent {
        app = app.window_options(rune::WindowOptions::default().transparent(true));
    }
    // Open maximized on the monitor the window appears on (work area, honoring
    // scale/taskbar/which-monitor). The 1200x800 spec above stays the restore size.
    app = app.maximized(true);
    app.run();
}
