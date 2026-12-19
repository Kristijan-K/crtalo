//! Bundled shape-pack content checks and golden sheets (`docs/next/shape-packs.md` §7).
//!
//! The sheets under `tests/golden/packs/` are one labelled page per bundled pack, rendered
//! headless in the clean hand and reviewed by a person. The drawing tests also render every sheet
//! in each offered hand (clean, careful, sketch, loose) and require every shape's tile to be
//! non-blank, so a missing or empty shape fails even without comparing pixels.
//!
//! Regenerate the committed sheets after an intended change and review them:
//!   CRTALO_UPDATE_GOLDENS=1 cargo test --locked --test pack_goldens -- --ignored
//! Compare against the committed sheets (needs a GPU/software renderer):
//!   cargo test --locked --test pack_goldens -- --ignored

use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

const PACKS: &[&str] = &[
    "flowchart",
    "bpmn",
    "c4",
    "network",
    "cloud",
    "kubernetes",
    "aws",
    "azure",
    "gcp",
];
const HANDS: &[&str] = &["clean", "careful", "sketch", "loose"];

const PAPER: &str = "#fbfaf4";
const INK: &str = "#1f2937";
const TEXT: &str = "#1f2937";
const MUTED: &str = "#6b7280";

const HEADER: u32 = 76;
const MARGIN: u32 = 24;

struct SheetConfig {
    columns: u32,
    tile_w: u32,
    tile_h: u32,
    max_w: f32,
    max_h: f32,
}

fn config(id: &str) -> SheetConfig {
    match id {
        "flowchart" => SheetConfig {
            columns: 4,
            tile_w: 250,
            tile_h: 195,
            max_w: 180.0,
            max_h: 110.0,
        },
        "bpmn" => SheetConfig {
            columns: 5,
            tile_w: 250,
            tile_h: 205,
            max_w: 170.0,
            max_h: 95.0,
        },
        "c4" => SheetConfig {
            columns: 3,
            tile_w: 370,
            tile_h: 230,
            max_w: 260.0,
            max_h: 130.0,
        },
        "network" => SheetConfig {
            columns: 5,
            tile_w: 230,
            tile_h: 180,
            max_w: 150.0,
            max_h: 104.0,
        },
        "cloud" => SheetConfig {
            columns: 4,
            tile_w: 260,
            tile_h: 210,
            max_w: 180.0,
            max_h: 120.0,
        },
        "kubernetes" => SheetConfig {
            columns: 5,
            tile_w: 240,
            tile_h: 190,
            max_w: 90.0,
            max_h: 90.0,
        },
        "aws" => SheetConfig {
            columns: 5,
            tile_w: 240,
            tile_h: 190,
            max_w: 90.0,
            max_h: 90.0,
        },
        "azure" => SheetConfig {
            columns: 5,
            tile_w: 240,
            tile_h: 190,
            max_w: 90.0,
            max_h: 90.0,
        },
        "gcp" => SheetConfig {
            columns: 5,
            tile_w: 240,
            tile_h: 190,
            max_w: 90.0,
            max_h: 90.0,
        },
        other => panic!("no sheet layout for pack {other}"),
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn pack_path(id: &str) -> PathBuf {
    repo_root()
        .join("assets/packs")
        .join(format!("{id}.crtalo-pack.json"))
}

fn load_pack(id: &str) -> Value {
    let path = pack_path(id);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn golden_dir() -> PathBuf {
    repo_root().join("tests/golden/packs")
}

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "crtalo-pack-goldens-{tag}-{}",
        Uuid::new_v4().simple()
    ));
    fs::create_dir_all(root.join("runtime")).unwrap();
    root
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// --- Path flattening and label-box checks ---------------------------------

#[derive(Clone, Copy, Debug)]
enum Tok {
    Cmd(char),
    Num(f32),
}

fn tokenize_path(d: &str) -> Vec<Tok> {
    let bytes = d.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            out.push(Tok::Cmd(b as char));
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_digit()
                || bytes[i] == b'.'
                || bytes[i] == b'-'
                || bytes[i] == b'+')
            && !(bytes[i] == b'-' || bytes[i] == b'+')
        {
            i += 1;
        }
        let text = std::str::from_utf8(&bytes[start..i]).unwrap();
        out.push(Tok::Num(
            text.parse::<f32>()
                .unwrap_or_else(|_| panic!("bad number {text:?} in {d:?}")),
        ));
    }
    out
}

