//! Opt-in pixel audit of copied documents. No live folders or desktop are touched.
//!
//! CROP_CHECK_DIR=/path/to/copied/scenes CROP_CHECK_BIN=/path/to/crtalo \
//!   cargo test --locked crop_check::audit -- --ignored --nocapture
use super::{geometry, look};
use std::path::{Path, PathBuf};

fn scenes(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            scenes(&path, out);
        } else if path.to_string_lossy().ends_with(".rune-canvas.json") {
            out.push(path);
        }
    }
}

/// A separate, deliberately loose reference envelope: nominal boxes, local points and every
/// Bézier control point, including points beyond a stale box. It does not call painted_bounds.
fn reference_envelope(document: &crate::scene::Document) -> Option<geometry::Rect> {
    let mut result = None;
    for e in document
        .elements
        .iter()
        .filter(|e| !e.hidden && e.kind != "scene")
    {
        let world = |p: [f32; 2]| {
            crate::geometry::rotate(
                [e.x + p[0], e.y + p[1]],
                crate::geometry::centre(e),
                e.rotation,
            )
        };
        let mut points = vec![[0.0, 0.0], [e.w, 0.0], [e.w, e.h], [0.0, e.h]];
        points.extend(e.points.iter().copied());
        if let Some(path) =
            e.d.as_deref()
                .and_then(|d| kurbo::BezPath::from_svg(d).ok())
        {
            let mut add = |p: &kurbo::Point| points.push([p.x as f32, p.y as f32]);
            for el in path.elements() {
                match el {
                    kurbo::PathEl::MoveTo(a) | kurbo::PathEl::LineTo(a) => add(a),
                    kurbo::PathEl::QuadTo(a, b) => {
                        add(a);
                        add(b);
                    }
                    kurbo::PathEl::CurveTo(a, b, c) => {
                        add(a);
                        add(b);
                        add(c);
                    }
                    kurbo::PathEl::ClosePath => {}
                }
            }
        }
        if let Some(b) = geometry::bounds(&points.into_iter().map(world).collect::<Vec<_>>()) {
            result = Some(result.map_or(b, |old| geometry::union(old, b)));
        }
    }
    result
}

fn synthetic_scenes(dir: &Path) -> Vec<PathBuf> {
    use crate::scene::{Arrowhead, Brush, Document, Element, FillStyle, Hand, Route};
    let mut turned = Element::new("frame", 0.0, 0.0);
    (turned.x, turned.y, turned.w, turned.h, turned.rotation) = (100.0, 80.0, 360.0, 60.0, 65.0);
    turned.label = Some("A rotated frame title".into());
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    (arrow.x, arrow.y, arrow.w, arrow.h) = (600.0, 200.0, 10.0, 40.0);
    arrow.points = vec![[0.0, 0.0], [10.0, 40.0]];
    arrow.style.route = Route::Curved;
    arrow.style.arrow_end = Some(Arrowhead::Diamond);
    arrow.style.font_size = Some(30.0);
    arrow.label = Some("A curved connector label".into());
    let mut brush = Element::new("freehand", 0.0, 0.0);
    (brush.x, brush.y, brush.w, brush.h) = (100.0, 160.0, 10.0, 10.0);
    brush.d = Some("M0 0 C0 -300 600 -300 600 0".into());
    brush.brush = Some(Brush::Ink);
    brush.hand = Some(Hand::Loose);
    brush.style.stroke_width = 60.0;
    let mut fill = Element::new("freehand", 0.0, 0.0);
    (fill.x, fill.y, fill.w, fill.h, fill.rotation) = (200.0, 200.0, 400.0, 180.0, -30.0);
    fill.d = Some("M0 0 C100 -40 300 -40 400 0 L350 180 L30 150 Z".into());
    fill.closed = true;
    fill.hand = Some(Hand::Sketch);
    fill.style.fill_style = FillStyle::Marker;
    fill.style.fill = "#ee9833".into();
    let lettering = crate::ink::letter_slanted("Ágyp\nŠj", 110.0, -20.0);
    let mut text = Element::new("freehand", 0.0, 0.0);
    (text.x, text.y, text.w, text.h) = (80.0, 90.0, lettering.width, lettering.height);
    text.d = Some(
        lettering
            .strokes
            .iter()
            .map(|s| s.d.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    );
    text.style.stroke_width = lettering.pen;
    text.brush = Some(Brush::Ink);
    text.hand = Some(Hand::Sketch);
    [vec![turned, arrow], vec![brush, fill], vec![text]]
        .into_iter()
        .enumerate()
        .map(|(i, elements)| {
            let path = dir.join(format!("synthetic-{i}.rune-canvas.json"));
            let doc = Document {
                elements,
                ..Default::default()
            };
            std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
            path
        })
        .collect()
}

fn screenshot(
    bin: &Path,
    scene: &Path,
    frame: look::Frame,
    scratch: &Path,
    name: &str,
) -> image::RgbaImage {
    let output = scratch.join(format!("{name}.png"));
    let view = frame.world.map(|n| n.to_string()).join(",");
    let size = format!("{}x{}", frame.px[0], frame.px[1]);
    let mut renderer = std::process::Command::new(bin);
    renderer
        .args(["--headless-document"])
        .arg(scene)
        .args([
            "--canvas-only",
            "--plain",
            "--paper",
            "none",
            "--view",
            &view,
            "--size",
            &size,
            "--scale",
            "1",
            "--frames",
            "1",
            "--snap",
        ])
        .arg(&output)
        .env("HOME", scratch)
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        .env("XDG_CACHE_HOME", scratch.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    crate::process::hide_console(&mut renderer);
    let run = renderer.output().expect("start headless renderer");
    assert!(
        run.status.success(),
        "{}: {}",
        scene.display(),
        String::from_utf8_lossy(&run.stderr)
    );
    let image = image::open(&output).expect("renderer wrote PNG").to_rgba8();
    assert_eq!(
        [image.width(), image.height()],
        frame.px,
        "{}",
        scene.display()
    );
    image
}

fn ink_bounds(image: &image::RgbaImage, frame: look::Frame) -> Option<geometry::Rect> {
    let mut bounds = None;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] < 4 {
            continue;
        }
        let p = [
            frame.world[0] + (x as f32 + 0.5) / frame.scale,
            frame.world[1] + (y as f32 + 0.5) / frame.scale,
            0.0,
            0.0,
        ];
        bounds = Some(bounds.map_or(p, |b| geometry::union(b, p)));
    }
    bounds
}

