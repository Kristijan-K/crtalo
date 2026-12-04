//! Hatch fills in the vector formats: real lines inside the shape, as the renderer draws them.
use super::*;
use crate::scene::{Document, Element, FillStyle, Hand, Viewport};

const HATCH: &str = "#cc3300";

fn hatched(kind: &str, hand: Option<Hand>) -> Element {
    let mut e = Element::new(kind, 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 180.0, 120.0);
    e.id = format!("hatch-{kind}");
    e.label = None;
    e.hand = hand;
    e.style.stroke = "#241812".into();
    e.style.stroke_width = 2.0;
    e.style.fill = HATCH.into();
    e.style.fill_style = FillStyle::Hatch;
    e
}

fn export(e: Element) -> String {
    let mut doc = Document::default();
    doc.elements.push(e);
    let viewport = Viewport::default();
    svg(
        &doc,
        &Options {
            viewport: &viewport,
            size: [400.0, 320.0],
            dark: false,
            paper: Some("#ffffff"),
            only: None,
            assets: &[],
            mine: None,
        },
    )
}

/// Every filled hatch piece in the picture, as its polygon.
fn pieces(svg: &str) -> Vec<Vec<Point>> {
    let xml = roxmltree::Document::parse(svg).unwrap();
    let mut out = Vec::new();
    for node in xml
        .descendants()
        .filter(|n| n.has_tag_name("path") && n.attribute("fill") == Some(HATCH))
    {
        let mut words = node.attribute("d").unwrap().split_whitespace();
        let mut points = Vec::new();
        while let Some(word) = words.next() {
            if word == "Z" {
                if points.len() >= 3 {
                    out.push(std::mem::take(&mut points));
                }
                continue;
            }
            let x = word[1..].parse().unwrap();
            let y = words.next().unwrap().parse().unwrap();
            points.push([x, y]);
        }
    }
    out
}

