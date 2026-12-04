//! Replays a document as a hand would make it: real timing, pen-up travel between strokes, and
//! a cursor that lifts. Built on `ink::timeline`; the last frame is always the original document.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, Current, HandProfile, Pose, StrokeInput, Timed, timeline};
use crate::scene::{Brush, Document, Element, Hand, Stage};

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
                let head = geometry::head(kind, line, width);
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

/// A plain, already-drawn stroke: the ink has already been computed, so the renderer need only
/// draw its points.
fn plain(part: &Part, stroke: &ink::InkStroke) -> Option<Element> {
    let points: Vec<Point> = stroke
        .samples
        .iter()
        .filter(|s| s.width > 0.0)
        .map(|s| [s.x, s.y])
        .collect();
    if points.len() < 2 {
        return None;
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
    Some(e)
}

/// The pen, with a shadow that lifts off the paper between strokes.
fn cursor(pose: &Pose) -> Vec<Element> {
    let lift = pose.lift.clamp(0.0, 1.0);
    let shadow_at = [pose.x + 2.0 + lift * 5.0, pose.y + 3.0 + lift * 7.0];
    let mut shadow = Element::new("ellipse", shadow_at[0], shadow_at[1]);
    shadow.id = "opendraw-replay-shadow".into();
    let sr = 5.0 + lift * 2.0;
    (shadow.x, shadow.y, shadow.w, shadow.h) =
        (shadow_at[0] - sr, shadow_at[1] - sr, sr * 2.0, sr * 2.0);
    shadow.style.stroke = "transparent".into();
    shadow.style.fill = "#000000".into();
    shadow.style.opacity = (0.22 - lift * 0.12).max(0.03);
    let mut tip = Element::new("ellipse", pose.x, pose.y);
    tip.id = "opendraw-replay-tip".into();
    let r = 4.0;
    (tip.x, tip.y, tip.w, tip.h) = (pose.x - r, pose.y - r, r * 2.0, r * 2.0);
    tip.style.fill = "#282839".into();
    tip.style.stroke = "#ffffff".into();
    tip.style.stroke_width = 1.0;
    tip.style.opacity = (1.0 - lift * 0.45).max(0.4);
    tip.rotation = pose.angle.to_degrees();
    vec![shadow, tip]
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
                if let Some(e) = plain(&parts[i], &parts[i].stroke) {
                    out.elements.push(e);
                }
            } else if let Some(Current { stroke, time, .. }) = pose.current
                && stroke == i
                && let Some(e) = plain(&parts[i], &parts[i].stroke.slice(time))
            {
                out.elements.push(e);
            }
        }
    }
    if show_tip {
        out.elements.extend(cursor(&pose));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
