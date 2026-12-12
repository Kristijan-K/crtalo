//! Replays a document as a hand would make it: real timing, pen-up travel between strokes, and
//! a cursor that lifts. Built on `ink::timeline`; the last frame is always the original document.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, Current, HandProfile, Pose, StrokeInput, Timed, timeline};
use crate::render::Theme;
use crate::scene::{Align, Anchor, Brush, Document, Element, FillStyle, Hand, SourceData, Stage};
use std::collections::HashMap;

/// One planned stroke: where it came from, and how to draw it unfinished.
struct Part {
    source: usize,
    stroke: ink::InkStroke,
    brush: Brush,
    colour: String,
    width: f32,
    opacity: f32,
    is_fill: bool,
    /// Set for one line of a clean text label, which is written a character at a time.
    writing: Option<Writing>,
    /// Set for a stretch of a timeline's clock: the times it covers, from and to. Its timing sweeps
    /// the now line between them, and it is never drawn itself. A chart's stretches cover its share of
    /// the replay instead (0 to 1), which is the reveal the chart is drawn at.
    clock: Option<(f32, f32)>,
    /// Set for the quick pop of a linked element: the pen glides along its top edge while the
    /// element and its children appear whole. The element is never traced.
    pop: bool,
    /// Set for every part of a timeline that has links: they are one gesture for the pen's timing.
    gesture: bool,
}

/// One line of a label as it is written, left to right.
struct Writing {
    line: String,
    /// Replay seconds of the pen per character.
    step: f32,
    /// The text-only element this line is drawn as while it is being written. Its label is filled
    /// in one character at a time; it is never part of the finished drawing.
    template: Element,
}

/// Seconds the pen takes to write one character of a clean text label, before the replay's pace.
const WRITE_STEP: f32 = 0.05;
/// Labels with longer lines are written as one stroke, so every character is placed in linear time.
const WRITE_EXACT: usize = 200;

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

/// The text-only element one line of a label is drawn as while it is being written. It keeps the
/// finished label's font, size, colour and turn, but has no box, outline or fill of its own.
fn label_template(
    e: &Element,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    size: f32,
    colour: &str,
) -> Element {
    let centre = geometry::centre(e);
    let middle = geometry::rotate(
        [e.x + left + width / 2.0, e.y + top + height / 2.0],
        centre,
        e.rotation,
    );
    let mut t = Element::new("text", 0.0, 0.0);
    t.x = middle[0] - width / 2.0;
    t.y = middle[1] - height / 2.0;
    (t.w, t.h) = (width.max(1.0), height.max(1.0));
    t.rotation = e.rotation;
    t.style.font = Some(geometry::font(e));
    t.style.font_size = Some(size);
    t.style.align = Some(Align::Left);
    t.style.text_color = Some(colour.to_owned());
    t.style.stroke = colour.to_owned();
    t.style.stroke_width = 0.0;
    t.style.fill = "transparent".into();
    t.style.fill_style = FillStyle::None;
    t.style.opacity = e.style.opacity;
    t
}

/// A label, one line at a time, as the pen writes it: along each line, one character per step, so
/// the label reads as it is written and its pen is on the character being written. Works for a
/// text element and for the label of a sticky, shape, pin or UI box, in the label's own layout and
/// turn. The finished element still replaces every one of these lines at the end.
fn text_lines(e: &Element, source: usize, theme: &Theme) -> Vec<Part> {
    let Some(placed) = crate::render::text::place(e) else {
        return Vec::new();
    };
    let size = placed.look.size;
    let line_height = size * crate::render::text::LINE;
    // The full hex, alpha included: a translucent label stays translucent while it is written.
    let colour = theme.label(e).hex();
    let colour = colour.as_str();
    let mut out = Vec::new();
    for (number, line) in placed.lines.iter().enumerate() {
        let count = line.chars().count();
        if count == 0 {
            continue;
        }
        let used = crate::render::text::advance(line, placed.look);
        let left = placed.at[0]
            + match placed.align {
                Align::Left => 0.0,
                Align::Center => (placed.width - used) / 2.0,
                Align::Right => placed.width - used,
            };
        let top = placed.at[1] + number as f32 * line_height;
        let height = line_height * 1.02;
        let template = label_template(e, left, top, used + 1.0, height, size, colour);
        // The pen runs along the middle of the line, through the end of each character. A turned
        // label is written along the same turned line the finished text sits on.
        let middle = top + size * 0.5;
        let centre = geometry::centre(e);
        let mut samples = Vec::with_capacity(count + 1);
        for k in 0..=count {
            let x = if count <= WRITE_EXACT {
                let prefix = line.chars().take(k).collect::<String>();
                left + crate::render::text::advance(&prefix, placed.look)
            } else {
                left + used * k as f32 / count as f32
            };
            let point = geometry::rotate([e.x + x, e.y + middle], centre, e.rotation);
            samples.push(ink::Sample {
                x: point[0],
                y: point[1],
                width: size,
                t: k as f32 * WRITE_STEP,
            });
        }
        out.push(Part {
            source,
            stroke: ink::InkStroke {
                duration: count as f32 * WRITE_STEP,
                samples,
                corners: Vec::new(),
            },
            brush: Brush::Ink,
            colour: colour.to_owned(),
            width: size,
            opacity: e.style.opacity,
            is_fill: false,
            writing: Some(Writing {
                line: line.clone(),
                step: WRITE_STEP,
                template,
            }),
            clock: None,
            pop: false,
            gesture: false,
        });
    }
    out
}

/// Whether an element's label is drawn by the text layout that `text_lines` knows. Frames and
/// lanes put their title in their own band, lines and arrows centre it on the path, and code,
/// Markdown and table cards draw their own text: those keep their finished form for now.
fn label_writing_kind(e: &Element) -> bool {
    matches!(
        e.kind.as_str(),
        "text"
            | "sticky"
            | "rect"
            | "ellipse"
            | "diamond"
            | "database"
            | "ui_button"
            | "ui_input"
            | "ui_card"
            | "ui_modal"
            | "ui_navbar"
    ) || (e.kind == "freehand" && e.closed)
}

/// Seconds of replay per distinct event time on a timeline's clock.
const CLOCK_STEP: f32 = 0.8;
/// How long the replay holds a timeline's clock at a milestone while the elements it brings in are drawn.
const HOLD_SECONDS: f32 = 0.6;

/// How long a timeline's clock takes to sweep from its earliest time to its latest.
fn clock_duration(times: usize) -> f32 {
    (CLOCK_STEP * times as f32).clamp(4.0, 20.0)
}

/// A stretch of a timeline's clock: a stroke along its time axis from one point to another, lasting
/// `duration`, which covers the times `span` on the axis. It is never drawn itself.
fn clock_part(
    e: &Element,
    source: usize,
    from: Point,
    to: Point,
    duration: f32,
    span: (f32, f32),
) -> Part {
    let sample = |p: Point, t: f32| ink::Sample {
        x: p[0],
        y: p[1],
        width: 2.0,
        t,
    };
    Part {
        source,
        stroke: ink::InkStroke {
            duration,
            samples: vec![sample(from, 0.0), sample(to, duration)],
            corners: Vec::new(),
        },
        brush: Brush::Ink,
        colour: e.style.stroke.clone(),
        width: 2.0,
        opacity: e.style.opacity,
        is_fill: false,
        writing: None,
        clock: Some(span),
        pop: false,
        gesture: false,
    }
}

/// A milestone's link: the arrow that ends on it, the element at the arrow's other end and that
/// element's children. The replay draws them when its clock reaches the milestone.
struct Link {
    /// The timeline element, by index, and the milestone's time.
    timeline: usize,
    t: f32,
    /// The element indices of the link, in document order.
    members: Vec<usize>,
    /// The arrows of the link that end on the milestone. They are traced first.
    arrows: Vec<usize>,
}