fn flatten_path(d: &str) -> Vec<Vec<[f32; 2]>> {
    let tokens = tokenize_path(d);
    let mut rings: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut current_ring: Vec<[f32; 2]> = Vec::new();
    let mut current = [0.0f32, 0.0];
    let mut start = [0.0f32, 0.0];
    let mut i = 0usize;
    while i < tokens.len() {
        let Tok::Cmd(cmd) = tokens[i] else {
            panic!("number before command in path {d:?}");
        };
        i += 1;
        let relative = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        if upper == 'Z' {
            if !current_ring.is_empty() {
                if current_ring.first() != current_ring.last() {
                    current_ring.push(current_ring[0]);
                }
                rings.push(std::mem::take(&mut current_ring));
            }
            current = start;
            continue;
        }
        let arity = match upper {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            _ => panic!("unsupported path command {cmd} in {d:?}"),
        };
        let mut first = true;
        while i < tokens.len() {
            let Tok::Num(_) = tokens[i] else { break };
            let mut nums = [0.0f32; 6];
            for slot in nums.iter_mut().take(arity) {
                let Some(Tok::Num(value)) = tokens.get(i) else {
                    panic!("command {cmd} missing numbers in {d:?}");
                };
                *slot = *value;
                i += 1;
            }
            let rel = |dx: f32, dy: f32| -> [f32; 2] {
                if relative {
                    [current[0] + dx, current[1] + dy]
                } else {
                    [dx, dy]
                }
            };
            match upper {
                'M' => {
                    let p = rel(nums[0], nums[1]);
                    if first {
                        if !current_ring.is_empty() {
                            rings.push(std::mem::take(&mut current_ring));
                        }
                        start = p;
                    }
                    // Extra pairs after M draw implicit line-to points.
                    current_ring.push(p);
                    current = p;
                }
                'L' => {
                    let p = rel(nums[0], nums[1]);
                    current_ring.push(p);
                    current = p;
                }
                'H' => {
                    let x = if relative {
                        current[0] + nums[0]
                    } else {
                        nums[0]
                    };
                    current = [x, current[1]];
                    current_ring.push(current);
                }
                'V' => {
                    let y = if relative {
                        current[1] + nums[0]
                    } else {
                        nums[0]
                    };
                    current = [current[0], y];
                    current_ring.push(current);
                }
                'C' => {
                    let c1 = rel(nums[0], nums[1]);
                    let c2 = rel(nums[2], nums[3]);
                    let end = rel(nums[4], nums[5]);
                    let p0 = current;
                    for step in 1..=12 {
                        let t = step as f32 / 12.0;
                        let u = 1.0 - t;
                        let x = u * u * u * p0[0]
                            + 3.0 * u * u * t * c1[0]
                            + 3.0 * u * t * t * c2[0]
                            + t * t * t * end[0];
                        let y = u * u * u * p0[1]
                            + 3.0 * u * u * t * c1[1]
                            + 3.0 * u * t * t * c2[1]
                            + t * t * t * end[1];
                        current_ring.push([x, y]);
                    }
                    current = end;
                }
                'Q' => {
                    let c1 = rel(nums[0], nums[1]);
                    let end = rel(nums[2], nums[3]);
                    let p0 = current;
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let u = 1.0 - t;
                        let x = u * u * p0[0] + 2.0 * u * t * c1[0] + t * t * end[0];
                        let y = u * u * p0[1] + 2.0 * u * t * c1[1] + t * t * end[1];
                        current_ring.push([x, y]);
                    }
                    current = end;
                }
                _ => panic!("unsupported path command {cmd}"),
            }
            first = false;
        }
    }
    if current_ring.len() >= 2 {
        rings.push(current_ring);
    }
    rings
}

fn point_on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> bool {
    let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    if cross.abs() > 1e-4 {
        return false;
    }
    let dot = (p[0] - a[0]) * (p[0] - b[0]) + (p[1] - a[1]) * (p[1] - b[1]);
    dot <= 1e-4
}

