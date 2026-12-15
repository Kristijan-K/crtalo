//! Unit tests of the pixel statistics (script_pixels.rs): the measurements on known pictures, the
//! blank-area search, and `canvas.pixels` end to end through a host that paints the drawing.

use super::*;
use crate::canvas_api::look::{self, Frame};
use crate::canvas_api::testing::Recorder;
use crate::canvas_api::{Change, Draft, Host, ImageSource, LookRequest, Mode, Profile};
use crate::scene::{Document, Element};
use image::{Rgba, RgbaImage};

/// A frame of `size` pixels showing the world rectangle `[0, 0, size, size]` at one pixel a unit.
fn unit_frame(size: u32) -> Frame {
    Frame {
        world: [0.0, 0.0, size as f32, size as f32],
        px: [size, size],
        scale: 1.0,
    }
}

/// A white picture with a black block at `[x, y, w, h]`.
fn block_picture(size: u32, x: u32, y: u32, w: u32, h: u32) -> RgbaImage {
    let mut image = RgbaImage::from_pixel(size, size, Rgba([255, 255, 255, 255]));
    for py in y..y + h {
        for px in x..x + w {
            image.put_pixel(px, py, Rgba([0, 0, 0, 255]));
        }
    }
    image
}

#[test]
fn a_black_block_on_white_has_its_coverage_bounds_colours_and_full_contrast() {
    let image = block_picture(100, 10, 10, 20, 20);
    let out = analyse(&image, unit_frame(100));
    assert_eq!(out["empty"], false, "{out}");
    assert_eq!(out["coverage"], 0.04, "{out}");
    assert_eq!(out["ink_bounds"], json!([10.0, 10.0, 20.0, 20.0]), "{out}");
    assert_eq!(out["colours"][0]["hex"], "#ffffff", "{out}");
    assert_eq!(out["colours"][0]["role"], "paper", "{out}");
    assert_eq!(out["colours"][1]["hex"], "#000000", "{out}");
    assert_eq!(out["colours"][1]["role"], "ink", "{out}");
    assert_eq!(out["min_contrast"], 21.0, "{out}");
    assert_eq!(out["pixels"], json!([100, 100]));
}

#[test]
fn a_blank_picture_is_empty_with_no_ink_and_the_whole_grid_free() {
    let image = RgbaImage::from_pixel(64, 64, Rgba([240, 240, 240, 255]));
    let out = analyse(&image, unit_frame(64));
    assert_eq!(out["empty"], true, "{out}");
    assert_eq!(out["coverage"], 0.0);
    assert_eq!(out["ink_bounds"], Value::Null);
    assert_eq!(out["min_contrast"], Value::Null);
    assert_eq!(out["blank_share"], 1.0, "{out}");
}

#[test]
fn transparent_pixels_are_neither_paper_nor_ink() {
    let mut image = RgbaImage::from_pixel(40, 40, Rgba([255, 255, 255, 255]));
    for y in 0..40 {
        for x in 0..20 {
            image.put_pixel(x, y, Rgba([0, 0, 0, 0]));
        }
    }
    let out = analyse(&image, unit_frame(40));
    assert_eq!(
        out["empty"], true,
        "a fully transparent half is not ink: {out}"
    );
}

#[test]
fn the_largest_blank_area_avoids_the_block_and_is_large() {
    let image = block_picture(100, 10, 10, 20, 20);
    let out = analyse(&image, unit_frame(100));
    let first = out["blank"][0].as_array().unwrap();
    let f: Vec<f64> = first.iter().map(|v| v.as_f64().unwrap()).collect();
    let (x, y, w, h) = (f[0], f[1], f[2], f[3]);
    assert!(
        w * h >= 6000.0,
        "the largest blank area is at least 60% of the picture: {out}"
    );
    let clear = x + w <= 10.0 || x >= 30.0 || y + h <= 10.0 || y >= 30.0;
    assert!(clear, "the blank area {f:?} overlaps the block");
}

