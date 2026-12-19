//! Picture exports: the crop, redactions, spotlight and rotation of a picture reach the SVG and the
//! PDF as the editor draws them. Every picture here has a red square under the redaction and a green
//! block in the half a crop removes; an SVG picture also carries a text marker that must never reach
//! an export.
use super::*;
use crate::scene::{Document, Element, ImageData, Obscure, ObscureKind, Viewport};
use base64::engine::general_purpose::STANDARD;
use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};

const RED: [u8; 3] = [255, 0, 0];
const MARKER: [u8; 3] = [18, 200, 40];
const SECRET: &str = "SECRET-CROP-MARKER";
const PNG_ASSET: &str =
    "sha256-1111111111111111111111111111111111111111111111111111111111111111.png";
const SVG_ASSET: &str =
    "sha256-2222222222222222222222222222222222222222222222222222222222222222.svg";
/// Covers the red square (x 10..40, y 10..40 of the 200 by 100 picture) and nothing green.
const REDACT: [f32; 4] = [0.05, 0.05, 0.2, 0.4];
/// Keeps the red square and removes the green block (x 120..180).
const LEFT_HALF: [f32; 4] = [0.0, 0.0, 0.5, 1.0];

struct Feature {
    name: &'static str,
    crop: Option<[f32; 4]>,
    redact: Vec<[f32; 4]>,
    obscure: Vec<Obscure>,
    rotation: f32,
}

/// The red square ends at x = 40 of 200; a region crossing that edge mixes both colours.
fn blur_region() -> Obscure {
    Obscure {
        rect: [0.18, 0.15, 0.03, 0.2],
        kind: ObscureKind::Blur,
        strength: 0.03,
    }
}

fn pixelate_region() -> Obscure {
    Obscure {
        rect: [0.195, 0.15, 0.03, 0.2],
        kind: ObscureKind::Pixelate,
        strength: 0.03,
    }
}

fn features() -> Vec<Feature> {
    vec![
        Feature {
            name: "redact",
            crop: None,
            redact: vec![REDACT],
            obscure: vec![],
            rotation: 0.0,
        },
        Feature {
            name: "crop",
            crop: Some(LEFT_HALF),
            redact: vec![],
            obscure: vec![],
            rotation: 0.0,
        },
        Feature {
            name: "crop+redact",
            crop: Some(LEFT_HALF),
            redact: vec![REDACT],
            obscure: vec![],
            rotation: 0.0,
        },
        Feature {
            name: "rotated+redact",
            crop: None,
            redact: vec![REDACT],
            obscure: vec![],
            rotation: 30.0,
        },
        Feature {
            name: "blur",
            crop: None,
            redact: vec![],
            obscure: vec![blur_region()],
            rotation: 0.0,
        },
        Feature {
            name: "pixelate",
            crop: None,
            redact: vec![],
            obscure: vec![pixelate_region()],
            rotation: 0.0,
        },
        Feature {
            name: "pixelate+redact",
            crop: None,
            redact: vec![REDACT],
            obscure: vec![Obscure {
                rect: [0.595, 0.2, 0.03, 0.4],
                kind: ObscureKind::Pixelate,
                strength: 0.03,
            }],
            rotation: 0.0,
        },
    ]
}

/// The same picture as PNG pixels and as SVG text.
fn picture_png() -> Vec<u8> {
    let mut picture = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
    fill(&mut picture, (10, 10, 40, 40), RED);
    fill(&mut picture, (120, 20, 180, 80), MARKER);
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

fn fill(picture: &mut RgbaImage, (x0, y0, x1, y1): (u32, u32, u32, u32), colour: [u8; 3]) {
    for y in y0..y1 {
        for x in x0..x1 {
            picture.put_pixel(x, y, Rgba([colour[0], colour[1], colour[2], 255]));
        }
    }
}

fn picture_svg() -> Vec<u8> {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>\
         <desc>{SECRET}</desc><rect width='200' height='100' fill='#ffffff'/>\
         <rect x='10' y='10' width='30' height='30' fill='#ff0000'/>\
         <rect x='120' y='20' width='60' height='60' fill='#12c828'/></svg>"
    )
    .into_bytes()
}

/// A folder with both assets, as an export reads them.
fn picture_folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-picture-tests-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(PNG_ASSET), picture_png()).unwrap();
    std::fs::write(dir.join(SVG_ASSET), picture_svg()).unwrap();
    dir
}