/// The links of a document, and for each element the index of the link it belongs to. An element
/// belongs to one link only: the earliest milestone that reaches it. Only arrows that end on a
/// milestone of a timeline with a clock make links.
fn find_links(
    document: &Document,
    keep: impl Fn(usize) -> bool,
) -> (Vec<Link>, Vec<Option<usize>>) {
    let position: HashMap<&str, usize> = document
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    // Each arrow end on a milestone: the milestone's time, the timeline, the arrow and the partner.
    let mut found: Vec<(f32, usize, usize, Option<usize>)> = Vec::new();
    for (i, arrow) in document.elements.iter().enumerate() {
        if !keep(i) || !geometry::is_connector(arrow) {
            continue;
        }
        let Some(binding) = &arrow.bindings else {
            continue;
        };
        let ends = [
            (&binding.start_id, &binding.start_anchor, &binding.end_id),
            (&binding.end_id, &binding.end_anchor, &binding.start_id),
        ];
        for (id, anchor, other) in ends {
            let Some(Anchor::Mark(mark)) = anchor else {
                continue;
            };
            let Some(&timeline) = id.as_deref().and_then(|id| position.get(id)) else {
                continue;
            };
            let element = &document.elements[timeline];
            if !keep(timeline)
                || element.kind != "timeline"
                || crate::timeline::clock(element).is_none()
            {
                continue;
            }
            let Some(spot) = crate::timeline::marks(element)
                .into_iter()
                .find(|m| &m.id == mark)
            else {
                continue;
            };
            let partner = other
                .as_deref()
                .and_then(|id| position.get(id))
                .copied()
                .filter(|&k| {
                    k != i && k != timeline && !geometry::is_connector(&document.elements[k])
                });
            found.push((spot.t, timeline, i, partner));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut links: Vec<Link> = Vec::new();
    let mut member_of: Vec<Option<usize>> = vec![None; document.elements.len()];
    for (t, timeline, arrow, partner) in found {
        let group = match links
            .iter()
            .position(|link| link.timeline == timeline && link.t == t)
        {
            Some(group) => group,
            None => {
                links.push(Link {
                    timeline,
                    t,
                    members: Vec::new(),
                    arrows: Vec::new(),
                });
                links.len() - 1
            }
        };
        let mut claim = vec![arrow];
        if let Some(k) = partner {
            claim.push(k);
            let id = document.elements[k].id.as_str();
            claim.extend(
                document
                    .elements
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.parent.as_deref() == Some(id))
                    .map(|(j, _)| j),
            );
        }
        for k in claim {
            if member_of[k].is_none() && keep(k) {
                member_of[k] = Some(group);
                links[group].members.push(k);
                if k == arrow {
                    links[group].arrows.push(k);
                }
            }
        }
    }
    for link in &mut links {
        link.members.sort_unstable();
        link.arrows.sort_unstable();
    }
    (links, member_of)
}

/// The document with one timeline shown at a time, for the geometry that depends on that time.
fn view_at(document: &Document, timeline: usize, t: f32) -> Document {
    let mut view = document.clone();
    if let Some(data) = view.elements[timeline].timeline.as_mut() {
        data.until = Some(t);
    }
    view
}

/// The clock stretch from one time to another: its share of the clock's duration by its share of
/// the span. None for an empty stretch.
fn stretch(
    e: &Element,
    source: usize,
    (from, to): (Point, Point),
    (a, b): (f32, f32),
    clock: (f32, f32),
) -> Option<Part> {
    let (span, duration) = clock;
    (b > a && span > 0.0)
        .then(|| clock_part(e, source, from, to, duration * (b - a) / span, (a, b)))
}

/// How much faster than the hand's own pace a milestone's arrow is traced: twice as fast.
const LINKED_ARROW_SPEED: f32 = 2.0;

/// A part traced `speed` times faster: its stroke takes that much less time.
fn hurry(part: &mut Part, speed: f32) {
    part.stroke.duration /= speed;
    for sample in &mut part.stroke.samples {
        sample.t /= speed;
    }
}

/// Seconds a linked element takes to pop in: the pen glides along its top edge while it appears.
const POP_SECONDS: f32 = 0.35;
/// Half the length of a popped element's glide along its top edge, in world units.
const POP_GLIDE: f32 = 20.0;

/// The quick pop of a linked element: a short stroke along its top edge, which the pen glides over
/// while the element and its children appear whole. It is never traced.
fn pop_part(document: &Document, index: &Index, i: usize) -> Part {
    let e = &document.elements[i];
    // The glide is short and centred, so the pen does not travel far from where an arrow ended.
    let [left, top, right, _] = geometry::bounds(index, e);
    let middle = (left + right) / 2.0;
    let half = POP_GLIDE.min((right - left) / 2.0);
    let sample = |x: f32, t: f32| ink::Sample {
        x,
        y: top,
        width: 2.0,
        t,
    };
    Part {
        source: i,
        stroke: ink::InkStroke {
            duration: POP_SECONDS,
            samples: vec![
                sample(middle - half, 0.0),
                sample(middle + half, POP_SECONDS),
            ],
            corners: Vec::new(),
        },
        brush: Brush::Ink,
        colour: e.style.stroke.clone(),
        width: 2.0,
        opacity: e.style.opacity,
        is_fill: false,
        writing: None,
        clock: None,
        pop: true,
        gesture: false,
    }
}

/// A pause on a timeline's clock at a point and time, while the linked elements are drawn.
fn hold(e: &Element, source: usize, at: Point, t: f32) -> Part {
    clock_part(e, source, at, at, HOLD_SECONDS, (t, t))
}

/// A timeline's parts. Without links, its clock is one stretch. With links, the clock runs in
/// stretches: each linked group is drawn at its milestone, and the clock holds there a moment.
fn timeline_parts(
    document: &Document,
    i: usize,
    groups: &[&Link],
    mine: Option<&HandProfile>,
    theme: &Theme,
) -> Vec<Part> {
    let e = &document.elements[i];
    // A timeline that does not parse has no clock, and is shown whole from the start.
    let Some(clock) = crate::timeline::clock(e) else {
        return Vec::new();
    };
    let duration = clock_duration(clock.times);
    let span = clock.t_max - clock.t_min;
    if groups.is_empty() {
        let span = (clock.t_min, clock.t_max);
        return vec![clock_part(e, i, clock.from, clock.to, duration, span)];
    }
    let point = |t: f32| {
        let f = if span > 0.0 {
            (t - clock.t_min) / span
        } else {
            0.0
        };
        [
            clock.from[0] + (clock.to[0] - clock.from[0]) * f,
            clock.from[1] + (clock.to[1] - clock.from[1]) * f,
        ]
    };
    let mut out = Vec::new();
    let mut at = clock.t_min;
    for group in groups {
        let from = point(at);
        out.extend(stretch(
            e,
            i,
            (from, point(group.t)),
            (at, group.t),
            (span, duration),
        ));
        let view = view_at(document, i, group.t);
        let index = Index::new(&view);
        let first = out.len();
        // The arrows to the milestone are traced first. Then the other end and its children pop in
        // whole, and any arrow among its children is traced once they are there.
        for &arrow in &group.arrows {
            let from = out.len();
            out.extend(element_parts(&view, &index, arrow, mine, theme));
            for part in &mut out[from..] {
                hurry(part, LINKED_ARROW_SPEED);
            }
        }
        let rest = group
            .members
            .iter()
            .copied()
            .filter(|m| !group.arrows.contains(m));
        let (shapes, connectors): (Vec<usize>, Vec<usize>) =
            rest.partition(|&m| !geometry::is_connector(&view.elements[m]));
        for member in shapes {
            out.push(pop_part(&view, &index, member));
        }
        for member in connectors {
            out.extend(element_parts(&view, &index, member, mine, theme));
        }
        out.push(hold(e, i, point(group.t), group.t));
        // The group's parts are one gesture for the pen's timing. The clock stretches are not.
        for part in &mut out[first..] {
            part.gesture = true;
        }
        at = group.t;
    }
    let from = point(at);
    out.extend(stretch(
        e,
        i,
        (from, point(clock.t_max)),
        (at, clock.t_max),
        (span, duration),
    ));
    out
}

/// Every element's strokes, in document order, ready for `ink::timeline`.
fn plan(
    document: &Document,
    mine: Option<&HandProfile>,
    only: Option<&std::collections::HashSet<String>>,
    theme: &Theme,
) -> Vec<Part> {
    let keep = |i: usize| {
        let e = &document.elements[i];
        !e.hidden && e.kind != "scene" && only.is_none_or(|ids| ids.contains(&e.id))
    };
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
    let (links, member_of) = find_links(document, keep);
    for i in order {
        if !keep(i) || member_of[i].is_some() {
            continue;
        }
        if document.elements[i].kind == "timeline" {
            let groups: Vec<&Link> = links.iter().filter(|link| link.timeline == i).collect();
            parts.extend(timeline_parts(document, i, &groups, mine, theme));
            continue;
        }
        if document.elements[i].kind == "chart" {
            parts.extend(chart_parts(document, &index, i, mine, theme));
            continue;
        }
        parts.extend(element_parts(document, &index, i, mine, theme));
    }
    parts
}

/// A chart's parts, by its replay. `grow` draws its stretches, the pen following the edges that grow.
/// `pen` draws the ordinary elements it expands to, one after another. `whole` pops it in. A chart that
/// does not parse has no parts, so it is shown whole from the start, as is one whose link is broken.
fn chart_parts(
    document: &Document,
    index: &Index,
    i: usize,
    mine: Option<&HandProfile>,
    theme: &Theme,
) -> Vec<Part> {
    let e = &document.elements[i];
    let find = |id: &str| index.get(id);
    match crate::chart::replay_mode(e) {
        None => Vec::new(),
        Some(crate::chart::Replay::Whole) => vec![pop_part(document, index, i)],
        Some(crate::chart::Replay::Pen) => {
            let mut parts = Vec::new();
            for child in crate::chart::expand_linked_pen_order(e, &find) {
                let mut child_parts = element_parts_of(&child, index, i, mine, theme);
                // A chart label's automatic backing is the theme's panel, not its ink. Resolve
                // it now: synthetic replay strokes interpret "auto" as ink, unlike shape fills.
                if child.kind == "rect"
                    && child.style.fill == "auto"
                    && child.style.stroke == "transparent"
                {
                    let panel = theme.fill(&child).hex();
                    for part in &mut child_parts {
                        if part.is_fill {
                            part.colour = panel[..7].to_owned();
                            // Marker replay is translucent and uses multiply, which would make a
                            // white backing disappear over a coloured bar. A solid surface needs
                            // opaque ink while it is replayed, just as in the finished chart.
                            part.brush = Brush::Ink;
                        }
                    }
                }
                shorten_jumps(&mut child_parts);
                parts.extend(chain_fill(child_parts));
            }
            hurry_chart(&mut parts);
            parts
        }
        Some(crate::chart::Replay::Grow) => crate::chart::timing(e, &find)
            .map_or_else(Vec::new, |timing| grown_parts(e, i, &timing)),
    }
}

/// Reconnects one chart child's own strokes so the pen does not lift farther than it must between
/// one and the next: a stroke whose far end is nearer the one before it is traced backwards instead.
/// This is how a hand draws a rectangle's sides in one trip around it, or hatches it row by row,
/// rather than returning across the whole shape before every pass. What each stroke draws, once it
/// is finished, is exactly the same either way; only which end the pen starts from changes.
fn shorten_jumps(parts: &mut [Part]) {
    for i in 1..parts.len() {
        let Some(from) = parts[i - 1].stroke.samples.last().map(|s| [s.x, s.y]) else {
            continue;
        };
        let Some(first) = parts[i].stroke.samples.first().map(|s| [s.x, s.y]) else {
            continue;
        };
        let Some(last) = parts[i].stroke.samples.last().map(|s| [s.x, s.y]) else {
            continue;
        };
        let distance = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        if distance(from, last) < distance(from, first) {
            reverse_stroke(&mut parts[i].stroke);
        }
    }
}

/// Chains a run of a chart child's own parts into one continuous stroke, so the pen does not lift and
/// think between one pass and the next the way it would between two unrelated strokes: once
/// `shorten_jumps` has put them in the order that keeps each one closest to the last, a rectangle's
/// four sides, traced one after another, or a hatch's many lines, become one gesture. Only a run of
/// the same kind (outline or fill) in the same colour, width and brush is joined, so an outline never
/// runs into its own fill, and the next child's own parts keep theirs.
fn chain_fill(parts: Vec<Part>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::with_capacity(parts.len());
    for part in parts {
        let joins = part.writing.is_none()
            && out.last().is_some_and(|p: &Part| {
                p.writing.is_none()
                    && p.is_fill == part.is_fill
                    && p.colour == part.colour
                    && p.width == part.width
                    && p.brush == part.brush
            });
        if joins {
            let prev = out.last_mut().expect("just checked a last part");
            let offset = prev.stroke.duration;
            let base = prev.stroke.samples.len() as u32;
            prev.stroke
                .corners
                .extend(part.stroke.corners.iter().map(|c| c + base));
            prev.stroke
                .samples
                .extend(part.stroke.samples.into_iter().map(|mut s| {
                    s.t += offset;
                    s
                }));
            prev.stroke.duration += part.stroke.duration;
        } else {
            out.push(part);
        }
    }
    out
}

/// A stroke drawn from its last sample back to its first, in the same time.
fn reverse_stroke(stroke: &mut ink::InkStroke) {
    let duration = stroke.duration;
    let last = stroke.samples.len().saturating_sub(1) as u32;
    stroke.samples.reverse();
    for sample in &mut stroke.samples {
        sample.t = duration - sample.t;
    }
    for corner in &mut stroke.corners {
        *corner = last.saturating_sub(*corner);
    }
}

/// Longest a chart's own pen replay may take, fast enough to watch, however many bars or hatch
/// passes it draws. Its own strokes are sped up together, like a linked arrow's, so it still
/// outlines then fills each bar in turn, only quicker.
const CHART_PEN_BUDGET: f32 = 2.0;

/// Speeds up a chart's own pen parts together so their natural pace fits `CHART_PEN_BUDGET`,
/// leaving a chart that is already quick enough alone. Its parts also count as one gesture for the
/// pen's timing, like a linked group's: the pen is already out and drawing the chart, so it does not
/// pause to "reach for another pen" between one series' colour and the next the way it would between
/// two unrelated elements.
fn hurry_chart(parts: &mut [Part]) {
    let natural: f32 = parts.iter().map(|p| p.stroke.duration.max(0.0)).sum();
    if natural > CHART_PEN_BUDGET {
        let speed = natural / CHART_PEN_BUDGET;
        for part in parts.iter_mut() {
            hurry(part, speed);
        }
    }
    for part in parts.iter_mut() {
        part.gesture = true;
    }
}

/// The parts of a growing chart: one stretch of the pen for each stretch of its replay, moved to the
/// chart's place in the drawing. Its clock runs in shares of the chart, so the chart is drawn at them.
fn grown_parts(e: &Element, source: usize, timing: &crate::chart::Timing) -> Vec<Part> {
    timing
        .stretches
        .iter()
        .map(|stretch| {
            let duration = stretch.to - stretch.from;
            let samples = stretch
                .path
                .iter()
                .zip(&stretch.shares)
                .map(|(p, share)| ink::Sample {
                    x: e.x + p[0],
                    y: e.y + p[1],
                    width: 2.0,
                    t: duration * share,
                })
                .collect();
            Part {
                source,
                stroke: ink::InkStroke {
                    duration,
                    samples,
                    corners: Vec::new(),
                },
                brush: Brush::Ink,
                colour: e.style.stroke.clone(),
                width: 2.0,
                opacity: e.style.opacity,
                is_fill: false,
                writing: None,
                clock: Some((stretch.from / timing.seconds, stretch.to / timing.seconds)),
                pop: false,
                gesture: false,
            }
        })
        .collect()
}

/// The parts of one element that is not a timeline, in the order a hand would draw them.
fn element_parts(
    document: &Document,
    index: &Index,
    i: usize,
    mine: Option<&HandProfile>,
    theme: &Theme,
) -> Vec<Part> {
    let resolved = geometry::resolved_pin(index, &document.elements[i]);
    element_parts_of(&resolved, index, i, mine, theme)
}

/// The parts of one element, drawn as `source` in the plan. Expanded children use the chart's index.
fn element_parts_of(
    e: &Element,
    index: &Index,
    i: usize,
    mine: Option<&HandProfile>,
    theme: &Theme,
) -> Vec<Part> {
    let mut parts = Vec::new();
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
                    opacity: e.style.opacity * paper_opacity(brush, is_fill, theme.dark),
                    is_fill,
                    writing: None,
                    clock: None,
                    pop: false,
                    gesture: false,
                });
            }
        };
    // A picture is not drawn stroke by stroke. It is one empty part, which takes no time, so it
    // comes in when the strokes before it in the plan are done: the strokes after it draw over it,
    // and the picture itself is shown whole (crop, redactions and spotlight included) or not at all.
    if e.kind == "image" && e.image.is_some() {
        parts.push(Part {
            source: i,
            stroke: ink::InkStroke::default(),
            brush,
            colour: String::new(),
            width,
            opacity: e.style.opacity,
            is_fill: false,
            writing: None,
            clock: None,
            pop: false,
            gesture: false,
        });
        return parts;
    }
    let visible_outline = e.style.stroke != "transparent" && e.style.stroke_width > 0.0;
    if e.kind == "text" {
        parts.extend(text_lines(e, i, theme));
        return parts;
    }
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
                tilt: &e.tilt,
                time_ms: &e.time_ms,
                seed: &e.id,
                natural: !e.time_ms.is_empty(),
            });
            for stroke in split(world(e, drawn)) {
                add(stroke, brush, &e.style.stroke, width, false);
            }
        } else {
            for stroke in geometry::paths(index, e) {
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
        let path = geometry::paths(index, e)
            .into_iter()
            .next()
            .unwrap_or_default();
        if path.len() >= 2 {
            let mut back = path.clone();
            back.reverse();
            let kinds = geometry::heads(e);
            let heads = [
                geometry::element_head(e, kinds[0], &back),
                geometry::element_head(e, kinds[1], &path),
            ];
            let hollow = kinds.iter().any(|k| {
                matches!(
                    k,
                    crate::scene::Arrowhead::ZeroOrOne | crate::scene::Arrowhead::ZeroOrMany
                )
            });
            let body = if hollow {
                geometry::connector_shaft(&path, kinds, [heads[0].trim, heads[1].trim])
            } else {
                path.clone()
            };
            if body.len() >= 2 {
                add(
                    exact_stroke(&body, width, hand.speed),
                    brush,
                    &e.style.stroke,
                    width,
                    false,
                );
            }
            for head in heads {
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
                    tilt: &[],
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
            if e.style.fill_style == FillStyle::Solid {
                options.inset = -size * SOLID_INSET;
            }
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
                    tilt: &[],
                    time_ms: &[],
                    seed: &format!("{}-fill-{j}", e.id),
                    natural: false,
                });
                add(world(e, stroke), fill_brush, &e.style.fill, size, true);
            }
        }
    }
    // Labels are written after the box or shape they sit on, and the finished element replaces
    // the written lines at the end.
    if label_writing_kind(e) {
        parts.extend(text_lines(e, i, theme));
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
    let theme = Theme::on_paper(document.meta.paper.as_deref(), false);
    for part in plan(document, mine, None, &theme) {
        let source = &document.elements[part.source];
        if !keep(source) {
            continue;
        }
        if source.kind == "image" && source.image.is_some() {
            // A picture is shown whole once it comes in, so the replay covers all of it.
            let b = [source.x, source.y, source.x + source.w, source.y + source.h];
            result = Some(result.map_or(b, |old| geometry::union(old, b)));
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
        if part.clock.is_some() {
            // A timeline is drawn inside its box, so the replay covers all of it.
            let e = &document.elements[part.source];
            b = [e.x, e.y, e.x + e.w, e.y + e.h];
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

/// The opacity a brush's stroke or fill is painted with on the replay's paper, before the element's
/// own. The highlighter is see-through and brighter on dark paper; a marker fill keeps the
/// translucent felt of its passes. The pencil's is applied when the stroke is drawn (see [`plain`]).
fn paper_opacity(brush: Brush, is_fill: bool, dark: bool) -> f32 {
    match (brush, is_fill) {
        (Brush::Highlighter, _) => ink::look(brush).opacity_on(dark),
        (Brush::Marker, true) => ink::MARKER_FILL.opacity,
        _ => 1.0,
    }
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
                format!("crtalo-replay-{}-{index}", part.source),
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
    e.id = format!("crtalo-replay-{}-{index}", part.source);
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
    if part.brush == Brush::Highlighter {
        // The highlighter is a wash under the ink. Its opacity is already in `part.opacity`.
        e.stage = Some(Stage::Colour);
    } else if part.brush == Brush::Pencil {
        e.style.opacity *= ink::look(Brush::Pencil).opacity;
    }
    Some(e)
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
        format: "crtalo-replay-cursor".into(),
        text: String::new(),
    });
    e
}

/// The pencil in hand, turned to the pose's angle, with a soft shadow on the paper. Its point is
/// the origin, so it sits on the drawn point. The shadow spreads and fades as the pencil lifts, so a
/// pen-up moment reads as off the page.
fn cursor(pose: &Pose, ink: &str) -> Vec<Element> {
    let lift = pose.lift.clamp(0.0, 1.0);
    let ink = if ink.starts_with('#') { ink } else { "#282839" };
    let (c, s) = (pose.angle.cos(), pose.angle.sin());
    let turn = |p: Point, [dx, dy]: Point| {
        [
            pose.x + dx + p[0] * c - p[1] * s,
            pose.y + dy + p[0] * s + p[1] * c,
        ]
    };
    let shadow_offset = [6.0 + lift * 10.0, 5.0 + lift * 14.0];
    let shadow_opacity = (0.10 - lift * 0.04).max(0.04);
    let shadow: Vec<Point> = [[4.0, -5.0], [154.0, -5.0], [154.0, 7.0], [4.0, 7.0]]
        .iter()
        .map(|&p| turn(p, shadow_offset))
        .collect();
    let mut out = vec![solid(
        "crtalo-replay-shadow".into(),
        &shadow,
        "#000000",
        shadow_opacity,
    )];
    for (i, (points, fill)) in pencil_parts(ink).into_iter().enumerate() {
        let placed: Vec<Point> = points.iter().map(|&p| turn(p, [0.0, 0.0])).collect();
        out.push(solid(
            format!("crtalo-replay-tool-{i}"),
            &placed,
            &fill,
            1.0,
        ));
    }
    out
}

/// The pencil as polygons, its point at the origin and its body along +x: a wood cone, a graphite
/// point in the ink's colour, a navy barrel in three shades, a grey ferrule and a pink eraser.
fn pencil_parts(ink: &str) -> Vec<(Vec<Point>, String)> {
    let band = |top: f32, height: f32, fill: &str| {
        (
            vec![
                [20.0, top],
                [148.0, top],
                [148.0, top + height],
                [20.0, top + height],
            ],
            fill.to_owned(),
        )
    };
    vec![
        (
            vec![[0.0, 0.0], [20.0, -6.5], [20.0, 6.5]],
            "#edcc9e".into(),
        ),
        (vec![[0.0, 0.0], [7.0, -2.3], [7.0, 2.3]], ink.to_owned()),
        band(-6.5, 4.2, "#36415e"),
        band(-2.3, 4.6, "#3b4766"),
        band(2.3, 4.2, "#303a54"),
        (
            vec![[148.0, -6.5], [157.0, -6.5], [157.0, 6.5], [148.0, 6.5]],
            "#bfbfc7".into(),
        ),
        (
            vec![[157.0, -6.0], [170.0, -6.0], [170.0, 6.0], [157.0, 6.0]],
            "#db7378".into(),
        ),
    ]
}

/// Where a solid fill's passes run, as a share of their width beyond the outline. A pass that reaches
/// the outline lets its reveal cover the region right up to it, so the flat colour is complete when
/// the last pass ends. These passes are only the replay's timing and reveal; the picture is solid.
const SOLID_INSET: f32 = 0.4;

/// How far ahead of the pen a solid fill's colour is revealed, in replay seconds: one frame at 30
/// frames a second. Each pass is then complete in the frame before it ends.
const REVEAL_LEAD: f32 = 1.0 / 30.0;

/// How far a solid fill's passes reach beyond their centre line, in world units, on each side of
/// the width they are drawn with. It closes the paper streaks between passes and the strip the
/// passes leave at the outline, so the revealed colour covers the whole region by the last pass.
const REVEAL_GROWTH: f32 = 12.0;

/// A solid fill's region, and how its flat colour is revealed while its passes are drawn.
struct Solid {
    /// The region as simple polygons, exactly as the finished fill paints it.
    pieces: Vec<Vec<Point>>,
    /// Whether the passes cannot all be clipped within the budget: the region then fades in whole.
    whole: bool,
}

/// How a replay is paced: either a drawing speed multiplier, or a total length in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplayPace {
    /// Drawing speed relative to natural hand pace: 1 natural, 2 twice as fast, 0.5 half speed.
    Speed(f32),
    /// A wanted total replay length in seconds.
    Duration(f32),
}

impl ReplayPace {
    /// The clamped speed multiplier, when this pace is speed-driven.
    pub fn speed(self) -> Option<f32> {
        match self {
            ReplayPace::Speed(speed) => {
                Some(speed.clamp(crate::scenes::MIN_SPEED, crate::scenes::MAX_SPEED))
            }
            ReplayPace::Duration(_) => None,
        }
    }

    /// The wanted total length, when this pace is duration-driven.
    pub fn duration(self) -> Option<f32> {
        match self {
            ReplayPace::Duration(seconds) if seconds.is_finite() && seconds > 0.0 => Some(seconds),
            _ => None,
        }
    }
}

/// The natural-pace replay of a plan built for a total length, or natural when it has none.
fn pace_of(target: Option<f32>) -> ReplayPace {
    target.map_or(ReplayPace::Speed(1.0), ReplayPace::Duration)
}

/// Cached, deterministic drawing instructions. Generating marker passes is expensive; do it once
/// when replay starts, not once for every video or interactive frame.
pub struct ReplayPlan {
    parts: Vec<Part>,
    line: ink::Timeline,
    colours: Vec<String>,
    by_source: Vec<Vec<usize>>,
    complete: Vec<Option<Element>>,
    /// Per element: the reveal of its solid fill, if it has one.
    solid: Vec<Option<Solid>>,
    /// Per part: the flat colour its pass covers, in document coordinates (solid fills only).
    covered: Vec<Vec<Vec<Point>>>,
}

impl ReplayPlan {
    #[cfg(test)]
    pub fn new(document: &Document, target: Option<f32>, mine: Option<&HandProfile>) -> Self {
        Self::only_themed(document, target, mine, None, false)
    }

    #[cfg(test)]
    pub fn only(
        document: &Document,
        target: Option<f32>,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
    ) -> Self {
        Self::only_themed(document, target, mine, only, false)
    }

    /// A plan for a window in the light or dark look. The look decides the colour of a label while
    /// it is being written; the finished frame always takes the element's own style.
    #[allow(dead_code)] // The paced constructor is used directly; this keeps the length-based call.
    pub fn only_themed(
        document: &Document,
        target: Option<f32>,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
        dark: bool,
    ) -> Self {
        Self::build(document, pace_of(target), mine, only, dark, None)
    }

    /// A plan played at `pace`: a drawing speed multiplier, or a total length in seconds.
    pub fn only_themed_pace(
        document: &Document,
        pace: ReplayPace,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
        dark: bool,
    ) -> Self {
        Self::build(document, pace, mine, only, dark, None)
    }

    /// A plan for the light look played at `pace`, with no window-only selection.
    pub fn paced(
        document: &Document,
        pace: ReplayPace,
        mine: Option<&HandProfile>,
        dark: bool,
    ) -> Self {
        Self::build(document, pace, mine, None, dark, None)
    }

    /// A plan whose parts are stable-sorted by `key` of their source element before the ink
    /// timeline is built, so each key's parts are drawn together, in their own order. An element
    /// whose key is None is drawn last. Its ink is the same as an unordered plan's.
    #[allow(dead_code)] // Used by scene replays, which arrive in the next change.
    pub fn ordered_themed(
        document: &Document,
        target: Option<f32>,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
        dark: bool,
        key: &[Option<u32>],
    ) -> Self {
        Self::build(document, pace_of(target), mine, only, dark, Some(key))
    }

    fn build(
        document: &Document,
        pace: ReplayPace,
        mine: Option<&HandProfile>,
        only: Option<&std::collections::HashSet<String>>,
        dark: bool,
        key: Option<&[Option<u32>]>,
    ) -> Self {
        let theme = Theme::on_paper(document.meta.paper.as_deref(), dark);
        let mut parts = plan(document, mine, only, &theme);
        if let Some(key) = key {
            parts.sort_by_key(|part| match key.get(part.source).copied().flatten() {
                Some(k) => (0u8, k),
                None => (1u8, 0),
            });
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
                    gesture: part.gesture,
                }
            })
            .collect();
        let line = if let Some(speed) = pace.speed() {
            // Build the hand's own timeline, then play every moment of it faster or slower. This
            // keeps pauses and strokes in proportion, unlike a total-length target, which
            // compresses the pauses first.
            timeline(&timed, None, &document.meta.title).scaled(speed)
        } else {
            let target = pace.duration().unwrap_or(8.0).max(0.05);
            timeline(&timed, Some(target), &document.meta.title)
        };
        let mut by_source = vec![Vec::new(); document.elements.len()];
        for (i, part) in parts.iter().enumerate() {
            by_source[part.source].push(i);
        }
        let complete = parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                if part.writing.is_some() || part.clock.is_some() || part.pop {
                    return None;
                }
                plain(part, &part.stroke, i).map(|e| tag_source(e, &document.elements[part.source]))
            })
            .collect();
        let (solid, covered) = solid_reveals(document, &parts, &by_source);
        Self {
            parts,
            line,
            colours,
            by_source,
            complete,
            solid,
            covered,
        }
    }

    /// Seconds the whole ink takes at natural pace, and zero when there is none.
    #[allow(dead_code)] // Used by scene replays, which arrive in the next change.
    pub fn ink_duration(&self) -> f32 {
        self.line.duration
    }

    /// Each part's source element and the seconds it starts and ends on the ink timeline, in part
    /// order. A part with no timing is left out.
    #[allow(dead_code)] // Used by scene replays, which arrive in the next change.
    pub fn part_spans(&self) -> Vec<(usize, f32, f32)> {
        (0..self.parts.len())
            .filter_map(|i| {
                self.line
                    .stroke(i)
                    .map(|(start, end)| (self.parts[i].source, start, end))
            })
            .collect()
    }

    pub fn schedule(&self) -> Option<(f32, Vec<ink::timeline::StageRange>)> {
        (!self.line.is_empty()).then(|| (self.line.duration, self.line.stages.clone()))
    }

    /// The time a timeline shows at a pose: the clock's time while one of its stretches runs, or the
    /// end of the last stretch drawn so far. None before its clock has started.
    fn clock_until(&self, own: &[usize], pose: &Pose) -> Option<f32> {
        if let Some(Current { stroke, time, .. }) = pose.current
            && own.contains(&stroke)
            && let Some((from, to)) = self.parts[stroke].clock
        {
            let duration = self.parts[stroke].stroke.duration.max(1e-6);
            let f = (time / duration).clamp(0.0, 1.0);
            return Some(from + f * (to - from));
        }
        own.iter()
            .rev()
            .find(|&&i| i < pose.finished && self.parts[i].clock.is_some())
            .and_then(|&i| self.parts[i].clock.map(|(_, to)| to))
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
            if element.hidden {
                continue;
            }
            if own.is_empty() {
                if element.kind == "timeline" || element.kind == "chart" {
                    out.elements.push(element.clone());
                }
                continue;
            }
            if own.iter().all(|&i| i < pose.finished) {
                out.elements.push(element.clone());
                continue;
            }
            // A solid fill is drawn as flat colour under the area its passes have covered, beneath
            // its outline, as the finished drawing draws it. Its passes are never drawn as marker.
            let mut under = Vec::new();
            let mut over = Vec::new();
            let solid = self.solid[ei].as_ref();
            if let Some(solid) = solid.filter(|s| s.whole) {
                // Passes that cannot be clipped: the whole region fades in as its passes go.
                let fills = own
                    .iter()
                    .filter(|&&i| self.parts[i].is_fill)
                    .count()
                    .max(1);
                let done = own
                    .iter()
                    .filter(|&&i| self.parts[i].is_fill && i < pose.finished)
                    .count();
                let opacity = element.style.opacity * done as f32 / fills as f32;
                for (k, piece) in solid.pieces.iter().enumerate() {
                    let id = format!("crtalo-replay-{ei}-whole-{k}");
                    under.push(revealed(id, piece, element, opacity));
                }
            }
            if let Some(until) = self.clock_until(own, &pose) {
                // A chart's clock runs in its shares of the replay (0 to 1). It is absent until it has begun.
                if element.kind == "chart" {
                    if until > 0.0 {
                        over.push(tag_source(with_reveal(element, until), element));
                    }
                } else {
                    over.push(tag_source(with_until(element, until), element));
                }
            }
            for &i in own {
                let part = &self.parts[i];
                match solid {
                    // A clock stretch is never drawn: the timeline is drawn at its time, below.
                    _ if part.clock.is_some() => {}
                    // A popped element is whole from the moment its pop starts.
                    _ if part.pop => {
                        if i < pose.finished
                            || matches!(pose.current, Some(Current { stroke, .. }) if stroke == i)
                        {
                            over.push(tag_source(element.clone(), element));
                        }
                    }
                    _ if part.writing.is_some() => {
                        if let Some(writing) = &part.writing {
                            let count = writing.line.chars().count();
                            let shown = if i < pose.finished {
                                count
                            } else {
                                match pose.current {
                                    Some(Current { stroke, time, .. }) if stroke == i => {
                                        ((time / writing.step + 1e-3).floor() as usize).min(count)
                                    }
                                    _ => 0,
                                }
                            };
                            if shown > 0 {
                                let id = format!("crtalo-replay-{ei}-text-{i}");
                                over.push(written(id, element, writing, shown));
                            }
                        }
                    }
                    // A solid fill's passes are never drawn: their colour is the reveal above.
                    Some(solid) if part.is_fill => {
                        if solid.whole {
                            continue;
                        }
                        let pieces = if i < pose.finished {
                            self.covered[i].clone()
                        } else {
                            // The reveal runs one frame ahead of the pen, so the colour is complete
                            // by the last frame before the fill finishes.
                            let ahead = self
                                .line
                                .at((seconds + REVEAL_LEAD).min(self.line.duration));
                            let drawn = match ahead.current {
                                _ if ahead.finished > i => Some(part.stroke.clone()),
                                Some(Current { stroke, time, .. }) if stroke == i => {
                                    Some(part.stroke.slice(time))
                                }
                                _ => None,
                            };
                            drawn
                                .and_then(|drawn| reveal_pieces(&solid.pieces, &drawn))
                                .unwrap_or_default()
                        };
                        for (k, piece) in pieces.iter().enumerate() {
                            let id = format!("crtalo-replay-{ei}-fill-{i}-{k}");
                            under.push(revealed(id, piece, element, element.style.opacity));
                        }
                    }
                    _ if i < pose.finished => {
                        if let Some(e) = &self.complete[i] {
                            over.push(e.clone());
                        }
                    }
                    _ => {
                        if let Some(Current { stroke, time, .. }) = pose.current
                            && stroke == i
                            && let Some(e) = plain(part, &part.stroke.slice(time), i)
                        {
                            over.push(tag_source(e, element));
                        }
                    }
                }
            }
            out.elements.extend(under);
            out.elements.extend(over);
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

/// The timeline as it stands at a time of its replay.
fn with_until(element: &Element, until: f32) -> Element {
    let mut e = element.clone();
    if let Some(timeline) = e.timeline.as_mut() {
        timeline.until = Some(until);
    }
    e
}

/// The chart as it stands at a share (0 to 1) of its replay.
fn with_reveal(element: &Element, reveal: f32) -> Element {
    let mut e = element.clone();
    if let Some(chart) = e.chart.as_mut() {
        chart.reveal = Some(reveal);
    }
    e
}

/// A synthetic replay stroke keeps its original ID for `--only` filtering.
fn tag_source(mut part: Element, source: &Element) -> Element {
    part.source = Some(SourceData {
        format: "crtalo-replay".into(),
        text: source.id.clone(),
    });
    part
}

/// The first `shown` characters of one line of a label, in the label's own style and place. It is
/// a text-only element, so a sticky or a shape's label can be written without drawing its card or
/// box again.
fn written(id: String, source: &Element, writing: &Writing, shown: usize) -> Element {
    let mut e = writing.template.clone();
    e.id = id;
    e.label = Some(writing.line.chars().take(shown).collect());
    tag_source(e, source)
}

/// A piece of a solid fill's flat colour, belonging to `source`.
fn revealed(id: String, piece: &[Point], source: &Element, opacity: f32) -> Element {
    tag_source(solid(id, piece, &source.style.fill, opacity), source)
}

/// A region in document coordinates, as the loops a closed element's solid fill covers.
fn world_region(e: &Element) -> Vec<Vec<Point>> {
    regions(e)
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|&p| {
                    geometry::rotate([e.x + p[0], e.y + p[1]], geometry::centre(e), e.rotation)
                })
                .collect()
        })
        .collect()
}

