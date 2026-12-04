//! Replays a document as a hand would make it: real timing, pen-up travel between strokes, and
//! a cursor that lifts. Built on `ink::timeline`; the last frame is always the original document.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, Current, HandProfile, Pose, StrokeInput, Timed, timeline};
use crate::scene::{Brush, Document, Element, FillStyle, Hand, Stage};

/// One planned stroke: where it came from, and how to draw it unfinished.
struct Part {
    source: usize,
    stroke: ink::InkStroke,
    brush: Brush,
    colour: String,
    width: f32,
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

/// Every element's strokes, in drawing order, ready for `ink::timeline`.
fn plan(document: &Document, mine: Option<&HandProfile>) -> Vec<Part> {
    let index = Index::new(document);
    let mut parts = Vec::new();
    for (i, e) in document.elements.iter().enumerate() {
        if e.hidden {
            continue;
        }
        let width = if e.style.stroke_width > 0.0 {
            e.style.stroke_width
        } else {
            1.5
        };
        let colour = if e.style.stroke != "transparent" {
            e.style.stroke.clone()
        } else {
            e.style.fill.clone()
        };
        if geometry::is_path(e) {
            let brush = e.brush.unwrap_or(Brush::Ink);
            let hand_drawn = wants_ink(e);
            let hand = match e.hand.unwrap_or(Hand::Clean) {
                Hand::Mine => mine.copied().unwrap_or_else(|| ink::profile(Hand::Mine)),
                other => ink::profile(other),
            };
            let natural = !e.time_ms.is_empty();
            let strokes = geometry::paths(&index, e);
            if e.kind == "freehand" {
                let several = strokes.len() > 1;
                for stroke in &strokes {
                    let drawn = if hand_drawn {
                        let input = StrokeInput {
                            points: stroke,
                            d: None,
                            closed: e.closed && !several,
                            brush,
                            hand: &hand,
                            size: width,
                            pressure: if several { &[] } else { &e.pressure },
                            time_ms: if several { &[] } else { &e.time_ms },
                            seed: &e.id,
                            natural: natural && !several,
                        };
                        ink::ink(&input)
                    } else {
                        exact_stroke(stroke, width, hand.speed)
                    };
                    parts.push(Part {
                        source: i,
                        stroke: drawn,
                        brush,
                        colour: colour.clone(),
                        width,
                    });
                }
                continue;
            }
            // A line or arrow: the shaft, then its head or heads.
            let Some(path) = strokes.into_iter().next() else {
                continue;
            };
            let total = geometry::path_length(&path);
            let drawn = if hand_drawn {
                let input = StrokeInput {
                    points: &path,
                    d: None,
                    closed: false,
                    brush,
                    hand: &hand,
                    size: width,
                    pressure: &[],
                    time_ms: &[],
                    seed: &e.id,
                    natural: false,
                };
                ink::ink(&input)
            } else {
                exact_stroke(&path, width, hand.speed)
            };
            parts.push(Part {
                source: i,
                stroke: drawn,
                brush,
                colour: colour.clone(),
                width,
            });
            let mut back = path.clone();
            back.reverse();
            for (kind, line) in geometry::heads(e).into_iter().zip([&back, &path]) {
                let head = geometry::element_head(e, kind, line);
                if total <= 0.0 {
                    continue;
                }
                for stroke in head.strokes.iter().chain(&head.fills) {
                    if stroke.len() < 2 {
                        continue;
                    }
                    parts.push(Part {
                        source: i,
                        stroke: quick(stroke),
                        brush,
                        colour: colour.clone(),
                        width,
                    });
                }
            }
            continue;
        }
        let points = outline_points(e);
        parts.push(Part {
            source: i,
            stroke: quick(&points),
            brush: Brush::Ink,
            colour,
            width,
        });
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
    for part in plan(document, mine) {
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

/// A plain, already-drawn stroke: the ink has already been computed, so the renderer need only
/// draw its points.
fn plain(
    part: &Part,
    stroke: &ink::InkStroke,
    source: &Element,
    part_index: usize,
) -> Vec<Element> {
    if source.kind == "freehand"
        && source.closed
        && source.style.stroke == "transparent"
        && source.style.fill_style == FillStyle::Marker
    {
        // A fill-tool region has no outline of its own. Its temporary replay stroke traces the
        // region's boundary; drawing that stroke at full width would put half the marker outside.
        // Clip the actual partially drawn ink, not just its centreline, as for the finished fill.
        let region: Vec<Vec<Point>> = ink::fill::region(&source.points, source.d.as_deref())
            .into_iter()
            .map(|ring| {
                ring.into_iter()
                    .map(|p| {
                        geometry::rotate(
                            [source.x + p[0], source.y + p[1]],
                            geometry::centre(source),
                            source.rotation,
                        )
                    })
                    .collect()
            })
            .collect();
        let mut elements = Vec::new();
        for polygon in stroke.outlines() {
            // Each temporary piece is its own element, so do not paint overlapping seam repairs:
            // their alpha would be composited twice and make dark stripes during replay.
            for piece in crate::render::fill::intersection(&region, &polygon).polygons {
                let b = piece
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
                e.id = format!(
                    "opendraw-replay-{}-{part_index}-{}",
                    part.source,
                    elements.len()
                );
                [e.x, e.y, e.w, e.h] =
                    [b[0], b[1], (b[2] - b[0]).max(0.01), (b[3] - b[1]).max(0.01)];
                e.points = piece
                    .into_iter()
                    .map(|p| [p[0] - e.x, p[1] - e.y])
                    .collect();
                e.closed = true;
                e.stage = source.stage;
                e.group = source.group.clone();
                e.style.stroke = "transparent".into();
                e.style.stroke_width = 0.0;
                e.style.fill = part.colour.clone();
                e.style.fill_style = FillStyle::Solid;
                e.style.opacity = source.style.opacity * 0.55;
                elements.push(e);
            }
        }
        return elements;
    }
    let points: Vec<Point> = stroke
        .samples
        .iter()
        .filter(|s| s.width > 0.0)
        .map(|s| [s.x, s.y])
        .collect();
    if points.len() < 2 {
        return Vec::new();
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
    e.id = format!("opendraw-replay-{}", part.source);
    [e.x, e.y, e.w, e.h] = [b[0], b[1], (b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0)];
    e.points = points
        .into_iter()
        .map(|p| [p[0] - e.x, p[1] - e.y])
        .collect();
    e.style.stroke = part.colour.clone();
    e.style.stroke_width = part.width;
    e.style.fill = "transparent".into();
    vec![e]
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
    e.closed = true;
    e.points = points
        .iter()
        .map(|p| [p[0] - lo[0], p[1] - lo[1]])
        .collect();
    (e.x, e.y, e.w, e.h) = (lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]);
    e.style.fill = fill.to_owned();
    e.style.fill_style = FillStyle::Solid;
    e.style.stroke = "transparent".into();
    e.style.stroke_width = 0.0;
    e.style.opacity = opacity;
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

/// How long a replay runs at a wanted length (`None`: the hand's own pace), and where each stage
/// starts and ends in it. None for a drawing without strokes.
pub fn schedule(
    document: &Document,
    target: Option<f32>,
) -> Option<(f32, Vec<ink::timeline::StageRange>)> {
    let parts = plan(document, None);
    if parts.is_empty() {
        return None;
    }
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
    Some((line.duration, line.stages))
}

/// A moment of the replay. `seconds` is absolute, however many strokes that is; `target` is the
/// wanted total length, or `None` for the hand's own unhurried pace (`natural`).
pub fn moment(document: &Document, seconds: f32, target: Option<f32>, show_tip: bool) -> Document {
    moment_with(document, seconds, target, show_tip, None)
}

pub fn moment_with(
    document: &Document,
    seconds: f32,
    target: Option<f32>,
    show_tip: bool,
    mine: Option<&HandProfile>,
) -> Document {
    let parts = plan(document, mine);
    if parts.is_empty() {
        return document.clone();
    }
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
    if line.is_empty() || seconds >= line.duration {
        return document.clone();
    }
    let seconds = seconds.max(0.0);
    let pose = line.at(seconds);
    let mut out = document.clone();
    out.elements.clear();
    let mut by_source: Vec<Vec<usize>> = vec![Vec::new(); document.elements.len()];
    for (i, part) in parts.iter().enumerate() {
        by_source[part.source].push(i);
    }
    for (ei, element) in document.elements.iter().enumerate() {
        let own = &by_source[ei];
        if own.is_empty() || element.hidden {
            continue;
        }
        if own.iter().all(|&i| i < pose.finished) {
            out.elements.push(element.clone());
            continue;
        }
        for &i in own {
            if i < pose.finished {
                out.elements
                    .extend(plain(&parts[i], &parts[i].stroke, element, i));
            } else if let Some(Current { stroke, time, .. }) = pose.current
                && stroke == i
            {
                out.elements
                    .extend(plain(&parts[i], &parts[i].stroke.slice(time), element, i));
            }
        }
    }
    if show_tip {
        let ink = colours.get(pose.colour).map(String::as_str).unwrap_or("");
        out.elements.extend(cursor(&pose, ink));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let parts = plan(&doc, None);
        assert_eq!(parts.len(), 2);
        for (sample, point) in parts[1].stroke.samples.iter().zip(&expected.strokes[0]) {
            assert!((sample.x - point[0]).abs() < 0.001 && (sample.y - point[1]).abs() < 0.001);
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