fn picture_element(asset: &str, feature: &Feature) -> Element {
    let mut e = Element::new("image", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (40.0, 30.0, 200.0, 100.0);
    e.id = format!("picture-{}", feature.name);
    e.rotation = feature.rotation;
    e.image = Some(ImageData {
        asset: asset.into(),
        natural: [200.0, 100.0],
        crop: feature.crop,
        redact: feature.redact.clone(),
        obscure: feature.obscure.clone(),
        ..Default::default()
    });
    e
}

fn export_svg(folder: &Path, e: Element) -> String {
    let mut doc = Document::default();
    doc.elements.push(e);
    let viewport = Viewport::default();
    let folders = [folder.to_path_buf()];
    svg(
        &doc,
        &Options {
            viewport: &viewport,
            size: [400.0, 300.0],
            dark: false,
            paper: Some("#ffffff"),
            only: None,
            assets: &folders,
            mine: None,
        },
    )
}

/// Every `data:` URL in an SVG export, decoded: MIME type and bytes.
fn embedded(svg: &str) -> Vec<(String, Vec<u8>)> {
    svg.split("href='data:")
        .skip(1)
        .map(|rest| {
            let (meta, tail) = rest.split_once("base64,").unwrap();
            let data = tail.split('\'').next().unwrap();
            (
                meta.trim_end_matches(';').to_owned(),
                STANDARD.decode(data).unwrap(),
            )
        })
        .collect()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// The RGB images in a PDF. The writer does not compress streams, so their pixels are in the file.
fn pdf_images(pdf: &[u8]) -> Vec<image::RgbImage> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = find(&pdf[from..], b"/Subtype /Image") {
        let at = from + offset;
        let open = rfind(&pdf[..at], b"<<").unwrap();
        let data_at = at + find(&pdf[at..], b"stream\n").unwrap() + "stream\n".len();
        from = data_at;
        let dict = std::str::from_utf8(&pdf[open..data_at]).unwrap();
        if !dict.contains("/DeviceRGB") {
            continue;
        }
        let tokens: Vec<&str> = dict.split_whitespace().collect();
        let number = |key: &str| -> usize {
            let at = tokens.iter().position(|t| *t == key).unwrap();
            tokens[at + 1].parse().unwrap()
        };
        let (w, h, len) = (number("/Width"), number("/Height"), number("/Length"));
        let stored = &pdf[data_at..data_at + len];
        let data = if dict.contains("/FlateDecode") {
            miniz_oxide::inflate::decompress_to_vec_zlib(stored).unwrap()
        } else {
            stored.to_vec()
        };
        found.push(image::RgbImage::from_raw(w as u32, h as u32, data).unwrap());
    }
    found
}

fn close(pixel: &image::Rgb<u8>, colour: [u8; 3]) -> bool {
    pixel.0.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 12)
}

/// Checks an exported picture against what its feature should leave: the cropped-out green is gone,
/// and every redaction is black (a pixel inside the redaction, not at its very edge) with no red
/// left under it.
fn assert_picture(picture: &image::RgbImage, feature: &Feature, label: &str) {
    let (w, h) = picture.dimensions();
    if feature.crop.is_some() {
        assert!(
            picture.pixels().all(|p| !close(p, MARKER)),
            "{label}: the cropped-out marker is in the picture"
        );
    }
    let [cx, cy, cw, ch] = feature.crop.unwrap_or(WHOLE);
    for [rx, ry, rw, rh] in &feature.redact {
        // Fractions of the whole picture, mapped into the cropped window.
        let x0 = ((rx - cx) / cw * w as f32).ceil() as u32 + 1;
        let x1 = (((rx + rw - cx) / cw * w as f32).floor() as u32).saturating_sub(1);
        let y0 = ((ry - cy) / ch * h as f32).ceil() as u32 + 1;
        let y1 = (((ry + rh - cy) / ch * h as f32).floor() as u32).saturating_sub(1);
        assert!(
            x1 > x0 && y1 > y0,
            "{label}: the redaction is not in the picture"
        );
        for y in y0..y1 {
            for x in x0..x1 {
                assert_eq!(
                    picture.get_pixel(x, y).0,
                    [0, 0, 0],
                    "{label}: pixel ({x}, {y}) under the redaction is not black"
                );
            }
        }
        assert!(
            picture.pixels().all(|p| !close(p, RED)),
            "{label}: the red under the redaction shows"
        );
    }
}