#[test]
fn the_largest_empty_rectangle_is_found_on_a_small_grid() {
    // 4 by 3 cells with one occupied in the middle: the right two columns are the largest free area.
    let mut occupied = vec![false; 12];
    occupied[5] = true; // row 1, column 1
    assert_eq!(largest_empty(&occupied, 4, 3), Some((2, 0, 2, 3)));
    // A full grid has nothing free.
    assert_eq!(largest_empty(&[true; 12], 4, 3), None);
}

#[test]
fn contrast_follows_the_wcag_ratio_between_paper_and_ink() {
    let black = luminance([0, 0, 0]);
    let white = luminance([255, 255, 255]);
    assert!((contrast_ratio(white, black) - 21.0).abs() < 1e-9);
    let grey = luminance([119, 119, 119]);
    let ratio = contrast_ratio(white, grey);
    assert!(
        (4.4..4.6).contains(&ratio),
        "a 119 grey on white is about 4.5:1, got {ratio}"
    );
}

#[test]
fn the_dominant_colours_are_shares_of_the_whole_picture() {
    let mut image = RgbaImage::from_pixel(10, 10, Rgba([255, 255, 255, 255]));
    for x in 0..5 {
        for y in 0..10 {
            image.put_pixel(x, y, Rgba([200, 30, 30, 255]));
        }
    }
    let out = analyse(&image, unit_frame(10));
    let red = out["colours"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["role"] == "ink")
        .unwrap();
    assert_eq!(red["share"], 0.5, "{out}");
}

/// A host that paints the drawing's rectangles black on white at the frame it is asked for.
struct PaintHost;

impl Host for PaintHost {
    fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
        let [w, h] = request.frame.px;
        let mut image = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
        let scale = request.frame.scale;
        for e in &request.document.elements {
            if e.kind != "rect" {
                continue;
            }
            let x0 = ((e.x - request.frame.world[0]) * scale).max(0.0) as u32;
            let y0 = ((e.y - request.frame.world[1]) * scale).max(0.0) as u32;
            let x1 = (((e.x + e.w) - request.frame.world[0]) * scale).min(w as f32) as u32;
            let y1 = (((e.y + e.h) - request.frame.world[1]) * scale).min(h as f32) as u32;
            for py in y0..y1 {
                for px in x0..x1 {
                    image.put_pixel(px, py, Rgba([0, 0, 0, 255]));
                }
            }
        }
        look::encode(&image)
    }
    fn read_image(&mut self, _source: &ImageSource) -> Result<Vec<u8>, String> {
        Err("not readable here".into())
    }
    fn place_image(&mut self, _bytes: &[u8], _extension: &str) -> Result<String, String> {
        Err("not stored here".into())
    }
    fn strokes_added(&mut self, _change: &Change) {}
}

#[test]
fn canvas_pixels_measures_the_rendered_drawing_without_returning_a_picture() {
    let mut doc = Document::default();
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = "block".into();
    // Element::new centres on its point; the block's top-left corner is at (100, 100).
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 200.0, 100.0);
    doc.elements.push(e);
    let draft = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
    let out = pixels(&draft, &mut PaintHost, &json!({"crop": [0, 0, 400, 300]})).unwrap();
    assert_eq!(out["empty"], false, "{out}");
    let coverage = out["coverage"].as_f64().unwrap();
    assert!(
        coverage > 0.1 && coverage < 0.3,
        "200 x 100 of 400 x 300 is about a sixth: {out}"
    );
    let bounds: Vec<f64> = out["ink_bounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (got, want) in bounds.iter().zip([100.0, 100.0, 200.0, 100.0]) {
        assert!(
            (got - want).abs() <= 2.0,
            "ink bounds {bounds:?} are not the block"
        );
    }
    assert!(out["min_contrast"].as_f64().unwrap() > 20.0, "{out}");
    assert!(out.get("png").is_none() && out.get("pictures").is_none());
}

#[test]
fn canvas_pixels_on_a_blank_look_is_empty_and_refuses_a_bad_crop() {
    let draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
    let out = pixels(
        &draft,
        &mut Recorder::default(),
        &json!({"crop": [0, 0, 100, 100]}),
    )
    .unwrap();
    assert_eq!(out["empty"], true, "{out}");
    let refused = pixels(
        &draft,
        &mut Recorder::default(),
        &json!({"crop": [0, 0, -5, 100]}),
    );
    assert!(refused.is_err());
}