/// The flat colour a pass has covered: the region's simple `pieces` where the pass's painted
/// outline, widened by `REVEAL_GROWTH`, reaches. `None` when a piece is too intricate to clip.
fn reveal_pieces(pieces: &[Vec<Point>], stroke: &ink::InkStroke) -> Option<Vec<Vec<Point>>> {
    let mut wide = stroke.clone();
    for sample in wide.samples.iter_mut().filter(|s| s.width > 0.0) {
        sample.width += REVEAL_GROWTH;
    }
    let mut out = Vec::new();
    for outline in wide.outlines() {
        for piece in pieces {
            out.extend(
                crate::render::fill::clipped(std::slice::from_ref(piece), &outline, 0.8).ok()?,
            );
        }
    }
    Some(out)
}

/// How each solid fill is revealed. An element whose passes cannot all be clipped within budget
/// is marked `whole`: its region is then faded in, so it still ends as the finished colour.
fn solid_reveals(
    document: &Document,
    parts: &[Part],
    by_source: &[Vec<usize>],
) -> (Vec<Option<Solid>>, Vec<Vec<Vec<Point>>>) {
    let mut solid: Vec<Option<Solid>> = document.elements.iter().map(|_| None).collect();
    let mut covered = vec![Vec::new(); parts.len()];
    for (ei, e) in document.elements.iter().enumerate() {
        // A chart's fills are its expanded children's (a bar's hatch, a slice's wash). The chart has no region of
        // its own, so its children are drawn as the passes they are, and never as one solid fill of the chart.
        if e.kind == "chart" {
            continue;
        }
        let fills: Vec<usize> = by_source[ei]
            .iter()
            .copied()
            .filter(|&i| parts[i].is_fill)
            .collect();
        if fills.is_empty() || e.style.fill_style != FillStyle::Solid {
            continue;
        }
        let pieces = crate::ink::fill::solid_loops(&world_region(e));
        let revealed: Option<Vec<Vec<Vec<Point>>>> = fills
            .iter()
            .map(|&i| reveal_pieces(&pieces, &parts[i].stroke))
            .collect();
        solid[ei] = Some(match revealed {
            Some(revealed) => {
                for (&i, piece) in fills.iter().zip(revealed) {
                    covered[i] = piece;
                }
                Solid {
                    pieces,
                    whole: false,
                }
            }
            None => Solid {
                pieces,
                whole: true,
            },
        });
    }
    (solid, covered)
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
        // The wood cone is the pencil's first part, and its first point is the point.
        let nib = frame
            .elements
            .iter()
            .find(|e| e.id == "crtalo-replay-tool-0")?;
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
    pub(super) fn assert_nib_on_every_frame(doc: &Document) {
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
    fn a_solid_fill_too_intricate_to_reveal_fades_in_whole_and_ends_as_its_region() {
        // Teeth spanning the full height: the clipping budget cannot hold the reveal of this fill.
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.id = "comb".into();
        let mut points: Vec<Point> = (0..=1_600)
            .map(|i| [i as f32 * 0.5, (i % 2) as f32 * 100.0])
            .collect();
        points.push([800.0, 200.0]);
        points.push([0.0, 200.0]);
        e.points = points;
        e.closed = true;
        e.hand = Some(Hand::Sketch);
        e.style.stroke = "transparent".into();
        e.style.fill = "#e9772c".into();
        e.style.fill_style = FillStyle::Solid;
        doc.elements.push(e);
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        assert!(plan.solid[0].as_ref().is_some_and(|s| s.whole));
        let (start, end) = plan.by_source[0]
            .iter()
            .map(|&i| plan.line.stroke(i).unwrap())
            .fold((f32::MAX, 0.0_f32), |(lo, hi), (a, b)| {
                (lo.min(a), hi.max(b))
            });
        let opacity_at = |t: f32| -> Vec<f32> {
            plan.moment(&doc, t, false)
                .elements
                .iter()
                .filter(|e| e.id.starts_with("crtalo-replay-0-whole-"))
                .map(|e| e.style.opacity)
                .collect()
        };
        let early = opacity_at(start + (end - start) * 0.25);
        let late = opacity_at(start + (end - start) * 0.75);
        assert!(!early.is_empty() && !late.is_empty());
        assert!(early[0] < late[0] && late[0] < 1.0, "{early:?} {late:?}");
        // Once written it is the region itself.
        let finished = plan.moment(&doc, end + 1e-3, false);
        assert!(finished.elements.iter().any(|e| e.id == "comb"));
        assert!(
            !finished
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-0-"))
        );
    }

    #[test]
    fn a_text_label_is_written_inside_its_box_and_never_outlined() {
        // The still draws a text element as its label alone, so a replay writes the label within
        // its box and never outlines the box.
        let mut doc = Document::default();
        let mut label = Element::new("text", 0.0, 0.0);
        label.id = "label".into();
        (label.x, label.y, label.w, label.h) = (100.0, 100.0, 160.0, 36.0);
        label.label = Some("Z z z".into());
        label.style.stroke = "#5541bf".into();
        label.style.stroke_width = 2.0;
        doc.elements.push(label);
        let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
        assert!(!parts.is_empty());
        for part in &parts {
            assert!(part.writing.is_some(), "a label part is writing, not a box");
            for s in &part.stroke.samples {
                assert!(
                    (100.0..=260.0).contains(&s.x) && (100.0..=136.0).contains(&s.y),
                    "pen at {},{} outside the label box",
                    s.x,
                    s.y
                );
            }
        }
    }

    #[test]
    fn a_clean_label_is_written_one_character_at_a_time_and_ends_as_the_label() {
        let mut doc = Document::default();
        let mut label = Element::new("text", 0.0, 0.0);
        label.id = "label".into();
        (label.x, label.y, label.w, label.h) = (100.0, 100.0, 160.0, 36.0);
        label.label = Some("Step one".into());
        label.style.stroke = "#5541bf".into();
        doc.elements.push(label.clone());
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        let (start, end) = plan.line.stroke(0).unwrap();
        let mut written = Vec::new();
        let mut t = start;
        while t < end {
            let frame = plan.moment(&doc, t, false);
            let shown: Vec<String> = frame
                .elements
                .iter()
                .filter(|e| e.id.starts_with("crtalo-replay-0-text-"))
                .filter_map(|e| e.label.clone())
                .collect();
            assert!(shown.len() <= 1, "{shown:?}");
            written.push(shown.first().cloned().unwrap_or_default());
            t += 1.0 / 30.0;
        }
        // Each frame shows the same characters as before, or one more, in order.
        assert!(written.windows(2).all(|w| w[1].len() >= w[0].len()));
        assert!(written.iter().any(|w| !w.is_empty() && w != "Step one"));
        assert!(written.iter().all(|w| "Step one".starts_with(w.as_str())));
        // Once the label is written it is the label itself, with its own box.
        let finished = plan.moment(&doc, end + 1e-3, false);
        assert!(
            finished
                .elements
                .iter()
                .any(|e| e.id == "label" && e.label == label.label),
            "{:?}",
            finished
                .elements
                .iter()
                .map(|e| (e.id.clone(), e.label.clone()))
                .collect::<Vec<_>>()
        );
        assert!(
            !finished
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-0-text-"))
        );
    }

    /// The replay seconds covering every written line of one source element.
    fn writing_span(plan: &ReplayPlan, source: usize) -> Option<(f32, f32)> {
        plan.parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.source == source && part.writing.is_some())
            .map(|(i, _)| plan.line.stroke(i).unwrap())
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// What the replay shows as written label text for one source element, in painting order.
    fn written_labels(frame: &Document, source: usize) -> Vec<String> {
        frame
            .elements
            .iter()
            .filter(|e| e.id.starts_with(&format!("crtalo-replay-{source}-text-")))
            .filter_map(|e| e.label.clone())
            .collect()
    }

    #[test]
    fn a_wrapped_multiline_label_is_written_line_by_line_and_ends_as_the_label() {
        let mut doc = Document::default();
        let mut label = Element::new("text", 0.0, 0.0);
        label.id = "paragraph".into();
        (label.x, label.y, label.w, label.h) = (100.0, 100.0, 190.0, 120.0);
        label.label = Some("The quick brown fox jumps over the lazy dog".into());
        label.style.stroke = "#3a241a".into();
        doc.elements.push(label.clone());
        let placed = crate::render::text::place(&label).expect("the label wraps");
        assert!(placed.lines.len() > 1, "{:?}", placed.lines);
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        let lines: Vec<(f32, f32)> = plan
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.source == 0 && part.writing.is_some())
            .map(|(i, _)| plan.line.stroke(i).unwrap())
            .collect();
        assert_eq!(
            lines.len(),
            placed.lines.iter().filter(|line| !line.is_empty()).count()
        );
        // While the second line is being written the first is complete and the second is a
        // prefix, so the label reads as one piece of writing rather than a pop-in.
        let (start, end) = lines[1];
        let frame = plan.moment(&doc, (start + end) / 2.0, false);
        let shown = written_labels(&frame, 0);
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert_eq!(shown[0], placed.lines[0]);
        assert!(shown[1].chars().count() < placed.lines[1].chars().count());
        assert!(placed.lines[1].starts_with(&shown[1]));
        assert!(
            !frame.elements.iter().any(|e| e.id == "paragraph"),
            "the finished label must wait for its last line"
        );
        assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
    }

    #[test]
    fn a_sticky_note_and_a_pin_are_written_after_their_boxes_and_finish_as_the_document() {
        let mut doc = Document::default();
        let mut note = Element::new("sticky", 0.0, 0.0);
        note.id = "note".into();
        (note.x, note.y, note.w, note.h) = (100.0, 100.0, 180.0, 140.0);
        note.label = Some("Ship it".into());
        note.style.fill = "#ffe99a".into();
        let mut pin = crate::app::annotate::make_pin([420.0, 180.0], 12, "#e03131");
        pin.id = "pin2".into();
        doc.elements = vec![note.clone(), pin.clone()];
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        for (source, expected) in [(0, "Ship it"), (1, "12")] {
            let (start, end) = writing_span(&plan, source).expect("the label is written");
            assert!(end > start);
            let frame = plan.moment(&doc, start + (end - start) * 0.5, false);
            let shown = written_labels(&frame, source);
            assert_eq!(shown.len(), 1, "source {source}: {shown:?}");
            assert!(expected.starts_with(&shown[0]), "{shown:?}");
            assert!(!shown[0].is_empty());
            assert!(
                !frame
                    .elements
                    .iter()
                    .any(|e| e.id == doc.elements[source].id),
                "source {source} is still being written"
            );
        }
        assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
    }

    #[test]
    fn code_markdown_and_table_cards_keep_their_text_for_the_finished_card() {
        let mut doc = Document::default();
        let mut code = Element::new("code", 0.0, 0.0);
        code.id = "code".into();
        code.code.as_mut().unwrap().text = "fn main() {}\n    println!();".into();
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "table".into();
        table.table.as_mut().unwrap().rows = vec![
            vec!["Name".into(), "Value".into()],
            vec!["a".into(), "1".into()],
        ];
        let mut markdown = Element::new("markdown", 0.0, 0.0);
        markdown.id = "notes".into();
        markdown.markdown.as_mut().unwrap().text = "# Notes\n\nA paragraph.".into();
        doc.elements = vec![code, table, markdown];
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        assert!(
            plan.parts.iter().all(|part| part.writing.is_none()),
            "card bodies are not typed yet"
        );
        let (duration, _) = plan.schedule().unwrap();
        assert_eq!(plan.moment(&doc, duration, false), doc);
    }

    #[test]
    fn a_rotated_label_is_written_along_its_turned_line() {
        let mut doc = Document::default();
        let mut label = Element::new("text", 0.0, 0.0);
        label.id = "turned".into();
        (label.x, label.y, label.w, label.h) = (180.0, 120.0, 220.0, 44.0);
        label.rotation = 32.0;
        label.label = Some("Turned label".into());
        label.style.stroke = "#123456".into();
        doc.elements.push(label.clone());
        let plan = ReplayPlan::new(&doc, Some(3.0), None);
        let (start, end) = writing_span(&plan, 0).unwrap();
        let frame = plan.moment(&doc, (start + end) / 2.0, false);
        let overlay = frame
            .elements
            .iter()
            .find(|e| e.id.starts_with("crtalo-replay-0-text-"))
            .expect("a written overlay");
        assert!((overlay.rotation - label.rotation).abs() < 1e-4);
        let placed = crate::render::text::place(&label).unwrap();
        let used = crate::render::text::advance(&placed.lines[0], placed.look);
        let left = placed.at[0]
            + match placed.align {
                Align::Left => 0.0,
                Align::Center => (placed.width - used) / 2.0,
                Align::Right => placed.width - used,
            };
        let top = placed.at[1];
        let height = placed.look.size * crate::render::text::LINE * 1.02;
        let expected = geometry::rotate(
            [
                label.x + left + (used + 1.0) / 2.0,
                label.y + top + height / 2.0,
            ],
            geometry::centre(&label),
            label.rotation,
        );
        let centre = [overlay.x + overlay.w / 2.0, overlay.y + overlay.h / 2.0];
        assert!(
            (centre[0] - expected[0]).abs() < 1.5 && (centre[1] - expected[1]).abs() < 1.5,
            "{centre:?} is not {expected:?}"
        );
        // The pen follows the same turned line: every sample is on it.
        let part = plan
            .parts
            .iter()
            .find(|part| part.source == 0 && part.writing.is_some())
            .unwrap();
        let (from, to) = (
            part.stroke.samples.first().unwrap(),
            part.stroke.samples.last().unwrap(),
        );
        for sample in &part.stroke.samples {
            let along =
                (sample.x - from.x) * (to.x - from.x) + (sample.y - from.y) * (to.y - from.y);
            let cross =
                (sample.x - from.x) * (to.y - from.y) - (sample.y - from.y) * (to.x - from.x);
            let length = (to.x - from.x).hypot(to.y - from.y).max(1e-6);
            assert!(along >= -1e-3 && along <= length * length + 1e-3);
            assert!(cross.abs() / length < 0.05, "pen is off the turned line");
        }
        assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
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
                .filter(|e| e.id.starts_with("crtalo-replay-"))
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
        let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
        assert_eq!(parts.len(), 2);
        for (sample, point) in parts[1].stroke.samples.iter().zip(&expected.strokes[0]) {
            assert!((sample.x - point[0]).abs() < 0.001 && (sample.y - point[1]).abs() < 0.001);
        }
    }

    #[test]
    fn replay_keeps_optional_cardinality_circle_hollow() {
        use crate::scene::Arrowhead;
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        (arrow.x, arrow.y, arrow.w, arrow.h) = (10.0, 10.0, 100.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.style.arrow_end = Some(Arrowhead::ZeroOrOne);
        let path = [[10.0, 10.0], [110.0, 10.0]];
        let h = geometry::element_head(&arrow, Arrowhead::ZeroOrOne, &path);
        let mut doc = Document::default();
        doc.elements.push(arrow);
        let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
        let last = parts[0].stroke.samples.last().unwrap();
        assert!((last.x - (110.0 - h.trim)).abs() < 0.01);
        assert!(
            parts.len() >= 4,
            "shaft, inner stem, bar and ring replay separately"
        );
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
                    .find(|e| e.id == format!("crtalo-replay-0-{i}"))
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
                    "crtalo-replay-tool-2"
                } else {
                    "crtalo-replay-tool-1"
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
        let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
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
        let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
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
            tilt: &[],
            time_ms: &[],
            seed: &e.id,
            natural: false,
        });
        doc.elements.push(e.clone());
        let actual = &plan(&doc, None, None, &Theme::on_paper(None, false))[0].stroke;
        assert_eq!(actual.samples.len(), expected.samples.len());
        for (a, b) in actual.samples.iter().zip(&expected.samples) {
            assert!((a.x - b.x - e.x).abs() < 0.02 && (a.y - b.y - e.y).abs() < 0.02);
        }
    }
    /// Pixel centres of a `w`x`h` grid with its corner at `origin` (one unit a pixel) that lie
    /// inside any of `polygons`, each painted nonzero.
    fn raster(polygons: &[Vec<Point>], origin: Point, w: usize, h: usize) -> Vec<bool> {
        let mut bits = vec![false; w * h];
        for polygon in polygons {
            for row in 0..h {
                let y = origin[1] + row as f32 + 0.5;
                let mut crossings: Vec<(f32, i32)> = Vec::new();
                for k in 0..polygon.len() {
                    let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
                    if (a[1] <= y) != (b[1] <= y) {
                        let x = a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                        crossings.push((x, if b[1] > a[1] { 1 } else { -1 }));
                    }
                }
                crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
                let mut winding = 0;
                for pair in crossings.windows(2) {
                    winding += pair[0].1;
                    if winding == 0 {
                        continue;
                    }
                    for col in 0..w {
                        let x = origin[0] + col as f32 + 0.5;
                        if x >= pair[0].0 && x < pair[1].0 {
                            bits[row * w + col] = true;
                        }
                    }
                }
            }
        }
        bits
    }

    /// What one frame paints as solid colour, in document coordinates: the flat pieces a replay
    /// draws, or a finished solid fill's region.
    fn painted(frame: &Document) -> Vec<Vec<Point>> {
        frame
            .elements
            .iter()
            .filter(|e| e.closed && e.style.fill != "transparent")
            .flat_map(|e| {
                if e.id.starts_with("crtalo-replay-") {
                    vec![e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect()]
                } else {
                    crate::ink::fill::solid_loops(&world_region(e))
                }
            })
            .collect()
    }

    #[test]
    fn a_solid_fill_is_revealed_as_its_passes_cover_it_and_finishes_without_a_jump() {
        // A closed blob of solid colour with no outline, so only its fill is measured.
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.id = "blob".into();
        e.points = (0..24)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 24.0;
                [90.0 + 80.0 * a.cos(), 60.0 + 50.0 * a.sin()]
            })
            .collect();
        e.closed = true;
        e.hand = Some(Hand::Sketch);
        e.style.stroke = "transparent".into();
        e.style.fill = "#e9772c".into();
        e.style.fill_style = FillStyle::Solid;
        doc.elements.push(e);
        let plan = ReplayPlan::new(&doc, Some(3.0), None);
        let (start, end) = plan.by_source[0]
            .iter()
            .map(|&i| plan.line.stroke(i).unwrap())
            .fold((f32::MAX, 0.0_f32), |(lo, hi), (a, b)| {
                (lo.min(a), hi.max(b))
            });
        let origin = [60.0, 40.0];
        let (w, h) = (200, 150);
        let finished = raster(
            &painted(&plan.moment(&doc, end + 1e-3, false)),
            origin,
            w,
            h,
        );
        let before = raster(
            &painted(&plan.moment(&doc, end - 1.0 / 60.0, false)),
            origin,
            w,
            h,
        );
        let area = |bits: &[bool]| bits.iter().filter(|&&b| b).count();
        let whole = area(&finished);
        assert!(whole > 5_000, "{whole} pixels in the finished fill");
        let missing = before
            .iter()
            .zip(&finished)
            .filter(|(b, f)| **f && !**b)
            .count();
        let stray = before
            .iter()
            .zip(&finished)
            .filter(|(b, f)| **b && !**f)
            .count();
        let share_before = area(&before) as f32 / whole as f32;
        // The colour never leaves the region (a seam where two pieces overlap may show a pixel
        // beyond it), and mid-replay it is partly there, growing with the passes.
        assert!(
            stray * 1000 <= whole,
            "{stray} pixels of colour outside the region"
        );
        let middle = raster(
            &painted(&plan.moment(&doc, (start + end) / 2.0, false)),
            origin,
            w,
            h,
        );
        let share_middle = area(&middle) as f32 / whole as f32;
        assert!((0.2..0.8).contains(&share_middle), "{share_middle}");
        assert!(
            share_before > share_middle,
            "{share_before} <= {share_middle}"
        );
        // The last frame before completion differs from the first finished one by a sliver.
        let differ = missing as f32 / whole as f32;
        assert!(
            differ < 0.005,
            "{missing} of {whole} pixels ({differ:.4}) change at completion"
        );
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
            .filter(|e| e.id.starts_with("crtalo-replay-tool"))
            .count();
        assert!(tool >= 3, "{tool} tool parts");
        assert!(
            mid.elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-shadow"))
        );
        assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
    }

    #[test]
    fn three_pins_replay_in_document_order_and_end_as_the_document() {
        let mut doc = Document::default();
        for (i, at) in [[100.0, 100.0], [200.0, 100.0], [300.0, 100.0]]
            .into_iter()
            .enumerate()
        {
            let mut pin = crate::app::annotate::make_pin(at, i as u32 + 1, "#e03131");
            pin.id = format!("pin{}", i + 1);
            doc.elements.push(pin);
        }
        let plan = ReplayPlan::new(&doc, Some(1.0), None);
        let sources: Vec<usize> = plan.parts.iter().map(|part| part.source).collect();
        assert!(!sources.is_empty());
        assert!(sources.windows(2).all(|w| w[0] <= w[1]), "{sources:?}");
        assert!(
            (0..3).all(|i| sources.contains(&i)),
            "every pin is drawn: {sources:?}"
        );
        assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
    }
}