/// An obscured region has no pixel of the original high-contrast marker colours and its colour
/// variance is below a bound (it has been blurred or pixellated, not left as it was).
fn assert_obscured(picture: &image::RgbImage, region: &Obscure, label: &str) {
    let (w, h) = picture.dimensions();
    let [rx, ry, rw, rh] = region.rect;
    let x0 = ((rx * w as f32).floor() as u32).min(w);
    let y0 = ((ry * h as f32).floor() as u32).min(h);
    let x1 = (((rx + rw) * w as f32).ceil() as u32).clamp(x0, w);
    let y1 = (((ry + rh) * h as f32).ceil() as u32).clamp(y0, h);
    assert!(x1 > x0 && y1 > y0, "{label}: empty obscure region");
    let (mut sum, mut sum_sq, mut count) = (0f64, 0f64, 0u64);
    for y in y0..y1 {
        for x in x0..x1 {
            let pixel = picture.get_pixel(x, y);
            assert!(
                !close(pixel, RED) && !close(pixel, MARKER),
                "{label}: pixel ({x}, {y}) is still a marker colour {:?}",
                pixel.0
            );
            for &channel in &pixel.0[..3] {
                let value = channel as f64;
                sum += value;
                sum_sq += value * value;
                count += 1;
            }
        }
    }
    let mean = sum / count as f64;
    let variance = (sum_sq / count as f64 - mean * mean).max(0.0);
    assert!(
        variance < 6000.0,
        "{label}: region variance {variance:.1} is too high (mean {mean:.1})"
    );
}

#[test]
fn every_picture_feature_reaches_svg_and_pdf_as_the_editor_draws_it() {
    let folder = picture_folder();
    for (source, asset) in [("png", PNG_ASSET), ("svg", SVG_ASSET)] {
        for feature in features() {
            let label = format!("{source} {}", feature.name);
            let text = export_svg(&folder, picture_element(asset, &feature));
            assert!(
                !text.contains(SECRET),
                "{label}: the SVG text reached the export"
            );

            let pictures = embedded(&text);
            assert_eq!(pictures.len(), 1, "{label}: one picture in the SVG");
            assert_eq!(
                pictures[0].0, "image/png",
                "{label}: an edited picture is a raster"
            );
            for (_, bytes) in &pictures {
                assert!(
                    find(bytes, SECRET.as_bytes()).is_none(),
                    "{label}: marker in a payload"
                );
            }
            let picture = image::load_from_memory(&pictures[0].1).unwrap().to_rgb8();
            assert_picture(&picture, &feature, &format!("{label} svg"));
            for region in &feature.obscure {
                assert_obscured(&picture, region, &format!("{label} svg"));
            }
            if feature.rotation != 0.0 {
                assert!(
                    text.contains("rotate(30.00 140.00 80.00)"),
                    "{label}: {text}"
                );
            }

            let pdf = pdf::from_svg(&text).unwrap();
            assert!(
                find(&pdf, SECRET.as_bytes()).is_none(),
                "{label}: marker in the PDF"
            );
            let images = pdf_images(&pdf);
            assert_eq!(images.len(), 1, "{label}: the picture is in the PDF");
            assert_picture(&images[0], &feature, &format!("{label} pdf"));
            for region in &feature.obscure {
                assert_obscured(&images[0], region, &format!("{label} pdf"));
            }
        }
    }
}

#[test]
fn an_unedited_svg_stays_vector_in_svg_and_is_drawn_in_pdf() {
    let folder = picture_folder();
    let e = picture_element(
        SVG_ASSET,
        &Feature {
            name: "plain",
            crop: None,
            redact: vec![],
            obscure: vec![],
            rotation: 0.0,
        },
    );
    let text = export_svg(&folder, e);
    let pictures = embedded(&text);
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].0, "image/svg+xml");
    assert!(
        !text.contains(SECRET),
        "the SVG text is only in the base64 payload"
    );

    let pdf = pdf::from_svg(&text).unwrap();
    let images = pdf_images(&pdf);
    assert_eq!(images.len(), 1, "the SVG picture is in the PDF");
    // At least twice the page size of 200 by 100.
    assert!(
        images[0].width() >= 400 && images[0].height() >= 200,
        "{:?}",
        images[0].dimensions()
    );
    assert!(
        images[0].pixels().any(|p| close(p, MARKER)),
        "the drawn SVG has its marker"
    );
}

