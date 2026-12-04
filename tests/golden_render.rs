//! Golden pictures for every brush, hand and theme (DESIGN.md §9). The fixture document in
//! tests/fixtures/golden/strokes.json is drawn headless once for each brush and hand, in light and
//! dark, and each picture must match the PNG committed beside the fixture. Pictures are compared
//! per pixel with a small tolerance, and only a small share of pixels may differ.
//!
//! Opt-in, because it needs a GPU:
//!   cargo test --locked --test golden_render -- --ignored
//! After an intended change to the ink, render or theme, regenerate the goldens and review them:
//!   OPENDRAW_UPDATE_GOLDEN=1 cargo test --locked --test golden_render -- --ignored
//! A mismatch writes the actual picture and a diff (differing pixels in red) to target/golden-diff/
//! and fails with both paths. Every picture runs with its own HOME and XDG folders, so a saved hand
//! (for `Hand::Mine`) never leaks in and the render does not depend on the person's settings.
use image::{Rgba, RgbaImage};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The picture size. The view maps world units one to one, so the fixture draws at its own scale.
const WIDTH: u32 = 320;
const HEIGHT: u32 = 200;
/// A pixel differs when any channel is more than this many levels from its golden value.
const PIXEL_TOLERANCE: u8 = 4;
/// A picture matches when at most this share of its pixels differs.
const MAX_DIFFERING_SHARE: f64 = 0.001;

// The lists are `Brush::NAMES`, `Hand::NAMES` and the two themes in src/scene.rs and src/app/headless.rs.
const BRUSHES: &[&str] = &["ink", "pencil", "brush", "marker", "highlighter"];
const HANDS: &[&str] = &["clean", "careful", "sketch", "loose", "mine"];
const THEMES: &[&str] = &["light", "dark"];

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden")
}

fn diff_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
        .join("golden-diff")
}

/// The fixture with every stroke and the shape drawn with `brush` and `hand`. The label has no brush.
fn case_document(brush: &str, hand: &str) -> Value {
    let text = fs::read_to_string(golden_dir().join("strokes.json")).unwrap();
    let mut document: Value = serde_json::from_str(&text).unwrap();
    for element in document["elements"].as_array_mut().unwrap() {
        match element["kind"].as_str() {
            Some("freehand") => {
                element["brush"] = brush.into();
                element["hand"] = hand.into();
            }
            Some("ellipse") => element["hand"] = hand.into(),
            _ => {}
        }
    }
    document
}

