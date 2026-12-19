//! Golden contact sheets for bundled shape packs (`docs/next/shape-packs.md` §7).
//!
//! One sheet per pack is committed under `tests/golden/packs/` and reviewed by a person. The
//! normal test draws the UML pack at every hand and checks that every shape draws in its cell;
//! the ignored test compares the clean-hand sheet with the committed golden (or regenerates it
//! with `CRTALO_UPDATE_GOLDEN=1 cargo test --locked --test pack_golden -- --ignored`).
use image::RgbaImage;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PACK: &str = "uml";
const COLS: usize = 6;
const CELL_W: f32 = 260.0;
const CELL_H: f32 = 190.0;
const HEADING_H: f32 = 34.0;
const MARGIN: f32 = 24.0;
const SECTION_GAP: f32 = 12.0;
const CAPTION_H: f32 = 18.0;
const HANDS: &[&str] = &["clean", "careful", "sketch", "loose", "mine"];

struct Sheet {
    document: Value,
    width: u32,
    height: u32,
    /// `(shape id, [x, y, w, h])` of the drawing area of each shape's cell.
    cells: Vec<(String, [f32; 4])>,
}

fn pack() -> Value {
    let text = include_str!("../assets/packs/uml.crtalo-pack.json");
    serde_json::from_str(text).expect("the UML pack is valid JSON")
}

fn color(value: &str) -> String {
    match value {
        "paper" => "#f9f8fd".into(),
        "ink" => "#1a1723".into(),
        "auto" => "#1a1723".into(),
        other => other.into(),
    }
}

fn shape_element(shape: &Value, version: &str, hand: &str) -> Value {
    let label = &shape["label"];
    let mut data = json!({
        "parts": shape["parts"].clone(),
        "keep_aspect": shape.get("keep_aspect").and_then(Value::as_bool).unwrap_or(false),
        "label_at": label.get("at").and_then(Value::as_str).unwrap_or("inside"),
    });
    if let Some(b) = label.get("box") {
        data["label_box"] = b.clone();
    }
    let style = shape.get("style");
    let fill = style
        .and_then(|s| s.get("fill"))
        .and_then(Value::as_str)
        .unwrap_or("paper");
    let stroke = style
        .and_then(|s| s.get("stroke"))
        .and_then(Value::as_str)
        .unwrap_or("ink");
    let stroke_width = style
        .and_then(|s| s.get("stroke_width"))
        .and_then(Value::as_f64)
        .unwrap_or(2.0);
    json!({
        "id": format!("{PACK}-{}", shape["id"].as_str().unwrap()),
        "kind": "shape",
        "label": shape["name"],
        "hand": hand,
        "style": {
            "stroke": color(stroke),
            "fill": color(fill),
            "stroke_width": stroke_width,
            "fill_style": "solid",
            "opacity": 1.0,
            "font_size": 13.0,
            "roughness": 0.0,
        },
        "shape": data,
        "stencil": {
            "pack": PACK,
            "id": shape["id"],
            "version": version,
        },
        "ports": shape.get("ports").cloned().unwrap_or(Value::Null),
    })
}