#[test]
fn a_redaction_covers_every_pixel_its_region_touches() {
    // A one-pixel strip at 50.5 of 100 pixels covers pixel 50, and an edge at 99.5 covers 99.
    assert_eq!(
        crate::picture_fx::region_pixels([0.505, 0.0, 0.0001, 1.0], 100, 10),
        [50, 0, 51, 10]
    );
    assert_eq!(
        crate::picture_fx::region_pixels([0.0, 0.0, 0.9995, 1.0], 1000, 10),
        [0, 0, 1000, 10]
    );
    // Clamped to the picture, and never inverted.
    assert_eq!(
        crate::picture_fx::region_pixels([0.9, -0.5, 0.5, 0.7], 100, 100),
        [90, 0, 100, 20]
    );
    assert_eq!(
        crate::picture_fx::region_pixels([2.0, 2.0, -1.0, -1.0], 100, 100),
        [100, 100, 100, 100]
    );
}

#[test]
fn an_svg_is_rastered_at_twice_its_page_size_with_the_crop_window_kept_sharp() {
    let natural = [200.0, 100.0];
    // Whole picture on a 200 by 100 page: 400 px wide, the 2x of the page.
    assert_eq!(svg_side(natural, [200.0, 100.0], WHOLE), 400);
    // A half crop shows the picture at twice the page size, so the whole needs 800 px.
    assert_eq!(svg_side(natural, [200.0, 100.0], LEFT_HALF), 800);
    // Never more than 8000 px a side.
    assert_eq!(svg_side(natural, [50_000.0, 1.0], WHOLE), 8_000);
}

#[test]
fn spotlight_dims_the_picture_outside_its_lit_area() {
    let folder = picture_folder();
    let mut e = picture_element(
        PNG_ASSET,
        &Feature {
            name: "spot",
            crop: None,
            redact: vec![],
            obscure: vec![],
            rotation: 0.0,
        },
    );
    e.image.as_mut().unwrap().spotlight = Some([0.25, 0.0, 0.5, 1.0]);
    let text = export_svg(&folder, e);
    // The left and right parts are dimmed; the lit middle and the empty top and bottom are not.
    // The dim is the one the window draws with, 35% black.
    assert_eq!(crate::render::SPOTLIGHT_DIM, 0.35);
    assert_eq!(text.matches("fill-opacity='0.350'").count(), 2, "{text}");
}

/// The test picture encoded as a JPEG whose EXIF orientation is 6 (rotate 90 clockwise): the
/// stored 200 by 100 pixels become upright 100 by 200, with the red square at x 60..90, y 10..40.
fn exif_oriented_jpeg() -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut stored = image::RgbImage::from_pixel(200, 100, image::Rgb([255, 255, 255]));
    let fill =
        |picture: &mut image::RgbImage, (x0, y0, x1, y1): (u32, u32, u32, u32), colour: [u8; 3]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    picture.put_pixel(x, y, image::Rgb(colour));
                }
            }
        };
    fill(&mut stored, (10, 10, 40, 40), RED);
    fill(&mut stored, (120, 20, 180, 80), MARKER);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
        .write_image(
            stored.as_raw(),
            stored.width(),
            stored.height(),
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    // Insert an EXIF APP1 segment with one IFD0 entry: Orientation (0x0112) = 6.
    let mut exif = Vec::new();
    exif.extend_from_slice(b"Exif\0\0");
    exif.extend_from_slice(b"II*\0");
    exif.extend_from_slice(&8u32.to_le_bytes());
    exif.extend_from_slice(&1u16.to_le_bytes());
    exif.extend_from_slice(&0x0112u16.to_le_bytes());
    exif.extend_from_slice(&3u16.to_le_bytes());
    exif.extend_from_slice(&1u32.to_le_bytes());
    exif.extend_from_slice(&6u16.to_le_bytes());
    exif.extend_from_slice(&[0, 0]);
    exif.extend_from_slice(&0u32.to_le_bytes());
    let mut oriented = Vec::with_capacity(jpeg.len() + exif.len() + 4);
    oriented.extend_from_slice(&jpeg[..2]);
    oriented.extend_from_slice(&[0xFF, 0xE1]);
    oriented.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    oriented.extend_from_slice(&exif);
    oriented.extend_from_slice(&jpeg[2..]);
    oriented
}