#[cfg(test)]
mod timeline_replay_tests {
    use super::*;
    use crate::scene::TimelineData;

    #[test]
    fn a_linked_chart_replays_its_table_not_an_error_card() {
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "t3".into();
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Q".into(), "A".into()],
                vec!["q1".into(), "5".into()],
                vec!["q2".into(), "7".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        let mut chart = Element::new("chart", 0.0, 0.0);
        (chart.w, chart.h) = (640.0, 420.0);
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata_from t3\n".into(),
            reveal: None,
        });
        let theme = Theme::on_paper(None, false);
        let linked_doc = Document {
            elements: vec![table, chart.clone()],
            ..Document::default()
        };
        let unlinked_doc = Document {
            elements: vec![chart],
            ..Document::default()
        };
        let chart_parts = |doc: &Document, source: usize| {
            plan(doc, None, None, &theme)
                .iter()
                .filter(|p| p.source == source)
                .count()
        };
        let linked = chart_parts(&linked_doc, 1);
        let error_card = chart_parts(&unlinked_doc, 0);
        assert!(
            linked > error_card,
            "the linked chart draws its bars and axes ({linked} parts), not an error card ({error_card} parts)"
        );
    }

    #[test]
    fn a_chart_replays_its_expanded_parts_not_just_its_box() {
        // Pen replay draws each expanded element as its own part; grow draws the chart's stretches instead.
        let mut chart = Element::new("chart", 0.0, 0.0);
        (chart.w, chart.h) = (640.0, 420.0);
        chart.chart = Some(crate::scene::ChartData {
            text: crate::chart::EXAMPLE.replacen("chart bar\n", "chart bar\nreplay pen\n", 1),
            reveal: None,
        });
        let mut boxed = Element::new("rect", 0.0, 0.0);
        (boxed.w, boxed.h) = (640.0, 420.0);
        let theme = Theme::on_paper(None, false);
        let whole_doc = Document {
            elements: vec![chart],
            ..Document::default()
        };
        let outline_doc = Document {
            elements: vec![boxed],
            ..Document::default()
        };
        let whole = plan(&whole_doc, None, None, &theme);
        let outline = plan(&outline_doc, None, None, &theme);
        assert!(
            whole.len() > outline.len(),
            "{} vs {}",
            whole.len(),
            outline.len()
        );
        assert!(whole.iter().all(|p| p.source == 0));
    }

    fn timeline_document(text: &str) -> Document {
        let mut e = Element::new("timeline", 380.0, 260.0);
        e.id = "life".into();
        e.timeline = Some(TimelineData {
            text: text.into(),
            until: None,
        });
        Document {
            embed_assets: false,
            embedded_assets: Default::default(),
            requires: Default::default(),
            version: crate::scene::VERSION,
            meta: crate::scene::Meta {
                title: "clock".into(),
                grid_size: 16.0,
                paper: None,
                palette: Vec::new(),
                slides: None,
            },
            viewport: crate::scene::Viewport::default(),
            elements: vec![e],
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
        }
    }

    fn timeline_of(frame: &Document) -> Option<Option<f32>> {
        frame
            .elements
            .iter()
            .find(|e| e.kind == "timeline")
            .map(|e| e.timeline.as_ref().and_then(|t| t.until))
    }

    #[test]
    fn a_timeline_is_absent_before_its_clock_starts_and_whole_at_the_end() {
        let doc = timeline_document(crate::timeline::EXAMPLE);
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a clock");
        assert!(moment(&doc, 0.0, None, false).elements.is_empty());
        assert_eq!(plan.moment(&doc, duration, false), doc);
        assert_eq!(plan.moment(&doc, duration + 5.0, false), doc);
    }

    #[test]
    fn at_the_middle_of_the_clock_the_timeline_stands_at_the_middle_of_its_times() {
        let doc = timeline_document(crate::timeline::EXAMPLE);
        let plan = ReplayPlan::new(&doc, None, None);
        let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
        let frame = plan.moment(&doc, (start + end) / 2.0, false);
        let until = timeline_of(&frame)
            .expect("the timeline is drawn")
            .expect("cut at a time");
        assert!((until - 2007.5).abs() < 0.2, "{until}");
    }

    #[test]
    fn the_clock_moves_the_cut_forward_and_each_moment_is_deterministic() {
        let doc = timeline_document(crate::timeline::EXAMPLE);
        let plan = ReplayPlan::new(&doc, None, None);
        let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
        let mut last = f32::MIN;
        for k in 1..10 {
            let seconds = start + (end - start) * k as f32 / 10.0;
            let frame = plan.moment(&doc, seconds, false);
            let until = timeline_of(&frame).flatten().expect("a cut time");
            assert!(until > last, "{until} does not follow {last}");
            last = until;
            assert_eq!(frame, plan.moment(&doc, seconds, false));
            assert_eq!(frame, moment(&doc, seconds, None, false));
        }
    }

    #[test]
    fn a_timeline_paints_its_whole_box_during_the_replay() {
        let doc = timeline_document(crate::timeline::EXAMPLE);
        let e = &doc.elements[0];
        let [l, t, r, b] = painted_bounds(&doc, None, |_| true, false).expect("bounds");
        assert!(
            l <= e.x && t <= e.y && r >= e.x + e.w && b >= e.y + e.h,
            "{:?}",
            [l, t, r, b]
        );
    }

    #[test]
    fn a_written_label_does_not_disturb_the_clock_or_the_last_frame() {
        let mut doc = timeline_document(crate::timeline::EXAMPLE);
        let mut label = Element::new("text", 0.0, 0.0);
        label.id = "caption".into();
        (label.x, label.y, label.w, label.h) = (80.0, 760.0, 260.0, 40.0);
        label.label = Some("A written caption".into());
        doc.elements.push(label);
        let plan = ReplayPlan::new(&doc, None, None);
        let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
        let mid = plan.moment(&doc, (start + end) / 2.0, false);
        let until = timeline_of(&mid)
            .expect("the timeline is drawn")
            .expect("the clock is cut at its middle");
        assert!((until - 2007.5).abs() < 0.2, "{until}");
        let caption = plan
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.source == 1 && part.writing.is_some())
            .map(|(i, _)| plan.line.stroke(i).unwrap())
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .expect("the caption is written");
        let frame = plan.moment(&doc, (caption.0 + caption.1) / 2.0, false);
        assert!(
            frame
                .elements
                .iter()
                .any(|e| e.id.starts_with("crtalo-replay-1-text-") && e.label.is_some())
        );
        let (duration, _) = plan.schedule().unwrap();
        assert_eq!(plan.moment(&doc, duration, false), doc);
    }

    #[test]
    fn a_timeline_that_does_not_parse_is_shown_at_once_as_its_error() {
        let doc = timeline_document("lane a A\nnonsense");
        let frame = moment(&doc, 0.0, None, false);
        assert_eq!(frame.elements.len(), 1);
        assert_eq!(timeline_of(&frame), Some(None));
    }
}