fn area(polygon: &[Point]) -> f32 {
    (0..polygon.len())
        .map(|i| {
            let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

/// How far a point lies outside an outline (zero inside it).
fn outside_by(p: Point, outline: &[Point]) -> f32 {
    if geometry::inside(p, outline) {
        return 0.0;
    }
    (0..outline.len())
        .map(|i| {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            crate::ink::profile::segment_distance(
                [f64::from(p[0]), f64::from(p[1])],
                [f64::from(a[0]), f64::from(a[1])],
                [f64::from(b[0]), f64::from(b[1])],
            ) as f32
        })
        .fold(f32::INFINITY, f32::min)
}

fn pdf_text(svg: &str) -> String {
    String::from_utf8_lossy(&pdf::from_svg(svg).unwrap()).into_owned()
}

#[test]
fn clean_hatched_shapes_export_lines_clipped_to_their_outline_in_svg_and_pdf() {
    for kind in ["rect", "ellipse", "diamond"] {
        let e = hatched(kind, None);
        let outline = geometry::outline(&e, 0.1);
        let text = export(e);
        let lines = pieces(&text);
        assert!(
            lines.len() > 10,
            "{kind}: only {} hatch pieces",
            lines.len()
        );
        // A solid fill would cover the whole outline; hatch lines cover about a fifth of it.
        let covered: f32 = lines.iter().map(|p| area(p)).sum::<f32>() / area(&outline);
        assert!(
            (0.12..0.35).contains(&covered),
            "{kind}: the hatch covers {covered:.2} of the shape"
        );
        for piece in &lines {
            for &p in piece {
                let beyond = outside_by(p, &outline);
                assert!(
                    beyond < 0.05,
                    "{kind}: hatch point {p:?} is {beyond} outside"
                );
            }
        }
        assert!(
            !text.contains(&format!(
                "fill='{HATCH}' fill-rule='nonzero' fill-opacity='1.000'/>\n<text"
            )),
            "{kind}: the outline should not also be filled solid"
        );
        // The PDF paints the same lines in the same colour, with one fill per line.
        let pdf = pdf_text(&text);
        assert!(
            pdf.contains("0.8000 0.2000 0.0000 rg"),
            "{kind}: no hatch colour in the PDF"
        );
        assert!(
            pdf.matches(" f\n").count() >= lines.len(),
            "{kind}: the PDF has {} fills for {} lines",
            pdf.matches(" f\n").count(),
            lines.len()
        );
    }
}

#[test]
fn the_hatch_angle_sets_the_direction_of_the_lines() {
    let mut e = hatched("rect", None);
    e.style.fill_angle = Some(0.0);
    let lines = pieces(&export(e));
    assert!(!lines.is_empty());
    for piece in &lines {
        let ys: Vec<f32> = piece.iter().map(|p| p[1]).collect();
        let span = ys.iter().copied().fold(f32::MIN, f32::max)
            - ys.iter().copied().fold(f32::MAX, f32::min);
        // Horizontal lines are as wide as the stroke, which is 1.6 units.
        assert!(span <= 2.0, "a horizontal hatch line spans {span} units");
    }
}

#[test]
fn hand_drawn_hatch_is_the_hands_passes_inside_the_shape() {
    for (kind, hand) in [
        ("ui_card", Hand::Sketch),
        ("ellipse", Hand::Loose),
        ("diamond", Hand::Mine),
    ] {
        let e = hatched(kind, Some(hand));
        let outline = geometry::outline(&e, 0.1);
        let lines = pieces(&export(e));
        assert!(lines.len() >= 3, "{kind}: only {} hand passes", lines.len());
        for piece in &lines {
            for &p in piece {
                let beyond = outside_by(p, &outline);
                assert!(
                    beyond < 0.05,
                    "{kind}: hand pass point {p:?} is {beyond} outside"
                );
            }
        }
    }
}

#[test]
fn stickies_and_frames_stay_flat_cards_whatever_their_fill_style() {
    for kind in ["sticky", "frame"] {
        for style in [FillStyle::Hatch, FillStyle::Marker, FillStyle::None] {
            let mut e = hatched(kind, None);
            e.style.fill_style = style;
            let text = export(e);
            assert!(
                pieces(&text).is_empty(),
                "{kind} {style:?} is hatched in the export"
            );
            assert!(
                text.contains(&format!("fill='{HATCH}'")),
                "{kind} {style:?} lost its flat fill"
            );
        }
    }
}

#[test]
fn a_shape_without_a_fill_style_is_not_filled_in_the_export() {
    let mut e = hatched("rect", None);
    e.style.fill_style = FillStyle::None;
    let text = export(e);
    assert!(pieces(&text).is_empty());
    assert!(!text.contains(&format!("fill='{HATCH}'")), "{text}");
}

/// A band with a zigzag of `teeth` teeth along its top edge, as one closed outline. Clipping a
/// line to it exceeds the clipping budget.
fn zigzag(teeth: usize) -> Vec<Vec<Point>> {
    let mut outline = vec![[0.0, 0.0]];
    for i in 1..=teeth {
        outline.push([i as f32 * 0.5, ((i % 2) * 100) as f32]);
    }
    outline.extend([[teeth as f32 * 0.5, 200.0], [0.0, 200.0]]);
    vec![outline]
}

#[test]
fn a_clean_hatch_too_intricate_to_clip_is_still_drawn_as_its_lines() {
    // Each line is clipped to the outline, but this outline is too intricate for that. The lines are
    // then drawn as the screen draws them, round-capped and unclipped, so none is dropped.
    let region = zigzag(1_600);
    let lines = crate::render::fill::hatch(&region, HATCH_GAP, -45.0)
        .into_iter()
        .filter(|&[a, b]| (b[0] - a[0]).hypot(b[1] - a[1]) > HATCH_WIDTH)
        .count();
    assert!(lines > 10, "only {lines} hatch lines");
    let mut out = String::new();
    clean_hatch(&mut out, &region, rune::color::hex(HATCH).unwrap(), -45.0);
    let drawn = pieces(&format!(
        "<svg xmlns='http://www.w3.org/2000/svg'>{out}</svg>"
    ));
    assert_eq!(
        drawn.len(),
        lines,
        "{} of {lines} hatch lines drawn",
        drawn.len()
    );
}