#[test]
fn exif_oriented_picture_redaction_and_obscure_apply_in_the_upright_frame_in_svg_and_pdf() {
    let bytes = exif_oriented_jpeg();
    let (_, natural) = crate::assets::sniff(&bytes).unwrap();
    assert_eq!(
        natural,
        [100.0, 200.0],
        "the oriented picture is upright 100 by 200"
    );
    let name = "sha256-3333333333333333333333333333333333333333333333333333333333333333.jpg";
    let dir = std::env::temp_dir().join(format!(
        "crtalo-oriented-picture-tests-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), &bytes).unwrap();
    // Upright red is x 60..90, y 10..40 of 100 by 200.
    let redact = [0.58, 0.04, 0.34, 0.18];
    let obscure = Obscure {
        rect: [0.56, 0.03, 0.38, 0.22],
        kind: ObscureKind::Blur,
        strength: 0.12,
    };
    let cases = [
        (
            "redact",
            Feature {
                name: "exif-redact",
                crop: None,
                redact: vec![redact],
                obscure: vec![],
                rotation: 0.0,
            },
        ),
        (
            "obscure",
            Feature {
                name: "exif-obscure",
                crop: None,
                redact: vec![],
                obscure: vec![obscure],
                rotation: 0.0,
            },
        ),
    ];
    for (kind, feature) in cases {
        let mut e = picture_element(name, &feature);
        e.w = 100.0;
        e.h = 200.0;
        e.image.as_mut().unwrap().natural = [100.0, 200.0];
        let label = format!("oriented {kind}");
        let text = export_svg(&dir, e);
        let pictures = embedded(&text);
        assert_eq!(pictures.len(), 1, "{label}: one picture in the SVG");
        assert_eq!(
            pictures[0].0, "image/png",
            "{label}: edited picture is a raster"
        );
        let picture = image::load_from_memory(&pictures[0].1).unwrap().to_rgb8();
        assert_eq!(
            picture.dimensions(),
            (100, 200),
            "{label} svg: upright dimensions"
        );
        assert!(
            picture.pixels().all(|p| !close(p, RED)),
            "{label} svg: the red under the redaction/obscure shows"
        );
        if !feature.redact.is_empty() {
            assert_picture(&picture, &feature, &format!("{label} svg"));
        }
        for region in &feature.obscure {
            assert_obscured(&picture, region, &format!("{label} svg"));
        }

        let pdf = pdf::from_svg(&text).unwrap();
        let images = pdf_images(&pdf);
        assert_eq!(images.len(), 1, "{label}: the picture is in the PDF");
        assert_eq!(
            images[0].dimensions(),
            (100, 200),
            "{label} pdf: upright dimensions"
        );
        assert!(
            images[0].pixels().all(|p| !close(p, RED)),
            "{label} pdf: the red under the redaction/obscure shows"
        );
        if !feature.redact.is_empty() {
            assert_picture(&images[0], &feature, &format!("{label} pdf"));
        }
        for region in &feature.obscure {
            assert_obscured(&images[0], region, &format!("{label} pdf"));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_svg_with_an_obscured_region_is_rastered_without_its_source_text() {
    let folder = picture_folder();
    let e = picture_element(
        SVG_ASSET,
        &Feature {
            name: "obscured-svg",
            crop: None,
            redact: vec![],
            obscure: vec![blur_region()],
            rotation: 0.0,
        },
    );
    let text = export_svg(&folder, e);
    assert!(
        !text.contains(SECRET),
        "the SVG source text reached the export"
    );
    let pictures = embedded(&text);
    assert_eq!(pictures.len(), 1, "one picture in the SVG");
    assert_eq!(
        pictures[0].0, "image/png",
        "an obscured SVG picture is rastered to pixels"
    );
    assert!(
        !text.contains("image/svg+xml"),
        "the original SVG was embedded as vector"
    );
    assert!(
        find(&pictures[0].1, SECRET.as_bytes()).is_none(),
        "the marker reached the PNG payload"
    );
    let picture = image::load_from_memory(&pictures[0].1).unwrap().to_rgb8();
    assert_obscured(&picture, &blur_region(), "obscured svg");
    let pdf = pdf::from_svg(&text).unwrap();
    assert!(
        find(&pdf, SECRET.as_bytes()).is_none(),
        "the SVG source text reached the PDF"
    );
    let images = pdf_images(&pdf);
    assert_eq!(images.len(), 1, "the picture is in the PDF");
    assert_obscured(&images[0], &blur_region(), "obscured svg pdf");
}