fn in_polygon(p: [f32; 2], poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[j];
        if point_on_segment(p, a, b) {
            return true;
        }
        if ((a[1] > p[1]) != (b[1] > p[1]))
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn inside_shape(p: [f32; 2], rings: &[Vec<[f32; 2]>], even_odd: bool) -> bool {
    if even_odd {
        rings.iter().filter(|ring| in_polygon(p, ring)).count() % 2 == 1
    } else {
        rings.iter().any(|ring| in_polygon(p, ring))
    }
}

// --- Sheet document --------------------------------------------------------

fn resolve_color(value: &str, tokens: &serde_json::Map<String, Value>) -> String {
    let mut current = value;
    for _ in 0..8 {
        match current {
            "paper" => return "#ffffff".into(),
            "ink" | "auto" => return INK.into(),
            other if other.starts_with('$') => {
                let key = &other[1..];
                match tokens.get(key).and_then(Value::as_str) {
                    Some(next) => current = next,
                    None => return INK.into(),
                }
            }
            other => return other.to_owned(),
        }
    }
    INK.into()
}

struct BuiltSheet {
    document: Value,
    width: u32,
    height: u32,
    /// Shape tile rectangles (x0, y0, x1, y1), excluding the caption line.
    tiles: Vec<(String, [u32; 4])>,
}

fn build_sheet(pack: &Value, hand: &str) -> BuiltSheet {
    let id = pack["id"].as_str().unwrap();
    let cfg = config(id);
    let name = pack["name"].as_str().unwrap();
    let version = pack["version"].as_str().unwrap_or("");
    let tokens = pack["tokens"].as_object().cloned().unwrap_or_default();
    let shapes = pack["shapes"].as_array().unwrap();
    let rows = (shapes.len() as u32).div_ceil(cfg.columns);
    let width = MARGIN * 2 + cfg.columns * cfg.tile_w;
    let height = HEADER + rows * cfg.tile_h + MARGIN;
    let mut elements = Vec::new();

    elements.push(json!({
        "id": "sheet-title",
        "kind": "text",
        "x": MARGIN as f32,
        "y": 18.0,
        "w": (width - 2 * MARGIN) as f32,
        "h": 40.0,
        "label": format!("{name} {version} · {} shapes · {}", shapes.len(), hand),
        "style": {
            "stroke": "#111827",
            "fill": "transparent",
            "stroke_width": 0.0,
            "corner_radius": 0.0,
            "font_size": 22.0,
            "align": "left"
        }
    }));

    let mut tiles = Vec::new();
    for (index, shape) in shapes.iter().enumerate() {
        let shape_id = shape["id"].as_str().unwrap();
        let shape_name = shape["name"].as_str().unwrap();
        let size = shape["size"].as_array().unwrap();
        let natural_w = size[0].as_f64().unwrap() as f32;
        let natural_h = size[1].as_f64().unwrap() as f32;
        // Cloud boundary frames, the Kubernetes namespace and the AWS/Azure/GCP boundary
        // frames are large containers: show them big enough that their titles and emblems fit.
        let (fit_w, fit_h) = if id == "cloud" && shape_id.ends_with("-boundary") {
            (240.0_f32, 152.0_f32)
        } else if (id == "kubernetes" && shape_id == "namespace")
            || (id == "aws"
                && matches!(
                    shape_id,
                    "account" | "region" | "availability-zone" | "vpc" | "subnet"
                ))
            || (id == "azure"
                && matches!(
                    shape_id,
                    "subscription" | "resource-group" | "region" | "vnet" | "subnet"
                ))
            || (id == "gcp"
                && matches!(
                    shape_id,
                    "organization" | "project" | "region" | "zone" | "vpc"
                ))
        {
            (220.0_f32, 130.0_f32)
        } else {
            (cfg.max_w, cfg.max_h)
        };
        let scale = (fit_w / natural_w.max(1.0)).min(fit_h / natural_h.max(1.0));
        let w = natural_w * scale;
        let h = natural_h * scale;
        let col = index as u32 % cfg.columns;
        let row = index as u32 / cfg.columns;
        let tile_x = MARGIN + col * cfg.tile_w;
        let tile_y = HEADER + row * cfg.tile_h;
        let label_at = shape["label"]["at"].as_str().unwrap_or("inside");
        let x = if label_at == "right" {
            tile_x as f32 + 22.0
        } else {
            tile_x as f32 + (cfg.tile_w as f32 - w) / 2.0
        };
        let y = tile_y as f32 + 24.0;

        let style = shape.get("style").cloned().unwrap_or_else(|| json!({}));
        let fill = resolve_color(style["fill"].as_str().unwrap_or("paper"), &tokens);
        let stroke_color = resolve_color(style["stroke"].as_str().unwrap_or("ink"), &tokens);
        let stroke_width = style["stroke_width"].as_f64().unwrap_or(2.0) as f32;

        let mut shape_data = serde_json::Map::new();
        shape_data.insert("parts".into(), shape["parts"].clone());
        if shape["keep_aspect"].as_bool().unwrap_or(false) {
            shape_data.insert("keep_aspect".into(), json!(true));
        }
        shape_data.insert("label_at".into(), json!(label_at));
        if let Some(label_box) = shape["label"].get("box") {
            shape_data.insert("label_box".into(), label_box.clone());
        }
        let label_text = if id == "c4" && shape_id != "boundary" {
            format!("{shape_name}\n[Technology]\nDescription")
        } else {
            shape_name.to_owned()
        };

        elements.push(json!({
            "id": format!("shape-{shape_id}"),
            "kind": "shape",
            "x": x,
            "y": y,
            "w": w,
            "h": h,
            "label": label_text,
            "brush": "ink",
            "hand": hand,
            "style": {
                "stroke": stroke_color,
                "fill": fill,
                "stroke_width": stroke_width,
                "corner_radius": 0.0,
                "text_color": TEXT
            },
            "shape": Value::Object(shape_data)
        }));
        elements.push(json!({
            "id": format!("caption-{shape_id}"),
            "kind": "text",
            "x": tile_x as f32 + 6.0,
            "y": (tile_y + cfg.tile_h - 28) as f32,
            "w": (cfg.tile_w - 12) as f32,
            "h": 18.0,
            "label": shape_id,
            "style": {
                "stroke": MUTED,
                "fill": "transparent",
                "stroke_width": 0.0,
                "corner_radius": 0.0,
                "font_size": 11.0,
                "align": "center"
            }
        }));

        tiles.push((
            shape_id.to_owned(),
            [
                tile_x,
                tile_y + 2,
                tile_x + cfg.tile_w,
                tile_y + cfg.tile_h - 30,
            ],
        ));
    }

    BuiltSheet {
        document: json!({
            "version": 2,
            "meta": {"title": format!("{name} pack sheet"), "paper": PAPER},
            "viewport": {"pan_x": 0.0, "pan_y": 0.0, "zoom": 1.0},
            "elements": elements
        }),
        width,
        height,
        tiles,
    }
}

fn render_sheet(root: &Path, pack_id: &str, hand: &str, out: &Path) -> BuiltSheet {
    let pack = load_pack(pack_id);
    let sheet = build_sheet(&pack, hand);
    let document_path = root.join(format!("{pack_id}-{hand}.json"));
    fs::write(
        &document_path,
        serde_json::to_vec(&sheet.document).expect("sheet JSON"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--headless-document")
        .arg(&document_path)
        .args([
            "--canvas-only",
            "--plain",
            "--theme",
            "light",
            "--view",
            &format!("0,0,{},{}", sheet.width, sheet.height),
            "--size",
            &format!("{}x{}", sheet.width, sheet.height),
            "--scale",
            "1",
            "--frames",
            "1",
            "--snap",
        ])
        .arg(out)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_RUNTIME_DIR", root.join("runtime"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "rendering {pack_id} ({hand}) failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    sheet
}

fn differing_pixels(tile: &RgbaImage, background: Rgba<u8>) -> usize {
    tile.pixels()
        .filter(|pixel| {
            pixel
                .0
                .iter()
                .zip(background.0)
                .take(3)
                .any(|(a, b)| a.abs_diff(b) > 8)
        })
        .count()
}

// --- Tests -----------------------------------------------------------------

#[test]
fn bundled_packs_have_ports_and_inside_label_boxes_inside_the_outline() {
    for id in PACKS {
        let pack = load_pack(id);
        assert_eq!(pack["format"], "crtalo-pack/1", "{id}");
        assert_eq!(pack["id"], *id, "{id}");
        assert_eq!(pack["license"]["name"], "MIT", "{id}");
        let shapes = pack["shapes"].as_array().unwrap();
        assert!(!shapes.is_empty(), "{id} has shapes");
        let mut ids = HashSet::new();
        for shape in shapes {
            let shape_id = shape["id"].as_str().unwrap();
            assert!(
                ids.insert(shape_id.to_owned()),
                "{id}: duplicate shape {shape_id}"
            );
            assert_eq!(shape["type"], "path", "{id}/{shape_id}");
            let parts = shape["parts"].as_array().unwrap();
            assert!(!parts.is_empty(), "{id}/{shape_id} has parts");
            let outline_part = parts.iter().position(|part| {
                part.get("paint").is_none() || part.get("paint") == Some(&json!("outline"))
            });
            assert!(
                outline_part.is_none() || outline_part == Some(0),
                "{id}/{shape_id}: outline must be the first part"
            );

            // Ports: a preset or a non-empty list inside 0..1 with unique names.
            let ports = shape
                .get("ports")
                .unwrap_or_else(|| panic!("{id}/{shape_id} has no ports field"));
            match ports {
                Value::String(preset) => assert!(
                    preset == "box" || preset == "none",
                    "{id}/{shape_id}: unknown ports preset {preset:?}"
                ),
                Value::Array(list) => {
                    assert!(
                        !list.is_empty(),
                        "{id}/{shape_id}: ports list is empty (use \"none\")"
                    );
                    let mut names = HashSet::new();
                    for port in list {
                        let name = port["name"].as_str().unwrap();
                        assert!(
                            names.insert(name.to_owned()),
                            "{id}/{shape_id}: duplicate port {name}"
                        );
                        let at = port["at"].as_array().unwrap();
                        assert_eq!(at.len(), 2, "{id}/{shape_id}: port {name}");
                        for value in at {
                            let value = value.as_f64().unwrap();
                            assert!(
                                (0.0..=1.0).contains(&value),
                                "{id}/{shape_id}: port {name} outside the box"
                            );
                        }
                    }
                }
                other => panic!("{id}/{shape_id}: bad ports {other}"),
            }

            // An inside label box must lie inside the outline part's flattened shape.
            let label = &shape["label"];
            if label["at"] == "inside" {
                let box_fractions = label["box"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{id}/{shape_id}: inside label needs a box"));
                let [bx, by, bw, bh] =
                    [0, 1, 2, 3].map(|i| box_fractions[i].as_f64().unwrap() as f32);
                if let Some(index) = outline_part {
                    let d = parts[index]["d"].as_str().unwrap();
                    let rings = flatten_path(d);
                    let even_odd = parts[index]["fill_rule"] == json!("evenodd");
                    let points = [
                        [bx, by],
                        [bx + bw, by],
                        [bx, by + bh],
                        [bx + bw, by + bh],
                        [bx + bw / 2.0, by + bh / 2.0],
                    ];
                    for point in points {
                        assert!(
                            inside_shape(point, &rings, even_odd),
                            "{id}/{shape_id}: label box corner/point {point:?} lies outside the outline"
                        );
                    }
                }
            }
        }
    }
}

fn render_every_shape_in_every_hand(id: &str) {
    let scratch = Scratch(temp_root(id));
    for hand in HANDS {
        let out = scratch.0.join(format!("{id}-{hand}.png"));
        let sheet = render_sheet(&scratch.0, id, hand, &out);
        let picture = image::open(&out)
            .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", out.display()))
            .to_rgba8();
        assert_eq!(
            picture.dimensions(),
            (sheet.width, sheet.height),
            "{id} {hand}"
        );
        let background = *picture.get_pixel(0, 0);
        for (shape_id, [x0, y0, x1, y1]) in &sheet.tiles {
            let crop = image::imageops::crop_imm(&picture, *x0, *y0, x1 - x0, y1 - y0).to_image();
            let drawn = differing_pixels(&crop, background);
            assert!(
                drawn > 40,
                "{id}/{shape_id} renders blank in hand {hand}: {drawn} pixels differ from the paper"
            );
        }
    }
}

#[test]
fn flowchart_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("flowchart");
}

#[test]
fn bpmn_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("bpmn");
}

#[test]
fn c4_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("c4");
}

#[test]
fn network_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("network");
}