#[cfg(test)]
mod milestone_replay_tests {
    use super::*;
    use crate::scene::{Anchor, Bindings, TimelineData};

    /// The timeline of the milestone example, a rectangle "shot", and when linked, an arrow from the
    /// milestone "job" to the rectangle.
    fn document(linked: bool) -> Document {
        let mut tl = Element::new("timeline", 380.0, 260.0);
        tl.id = "life".into();
        tl.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        let mut shot = Element::new("rect", 900.0, 200.0);
        shot.id = "shot".into();
        let mut elements = vec![tl, shot];
        if linked {
            let mut arrow = Element::new("arrow", 0.0, 0.0);
            arrow.id = "arrow".into();
            arrow.bindings = Some(Bindings {
                start_id: Some("life".into()),
                end_id: Some("shot".into()),
                start_anchor: Some(Anchor::Mark("job".into())),
                end_anchor: None,
                ..Bindings::default()
            });
            elements.push(arrow);
        }
        Document {
            elements,
            ..Document::default()
        }
    }

    /// What a frame shows: the time its timeline stands at, and whether the shot and the arrow are there.
    fn state(frame: &Document) -> (Option<f32>, bool, bool) {
        let until = frame
            .elements
            .iter()
            .find(|e| e.id == "life")
            .and_then(|e| e.timeline.as_ref())
            .and_then(|t| t.until);
        let drawn = |name: &str| {
            frame
                .elements
                .iter()
                .any(|e| e.id == name || e.source.as_ref().is_some_and(|s| s.text == name))
        };
        (until, drawn("shot"), drawn("arrow"))
    }

