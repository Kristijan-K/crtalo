//! Replays a document as a hand would make it: real timing, pen-up travel between strokes, and
//! a cursor that lifts. Built on `ink::timeline`; the last frame is always the original document.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, Current, HandProfile, Pose, StrokeInput, Timed, timeline};
use crate::scene::{Brush, Document, Element, FillStyle, Hand, SourceData, Stage};

/// One planned stroke: where it came from, and how to draw it unfinished.
struct Part {
    source: usize,
    stroke: ink::InkStroke,
    brush: Brush,
    colour: String,
    width: f32,
    opacity: f32,
    is_fill: bool,
}

/// The strokes a hand would make for an element that is not itself drawn with ink: its outline,
/// traced once. Shares the shapes `geometry::painted_bounds` already knows about everything by.
fn outline_points(e: &Element) -> Vec<Point> {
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
fn wants_ink(e: &Element) -> bool {
    e.brush.is_some() || e.hand.is_some() || e.d.is_some() || !e.time_ms.is_empty()
}

/// The exact polyline, timed at a constant speed and width: what an element not drawn with ink
/// looks like finished, so the replay never shows a different line than the still does.
fn exact_stroke(points: &[Point], width: f32, speed: f32) -> ink::InkStroke {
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
fn quick(points: &[Point]) -> ink::InkStroke {
    exact_stroke(points, 1.5, 2_000.0)
}

/// Index of a stroke's colour in `colours`, adding it if new. Only used to time "reaching for
/// another colour"; the string itself is kept on the `Part` to draw with.
fn colour_index(colours: &mut Vec<String>, colour: &str) -> usize {
    match colours.iter().position(|c| c == colour) {
        Some(i) => i,
        None => {
            colours.push(colour.to_owned());
            colours.len() - 1
        }
    }
}

/// Convert a locally generated ink stroke to the exact world-space path the renderer uses.
fn world(e: &Element, mut stroke: ink::InkStroke) -> ink::InkStroke {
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
fn split(stroke: ink::InkStroke) -> Vec<ink::InkStroke> {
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
fn regions(e: &Element) -> Vec<Vec<Point>> {
    if e.kind == "freehand" {
        if !e.closed {
            return Vec::new();
        }
        return ink::fill::region(&e.points, e.d.as_deref());
    }
    if !matches!(e.kind.as_str(), "rect" | "ellipse" | "diamond") {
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

/// Every element's strokes, in document order, ready for `ink::timeline`.
fn plan(
    document: &Document,
    mine: Option<&HandProfile>,
    only: Option<&std::collections::HashSet<String>>,
) -> Vec<Part> {
    let index = Index::new(document);
    let mut parts = Vec::new();
    let mut order: Vec<usize> = (0..document.elements.len()).collect();
    // Staged tools may store fills behind contours for painting. Replay the stages in the
    // order they were drawn, independently of that visual stacking order.
    if document
        .elements
        .iter()
        .any(|e| e.stage == Some(Stage::Contour))
        && document
            .elements
            .iter()
            .any(|e| e.stage == Some(Stage::Colour))
    {
        order.sort_by_key(
            |&i| match document.elements[i].stage.unwrap_or(Stage::Construct) {
                Stage::Construct => 0,
                Stage::Contour => 1,
                Stage::Detail => 2,
                Stage::Colour => 3,
                Stage::Shade => 4,
                Stage::Finish => 5,
            },
        );
    }
    for i in order {
        let e = &document.elements[i];
        if e.hidden || only.is_some_and(|ids| !ids.contains(&e.id)) {
            continue;
        }
        let width = e.style.stroke_width.max(0.05);
        let brush = e.brush.unwrap_or(Brush::Ink);
        let hand = match e.hand.unwrap_or(Hand::Clean) {
            Hand::Mine => mine.copied().unwrap_or_else(|| ink::profile(Hand::Mine)),
            other => ink::profile(other),
        };
        let mut add =
            |stroke: ink::InkStroke, brush: Brush, colour: &str, width: f32, is_fill: bool| {
                if !stroke.samples.is_empty() {
                    parts.push(Part {
                        source: i,
                        stroke,
                        brush,
                        colour: colour.to_owned(),
                        width,
                        opacity: e.style.opacity,
                        is_fill,
                    });
                }
            };
        let visible_outline = e.style.stroke != "transparent" && e.style.stroke_width > 0.0;
        if e.kind == "freehand" && visible_outline {
            if wants_ink(e) {
                let drawn = ink::ink(&StrokeInput {
                    points: &e.points,
                    d: e.d.as_deref(),
                    closed: e.closed,
                    brush,
                    hand: &hand,
                    size: width,
                    pressure: &e.pressure,
                    time_ms: &e.time_ms,
                    seed: &e.id,
                    natural: !e.time_ms.is_empty(),
                });
                for stroke in split(world(e, drawn)) {
                    add(stroke, brush, &e.style.stroke, width, false);
                }
            } else {
                for stroke in geometry::paths(&index, e) {
                    add(
                        exact_stroke(&stroke, width, hand.speed),
                        brush,
                        &e.style.stroke,
                        width,
                        false,
                    );
                }
            }
        } else if geometry::is_connector(e) && visible_outline {
            let path = geometry::paths(&index, e)
                .into_iter()
                .next()
                .unwrap_or_default();
            if path.len() >= 2 {
                add(
                    exact_stroke(&path, width, hand.speed),
                    brush,
                    &e.style.stroke,
                    width,
                    false,
                );
                let mut back = path.clone();
                back.reverse();
                for (kind, line) in geometry::heads(e).into_iter().zip([&back, &path]) {
                    let head = geometry::element_head(e, kind, line);
                    for stroke in head.strokes.iter().chain(&head.fills) {
                        if stroke.len() >= 2 {
                            add(quick(stroke), brush, &e.style.stroke, width, false);
                        }
                    }
                }
            }
        } else if !geometry::is_path(e) && visible_outline && e.kind != "text" {
            let shape = match e.kind.as_str() {
                "ellipse" => Some(ink::outline::Shape::Ellipse),
                "diamond" => Some(ink::outline::Shape::Diamond),
                "rect" => Some(ink::outline::Shape::Rect),
                _ => None,
            };
            if let Some(shape) = shape.filter(|_| e.hand.is_some_and(|h| h != Hand::Clean)) {
                for (side, points) in ink::outline::outline(shape, e.w, e.h, e.style.corner_radius)
                    .iter()
                    .enumerate()
                {
                    let stroke = ink::ink(&StrokeInput {
                        points,
                        d: None,
                        closed: shape == ink::outline::Shape::Ellipse,
                        brush,
                        hand: &hand,
                        size: width,
                        pressure: &[],
                        time_ms: &[],
                        seed: &format!("{}-side-{side}", e.id),
                        natural: false,
                    });
                    add(world(e, stroke), brush, &e.style.stroke, width, false);
                }
            } else {
                let points = outline_points(e);
                add(
                    exact_stroke(&points, width, hand.speed),
                    brush,
                    &e.style.stroke,
                    width,
                    false,
                );
            }
        }
        // A fill is laid down after this element's contour, in the order of the plan. Solid
        // fills use a marker gesture for replay but retain their original editable final form.
        if e.style.fill != "transparent" && e.style.fill_style != FillStyle::None {
            let loops = regions(e);
            if let Some(region) = loops.first() {
                let marker = e.style.fill_style != FillStyle::Hatch;
                let size = if marker {
                    ink::fill::marker_size(region).max(width)
                } else {
                    width.max(2.0)
                };
                let mut options = if marker {
                    ink::Hatch::marker(size)
                } else {
                    ink::Hatch::pen(size)
                };
                options.angle = e.style.fill_angle.unwrap_or(options.angle);
                options.holes = loops[1..].to_vec();
                let fill_brush = if marker { Brush::Marker } else { Brush::Ink };
                for (j, pass) in ink::hatch(region, &options, &e.id).iter().enumerate() {
                    let stroke = ink::ink(&StrokeInput {
                        points: pass,
                        d: None,
                        closed: false,
                        brush: fill_brush,
                        hand: &hand,
                        size,
                        pressure: &[],
                        time_ms: &[],
                        seed: &format!("{}-fill-{j}", e.id),
                        natural: false,
                    });
                    add(world(e, stroke), fill_brush, &e.style.fill, size, true);
                }
            }
        }
    }
    parts
}

/// Bounds of all intermediate ink, optionally including the travelling tool and shadow.
/// The hand can overshoot the final scene. The cursor also follows curved pen-up trips,
/// starts 46x58 units off the first stroke and has a 134-unit body and an offset shadow.
pub fn painted_bounds(
    document: &Document,
    mine: Option<&HandProfile>,
    keep: impl Fn(&Element) -> bool,
    show_tip: bool,
) -> Option<[f32; 4]> {
    let mut result: Option<[f32; 4]> = None;
    for part in plan(document, mine, None) {
        if !keep(&document.elements[part.source]) {
            continue;
        }
        let mut b = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for sample in part.stroke.samples.iter().filter(|s| s.width > 0.0) {
            b = [
                b[0].min(sample.x),
                b[1].min(sample.y),
                b[2].max(sample.x),
                b[3].max(sample.y),
            ];
        }
        if b[0] > b[2] {
            continue;
        }
        let radius = part.width.max(0.0) / 2.0 + 1.0;
        b = [b[0] - radius, b[1] - radius, b[2] + radius, b[3] + radius];
        result = Some(result.map_or(b, |old| geometry::union(old, b)));
    }
    result.map(|b| {
        if !show_tip {
            return b;
        }
        // The largest bend is 15% of the distance along the other axis; 214 covers
        // the cursor, its shadow, the first approach, the final lift and small sway.
        let margin = 214.0 + 0.15 * (b[2] - b[0]).max(b[3] - b[1]);
        [b[0] - margin, b[1] - margin, b[2] + margin, b[3] + margin]
    })
}

/// A stroke already computed by the ink engine. Preserve its variable-width painted outline;
/// marker passes use a centreline while colouring to keep very long zigzags inexpensive.
fn plain(part: &Part, stroke: &ink::InkStroke, index: usize) -> Option<Element> {
    let points: Vec<Point> = stroke
        .samples
        .iter()
        .filter(|s| s.width > 0.0)
        .map(|s| [s.x, s.y])
        .collect();
    if points.len() < 2 {
        return None;
    }
    let variable = stroke
        .samples
        .iter()
        .any(|sample| (sample.width - part.width).abs() > 0.01);
    if variable && !matches!(part.brush, Brush::Marker | Brush::Highlighter) {
        let polygon = stroke.outline_polygon();
        if polygon.len() >= 3 {
            let mut element = solid(
                format!("opendraw-replay-{}-{index}", part.source),
                &polygon,
                &part.colour,
                part.opacity * ink::look(part.brush).opacity,
            );
            element.source = None; // It is an ink mark, not a cursor polygon.
            if part.is_fill {
                element.stage = Some(Stage::Colour);
            }
            return Some(element);
        }
    }
    let b = points
        .iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        });
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = format!("opendraw-replay-{}-{index}", part.source);
    [e.x, e.y, e.w, e.h] = [b[0], b[1], (b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0)];
    e.points = points
        .into_iter()
        .map(|p| [p[0] - e.x, p[1] - e.y])
        .collect();
    e.style.stroke = part.colour.clone();
    e.style.stroke_width = part.width;
    e.style.fill = "transparent".into();
    e.style.opacity = part.opacity;
    if part.is_fill {
        e.stage = Some(Stage::Colour);
    }
    if matches!(part.brush, Brush::Marker | Brush::Highlighter) {
        e.stage = Some(Stage::Colour);
        e.style.opacity *= ink::look(part.brush).opacity;
    } else if part.brush == Brush::Pencil {
        e.style.opacity *= ink::look(Brush::Pencil).opacity;
    }
    Some(e)
}

/// The tool in hand, drawn as a pencil, a pen or a marker from the brush it is using.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Pencil,
    Pen,
    Marker,
}

/// The parts of a tool as polygons, with its body along +x from the tip at the origin.
fn tool_parts(tool: Tool, ink: &str) -> Vec<(Vec<Point>, String)> {
    match tool {
        Tool::Pencil => {
            let (len, half) = (120.0, 8.0);
            vec![
                (
                    vec![
                        [16.0, -half],
                        [len, -half],
                        [len + 3.0, 0.0],
                        [len, half],
                        [16.0, half],
                    ],
                    "#f2c230".into(),
                ),
                (
                    vec![[0.0, 0.0], [16.0, -half], [16.0, half]],
                    "#e9c9a0".into(),
                ),
                (vec![[0.0, 0.0], [5.0, -2.5], [5.0, 2.5]], "#3a3a44".into()),
                (
                    vec![
                        [len - 18.0, -half - 0.5],
                        [len - 12.0, -half - 0.5],
                        [len - 12.0, half + 0.5],
                        [len - 18.0, half + 0.5],
                    ],
                    "#c9ccd3".into(),
                ),
            ]
        }
        Tool::Pen => {
            let (len, half) = (130.0, 6.0);
            vec![
                (
                    vec![
                        [10.0, -half],
                        [len, -half],
                        [len + 2.0, 0.0],
                        [len, half],
                        [10.0, half],
                    ],
                    ink.to_owned(),
                ),
                (
                    vec![[0.0, 0.0], [10.0, -half], [10.0, half]],
                    ink.to_owned(),
                ),
                (
                    vec![
                        [len - 22.0, -half - 0.5],
                        [len - 16.0, -half - 0.5],
                        [len - 16.0, half + 0.5],
                        [len - 22.0, half + 0.5],
                    ],
                    "#c9ccd3".into(),
                ),
            ]
        }
        Tool::Marker => {
            let (len, half) = (130.0, 11.0);
            vec![
                (
                    vec![
                        [12.0, -half],
                        [len, -half],
                        [len + 4.0, 0.0],
                        [len, half],
                        [12.0, half],
                    ],
                    ink.to_owned(),
                ),
                (vec![[0.0, 0.0], [12.0, -6.0], [12.0, 6.0]], ink.to_owned()),
                (
                    vec![
                        [len - 24.0, -half - 0.5],
                        [len - 16.0, -half - 0.5],
                        [len - 16.0, half + 0.5],
                        [len - 24.0, half + 0.5],
                    ],
                    "#202026".into(),
                ),
            ]
        }
    }
}

/// A closed, filled polygon as an element, in document coordinates.
fn solid(id: String, points: &[Point], fill: &str, opacity: f32) -> Element {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in points {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mut e = Element::new("freehand", lo[0], lo[1]);
    e.id = id;
    // Element::new takes a centre, but these points are relative to the bounding-box origin.
    // Leaving its default 160x100 centring offset moves every nib by (-80,-50) world units.
    (e.x, e.y) = (lo[0], lo[1]);
    e.closed = true;
    e.points = points
        .iter()
        .map(|p| [p[0] - lo[0], p[1] - lo[1]])
        .collect();
    (e.w, e.h) = (hi[0] - lo[0], hi[1] - lo[1]);
    e.style.fill = fill.to_owned();
    e.style.fill_style = FillStyle::Solid;
    e.style.stroke = "transparent".into();
    e.style.stroke_width = 0.0;
    e.style.opacity = opacity;
    e.source = Some(SourceData {
        format: "opendraw-replay-cursor".into(),
        text: String::new(),
    });
    e
}

/// The pen in hand, turned to the pose's angle, with a shadow on the paper. The shadow spreads
/// and fades as the tool lifts, so a pen-up moment reads as off the page.
fn cursor(pose: &Pose, ink: &str) -> Vec<Element> {
    let lift = pose.lift.clamp(0.0, 1.0);
    let tool = match pose.brush {
        Brush::Marker | Brush::Highlighter => Tool::Marker,
        Brush::Ink => Tool::Pen,
        Brush::Pencil | Brush::Brush => Tool::Pencil,
    };
    let ink = if ink.starts_with('#') { ink } else { "#282839" };
    let (c, s) = (pose.angle.cos(), pose.angle.sin());
    let turn = |p: Point, [dx, dy]: Point| {
        [
            pose.x + dx + p[0] * c - p[1] * s,
            pose.y + dy + p[0] * s + p[1] * c,
        ]
    };
    let shadow_offset = [2.0 + lift * 7.0, 3.0 + lift * 10.0];
    let shadow_opacity = (0.26 - lift * 0.18).max(0.04);
    let mut out = Vec::new();
    for (i, (points, fill)) in tool_parts(tool, ink).into_iter().enumerate() {
        let placed: Vec<Point> = points.iter().map(|&p| turn(p, [0.0, 0.0])).collect();
        let shadowed: Vec<Point> = points.iter().map(|&p| turn(p, shadow_offset)).collect();
        out.push(solid(
            format!("opendraw-replay-shadow-{i}"),
            &shadowed,
            "#000000",
            shadow_opacity,
        ));
        out.push(solid(
            format!("opendraw-replay-tool-{i}"),
            &placed,
            &fill,
            1.0,
        ));
    }
    out
}

/// Cached, deterministic drawing instructions. Generating marker passes is expensive; do it once
/// when replay starts, not once for every video or interactive frame.
pub struct ReplayPlan {
    parts: Vec<Part>,
    line: ink::Timeline,
    colours: Vec<String>,
    by_source: Vec<Vec<usize>>,
    complete: Vec<Option<Element>>,
}

impl ReplayPlan {
    pub fn new(document: &Document, target: Option<f32>, mine: Option<&HandProfile>) -> Self {
        Self::only(document, target, mine, None)
    }

    pub fn only(
        document: &Document,
        target: Option<f32>,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
    ) -> Self {
        let parts = plan(document, mine, only);
        let mut colours = Vec::new();
        let timed: Vec<Timed> = parts
            .iter()
            .map(|part| {
                let source = &document.elements[part.source];
                Timed {
                    stroke: &part.stroke,
                    brush: part.brush,
                    colour: colour_index(&mut colours, &part.colour),
                    stage: source.stage.unwrap_or(Stage::Construct),
                    group: source.group.as_deref().unwrap_or(&source.id),
                }
            })
            .collect();
        let line = timeline(&timed, target, &document.meta.title);
        let mut by_source = vec![Vec::new(); document.elements.len()];
        for (i, part) in parts.iter().enumerate() {
            by_source[part.source].push(i);
        }
        let complete = parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                plain(part, &part.stroke, i).map(|e| tag_source(e, &document.elements[part.source]))
            })
            .collect();
        Self {
            parts,
            line,
            colours,
            by_source,
            complete,
        }
    }

    pub fn schedule(&self) -> Option<(f32, Vec<ink::timeline::StageRange>)> {
        (!self.line.is_empty()).then(|| (self.line.duration, self.line.stages.clone()))
    }

    pub fn moment(&self, document: &Document, seconds: f32, show_tip: bool) -> Document {
        if self.line.is_empty() || seconds >= self.line.duration {
            return document.clone();
        }
        let pose = self.line.at(seconds.max(0.0));
        let mut out = document.clone();
        out.elements.clear();
        for (ei, element) in document.elements.iter().enumerate() {
            let own = &self.by_source[ei];
            if own.is_empty() || element.hidden {
                continue;
            }
            if own.iter().all(|&i| i < pose.finished) {
                out.elements.push(element.clone());
                continue;
            }
            for &i in own {
                if i < pose.finished {
                    if let Some(e) = &self.complete[i] {
                        out.elements.push(e.clone());
                    }
                } else if let Some(Current { stroke, time, .. }) = pose.current
                    && stroke == i
                    && let Some(e) = plain(&self.parts[i], &self.parts[i].stroke.slice(time), i)
                {
                    out.elements.push(tag_source(e, element));
                }
            }
        }
        if show_tip {
            let ink = self
                .colours
                .get(pose.colour)
                .map(String::as_str)
                .unwrap_or("");
            out.elements.extend(cursor(&pose, ink));
        }
        out
    }
}

/// A synthetic replay stroke keeps its original ID for `--only` filtering.
fn tag_source(mut part: Element, source: &Element) -> Element {
    part.source = Some(SourceData {
        format: "opendraw-replay".into(),
        text: source.id.clone(),
    });
    part
}

/// A moment of the replay at absolute seconds.
#[cfg(test)]
pub fn moment(document: &Document, seconds: f32, target: Option<f32>, show_tip: bool) -> Document {
    moment_with(document, seconds, target, show_tip, None)
}

#[cfg(test)]
pub fn moment_with(
    document: &Document,
    seconds: f32,
    target: Option<f32>,
    show_tip: bool,
    mine: Option<&HandProfile>,
) -> Document {
    ReplayPlan::new(document, target, mine).moment(document, seconds, show_tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far, in pixels, the drawn nib is from the point the pen is on at `seconds`, measured in
    /// the viewports the headless renderer uses (fitted, and cropped at 2x). None while the pen is up.
    fn nib_error_px(doc: &Document, prepared: &ReplayPlan, seconds: f32) -> Option<f32> {
        let pose = prepared.line.at(seconds);
        let current = pose.current?;
        let head = prepared.parts[current.stroke].stroke.at(current.time)?;
        let frame = prepared.moment(doc, seconds, true);
        let nib_id = if pose.brush == Brush::Pencil {
            "opendraw-replay-tool-2"
        } else {
            "opendraw-replay-tool-1"
        };
        let nib = frame.elements.iter().find(|e| e.id == nib_id)?;
        let nib = [nib.x + nib.points[0][0], nib.y + nib.points[0][1]];
        let head = [head.x, head.y];
        let mut worst = 0.0_f32;
        for (headless, size, scale) in [
            (
                crate::app::headless::Headless {
                    fit: Some(24.0),
                    ..Default::default()
                },
                [1200.0, 800.0],
                1.0,
            ),
            (
                crate::app::headless::Headless {
                    view: Some([80.0, 70.0, 400.0, 270.0]),
                    ..Default::default()
                },
                [800.0, 600.0],
                2.0,
            ),
        ] {
            let v = headless.viewport(doc, size);
            let pixel = |p: Point| {
                [
                    (p[0] * v.zoom + v.pan_x) * scale,
                    (p[1] * v.zoom + v.pan_y) * scale,
                ]
            };
            let (a, b) = (pixel(nib), pixel(head));
            worst = worst.max((a[0] - b[0]).hypot(a[1] - b[1]));
        }
        Some(worst)
    }

    /// Every frame of a replay with the pen down must put the nib on the head being drawn, and the
    /// pen must travel between strokes without drawing.
    fn assert_nib_on_every_frame(doc: &Document) {
        let prepared = ReplayPlan::new(doc, Some(10.0), None);
        let (mut drawing, mut lifted) = (0, 0);
        let mut t = 0.0_f32;
        while t < prepared.line.duration {
            match nib_error_px(doc, &prepared, t) {
                Some(error) => {
                    assert!(error < 0.05, "t={t:.3}s: nib {error:.3}px from the head");
                    drawing += 1;
                }
                None => lifted += 1,
            }
            t += 1.0 / 30.0;
        }
        assert!(drawing >= 40, "{drawing} frames with the pen down");
        assert!(lifted > 0, "the pen travels between strokes");
    }

    #[test]
    fn every_frame_of_a_legacy_plan_puts_the_nib_on_the_head_being_drawn() {
        // The same path create_drawing takes: plan deserialisation, defaults, then the document.
        let plan: crate::service::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"s_body","kind":"ellipse","x":120,"y":200,"w":300,"h":160,"style":{"stroke":"#a0aec0","stroke_width":2}},
            {"id":"s_head","kind":"ellipse","x":330,"y":220,"w":120,"h":90,"style":{"stroke":"#a0aec0","stroke_width":2}},
            {"id":"contour","kind":"freehand","x":100,"y":100,"w":200,"h":120,"points":[[0,100],[40,20],[120,90],[200,10]],"style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"zig","kind":"freehand","x":120,"y":300,"w":100,"h":40,"points":[[0,0],[20,30],[40,0],[60,30],[80,0]],"style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"curve","kind":"freehand","x":300,"y":60,"w":160,"h":90,"d":"M0 0 C30 60 70 -30 120 40 M10 70 L90 70","style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"body_colour","kind":"ellipse","x":130,"y":210,"w":280,"h":140,"style":{"fill":"#e9772c"}},
            {"id":"cheek","kind":"rect","x":380,"y":260,"w":40,"h":24,"style":{"stroke":"#1a1a1a","fill":"#fab1a0"}}
        ]})).unwrap();
        assert_nib_on_every_frame(&crate::service::document(&plan).unwrap());
    }

    #[test]
    fn every_frame_of_a_staged_drawing_puts_the_nib_on_the_head_being_drawn() {
        // Staged strokes carry their stage, brush and hand; a solid wash is coloured after its contour.
        let mut doc = Document::default();
        let mut construct = Element::new("ellipse", 120.0, 200.0);
        (construct.w, construct.h) = (300.0, 160.0);
        construct.id = "construct".into();
        construct.stage = Some(Stage::Construct);
        construct.brush = Some(Brush::Pencil);
        construct.hand = Some(Hand::Sketch);
        construct.style.stroke = "#a0aec0".into();
        construct.style.fill = "transparent".into();
        let mut contour = Element::new("freehand", 100.0, 100.0);
        contour.id = "contour".into();
        contour.d = Some("M0 60 C40 0 120 0 160 60 S200 120 120 110".into());
        contour.stage = Some(Stage::Contour);
        contour.brush = Some(Brush::Ink);
        contour.hand = Some(Hand::Sketch);
        contour.style.stroke = "#2a1810".into();
        contour.style.stroke_width = 3.0;
        contour.style.fill = "transparent".into();
        let mut letter = Element::new("freehand", 320.0, 80.0);
        letter.id = "letter".into();
        letter.d = Some("M0 0 L0 30 M10 0 L30 30 M30 0 L30 30".into());
        letter.stage = Some(Stage::Finish);
        letter.brush = Some(Brush::Ink);
        letter.hand = Some(Hand::Sketch);
        letter.style.stroke = "#2a1810".into();
        letter.style.fill = "transparent".into();
        let mut wash = Element::new("freehand", 130.0, 210.0);
        wash.id = "wash".into();
        wash.points = vec![[0.0, 0.0], [240.0, 0.0], [240.0, 120.0], [0.0, 120.0]];
        wash.closed = true;
        wash.stage = Some(Stage::Colour);
        wash.hand = Some(Hand::Sketch);
        wash.style.stroke = "transparent".into();
        wash.style.stroke_width = 0.0;
        wash.style.fill = "#e8833a".into();
        wash.style.fill_style = FillStyle::Solid;
        doc.elements = vec![construct, contour, letter, wash];
        assert_nib_on_every_frame(&doc);
    }

    #[test]
    fn a_text_label_is_not_replayed_as_its_box() {
        // The still draws a text element as its label alone, so a replay must not outline its box
        // while the label is pending and then drop the box when the element is complete.
        let mut doc = Document::default();
        let mut label = Element::new("text", 100.0, 100.0);
        label.id = "label".into();
        label.label = Some("Z z z".into());
        label.style.stroke = "#5541bf".into();
        label.style.stroke_width = 2.0;
        doc.elements.push(label);
        let parts = plan(&doc, None, None);
        assert!(parts.is_empty(), "{} parts for a label", parts.len());
    }

    #[test]
    fn replay_tool_is_anchored_at_its_pose_not_the_default_element_centre() {
        let pose = Pose {
            finished: 0,
            current: None,
            x: 20.0,
            y: 30.0,
            lift: 0.0,
            angle: 0.0,
            brush: Brush::Ink,
            colour: 0,
            stage: Stage::Contour,
        };
        let parts = cursor(&pose, "#000000");
        let doc = Document {
            elements: parts,
            ..Document::default()
        };
        let index = Index::new(&doc);
        let min_x = doc
            .elements
            .iter()
            .flat_map(|e| geometry::paths(&index, e))
            .flatten()
            .map(|p| p[0])
            .fold(f32::INFINITY, f32::min);
        assert!(
            (min_x - pose.x).abs() < 0.01,
            "tip x {min_x}, pose {}",
            pose.x
        );
    }

    #[test]
    fn a_replaying_marker_fill_does_not_draw_outside_its_region() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (100.0, 100.0, 120.0, 120.0);
        e.id = "filled-region".into();
        e.points = vec![
            [0.0, 0.0],
            [120.0, 0.0],
            [120.0, 120.0],
            [0.0, 120.0],
            [0.0, 0.0],
        ];
        e.closed = true;
        e.hand = Some(Hand::Clean);
        e.brush = Some(Brush::Marker);
        e.style.stroke = "transparent".into();
        e.style.stroke_width = 12.0;
        e.style.fill = "#ef7f27".into();
        e.style.fill_style = FillStyle::Marker;
        doc.elements.push(e);
        let mut partials = 0;
        for i in 1..30 {
            let frame = moment(&doc, i as f32 * 0.1, Some(3.0), false);
            for e in frame
                .elements
                .iter()
                .filter(|e| e.id.starts_with("opendraw-replay-"))
            {
                partials += 1;
                let radius = if e.style.stroke == "transparent" {
                    0.0
                } else {
                    e.style.stroke_width / 2.0
                };
                for p in &e.points {
                    let q = [e.x + p[0], e.y + p[1]];
                    assert!(
                        q[0] - radius >= 99.95
                            && q[0] + radius <= 220.05
                            && q[1] - radius >= 99.95
                            && q[1] + radius <= 220.05,
                        "partial marker leaked at {q:?} with radius {radius}"
                    );
                }
            }
        }
        assert!(
            partials > 0,
            "examined at least one intermediate marker frame"
        );
    }

    #[test]
    fn replay_uses_the_connectors_scaled_arrowhead() {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        (arrow.x, arrow.y, arrow.w, arrow.h) = (10.0, 10.0, 100.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.style.arrow_size = Some(20.0);
        let expected = geometry::element_head(
            &arrow,
            crate::scene::Arrowhead::Arrow,
            &[[10.0, 10.0], [110.0, 10.0]],
        );
        let mut doc = Document::default();
        doc.elements.push(arrow);
        let parts = plan(&doc, None, None);
        assert_eq!(parts.len(), 2);
        for (sample, point) in parts[1].stroke.samples.iter().zip(&expected.strokes[0]) {
            assert!((sample.x - point[0]).abs() < 0.001 && (sample.y - point[1]).abs() < 0.001);
        }
    }

    #[test]
    fn only_replays_selected_sources() {
        let mut doc = Document::default();
        let mut hidden = Element::new("freehand", 100.0, 100.0);
        hidden.id = "not-selected".into();
        hidden.points = vec![[0.0, 0.0], [100.0, 100.0]];
        let mut selected = hidden.clone();
        selected.id = "selected".into();
        selected.x += 200.0;
        doc.elements = vec![hidden, selected];
        let only = ["selected".to_owned()].into();
        let plan = ReplayPlan::only(&doc, Some(4.0), None, Some(&only));
        assert!(plan.parts.iter().all(|part| part.source == 1));
        assert_eq!(plan.parts.len(), 1);
    }

    #[test]
    fn progressive_ink_keeps_the_engines_variable_width_outline() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.id = "pressure".into();
        e.points = vec![[0.0, 0.0], [60.0, 90.0], [180.0, 20.0]];
        e.style.stroke = "#123456".into();
        e.style.fill = "transparent".into();
        e.style.stroke_width = 5.0;
        e.brush = Some(Brush::Ink);
        e.hand = Some(Hand::Sketch);
        doc.elements.push(e);
        let plan = ReplayPlan::new(&doc, Some(8.0), None);
        let (start, end) = plan.line.stroke(0).unwrap();
        let t = (start + end) / 2.0;
        let local = plan.line.at(t).current.unwrap().time;
        let expected = plan.parts[0].stroke.slice(local).outline_polygon();
        let frame = plan.moment(&doc, t, false);
        let actual = &frame.elements[0];
        assert!(actual.closed);
        assert_eq!(actual.style.fill, "#123456");
        assert_eq!(actual.points.len(), expected.len());
        for (a, b) in actual.points.iter().zip(expected) {
            assert!((a[0] + actual.x - b[0]).abs() < 0.001);
            assert!((a[1] + actual.y - b[1]).abs() < 0.001);
        }
    }

    #[test]
    fn frame_nib_and_progressive_head_agree_across_kinds_and_crops() {
        use crate::app::headless::Headless;
        let mut cases = Vec::new();
        for kind in ["ellipse", "rect", "diamond", "arrow", "freehand"] {
            let mut e = Element::new(kind, 150.0, 130.0);
            e.id = format!("case-{kind}");
            (e.w, e.h) = (180.0, 110.0);
            e.rotation = 17.0;
            e.style.fill = "transparent".into();
            if matches!(kind, "arrow" | "freehand") {
                e.points = vec![[0.0, 10.0], [60.0, 80.0], [180.0, 30.0]];
            }
            if kind != "arrow" {
                e.hand = Some(Hand::Sketch);
            }
            cases.push(e);
        }
        let mut letter = Element::new("freehand", 160.0, 140.0);
        letter.id = "letter".into();
        letter.d = Some("M0 80 C20 0 50 0 70 80 M12 52 L58 52".into());
        letter.brush = Some(Brush::Ink);
        letter.hand = Some(Hand::Sketch);
        letter.style.fill = "transparent".into();
        (letter.w, letter.h) = (70.0, 80.0);
        cases.push(letter);
        let mut fill = Element::new("freehand", 160.0, 140.0);
        fill.id = "fill".into();
        fill.points = vec![[0.0, 0.0], [160.0, 0.0], [160.0, 100.0], [0.0, 100.0]];
        fill.closed = true;
        fill.hand = Some(Hand::Sketch);
        fill.style.stroke = "transparent".into();
        fill.style.fill = "#e9772c".into();
        fill.style.fill_style = FillStyle::Marker;
        (fill.w, fill.h) = (160.0, 100.0);
        cases.push(fill);
        for e in cases {
            let mut doc = Document::default();
            doc.elements.push(e.clone());
            let prepared = ReplayPlan::new(&doc, Some(12.0), None);
            let mut checked = 0;
            for i in 0..prepared.parts.len() {
                let (start, end) = prepared.line.stroke(i).unwrap();
                if end - start < 0.001 {
                    continue;
                }
                let seconds = (start + end) / 2.0;
                let pose = prepared.line.at(seconds);
                let current = pose.current.unwrap();
                let frame = prepared.moment(&doc, seconds, true);
                let partial = frame
                    .elements
                    .iter()
                    .find(|e| e.id == format!("opendraw-replay-0-{i}"))
                    .unwrap();
                let expected = prepared.parts[i].stroke.at(current.time).unwrap();
                let head = if partial.closed {
                    // A variable-width outline surrounds the centreline; its cap must reach
                    // the sampled head even though the last polygon vertex is on the other side.
                    let nearest = partial
                        .points
                        .iter()
                        .map(|p| {
                            (p[0] + partial.x - expected.x).hypot(p[1] + partial.y - expected.y)
                        })
                        .fold(f32::INFINITY, f32::min);
                    assert!(nearest <= expected.width + 0.1, "{} cap {nearest}", e.id);
                    [expected.x, expected.y]
                } else {
                    partial
                        .points
                        .last()
                        .map(|p| [p[0] + partial.x, p[1] + partial.y])
                        .unwrap()
                };
                let nib_id = if pose.brush == Brush::Pencil {
                    "opendraw-replay-tool-2"
                } else {
                    "opendraw-replay-tool-1"
                };
                let nib = frame.elements.iter().find(|e| e.id == nib_id).unwrap();
                let nib = [nib.x + nib.points[0][0], nib.y + nib.points[0][1]];
                for (headless, size, scale) in [
                    (
                        Headless {
                            fit: Some(24.0),
                            ..Headless::default()
                        },
                        [1200.0, 800.0],
                        1.0,
                    ),
                    (
                        Headless {
                            view: Some([80.0, 70.0, 400.0, 270.0]),
                            ..Headless::default()
                        },
                        [800.0, 600.0],
                        2.0,
                    ),
                ] {
                    let v = headless.viewport(&doc, size);
                    let pixel = |p: Point| {
                        [
                            (p[0] * v.zoom + v.pan_x) * scale,
                            (p[1] * v.zoom + v.pan_y) * scale,
                        ]
                    };
                    let distance = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
                    assert!(
                        distance(pixel(head), pixel([expected.x, expected.y])) < 0.05,
                        "{} part {i}",
                        e.id
                    );
                    assert!(
                        distance(pixel(nib), pixel(head)) < 0.05,
                        "{} part {i}, nib={nib:?}, head={head:?}, pose=({},{}) scale={} zoom={}",
                        e.id,
                        pose.x,
                        pose.y,
                        scale,
                        v.zoom
                    );
                }
                checked += 1;
            }
            assert!(checked > 0, "{}", e.id);
            if e.id == "letter" {
                assert!(checked >= 2);
            }
            if prepared.parts.len() > 1 {
                let end = prepared.line.stroke(0).unwrap().1;
                let start = prepared.line.stroke(1).unwrap().0;
                let travel = prepared.line.at((start + end) / 2.0);
                assert!(
                    travel.current.is_none() && travel.lift > 0.0,
                    "{} pen-up",
                    e.id
                );
            }
        }
    }

    #[test]
    fn staged_washes_replay_after_contours_despite_visual_stacking() {
        let mut doc = Document::default();
        let mut wash = Element::new("freehand", 0.0, 0.0);
        wash.id = "wash".into();
        wash.closed = true;
        wash.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [0.0, 80.0]];
        wash.style.stroke = "transparent".into();
        wash.style.fill = "#e9772c".into();
        wash.stage = Some(Stage::Colour);
        let mut contour = Element::new("freehand", 0.0, 0.0);
        contour.id = "contour".into();
        contour.points = vec![[0.0, 0.0], [100.0, 80.0]];
        contour.style.fill = "transparent".into();
        contour.stage = Some(Stage::Contour);
        doc.elements = vec![wash, contour];
        let parts = plan(&doc, None, None);
        assert_eq!(parts[0].source, 1);
        assert!(
            parts
                .iter()
                .any(|p| p.source == 0 && p.brush == Brush::Marker)
        );
    }

    #[test]
    fn replay_colors_a_filled_region_with_real_marker_passes() {
        let mut doc = Document::default();
        let mut e = Element::new("ellipse", 100.0, 100.0);
        e.id = "coloured".into();
        e.hand = Some(Hand::Sketch);
        e.style.fill = "#e9772c".into();
        e.style.fill_style = FillStyle::Marker;
        doc.elements.push(e);
        let parts = plan(&doc, None, None);
        assert!(
            parts
                .iter()
                .any(|p| p.brush == Brush::Marker && p.colour == "#e9772c")
        );
        assert!(parts.iter().position(|p| p.brush == Brush::Marker).unwrap() > 0);
    }

    #[test]
    fn replay_uses_the_same_curve_as_a_staged_svg_stroke() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 200.0, 150.0);
        e.id = "curved".into();
        e.d = Some("M0 10 C40 120 90 -40 180 80".into());
        e.brush = Some(Brush::Ink);
        e.hand = Some(Hand::Sketch);
        e.style.fill = "transparent".into();
        let expected = ink::ink(&StrokeInput {
            points: &e.points,
            d: e.d.as_deref(),
            closed: false,
            brush: Brush::Ink,
            hand: &ink::profile(Hand::Sketch),
            size: e.style.stroke_width,
            pressure: &[],
            time_ms: &[],
            seed: &e.id,
            natural: false,
        });
        doc.elements.push(e.clone());
        let actual = &plan(&doc, None, None)[0].stroke;
        assert_eq!(actual.samples.len(), expected.samples.len());
        for (a, b) in actual.samples.iter().zip(&expected.samples) {
            assert!((a.x - b.x - e.x).abs() < 0.02 && (a.y - b.y - e.y).abs() < 0.02);
        }
    }
    #[test]
    fn stroke_is_progressive_and_final_is_original() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
        doc.elements.push(e);
        let a = moment(&doc, 0.5, Some(1.0), false);
        let b = moment(&doc, 0.85, Some(1.0), false);
        let length = |d: &Document| -> f32 {
            d.elements
                .first()
                .map(|e| geometry::path_length(&e.points))
                .unwrap_or(0.0)
        };
        assert!(length(&a) < length(&b));
        assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
    }

    #[test]
    fn the_tool_in_hand_is_drawn_mid_replay_and_not_on_the_still() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
        e.brush = Some(Brush::Marker);
        e.style.stroke = "#e9772c".into();
        doc.elements.push(e);
        let mid = moment(&doc, 0.5, Some(1.0), true);
        let tool = mid
            .elements
            .iter()
            .filter(|e| e.id.starts_with("opendraw-replay-tool"))
            .count();
        assert!(tool >= 3, "{tool} tool parts");
        assert!(
            mid.elements
                .iter()
                .any(|e| e.id.starts_with("opendraw-replay-shadow"))
        );
        assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
    }
}