#[test]
fn cloud_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("cloud");
}

#[test]
fn kubernetes_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("kubernetes");
}

#[test]
fn aws_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("aws");
}

#[test]
fn azure_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("azure");
}

#[test]
fn gcp_shapes_render_in_every_hand() {
    render_every_shape_in_every_hand("gcp");
}

#[test]
fn committed_golden_sheets_exist_and_are_drawn() {
    for id in PACKS {
        let path = golden_dir().join(format!("{id}.png"));
        let picture = image::open(&path)
            .unwrap_or_else(|e| {
                panic!(
                    "{}: {e} (run CRTALO_UPDATE_GOLDENS=1 cargo test --locked --test pack_goldens -- --ignored)",
                    path.display()
                )
            })
            .to_rgba8();
        let pack = load_pack(id);
        let cfg = config(id);
        let shapes = pack["shapes"].as_array().unwrap().len() as u32;
        let rows = shapes.div_ceil(cfg.columns);
        let expected = (
            MARGIN * 2 + cfg.columns * cfg.tile_w,
            HEADER + rows * cfg.tile_h + MARGIN,
        );
        assert_eq!(picture.dimensions(), expected, "{}", path.display());
        let background = *picture.get_pixel(0, 0);
        assert!(
            differing_pixels(&picture, background) > 5000,
            "{} looks blank",
            path.display()
        );
    }
}