#[test]
#[ignore = "requires a headless GPU and a built binary"]
fn hand_shape_ink_has_the_same_world_bounds_at_different_zooms() {
    let bin = PathBuf::from(std::env::var_os("CROP_CHECK_BIN").expect("CROP_CHECK_BIN"));
    let scratch = std::env::temp_dir().join(format!(
        "crtalo-zoom-audit-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&scratch).unwrap();
    let scene = scratch.join("shape.rune-canvas.json");
    let mut e = crate::scene::Element::new("rect", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (60.0, 70.0, 200.0, 60.0);
    e.hand = Some(crate::scene::Hand::Sketch);
    e.style.fill = "transparent".into();
    e.style.stroke = "#000000".into();
    e.style.stroke_width = 16.0;
    let document = crate::scene::Document {
        elements: vec![e],
        ..Default::default()
    };
    std::fs::write(&scene, serde_json::to_vec(&document).unwrap()).unwrap();
    let world = [0.0, 0.0, 320.0, 220.0];
    let one = look::Frame {
        world,
        scale: 1.0,
        px: [320, 220],
    };
    let three = look::Frame {
        world,
        scale: 3.0,
        px: [960, 660],
    };
    let low = ink_bounds(&screenshot(&bin, &scene, one, &scratch, "low"), one).unwrap();
    let high = ink_bounds(&screenshot(&bin, &scene, three, &scratch, "high"), three).unwrap();
    std::fs::remove_dir_all(&scratch).unwrap();
    assert!(
        geometry::inside(low, high, 2.0) && geometry::inside(high, low, 2.0),
        "zoom changes world-space ink: 1x {low:?}, 3x {high:?}"
    );
}

#[test]
#[ignore = "requires a headless GPU, a built binary, and copied scenes"]
fn audit() {
    let source = PathBuf::from(std::env::var_os("CROP_CHECK_DIR").expect("CROP_CHECK_DIR"));
    let bin = PathBuf::from(std::env::var_os("CROP_CHECK_BIN").expect("CROP_CHECK_BIN"));
    let scratch = std::env::temp_dir().join(format!(
        "crtalo-crop-audit-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&scratch).unwrap();
    let mut files = Vec::new();
    scenes(&source, &mut files);
    files.sort();
    assert!(
        !files.is_empty(),
        "no scenes copied to {}",
        source.display()
    );
    files.extend(synthetic_scenes(&scratch));
    let mut failures = Vec::new();
    for scene in &files {
        let (document, _) = crate::persistence::load(scene).unwrap();
        let Some(bounds) = look::ink_bounds(&document) else {
            continue;
        };
        let crop = look::frame(look::padded(bounds), None, 1600);
        // The large, independent reference extends far beyond the proposed crop. This tests
        // real rendered pixels, not just another copy of the bounds algorithm.
        let envelope = geometry::union(
            crop.world,
            reference_envelope(&document).unwrap_or(crop.world),
        );
        let padding = (envelope[2].max(envelope[3]) * 0.2).max(200.0);
        let page = look::frame(geometry::grow(envelope, padding), Some(crop.scale), 4096);
        let full = screenshot(&bin, scene, page, &scratch, "page");
        let clipped = screenshot(&bin, scene, crop, &scratch, "crop");
        let actual = ink_bounds(&full, page);
        let result = ink_bounds(&clipped, crop);
        println!(
            "{}: crop {:?}; page ink {:?}; cropped ink {:?}",
            scene.display(),
            crop.world,
            actual,
            result
        );
        match (actual, result) {
            (Some(full), Some(cropped)) => {
                let slack = 3.0 / page.scale.min(crop.scale);
                if !geometry::inside(full, crop.world, slack)
                    || !geometry::inside(full, cropped, slack)
                    || !geometry::inside(cropped, full, slack)
                {
                    failures.push(format!(
                        "{}: crop {:?}, page {:?}, rendered {:?}",
                        scene.display(),
                        crop.world,
                        full,
                        cropped
                    ));
                }
                // A reference with ink on its edge cannot prove it was uncropped.
                if !geometry::inside(full, geometry::grow(page.world, -slack), 0.0) {
                    failures.push(format!(
                        "{}: reference page itself has ink at the edge",
                        scene.display()
                    ));
                }
            }
            _ => failures.push(format!(
                "{}: no visible ink in at least one render",
                scene.display()
            )),
        }
    }
    std::fs::remove_dir_all(&scratch).unwrap();
    assert!(
        failures.is_empty(),
        "{} files checked; failures:\n{}",
        files.len(),
        failures.join("\n")
    );
    println!("checked {} documents", files.len());
}