/// Draws `document` to `png` as the canvas only, in `theme`, with no display in the environment.
fn render(root: &Path, document: &Path, theme: &str, png: &Path) -> Output {
    let size = format!("{WIDTH}x{HEIGHT}");
    Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .arg("--headless-document")
        .arg(document)
        .args([
            "--canvas-only",
            "--plain",
            "--theme",
            theme,
            "--view",
            &format!("0,0,{WIDTH},{HEIGHT}"),
            "--size",
            &size,
            "--scale",
            "1",
            "--frames",
            "1",
            "--snap",
        ])
        .arg(png)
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

/// Pixels that differ from the golden one by more than the tolerance, and a diff picture: the
/// golden faded, with the differing pixels in red.
fn compare(actual: &RgbaImage, golden: &RgbaImage) -> (usize, RgbaImage) {
    let mut diff = golden.clone();
    let mut differing = 0;
    for (x, y, pixel) in actual.enumerate_pixels() {
        let expected = golden.get_pixel(x, y);
        let worst = pixel
            .0
            .iter()
            .zip(expected.0)
            .take(3)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        if worst > PIXEL_TOLERANCE {
            differing += 1;
            diff.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        } else {
            let faded = expected.0.map(|c| (u16::from(c) * 3 / 10 + 179) as u8);
            diff.put_pixel(x, y, Rgba(faded));
        }
    }
    (differing, diff)
}

/// Whether a picture has something drawn on it: more than 1% of its pixels differ from the corner.
fn is_drawn(picture: &RgbaImage) -> bool {
    let corner = *picture.get_pixel(0, 0);
    let differing = picture.pixels().filter(|pixel| **pixel != corner).count();
    differing * 100 > picture.pixels().len()
}

/// Checks `actual` against the golden picture `name`. On a mismatch, writes the actual picture and
/// the diff beside each other in the diff folder and returns a message with both paths.
fn check(actual_path: &Path, golden_path: &Path, name: &str) -> Result<(), String> {
    let actual = image::open(actual_path)
        .map_err(|e| format!("{name}: the render is not a PNG: {e}"))?
        .to_rgba8();
    if actual.dimensions() != (WIDTH, HEIGHT) {
        return Err(format!(
            "{name}: the render is {:?}, not {WIDTH}x{HEIGHT}",
            actual.dimensions()
        ));
    }
    if !is_drawn(&actual) {
        return Err(format!("{name}: the render is blank"));
    }
    let golden = match image::open(golden_path) {
        Ok(picture) => picture.to_rgba8(),
        Err(e) => {
            return Err(format!(
                "{name}: no golden picture at {} ({e}); run with OPENDRAW_UPDATE_GOLDEN=1",
                golden_path.display()
            ));
        }
    };
    let (differing, diff) = compare(&actual, &golden);
    let share = differing as f64 / f64::from(WIDTH * HEIGHT);
    let stale = |suffix: &str| diff_dir().join(format!("{name}.{suffix}.png"));
    if golden.dimensions() == actual.dimensions() && share <= MAX_DIFFERING_SHARE {
        let _ = fs::remove_file(stale("actual"));
        let _ = fs::remove_file(stale("diff"));
        return Ok(());
    }
    fs::create_dir_all(diff_dir()).unwrap();
    let (actual_out, diff_out) = (stale("actual"), stale("diff"));
    actual.save(&actual_out).unwrap();
    diff.save(&diff_out).unwrap();
    Err(format!(
        "{name}: {differing} pixels differ ({:.3}% against at most {:.3}%); actual {}, diff {}",
        share * 100.0,
        MAX_DIFFERING_SHARE * 100.0,
        actual_out.display(),
        diff_out.display()
    ))
}

#[test]
#[ignore = "needs a GPU: cargo test --locked --test golden_render -- --ignored"]
fn every_brush_and_hand_matches_its_golden_picture_in_both_themes() {
    let update = std::env::var("OPENDRAW_UPDATE_GOLDEN").is_ok_and(|v| v == "1");
    let scratch = Scratch(
        std::env::temp_dir().join(format!("opendraw-golden-{}", uuid::Uuid::new_v4().simple())),
    );
    fs::create_dir_all(&scratch.0).unwrap();
    let mut failures = Vec::new();
    let mut total = 0;
    for theme in THEMES {
        for brush in BRUSHES {
            for hand in HANDS {
                total += 1;
                let name = format!("{theme}-{brush}-{hand}");
                let document = scratch.0.join(format!("{name}.json"));
                fs::write(&document, case_document(brush, hand).to_string()).unwrap();
                let actual = scratch.0.join(format!("{name}.png"));
                let output = render(&scratch.0, &document, theme, &actual);
                if !output.status.success() {
                    failures.push(format!(
                        "{name}: the render failed ({}): {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    ));
                    continue;
                }
                let golden = golden_dir().join(format!("{name}.png"));
                if update {
                    if let Err(message) = check_drawn(&actual, &name) {
                        failures.push(message);
                    } else {
                        fs::copy(&actual, &golden).unwrap();
                    }
                } else if let Err(message) = check(&actual, &golden, &name) {
                    failures.push(message);
                }
            }
        }
    }
    if update {
        assert!(
            failures.is_empty(),
            "not regenerated:\n{}",
            failures.join("\n")
        );
        eprintln!(
            "regenerated {total} golden pictures in {}",
            golden_dir().display()
        );
        return;
    }
    assert!(
        failures.is_empty(),
        "{} of {total} pictures do not match their goldens:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The check before an update: the render must be a drawn PNG of the right size.
fn check_drawn(actual_path: &Path, name: &str) -> Result<(), String> {
    let actual = image::open(actual_path)
        .map_err(|e| format!("{name}: the render is not a PNG: {e}"))?
        .to_rgba8();
    if actual.dimensions() != (WIDTH, HEIGHT) || !is_drawn(&actual) {
        return Err(format!("{name}: the render is blank or the wrong size"));
    }
    Ok(())
}