const PIXEL_TOLERANCE: u8 = 6;
const MAX_DIFFERING_SHARE: f64 = 0.002;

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
        if worst > PIXEL_TOLERANCE {
            differing += 1;
            diff.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        } else {
            let blended = Rgba([
                (u16::from(expected[0]) * 3 / 4 + 64) as u8,
                (u16::from(expected[1]) * 3 / 4 + 64) as u8,
                (u16::from(expected[2]) * 3 / 4 + 64) as u8,
                255,
            ]);
            diff.put_pixel(x, y, blended);
        }
    }
    (differing, diff)
}

#[test]
#[ignore = "renders headless pictures; run with --ignored"]
fn bundled_pack_goldens_match_rendered_sheets() {
    let update = std::env::var_os("CRTALO_UPDATE_GOLDENS").is_some();
    let scratch = Scratch(temp_root("compare"));
    fs::create_dir_all(golden_dir()).unwrap();
    let diff_dir = repo_root().join("target/golden-diff/packs");
    let mut failures = Vec::new();
    for id in PACKS {
        let actual_path = scratch.0.join(format!("{id}.png"));
        let sheet = render_sheet(&scratch.0, id, "clean", &actual_path);
        let golden_path = golden_dir().join(format!("{id}.png"));
        if update {
            fs::copy(&actual_path, &golden_path).unwrap();
            println!("updated {}", golden_path.display());
            continue;
        }
        let golden = match image::open(&golden_path) {
            Ok(picture) => picture.to_rgba8(),
            Err(e) => {
                failures.push(format!(
                    "{id}: no golden at {} ({e}); run with CRTALO_UPDATE_GOLDENS=1",
                    golden_path.display()
                ));
                continue;
            }
        };
        let actual = image::open(&actual_path).unwrap().to_rgba8();
        if golden.dimensions() != actual.dimensions() {
            failures.push(format!(
                "{id}: golden is {:?}, rendered {:?}",
                golden.dimensions(),
                actual.dimensions()
            ));
            continue;
        }
        let (differing, diff) = compare(&actual, &golden);
        let share = differing as f64 / (sheet.width as f64 * sheet.height as f64);
        if share > MAX_DIFFERING_SHARE {
            fs::create_dir_all(&diff_dir).unwrap();
            let diff_path = diff_dir.join(format!("{id}.png"));
            diff.save(&diff_path).unwrap();
            failures.push(format!(
                "{id}: {differing} pixels differ ({:.4}%); see {}",
                share * 100.0,
                diff_path.display()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} pack sheet(s) do not match their goldens:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