    /// Frames every 50 ms of the replay, with a cap on how many there are.
    /// A frame's time and what it shows: how far along, and two flags the tests read.
    type Frame = (f32, (Option<f32>, bool, bool));

    fn frames(doc: &Document) -> Vec<Frame> {
        let plan = ReplayPlan::new(doc, None, None);
        let duration = plan.schedule().map_or(0.0, |(d, _)| d);
        let count = ((duration / 0.05).ceil() as usize).min(4_000);
        (0..=count)
            .map(|k| {
                let at = (k as f32 * 0.05).min(duration);
                (at, state(&plan.moment(doc, at, false)))
            })
            .collect()
    }

    #[test]
    fn the_linked_parts_wait_for_their_milestone_and_hold_the_clock_there() {
        let doc = document(true);
        let seen = frames(&doc);
        for (at, (until, shot, arrow)) in &seen {
            if !shot {
                assert!(
                    until.is_none_or(|u| u <= 2008.0 + 1e-3),
                    "{at}: {until:?} before the shot"
                );
            }
            if !arrow {
                assert!(
                    !seen.iter().any(|(b, (_, _, a))| *a && b < at),
                    "the arrow came back"
                );
            }
        }
        let first = seen
            .iter()
            .position(|(_, (_, shot, _))| *shot)
            .expect("the shot is drawn");
        assert!(
            (seen[first].1.0.unwrap() - 2008.0).abs() < 1e-3,
            "the shot starts at 2008, got {:?}",
            seen[first].1.0
        );
        let arrow = seen
            .iter()
            .position(|(_, (_, _, arrow))| *arrow)
            .expect("the arrow is drawn");
        assert!((seen[arrow].1.0.unwrap() - 2008.0).abs() < 1e-3);
        let held = seen
            .iter()
            .skip(first)
            .take_while(|(_, (until, _, _))| until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
            .count();
        assert!(held >= 10, "the clock holds at 2008 for {held} frames");
        let after = seen[first + held..]
            .iter()
            .find_map(|(_, (until, _, _))| *until);
        assert!(
            after.is_some_and(|u| u > 2008.0),
            "the clock goes on after the pause: {after:?}"
        );
    }

    #[test]
    fn the_last_frame_is_the_document_itself() {
        let doc = document(true);
        let plan = ReplayPlan::new(&doc, None, None);
        let duration = plan.schedule().expect("a schedule").0;
        let last = plan.moment(&doc, duration, false);
        assert_eq!(state(&last), (None, true, true));
        assert_eq!(last.elements.len(), doc.elements.len());
    }

    #[test]
    fn an_unlinked_timeline_keeps_one_clock_stretch_over_its_whole_range() {
        let doc = document(false);
        let plan = ReplayPlan::new(&doc, None, None);
        let stretches: Vec<(f32, f32)> = plan.parts.iter().filter_map(|p| p.clock).collect();
        let clock = crate::timeline::clock(&doc.elements[0]).expect("a clock");
        assert_eq!(stretches, [(clock.t_min, clock.t_max)]);
        let duration = clock_duration(clock.times);
        let part = plan
            .parts
            .iter()
            .find(|p| p.clock.is_some())
            .expect("the clock");
        assert!((part.stroke.duration - duration).abs() < 1e-4);
    }

    /// A timeline with its clock, a shot to its right and an arrow from the job milestone to the shot.
    fn callout_document() -> Document {
        let mut life = Element::new("timeline", 0.0, 0.0);
        (life.id, life.x, life.y, life.w, life.h) = ("life".into(), 20.0, 20.0, 700.0, 620.0);
        life.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        let job = crate::timeline::final_mark_point(&life, "job").expect("the job milestone");
        let mut shot = Element::new("rect", 0.0, 0.0);
        (shot.id, shot.x, shot.y, shot.w, shot.h) = ("shot".into(), 800.0, 100.0, 300.0, 200.0);
        let end = [shot.x + shot.w / 2.0, shot.y + shot.h / 2.0];
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        (arrow.x, arrow.y) = (job[0].min(end[0]), job[1].min(end[1]));
        (arrow.w, arrow.h) = ((end[0] - job[0]).abs(), (end[1] - job[1]).abs());
        arrow.points = vec![
            [job[0] - arrow.x, job[1] - arrow.y],
            [end[0] - arrow.x, end[1] - arrow.y],
        ];
        arrow.bindings = Some(Bindings {
            start_id: Some("life".into()),
            start_anchor: Some(Anchor::Mark("job".into())),
            end_id: Some("shot".into()),
            end_anchor: None,
            ..Bindings::default()
        });
        Document {
            elements: vec![life, shot, arrow],
            ..Document::default()
        }
    }

    fn picture(id: &str, redact: Vec<[f32; 4]>) -> Element {
        let mut e = Element::new("image", 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y) = (100.0, 100.0);
        (e.w, e.h) = (200.0, 120.0);
        e.style.fill = "transparent".into();
        e.image = Some(crate::scene::ImageData {
            asset: format!("sha256-{}.png", "a".repeat(64)),
            natural: [200.0, 120.0],
            redact,
            ..Default::default()
        });
        e
    }

    fn red_line(id: &str) -> Element {
        let mut e = Element::new("freehand", 120.0, 140.0);
        e.id = id.into();
        e.points = vec![[0.0, 0.0], [160.0, 40.0], [60.0, 80.0]];
        e.style.stroke = "#e01010".into();
        e.style.stroke_width = 4.0;
        e
    }

    fn sketched_rect(id: &str) -> Element {
        let mut e = Element::new("rect", 140.0, 160.0);
        e.id = id.into();
        (e.w, e.h) = (120.0, 60.0);
        e.hand = Some(Hand::Sketch);
        e.style.stroke = "#1040e0".into();
        e.style.stroke_width = 3.0;
        e
    }

    fn doc_of(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    /// One frame of the callout replay: the clock, whether the shot and the arrow are drawn, and
    /// whether the pen is popping the shot in.
    struct Beat {
        at: f32,
        until: Option<f32>,
        shot: bool,
        shot_whole: bool,
        arrow: bool,
        popping: bool,
    }

    #[test]
    fn a_callout_from_a_milestone_traces_its_arrow_then_pops_the_shot_in_and_pauses_briefly() {
        let doc = callout_document();
        let plan = ReplayPlan::new(&doc, None, None);
        let duration = plan.schedule().expect("a schedule").0;
        let pop = plan.parts.iter().position(|p| p.pop).expect("a pop part");
        let step = 0.01_f32;
        let count = ((duration / step).ceil() as usize).min(20_000);
        let beats: Vec<Beat> = (0..=count)
            .map(|k| {
                let at = (k as f32 * step).min(duration);
                let frame = plan.moment(&doc, at, false);
                let until = frame
                    .elements
                    .iter()
                    .find(|e| e.id == "life")
                    .and_then(|e| e.timeline.as_ref())
                    .and_then(|t| t.until);
                Beat {
                    at,
                    until,
                    shot: frame.elements.iter().any(|e| {
                        e.id == "shot" || e.source.as_ref().is_some_and(|s| s.text == "shot")
                    }),
                    shot_whole: frame
                        .elements
                        .iter()
                        .any(|e| e.id == "shot" && (e.w - 300.0).abs() < 1e-3),
                    arrow: frame.elements.iter().any(|e| {
                        e.id == "arrow" || e.source.as_ref().is_some_and(|s| s.text == "arrow")
                    }),
                    popping: plan.line.at(at).current.is_some_and(|c| c.stroke == pop),
                }
            })
            .collect();
        let first = |f: &dyn Fn(&Beat) -> bool| beats.iter().find(|b| f(b)).map(|b| b.at);
        let arrow_at = first(&|b| b.arrow).expect("the arrow is drawn");
        let shot_at = first(&|b| b.shot).expect("the shot is drawn");
        assert!(
            arrow_at < shot_at,
            "the arrow ({arrow_at}) before the shot ({shot_at})"
        );
        let pop_at = first(&|b| b.popping).expect("the pen pops the shot in");
        assert!(
            shot_at >= pop_at - step && shot_at - pop_at <= 0.35 + 1e-3,
            "the shot ({shot_at}) appears within 0.35 s of its pop ({pop_at})"
        );
        let appeared = beats.iter().find(|b| b.at == shot_at).expect("its frame");
        assert!(appeared.shot_whole, "the shot is whole when it appears");
        let held: Vec<&Beat> = beats
            .iter()
            .skip_while(|b| !b.until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
            .take_while(|b| b.until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
            .collect();
        let pause = held.last().map_or(0.0, |b| b.at) - held.first().map_or(0.0, |b| b.at) + step;
        // Target 2.5 s is NOT met yet: most of the pause is pen-up gaps from the shared ink timing
        // (think time and travel), not the arrow. This bound guards against regressions.
        assert!(pause < 4.0, "the pause at the milestone lasts {pause} s");
        assert!(
            pause >= 0.9,
            "the arrow, the pop and the hold all show: {pause} s"
        );
        let last = plan.moment(&doc, duration, false);
        assert_eq!(
            last.elements
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            doc.elements
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_unlinked_document_is_timed_exactly_as_before_the_gesture_rule() {
        let mut doc = Document::default();
        for k in 0..6 {
            let mut e = Element::new(
                "rect",
                100.0 + 150.0 * k as f32,
                100.0 + 40.0 * (k % 2) as f32,
            );
            e.id = format!("r{k}");
            (e.w, e.h) = (120.0, 80.0);
            e.stage = Some(if k < 3 { Stage::Contour } else { Stage::Colour });
            e.group = Some(if k % 2 == 0 { "a".into() } else { "b".into() });
            e.style.stroke = if k % 2 == 0 {
                "#1971c2".into()
            } else {
                "#e03131".into()
            };
            doc.elements.push(e);
        }
        let plan = ReplayPlan::new(&doc, None, None);
        assert!(
            plan.parts.iter().all(|part| !part.gesture),
            "no link, no gesture"
        );
        let (duration, stages) = plan.schedule().expect("a schedule");
        let timed = |gesture: bool| -> Vec<ink::Timed> {
            plan.parts
                .iter()
                .map(|part| {
                    let source = &doc.elements[part.source];
                    ink::Timed {
                        stroke: &part.stroke,
                        brush: part.brush,
                        colour: plan.colours.iter().position(|c| c == &part.colour).unwrap(),
                        stage: source.stage.unwrap_or(Stage::Construct),
                        group: source.group.as_deref().unwrap_or(&source.id),
                        gesture,
                    }
                })
                .collect()
        };
        let before = ink::timeline::timeline(&timed(false), None, &doc.meta.title);
        assert_eq!(duration, before.duration);
        assert_eq!(stages, before.stages);
        let gestured = ink::timeline::timeline(&timed(true), None, &doc.meta.title);
        assert!(
            gestured.duration < before.duration,
            "the gesture rule is live: {} < {}",
            gestured.duration,
            before.duration
        );
    }

    /// The picture as the frame shows it: its element, when it is shown at all.
    fn shown_picture<'a>(frame: &'a Document, id: &str) -> Option<&'a Element> {
        frame.elements.iter().find(|e| e.id == id)
    }

    #[test]
    fn a_picture_alone_is_shown_whole_in_every_frame_with_its_redactions() {
        let pic = picture("pic", vec![[0.0, 0.0, 0.5, 1.0]]);
        let doc = doc_of(vec![pic.clone()]);
        let plan = ReplayPlan::new(&doc, Some(6.0), None);
        for step in 0..=30 {
            let t = step as f32 * 0.2;
            let frame = plan.moment(&doc, t, false);
            let shown = shown_picture(&frame, "pic")
                .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
            assert_eq!(shown.image, pic.image, "at {t}s");
        }
    }

    #[test]
    fn a_picture_is_visible_while_the_annotation_drawn_after_it_animates() {
        let pic = picture("pic", vec![[0.6, 0.0, 0.4, 1.0]]);
        let doc = doc_of(vec![pic.clone(), red_line("line")]);
        let plan = ReplayPlan::new(&doc, Some(6.0), None);
        let duration = plan.schedule().expect("a replay").0;
        assert!(duration > 1.0, "the line takes time to draw: {duration}s");
        let mut drawn_while_shown = false;
        for step in 0..=60 {
            let t = duration * step as f32 / 60.0;
            let frame = plan.moment(&doc, t, false);
            let shown = shown_picture(&frame, "pic")
                .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
            assert_eq!(shown.image, pic.image, "the redaction at {t}s");
            let picture_at = frame.elements.iter().position(|e| e.id == "pic").unwrap();
            if frame
                .elements
                .iter()
                .enumerate()
                .any(|(i, e)| i > picture_at && e.id.starts_with("crtalo-replay-1-"))
            {
                drawn_while_shown = true;
            }
        }
        assert!(drawn_while_shown, "the line never draws over the picture");
        // The picture is in its document place: beneath the annotation that follows it.
        let early = plan.moment(&doc, 0.5, false);
        assert!(shown_picture(&early, "pic").is_some());
    }

    #[test]
    fn a_picture_is_shown_at_its_place_in_the_plan_and_the_line_before_it_is_not_hidden() {
        // The line comes first: the picture is above it, so it appears once the line is drawn.
        let doc = doc_of(vec![red_line("line"), picture("pic", Vec::new())]);
        let plan = ReplayPlan::new(&doc, Some(6.0), None);
        let duration = plan.schedule().expect("a replay").0;
        let first_shown = (0..=600)
            .map(|step| duration * step as f32 / 600.0)
            .find(|&t| shown_picture(&plan.moment(&doc, t, false), "pic").is_some())
            .expect("the picture shows before the end");
        assert!(
            first_shown > 0.5,
            "shown at {first_shown}s, before its line"
        );
        assert!(
            first_shown < duration - 0.05,
            "shown only at the end: {first_shown}s"
        );
    }

    #[test]
    fn mixed_shapes_and_screenshot_markup_keep_their_z_order_in_every_frame() {
        let pic = picture("pic", vec![[0.0, 0.0, 1.0, 0.2]]);
        let doc = doc_of(vec![pic.clone(), sketched_rect("box"), red_line("line")]);
        let plan = ReplayPlan::new(&doc, Some(6.0), None);
        let duration = plan.schedule().expect("a replay").0;
        for step in 0..=80 {
            let t = duration * step as f32 / 80.0;
            let frame = plan.moment(&doc, t, true);
            let pic_at = frame
                .elements
                .iter()
                .position(|e| e.id == "pic")
                .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
            assert_eq!(frame.elements[pic_at].image, pic.image, "at {t}s");
            // Nothing from the markup is drawn beneath the picture it sits on.
            for (i, e) in frame.elements.iter().enumerate() {
                if e.id.starts_with("crtalo-replay-1-") || e.id.starts_with("crtalo-replay-2-") {
                    assert!(i > pic_at, "{} is beneath the picture at {t}s", e.id);
                }
            }
        }
    }

    #[test]
    fn the_last_frame_is_the_document_and_the_picture_matches_it() {
        let pic = picture("pic", vec![[0.2, 0.2, 0.3, 0.3]]);
        let mut pic_crop = picture("crop", vec![]);
        pic_crop.image.as_mut().unwrap().crop = Some([0.1, 0.1, 0.8, 0.8]);
        pic_crop.image.as_mut().unwrap().spotlight = Some([0.2, 0.2, 0.5, 0.5]);
        let doc = doc_of(vec![
            pic.clone(),
            red_line("line"),
            pic_crop.clone(),
            sketched_rect("box"),
        ]);
        let plan = ReplayPlan::new(&doc, Some(6.0), None);
        let duration = plan.schedule().expect("a replay").0;
        let last = plan.moment(&doc, duration - 1e-3, false);
        assert_eq!(shown_picture(&last, "pic").unwrap().image, pic.image);
        assert_eq!(shown_picture(&last, "crop").unwrap().image, pic_crop.image);
        assert_eq!(plan.moment(&doc, duration, false), doc);
        assert_eq!(plan.moment(&doc, duration + 1.0, false), doc);
    }

    #[test]
    fn a_picture_is_covered_by_the_replay_bounds_before_it_is_drawn() {
        let pic = picture("pic", Vec::new());
        let doc = doc_of(vec![pic, red_line("line")]);
        let bounds = painted_bounds(&doc, None, |_| true, false).expect("bounds");
        assert!(bounds[0] <= 100.0 && bounds[1] <= 100.0, "{bounds:?}");
        assert!(bounds[2] >= 300.0 && bounds[3] >= 220.0, "{bounds:?}");
    }
}

#[cfg(test)]
mod chart_replay_tests {
    use super::*;
    use crate::chart;
    use crate::scene::{Bindings, ChartData, Document};

    const BARS: &str = "chart bar\ntitle Sales\ndata\nQuarter,Sales,Target\nQ1,120,130\nQ2,135,150\nQ3,128,165\nQ4,150,180\n";
    const LINE: &str = "chart line\nmarkers\ndata\nDay,p50,p99\nMon,12,80\nTue,14,95\nWed,11,70\n";
    const PIE: &str = "chart pie\ndata\nSource,Visits\nSearch,4200\nDirect,2100\nSocial,900\n";
    const SCATTER: &str = "chart scatter\ndata\nX,Y\n1,2\n2,3\n3,5\n";
    const AREA: &str = "chart area\nsmooth\ndata\nDay,p50,p99\nMon,12,80\nTue,14,95\nWed,11,70\n";
    const PLOT: &str = "chart plot\nx x from -3 to 3 step 1\ny y from -2 to 2\ngrid\nfn sin(x) #1971c2 sin\npoint 0 0 Origin\n";

    fn chart_doc(text: &str) -> Document {
        let mut e = Element::new("chart", 40.0, 40.0);
        e.id = "sales".into();
        (e.w, e.h) = (640.0, 420.0);
        e.chart = Some(ChartData {
            text: text.into(),
            reveal: None,
        });
        Document {
            elements: vec![e],
            ..Document::default()
        }
    }

    #[test]
    fn pen_replay_uses_opaque_theme_panel_for_line_value_backings() {
        let mut doc = chart_doc("chart line\nlabels values\ndata\nQ,Rate\nQ1,1.25\nQ2,8.75\n");
        doc.elements[0].hand = Some(Hand::Sketch);
        let index = Index::new(&doc);
        for dark in [false, true] {
            let theme = Theme::on_paper(None, dark);
            let parts = chart_parts(&doc, &index, 0, None, &theme);
            let colour = theme.panel.hex();
            assert!(
                parts
                    .iter()
                    .any(|p| p.is_fill && p.colour == colour[..7] && p.brush == Brush::Ink),
                "the panel backing must be replayed as opaque ink in dark={dark}"
            );
        }
    }

    /// The reveal a frame shows its chart at: None while the chart is absent, 1 once it is whole.
    fn reveal_of(frame: &Document) -> Option<f32> {
        frame
            .elements
            .iter()
            .find(|e| e.kind == "chart")
            .map(|e| e.chart.as_ref().and_then(|c| c.reveal).unwrap_or(1.0))
    }

    fn frames(duration: f32) -> impl Iterator<Item = f32> {
        (0..)
            .map(|k| k as f32 / 30.0)
            .take_while(move |t| *t < duration)
    }

    #[test]
    fn a_chart_is_absent_before_its_clock_and_whole_at_the_end() {
        let doc = chart_doc(BARS);
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        assert_eq!(reveal_of(&moment(&doc, 0.0, None, false)), None);
        assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
        let whole = moment(&doc, duration, None, false);
        assert!(whole.elements[0].chart.as_ref().unwrap().reveal.is_none());
    }

    #[test]
    fn the_reveal_only_grows_and_each_moment_is_the_same_every_time() {
        for text in [BARS, LINE, AREA, PIE, SCATTER, PLOT] {
            let doc = chart_doc(text);
            let plan = ReplayPlan::new(&doc, None, None);
            let (duration, _) = plan.schedule().expect("a replay");
            let mut last = 0.0_f32;
            for t in frames(duration) {
                let frame = plan.moment(&doc, t, true);
                let reveal = reveal_of(&frame).unwrap_or(0.0);
                assert!(
                    reveal + 1e-6 >= last,
                    "reveal fell at {t}s: {last} -> {reveal}"
                );
                last = reveal;
                let again = ReplayPlan::new(&doc, None, None).moment(&doc, t, true);
                assert_eq!(
                    serde_json::to_value(&frame).unwrap(),
                    serde_json::to_value(&again).unwrap(),
                    "a moment is deterministic at {t}s"
                );
            }
        }
    }

    #[test]
    fn the_axes_data_and_labels_take_their_times() {
        let none = |_: &str| None::<&Element>;
        let bars = chart::timing(&chart_doc(BARS).elements[0], &none).expect("bars");
        assert_eq!(bars.seconds, 0.6 + 4.0 * 0.25 + 0.4);
        let pie = chart::timing(&chart_doc(PIE).elements[0], &none).expect("a pie");
        assert_eq!(pie.seconds, 3.0 * 0.25 + 0.4, "a pie has no axes");
        let scatter = chart::timing(&chart_doc(SCATTER).elements[0], &none).expect("a scatter");
        assert_eq!(scatter.seconds, 0.6 + 1.5 + 0.4);
    }

    #[test]
    fn the_pen_is_on_the_growing_edge_in_every_frame() {
        for text in [BARS, LINE, AREA, PIE, SCATTER, PLOT] {
            let doc = chart_doc(text);
            super::tests::assert_nib_on_every_frame(&doc);
        }
    }

    /// A bar's stretch: the pen goes straight up from its baseline to its top.
    fn rising(part: &Part) -> bool {
        match (part.stroke.samples.first(), part.stroke.samples.last()) {
            (Some(a), Some(b)) => (a.x - b.x).abs() < 1e-3 && a.y > b.y + 1.0,
            _ => false,
        }
    }

    #[test]
    fn the_pen_tip_is_on_the_top_of_the_bar_that_is_rising() {
        let doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\n");
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        let mut checked = 0;
        for t in frames(duration) {
            let Some(current) = plan.line.at(t).current else {
                continue;
            };
            if !rising(&plan.parts[current.stroke]) {
                continue;
            }
            let frame = plan.moment(&doc, t, true);
            let Some(cursor) = frame
                .elements
                .iter()
                .find(|e| e.id == "crtalo-replay-tool-0")
            else {
                continue;
            };
            let nib = [
                cursor.x + cursor.points[0][0],
                cursor.y + cursor.points[0][1],
            ];
            // The frame holds the chart as it stands; its bars are what it expands to at that reveal.
            let drawn = frame
                .elements
                .iter()
                .find(|e| e.kind == "chart")
                .map(|chart| chart::expand(chart, chart.chart.as_ref().and_then(|c| c.reveal)))
                .unwrap_or_default();
            let on_top = drawn.iter().any(|e| {
                e.kind == "rect"
                    && (e.x + e.w / 2.0 - nib[0]).abs() < 0.5
                    && (e.y - nib[1]).abs() < 0.5
            });
            assert!(on_top, "t={t}s: no bar top under the pen at {nib:?}");
            checked += 1;
        }
        assert!(
            checked > 5,
            "{checked} frames with a bar rising under the pen"
        );
    }

    #[test]
    fn pen_mode_replays_the_expanded_children_as_ordinary_parts_tagged_with_the_chart() {
        let text = BARS.replacen("chart bar\n", "chart bar\nreplay pen\n", 1);
        let doc = chart_doc(&text);
        let plan = ReplayPlan::new(&doc, None, None);
        assert!(!plan.parts.is_empty());
        assert!(
            plan.parts
                .iter()
                .all(|p| p.source == 0 && p.clock.is_none())
        );
        // Pen mode is the ordinary element replay of each expanded child, category by category, with
        // each child's own runs of the same outline or fill joined into one gesture.
        let index = Index::new(&doc);
        let theme = Theme::on_paper(None, false);
        let find = |id: &str| index.get(id);
        let mut expected: Vec<Part> = Vec::new();
        for child in chart::expand_linked_pen_order(&doc.elements[0], &find) {
            let mut child_parts = element_parts_of(&child, &index, 0, None, &theme);
            shorten_jumps(&mut child_parts);
            expected.extend(chain_fill(child_parts));
        }
        assert_eq!(plan.by_source[0].len(), plan.parts.len());
        assert_eq!(plan.parts.len(), expected.len());
        let actual = chart_parts(&doc, &index, 0, None, &theme);
        assert_eq!(actual.len(), expected.len());
        for (got, want) in actual.iter().zip(&expected) {
            assert_eq!(
                (
                    got.colour.as_str(),
                    got.width,
                    got.opacity,
                    got.is_fill,
                    got.brush
                ),
                (
                    want.colour.as_str(),
                    want.width,
                    want.opacity,
                    want.is_fill,
                    want.brush
                ),
            );
        }
        let (duration, _) = plan.schedule().expect("a replay");
        let mid = moment(&doc, duration / 2.0, None, false);
        assert!(
            mid.elements.iter().any(|e| {
                e.source
                    .as_ref()
                    .is_some_and(|s| s.format == "crtalo-replay" && s.text == "sales")
            }),
            "the pen draws parts tagged with the chart"
        );
        assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
    }

    #[test]
    fn none_mode_pops_the_chart_in_whole() {
        let text = BARS.replacen("chart bar\n", "chart bar\nreplay none\n", 1);
        let doc = chart_doc(&text);
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        for t in frames(duration) {
            if let Some(reveal) = reveal_of(&plan.moment(&doc, t, false)) {
                assert_eq!(reveal, 1.0, "a pop-in chart is never partly drawn ({t}s)");
            }
        }
        assert!(reveal_of(&plan.moment(&doc, duration / 2.0, false)).is_some());
        assert!(
            moment(&doc, duration, None, false).elements[0]
                .chart
                .as_ref()
                .unwrap()
                .reveal
                .is_none()
        );
    }

    #[test]
    fn a_chart_that_does_not_parse_is_shown_whole_at_once() {
        let doc = chart_doc("chart bar\nfn x");
        let frame = moment(&doc, 0.0, None, false);
        assert_eq!(frame.elements.len(), 1);
        assert_eq!(reveal_of(&frame), Some(1.0));
        assert!(ReplayPlan::new(&doc, None, None).schedule().is_none());
    }

    #[test]
    fn a_data_point_is_a_mark_where_its_bar_top_is_and_it_moves_with_the_data() {
        let mut doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\nq2,80\n");
        let top = |doc: &Document| {
            let chart = &doc.elements[0];
            let point = crate::geometry::anchor_point(chart, Some(Anchor::Mark("q2".into())), None)
                .expect("q2 is a mark");
            // Some bar has its top centre exactly on the mark.
            let on_a_bar = chart::expand(chart, None).iter().any(|bar| {
                bar.kind == "rect"
                    && (bar.x + bar.w / 2.0 - point[0]).abs() < 0.01
                    && (bar.y - point[1]).abs() < 0.01
            });
            assert!(on_a_bar, "{point:?} is on a bar's top");
            point
        };
        let before = top(&doc);
        // A taller neighbour rescales the axis, so the second bar's top, and its mark, move down the box.
        doc.elements[0].chart.as_mut().unwrap().text =
            "chart bar\ndata\nQ,A\nq1,100\nq2,80\n".into();
        let after = top(&doc);
        assert!(after[1] > before[1], "the mark moves with the data");
    }

    #[test]
    fn a_pin_bound_to_a_data_point_replays_resolved_not_stale() {
        let mut doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\nq2,80\n");
        let spot =
            crate::geometry::anchor_point(&doc.elements[0], Some(Anchor::Mark("q2".into())), None)
                .expect("q2 is a mark");
        let mut pin = crate::app::annotate::make_pin(spot, 1, "#e03131");
        pin.id = "pin".into();
        pin.parent = Some("sales".into());
        pin.bindings = Some(Bindings {
            start_id: Some("sales".into()),
            start_anchor: Some(Anchor::Mark("q2".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        // A stale stored place, far from the data point it is bound to.
        (pin.x, pin.y) = (0.0, 0.0);
        doc.elements.push(pin);
        let bounds = painted_bounds(&doc, None, |e| e.id == "pin", false).expect("the pin draws");
        let centre = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        assert!(
            (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 1.0,
            "{centre:?} is not on the data point {spot:?}"
        );
    }

    #[test]
    fn a_linked_chart_grows_from_its_table_rows() {
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "t3".into();
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Q".into(), "A".into()],
                vec!["q1".into(), "5".into()],
                vec!["q2".into(), "7".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        let mut chart_e = Element::new("chart", 0.0, 0.0);
        (chart_e.w, chart_e.h) = (640.0, 420.0);
        chart_e.chart = Some(ChartData {
            text: "chart bar\ndata_from t3\n".into(),
            reveal: None,
        });
        let doc = Document {
            elements: vec![table, chart_e],
            ..Document::default()
        };
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        assert!(plan.parts.iter().any(|p| p.source == 1));
        assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
    }

    #[test]
    fn a_hand_drawn_bar_is_outlined_and_filled_before_the_pen_moves_on_to_the_next() {
        // Pen mode draws each bar as its own parts: the outline in the series colour, then the hatch. A bar
        // that has finished is in the frame, and the bar after it is not started.
        let mut e = Element::new("chart", 40.0, 40.0);
        e.id = "sales".into();
        (e.w, e.h) = (640.0, 420.0);
        e.hand = Some(Hand::Sketch);
        e.chart = Some(ChartData {
            text: "chart bar\nseries A #1971c2 hatch\ndata\nTeam,A\nRed,3\nBlue,6\nGreen,4\n"
                .into(),
            reveal: None,
        });
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        let plan = ReplayPlan::new(&doc, None, None);
        let index = Index::new(&doc);
        let theme = Theme::on_paper(None, false);
        let find = |id: &str| index.get(id);
        // The parts of each child, in order: the bars are the rectangles. A single series has only
        // one segment per category, so the pen order is the same as the series order here.
        let mut bars = Vec::new();
        let mut at = 0;
        for child in chart::expand_linked_pen_order(&doc.elements[0], &find) {
            let mut child_parts = element_parts_of(&child, &index, 0, None, &theme);
            shorten_jumps(&mut child_parts);
            let n = chain_fill(child_parts).len();
            if child.kind == "rect" {
                bars.push(at..at + n);
            }
            at += n;
        }
        assert_eq!(at, plan.parts.len());
        assert_eq!(bars.len(), 3);
        let (first, last) = (bars[0].clone(), bars[2].clone());
        assert!(!plan.parts[first.start].is_fill, "the outline comes first");
        assert_eq!(plan.parts[first.start].colour, "#1971c2");
        assert!(
            first.clone().any(|i| plan.parts[i].is_fill),
            "the bar has hatch"
        );
        // The moment the first bar's last part is done.
        let (duration, _) = plan.schedule().expect("a replay");
        let when = (0..=4000)
            .map(|k| duration * k as f32 / 4000.0)
            .find(|&t| plan.line.at(t).finished >= first.end)
            .expect("the first bar finishes");
        let frame = plan.moment(&doc, when, false);
        let drawn = |i: usize| {
            let id = format!("crtalo-replay-0-{i}");
            frame.elements.iter().find(|e| e.id == id)
        };
        // A variable-width outline is replayed as an ink shape in the series colour, otherwise as a stroke.
        let outline = drawn(first.start).expect("the first bar's outline is drawn");
        assert!(
            outline.style.fill == "#1971c2" || outline.style.stroke == "#1971c2",
            "the outline is in its series colour: {:?}",
            outline.style
        );
        assert!(
            first
                .clone()
                .filter(|&i| plan.parts[i].is_fill)
                .any(|i| drawn(i).is_some()),
            "the first bar's fill is in the frame"
        );
        assert!(
            last.clone().all(|i| drawn(i).is_none()),
            "the last bar's fill is not started"
        );
    }

    #[test]
    fn a_hatched_hand_drawn_bar_chart_replays_well_under_fifteen_seconds() {
        // The chart from the sample drawing: two hatched, stacked series over three categories. Its
        // hatch alone used to take the hand's own pace for every line, well past a minute to replay.
        let text = "chart bar\ntitle Hand-drawn, hatched\nstack\nseries A #1971c2 hatch\nseries B #2f9e44 hatch\ndata\nTeam,A,B\nRed,3,5\nBlue,6,2\nGreen,4,4\n";
        let mut e = Element::new("chart", 0.0, 0.0);
        e.id = "sketch".into();
        (e.w, e.h) = (640.0, 400.0);
        e.hand = Some(Hand::Sketch);
        e.chart = Some(ChartData {
            text: text.into(),
            reveal: None,
        });
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        assert!(
            duration < 15.0,
            "a hatched bar chart should replay well under 15s, took {duration}s"
        );
    }

    #[test]
    fn pen_order_is_category_major_bottom_to_top_axes_first_labels_last() {
        // Two stacked series over three categories: the pen should finish Red's bottom-to-top
        // segments before it starts Blue's, not draw every bar of series A before any of series B.
        let text = "chart bar\nstack\nseries A #1971c2\nseries B #2f9e44\ndata\nTeam,A,B\nRed,3,5\nBlue,6,2\nGreen,4,4\n";
        let doc = chart_doc(text);
        let ordered = chart::expand_pen_order(&doc.elements[0]);
        // A bar is tall; a legend swatch is a small fixed-size square, so size tells them apart.
        let is_bar = |c: &Element| c.kind == "rect" && c.h > 20.0;
        let rects: Vec<&Element> = ordered.iter().filter(|c| is_bar(c)).collect();
        assert_eq!(rects.len(), 6, "two segments for each of three categories");
        for pair in rects.chunks(2) {
            assert_eq!(
                pair[0].style.fill, "#1971c2",
                "series A sits at the bottom of its category and is traced first"
            );
            assert_eq!(
                pair[1].style.fill, "#2f9e44",
                "series B stacks on top and is traced right after it"
            );
        }
        let centres: Vec<f32> = rects
            .chunks(2)
            .map(|pair| pair[0].x + pair[0].w / 2.0)
            .collect();
        assert!(
            centres[0] < centres[1] && centres[1] < centres[2],
            "categories run left to right, Red then Blue then Green: {centres:?}"
        );
        // Axes first: something is drawn before the first bar.
        let first_bar = ordered.iter().position(is_bar).expect("a bar");
        assert!(first_bar > 0, "the axes are traced before any bar");
        assert_ne!(
            ordered[0].kind, "rect",
            "the very first part is an axis, not a bar"
        );
        // Labels and legend last: only text and legend swatches follow the last bar.
        let last_bar = ordered.iter().rposition(is_bar).expect("a bar");
        assert!(
            ordered[last_bar + 1..]
                .iter()
                .all(|c| c.kind == "text" || (c.kind == "rect" && c.h <= 20.0)),
            "only labels and the legend are traced after the last bar"
        );
    }

    #[test]
    fn hand_drawn_pie_slices_are_outlined_in_their_own_colour_before_the_wash() {
        let mut hand = Element::new("chart", 0.0, 0.0);
        hand.id = "sales".into();
        (hand.w, hand.h) = (400.0, 400.0);
        hand.hand = Some(Hand::Sketch);
        hand.chart = Some(ChartData {
            text: PIE.into(),
            reveal: None,
        });
        let slices: Vec<Element> = chart::expand(&hand, None)
            .into_iter()
            .filter(|c| c.kind == "freehand" && c.closed)
            .collect();
        assert!(!slices.is_empty(), "a pie has slices");
        for slice in &slices {
            assert_eq!(
                slice.style.stroke, slice.style.fill,
                "a hand-drawn slice is outlined in its own colour, not the white separator"
            );
        }
        // Clean look keeps the white separator between slices.
        let mut clean = hand.clone();
        clean.hand = None;
        let clean_slices: Vec<Element> = chart::expand(&clean, None)
            .into_iter()
            .filter(|c| c.kind == "freehand" && c.closed)
            .collect();
        assert!(!clean_slices.is_empty());
        for slice in &clean_slices {
            assert_eq!(
                slice.style.stroke, "#ffffff",
                "the clean look is unchanged: a white separator"
            );
        }
        // Pen replay traces each slice's outline before its wash.
        let doc = Document {
            elements: vec![hand],
            ..Document::default()
        };
        let index = Index::new(&doc);
        let theme = Theme::on_paper(None, false);
        let find = |id: &str| index.get(id);
        let mut checked = 0;
        for child in chart::expand_linked_pen_order(&doc.elements[0], &find)
            .into_iter()
            .filter(|c| c.kind == "freehand" && c.closed)
        {
            let parts = element_parts_of(&child, &index, 0, None, &theme);
            assert!(!parts.is_empty());
            assert!(!parts[0].is_fill, "the slice's outline is traced first");
            assert!(
                parts.iter().skip(1).any(|p| p.is_fill),
                "then its wash follows"
            );
            checked += 1;
        }
        assert!(checked > 0, "at least one slice was checked");
    }

    fn a_stroke() -> Document {
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.id = "stroke".into();
        e.points = vec![
            [0.0, 0.0],
            [120.0, 0.0],
            [120.0, 90.0],
            [0.0, 90.0],
            [0.0, 0.0],
        ];
        Document {
            elements: vec![e],
            ..Document::default()
        }
    }

    #[test]
    fn a_speed_plays_the_same_drawing_in_less_time_and_keeps_its_proportions() {
        let doc = a_stroke();
        let natural = ReplayPlan::paced(&doc, ReplayPace::Speed(1.0), None, false);
        let fast = ReplayPlan::paced(&doc, ReplayPace::Speed(2.0), None, false);
        let slow = ReplayPlan::paced(&doc, ReplayPace::Speed(0.5), None, false);
        let (a, b, c) = (
            natural.ink_duration(),
            fast.ink_duration(),
            slow.ink_duration(),
        );
        assert!((b - a / 2.0).abs() < 1e-3, "{b} vs {a}");
        assert!((c - a * 2.0).abs() < 1e-3, "{c} vs {a}");
        // The first stroke's share of the whole timeline is unchanged: only the clock is scaled.
        let stroke = natural.line.stroke(0).expect("a stroke");
        let fast_stroke = fast.line.stroke(0).expect("a stroke");
        assert!((fast_stroke.1 - stroke.1 / 2.0).abs() < 1e-3);
        assert!((fast_stroke.0 / b - stroke.0 / a).abs() < 1e-3);
        // The schedule and the moment use the same clock.
        let schedule = fast.schedule().expect("a schedule");
        assert!((schedule.0 - b).abs() < 1e-3);
        assert_eq!(fast.moment(&doc, b, false), doc, "the end shows everything");
        let middle = (stroke.0 + stroke.1) / 2.0;
        let fast_middle = (fast_stroke.0 + fast_stroke.1) / 2.0;
        assert_eq!(
            fast.moment(&doc, fast_middle, false),
            natural.moment(&doc, middle, false)
        );
    }

    #[test]
    fn a_speed_is_clamped_to_the_supported_range() {
        let doc = a_stroke();
        let slowest = ReplayPlan::paced(&doc, ReplayPace::Speed(0.01), None, false);
        let floor = ReplayPlan::paced(&doc, ReplayPace::Speed(0.25), None, false);
        assert!((slowest.ink_duration() - floor.ink_duration()).abs() < 1e-3);
        let fastest = ReplayPlan::paced(&doc, ReplayPace::Speed(100.0), None, false);
        let ceiling = ReplayPlan::paced(&doc, ReplayPace::Speed(10.0), None, false);
        assert!((fastest.ink_duration() - ceiling.ink_duration()).abs() < 1e-3);
    }
}
