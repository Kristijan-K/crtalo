//! The background service draws pictures and replay videos in a child process of this same binary.
//! It removes DISPLAY and WAYLAND_DISPLAY from that child on purpose, so a render never touches the
//! user's desktop (src/service.rs `render`, src/canvas_api/render.rs `run`). These tests run the
//! child that way with the same flags and check what it wrote. A Rune pin that needs a display to
//! take a `--snap` or a `--video` fails here, not later in the MCP tools.
//! Debug builds always take Rune's agent flags, so a release-only break shows only in a release run:
//! `cargo test --release --locked --test headless_render` is the build `bin/install` ships.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use uuid::Uuid;

/// A new folder with its own HOME and XDG directories and a copy of the showcase document.
fn workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "opendraw-headless-render-{}",
        Uuid::new_v4().simple()
    ));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let assets = root.join("showcase.assets");
    fs::create_dir_all(&assets).unwrap();
    fs::copy(fixtures.join("showcase.json"), root.join("showcase.json")).unwrap();
    for entry in fs::read_dir(fixtures.join("showcase.assets")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), assets.join(entry.file_name())).unwrap();
    }
    root
}

/// Runs the binary as the service runs its render child: the document first, then the flags, with
/// no display in the environment.
fn render_child(root: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .arg("--headless-document")
        .arg(root.join("showcase.json"))
        .args(flags)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap()
}

fn assert_succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "the render child failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A PNG of the given size with something drawn on it: more than 1% of pixels differ from the corner.
fn assert_drawn_png(path: &Path, width: u32, height: u32) {
    let picture = image::open(path)
        .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", path.display()))
        .to_rgba8();
    assert_eq!(picture.dimensions(), (width, height), "{}", path.display());
    let corner = *picture.get_pixel(0, 0);
    let differing = picture.pixels().filter(|pixel| **pixel != corner).count();
    assert!(
        differing * 100 > picture.pixels().len(),
        "{} is blank: {differing} pixels differ from its corner",
        path.display()
    );
}

#[test]
fn the_service_child_draws_a_document_png_without_a_display() {
    let root = workspace();
    let png = root.join("page.png");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--plain",
            "--size",
            "1200x800",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    assert_drawn_png(&png, 1200, 800);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_picture_path_draws_at_its_own_size_without_a_display() {
    let root = workspace();
    let png = root.join("picture.png");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--size",
            "600x400",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    assert_drawn_png(&png, 600, 400);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_service_child_renders_a_short_replay_video_without_a_display() {
    // The service's replay for a 1.5 s video: 1 s of replay, 45 frames at 30 fps, with the tip.
    let root = workspace();
    let mp4 = root.join("replay.mp4");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--plain",
            "--size",
            "1200x800",
            "--scale",
            "1",
            "--replay",
            "--replay-duration",
            "1",
            "--video",
            mp4.to_str().unwrap(),
            "--fps",
            "30",
            "--frames",
            "45",
            "--replay-tip",
        ],
    );
    assert_succeeded(&output);
    let bytes = fs::read(&mp4).unwrap();
    assert!(
        bytes.len() > 1024 && &bytes[4..8] == b"ftyp",
        "the replay is not an MP4 ({} bytes)",
        bytes.len()
    );
    let _ = fs::remove_dir_all(&root);
}