fn build_sheet(hand: &str) -> Sheet {
    let pack = pack();
    let version = pack["version"].as_str().unwrap_or("1.0.0");
    let mut elements: Vec<Value> = Vec::new();
    let mut cells = Vec::new();
    let width = (MARGIN * 2.0 + COLS as f32 * CELL_W).ceil();
    let mut y = MARGIN;
    for category in pack["categories"].as_array().expect("categories") {
        let category_id = category["id"].as_str().unwrap();
        let name = category["name"].as_str().unwrap();
        elements.push(json!({
            "id": format!("heading-{category_id}"),
            "kind": "text",
            "x": MARGIN + 8.0,
            "y": y,
            "w": 400.0,
            "h": HEADING_H,
            "label": name,
            "style": {
                "stroke": "transparent",
                "fill": "transparent",
                "stroke_width": 0.0,
                "font_size": 18.0,
                "align": "left",
                "text_color": "#1a1723",
            }
        }));
        y += HEADING_H;
        let shapes: Vec<&Value> = pack["shapes"]
            .as_array()
            .expect("shapes")
            .iter()
            .filter(|s| s["category"].as_str() == Some(category_id))
            .collect();
        let rows = shapes.len().div_ceil(COLS);
        for (index, shape) in shapes.iter().enumerate() {
            let col = index % COLS;
            let row = index / COLS;
            let cell_x = MARGIN + col as f32 * CELL_W;
            let cell_y = y + row as f32 * CELL_H;
            let size = shape["size"].as_array().expect("size");
            let w = size[0].as_f64().unwrap() as f32;
            let h = size[1].as_f64().unwrap() as f32;
            let id = shape["id"].as_str().unwrap();
            let mut element = shape_element(shape, version, hand);
            element["x"] = json!(cell_x + (CELL_W - w) / 2.0);
            element["y"] = json!(cell_y + (CELL_H - CAPTION_H - h) / 2.0);
            element["w"] = json!(w);
            element["h"] = json!(h);
            elements.push(element);
            elements.push(json!({
                "id": format!("caption-{}", id),
                "kind": "text",
                "x": cell_x + 4.0,
                "y": cell_y + CELL_H - CAPTION_H + 2.0,
                "w": CELL_W - 8.0,
                "h": CAPTION_H - 2.0,
                "label": id,
                "style": {
                    "stroke": "transparent",
                    "fill": "transparent",
                    "stroke_width": 0.0,
                    "font_size": 10.5,
                    "align": "center",
                    "text_color": "#7a7488",
                }
            }));
            cells.push((
                id.to_owned(),
                [cell_x, cell_y, CELL_W, CELL_H - CAPTION_H - 2.0],
            ));
        }
        y += rows as f32 * CELL_H + SECTION_GAP;
    }
    let height = (y - SECTION_GAP + MARGIN).ceil();
    let document = json!({
        "version": 2,
        "meta": { "title": format!("UML pack — {hand}"), "grid_size": 16 },
        "viewport": { "pan_x": 0.0, "pan_y": 0.0, "zoom": 1.0 },
        "elements": elements,
    });
    Sheet {
        document,
        width: width as u32,
        height: height as u32,
        cells,
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/packs")
        .join(format!("{PACK}.png"))
}

fn render_sheet(scratch: &Path, sheet: &Sheet, hand: &str) -> PathBuf {
    let document = scratch.join(format!("uml-{hand}.json"));
    let png = scratch.join(format!("uml-{hand}.png"));
    fs::write(&document, sheet.document.to_string()).unwrap();
    let size = format!("{}x{}", sheet.width, sheet.height);
    let output = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--headless-document")
        .arg(&document)
        .args([
            "--canvas-only",
            "--plain",
            "--theme",
            "light",
            "--view",
            &format!("0,0,{},{}", sheet.width, sheet.height),
            "--size",
            &size,
            "--scale",
            "1",
            "--frames",
            "1",
            "--snap",
        ])
        .arg(&png)
        .env("HOME", scratch)
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        .env("XDG_STATE_HOME", scratch.join("state"))
        .env("XDG_CACHE_HOME", scratch.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .expect("run crtalo");
    assert!(
        output.status.success(),
        "rendering uml {hand} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    png
}

fn open_png(path: &Path, width: u32, height: u32) -> RgbaImage {
    let picture = image::open(path)
        .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", path.display()))
        .to_rgba8();
    assert_eq!(picture.dimensions(), (width, height), "{}", path.display());
    picture
}

fn compare(actual: &RgbaImage, golden: &RgbaImage) -> (usize, RgbaImage) {
    let mut diff = golden.clone();
    let mut differing = 0usize;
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
        if worst > 4 {
            differing += 1;
            diff.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        } else {
            let faded = expected.0.map(|c| (u16::from(c) * 3 / 10 + 179) as u8);
            diff.put_pixel(x, y, image::Rgba(faded));
        }
    }
    (differing, diff)
}

#[test]
fn uml_pack_renders_every_shape_at_every_hand() {
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "crtalo-pack-golden-{}",
        uuid::Uuid::new_v4().simple()
    )));
    fs::create_dir_all(&scratch.0).unwrap();
    for hand in HANDS {
        let sheet = build_sheet(hand);
        let png = render_sheet(&scratch.0, &sheet, hand);
        let picture = open_png(&png, sheet.width, sheet.height);
        let background = *picture.get_pixel(0, 0);
        for (id, [x, y, w, h]) in &sheet.cells {
            let (x0, y0) = (*x as u32, *y as u32);
            let (x1, y1) = ((*x + *w) as u32, (*y + *h) as u32);
            let mut drawn = 0usize;
            for py in y0..y1 {
                for px in x0..x1 {
                    let p = *picture.get_pixel(px, py);
                    let worst =
                        p.0.iter()
                            .zip(background.0)
                            .take(3)
                            .map(|(a, b)| a.abs_diff(b))
                            .max()
                            .unwrap_or(0);
                    if worst > 10 {
                        drawn += 1;
                    }
                }
            }
            assert!(
                drawn > 20,
                "uml/{id} drew only {drawn} pixels at hand {hand}"
            );
        }
    }
}

#[test]
#[ignore = "golden pixels need a GPU: cargo test --locked --test pack_golden -- --ignored"]
fn uml_pack_sheet_matches_golden() {
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "crtalo-pack-golden-update-{}",
        uuid::Uuid::new_v4().simple()
    )));
    fs::create_dir_all(&scratch.0).unwrap();
    let sheet = build_sheet("clean");
    let png = render_sheet(&scratch.0, &sheet, "clean");
    let actual = open_png(&png, sheet.width, sheet.height);
    let golden_path = golden_path();
    let update = std::env::var("CRTALO_UPDATE_GOLDEN").is_ok_and(|v| v == "1");
    if update {
        fs::create_dir_all(golden_path.parent().unwrap()).unwrap();
        fs::copy(&png, &golden_path).unwrap();
        eprintln!("wrote {}", golden_path.display());
        return;
    }
    let golden = open_png(&golden_path, sheet.width, sheet.height);
    let (differing, diff) = compare(&actual, &golden);
    let total = u64::from(sheet.width) * u64::from(sheet.height);
    let share = differing as f64 / total as f64;
    if share > 0.001 {
        let diff_dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
            .join("golden-diff");
        fs::create_dir_all(&diff_dir).unwrap();
        let actual_out = diff_dir.join("uml.actual.png");
        let diff_out = diff_dir.join("uml.diff.png");
        actual.save(&actual_out).unwrap();
        diff.save(&diff_out).unwrap();
        panic!(
            "uml pack sheet: {differing} pixels differ ({:.3}%); actual {}, diff {}",
            share * 100.0,
            actual_out.display(),
            diff_out.display()
        );
    }
}
