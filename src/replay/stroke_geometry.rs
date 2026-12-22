//! Turning an element into the timed ink strokes a replay draws: element outlines,
//! exact and quick strokes, world-space conversion, freehand splitting and local
//! fill regions. Moved mechanically from replay.rs; timed_samples stays private here.
//! Items are pub(super) and re-imported by the parent, so call sites are unchanged.

use crate::geometry::{self, Point};
use crate::ink;
use crate::scene::Element;

/// The strokes a hand would make for an element that is not itself drawn with ink: its outline,
/// traced once. Shares the shapes `geometry::painted_bounds` already knows about everything by.
pub(super) fn outline_points(e: &Element) -> Vec<Point> {
    let p = |x: f32, y: f32| geometry::rotate([e.x + x, e.y + y], geometry::centre(e), e.rotation);
    match e.kind.as_str() {
        "ellipse" => (0..=48)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 48.0;
                p(e.w * (0.5 + 0.5 * a.cos()), e.h * (0.5 + 0.5 * a.sin()))
            })
            .collect(),
        "diamond" => vec![
            p(e.w / 2.0, 0.0),
            p(e.w, e.h / 2.0),
            p(e.w / 2.0, e.h),
            p(0.0, e.h / 2.0),
            p(e.w / 2.0, 0.0),
        ],
        "triangle" => vec![
            p(e.w / 2.0, 0.0),
            p(e.w, e.h),
            p(0.0, e.h),
            p(e.w / 2.0, 0.0),
        ],
        "text" => vec![p(0.0, e.h), p(e.w, e.h)],
        _ => vec![
            p(0.0, 0.0),
            p(e.w, 0.0),
            p(e.w, e.h),
            p(0.0, e.h),
            p(0.0, 0.0),
        ],
    }
}

/// Whether a freehand element says enough about how it was drawn to earn the ink engine's
/// wobble and taper. Anything else replays as the exact line it will end as: the same test
/// `render::ink` uses, kept independent so replay does not depend on the renderer.
pub(super) fn wants_ink(e: &Element) -> bool {
    e.brush.is_some() || e.hand.is_some() || e.d.is_some() || !e.time_ms.is_empty()
}

/// The exact polyline, timed at a constant speed and width: what an element not drawn with ink
/// looks like finished, so the replay never shows a different line than the still does.
pub(super) fn exact_stroke(points: &[Point], width: f32, speed: f32) -> ink::InkStroke {
    let mut samples = Vec::with_capacity(points.len());
    let mut t = 0.0f32;
    let mut last: Option<Point> = None;
    for &p in points {
        if let Some(l) = last {
            t += (p[0] - l[0]).hypot(p[1] - l[1]) / speed.max(1.0);
        }
        samples.push(ink::Sample {
            x: p[0],
            y: p[1],
            width,
            t,
        });
        last = Some(p);
    }
    ink::InkStroke {
        duration: samples.last().map_or(0.0, |s| s.t),
        samples,
        corners: Vec::new(),
    }
}

/// A small, quick stroke: an arrowhead, or anything not meant to take real drawing time.
pub(super) fn quick(points: &[Point]) -> ink::InkStroke {
    exact_stroke(points, 1.5, 2_000.0)
}

/// Index of a stroke's colour in `colours`, adding it if new. Only used to time "reaching for
/// another colour"; the string itself is kept on the `Part` to draw with.
pub(super) fn colour_index(colours: &mut Vec<String>, colour: &str) -> usize {
    match colours.iter().position(|c| c == colour) {
        Some(i) => i,
        None => {
            colours.push(colour.to_owned());
            colours.len() - 1
        }
    }
}

/// Convert a locally generated ink stroke to the exact world-space path the renderer uses.
pub(super) fn world(e: &Element, mut stroke: ink::InkStroke) -> ink::InkStroke {
    for sample in &mut stroke.samples {
        let p = geometry::rotate(
            [e.x + sample.x, e.y + sample.y],
            geometry::centre(e),
            e.rotation,
        );
        (sample.x, sample.y) = (p[0], p[1]);
    }
    stroke
}

/// Separate SVG subpaths at the ink engine's zero-width pen-up samples. This retains the exact
/// curve fitting and seed of the still renderer, but lets the timeline lift between letters.
pub(super) fn split(stroke: ink::InkStroke) -> Vec<ink::InkStroke> {
    let mut out = Vec::new();
    let mut samples = Vec::new();
    for sample in stroke.samples {
        if sample.width <= 0.0 {
            if !samples.is_empty() {
                out.push(timed_samples(std::mem::take(&mut samples)));
            }
        } else {
            samples.push(sample);
        }
    }
    if !samples.is_empty() {
        out.push(timed_samples(samples));
    }
    out
}

fn timed_samples(mut samples: Vec<ink::Sample>) -> ink::InkStroke {
    let start = samples.first().map_or(0.0, |s| s.t);
    for s in &mut samples {
        s.t -= start;
    }
    ink::InkStroke {
        duration: samples.last().map_or(0.0, |s| s.t),
        samples,
        corners: Vec::new(),
    }
}

/// Local region used by both hand-shape stills and replay colouring.
pub(super) fn regions(e: &Element) -> Vec<Vec<Point>> {
    if e.kind == "freehand" {
        if !e.closed {
            return Vec::new();
        }
        return ink::fill::region(&e.points, e.d.as_deref());
    }
    if !matches!(e.kind.as_str(), "rect" | "ellipse" | "diamond" | "triangle") {
        return Vec::new();
    }
    let mut local = e.clone();
    local.x = 0.0;
    local.y = 0.0;
    local.rotation = 0.0;
    let points = geometry::outline(&local, 0.06);
    if points.len() < 3 {
        Vec::new()
    } else {
        vec![points]
    }
}
