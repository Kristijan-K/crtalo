//! Replays a document as a hand would make it: real timing, pen-up travel between strokes, and
//! a cursor that lifts. Built on `ink::timeline`; the last frame is always the original document.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, Current, HandProfile, Pose, StrokeInput, Timed, timeline};
use crate::render::Theme;
use crate::scene::{Align, Anchor, Brush, Document, Element, FillStyle, Hand, SourceData, Stage};
use std::collections::HashMap;

mod stroke_geometry;

use self::stroke_geometry::*;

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

/// The writing parts of a placed end label, using the connector's opacity and colour theme.
/// Each line becomes a text-only element at the placed box's exact line position, so the pen
/// writes the label after the shaft and the finished connector still replaces it at the end.
fn placed_label_parts(
    e: &Element,
    placed: &crate::render::text::Placed,
    source: usize,
    theme: &Theme,
) -> Vec<Part> {
    let colour = theme.label(e).hex();
    let colour = colour.as_str();
    let line_height = placed.look.size * crate::render::text::LINE;
    let mut out = Vec::new();
    for (number, line) in placed.lines.iter().enumerate() {
        let used = crate::render::text::advance(line, placed.look);
        if used <= 0.0 || line.is_empty() {
            continue;
        }
        let left = placed.at[0]
            + match placed.align {
                Align::Left => 0.0,
                Align::Center => (placed.width - used) / 2.0,
                Align::Right => placed.width - used,
            };
        let top = placed.at[1] + number as f32 * line_height;
        let mut template = Element::new("text", 0.0, 0.0);
        template.x = left;
        template.y = top;
        (template.w, template.h) = (used + 1.0, line_height * 1.02);
        template.label = Some(line.clone());
        template.style.font = Some(placed.look.font);
        template.style.font_size = Some(placed.look.size);
        template.style.align = Some(Align::Left);
        template.style.stroke = colour.to_owned();
        template.style.text_color = None;
        template.style.fill = "transparent".into();
        template.style.fill_style = FillStyle::None;
        template.style.opacity = e.style.opacity;
        out.extend(text_lines(&template, source, theme));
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
            | "triangle"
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
        if let Some(kind) = crate::source_element::of(&document.elements[i]) {
            match kind.kind() {
                "timeline" => {
                    let groups: Vec<&Link> =
                        links.iter().filter(|link| link.timeline == i).collect();
                    parts.extend(timeline_parts(document, i, &groups, mine, theme));
                }
                "chart" => parts.extend(chart_parts(document, &index, i, mine, theme)),
                _ => parts.extend(source_parts(document, &index, i, kind, mine, theme)),
            }
            continue;
        }
        parts.extend(element_parts(document, &index, i, mine, theme));
    }
    parts
}

/// A source kind's parts from its pen-order children: a timeline and a chart keep their own
/// replay plans above, while later kinds (a diagram block) inherit this through their adapter.
fn source_parts(
    document: &Document,
    index: &Index,
    i: usize,
    kind: &dyn crate::source_element::SourceKind,
    mine: Option<&HandProfile>,
    theme: &Theme,
) -> Vec<Part> {
    let ctx = crate::source_element::Ctx::new(Some(document), theme.dark);
    let mut parts = Vec::new();
    for (child, _share) in kind.replay_parts(&document.elements[i], &ctx) {
        let mut child_parts = element_parts_of(&child, index, i, mine, theme);
        shorten_jumps(&mut child_parts);
        parts.extend(chain_fill(child_parts));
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
    // Set only while a recorded Pencil stroke is added: its stylus pressure scales the opacity the
    // way the canvas and exports do (see `ink::brush::pencil_opacity_factor`).
    let pressure_scale = std::cell::Cell::new(1.0_f32);
    let mut add =
        |stroke: ink::InkStroke, brush: Brush, colour: &str, width: f32, is_fill: bool| {
            if !stroke.samples.is_empty() {
                parts.push(Part {
                    source: i,
                    stroke,
                    brush,
                    colour: colour.to_owned(),
                    width,
                    opacity: e.style.opacity
                        * paper_opacity(brush, is_fill, theme.dark)
                        * pressure_scale.get(),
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
                smooth: e.smooth.unwrap_or(true),
            });
            if brush == Brush::Pencil {
                pressure_scale.set(ink::brush::pencil_opacity_factor(&e.pressure));
            }
            for stroke in split(world(e, drawn)) {
                add(stroke, brush, &e.style.stroke, width, false);
            }
            pressure_scale.set(1.0);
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
            drop(add);
            for (_, _, placed) in geometry::connector_end_labels(e, Some(index), &path) {
                parts.extend(placed_label_parts(e, &placed, i, theme));
            }
            return parts;
        }
    } else if !geometry::is_path(e) && visible_outline && e.kind != "text" {
        let shape = match e.kind.as_str() {
            "ellipse" => Some(ink::outline::Shape::Ellipse),
            "diamond" => Some(ink::outline::Shape::Diamond),
            "triangle" => Some(ink::outline::Shape::Triangle),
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
                    smooth: true,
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
                    smooth: true,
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
    /// Per element id: the time its last reveal part finishes (0.0 when it has no timed parts).
    /// Connector flow and element effects start after this moment in a document replay.
    drawn_at: HashMap<String, f32>,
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
        let mut drawn_at: HashMap<String, f32> = document
            .elements
            .iter()
            .map(|e| (e.id.clone(), 0.0_f32))
            .collect();
        for (i, part) in parts.iter().enumerate() {
            if let Some((_, end)) = line.stroke(i)
                && let Some(element) = document.elements.get(part.source)
            {
                let entry = drawn_at.entry(element.id.clone()).or_insert(0.0);
                *entry = entry.max(end);
            }
        }
        Self {
            parts,
            line,
            colours,
            by_source,
            complete,
            solid,
            covered,
            drawn_at,
        }
    }

    /// When each element's pen reveal finishes in this plan, by element id. Connector flow and
    /// element effects wait for this moment before they start.
    pub fn drawn_at(&self) -> &HashMap<String, f32> {
        &self.drawn_at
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
                if crate::source_element::is_source(&element.kind) {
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
                let kind = crate::source_element::of(element);
                if kind.is_some_and(|kind| kind.kind() == "chart") {
                    if until > 0.0 {
                        let frame = kind
                            .map(|kind| kind.with_progress(element, until))
                            .unwrap_or_else(|| element.clone());
                        over.push(tag_source(frame, element));
                    }
                } else if let Some(kind) = kind {
                    over.push(tag_source(kind.with_progress(element, until), element));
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
        if crate::source_element::of(e).is_some_and(|kind| !kind.uses_own_fill()) {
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
mod tests;

#[cfg(test)]
mod timeline_replay_tests;

#[cfg(test)]
mod milestone_replay_tests;

#[cfg(test)]
mod chart_replay_tests;

#[cfg(test)]
mod flow_replay_tests {
    use super::*;
    use crate::flow::{FlowClock, flow_time_for};

    fn arrow(id: &str, x: f32, flow: bool) -> Element {
        let mut e = Element::new("arrow", x, 0.0);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, 0.0, 100.0, 0.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0]];
        if flow {
            e.style.flow = Some(crate::scene::Flow {
                delay: 0.5,
                ..crate::scene::Flow::default()
            });
        }
        e
    }

    #[test]
    fn replay_records_when_each_connector_finishes_revealing() {
        let mut doc = Document::default();
        let mut box_a = Element::new("rect", 0.0, 0.0);
        box_a.id = "a".into();
        box_a.w = 60.0;
        box_a.h = 40.0;
        doc.elements.push(box_a);
        doc.elements.push(arrow("first", 10.0, true));
        doc.elements.push(arrow("second", 20.0, true));
        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        let total = plan.schedule().map_or(0.0, |(duration, _)| duration);
        let first = plan.drawn_at().get("first").copied().expect("first reveal");
        let second = plan
            .drawn_at()
            .get("second")
            .copied()
            .expect("second reveal");
        assert!(
            first > 0.0 && first < total,
            "first finishes at {first} of {total}"
        );
        assert!(
            second > first,
            "the second connector reveals after the first: {second} <= {first}"
        );
        assert!(
            doc.elements
                .iter()
                .all(|e| !geometry::is_connector(e) || plan.drawn_at().contains_key(&e.id))
        );
        let clock = FlowClock::Replay {
            drawn_at: plan.drawn_at(),
        };
        let flow = doc.elements[1].style.flow.as_ref().expect("flow");
        assert_eq!(flow_time_for("first", flow, &clock, first + 0.49), None);
        assert_eq!(flow_time_for("first", flow, &clock, first + 0.5), Some(0.0));
        let local = flow_time_for("first", flow, &clock, first + 1.5).expect("running");
        assert!((local - 1.0).abs() < 1e-4);
        assert_eq!(
            flow_time_for("second", flow, &clock, first + 1.0),
            None,
            "the later connector waits for its own reveal"
        );
    }

    #[test]
    fn replay_records_when_non_connector_elements_finish_revealing() {
        use crate::effects::{EffectClock, effect_time_for};
        use crate::scene::{Effect, EffectKind, EffectTrigger};

        let mut doc = Document::default();
        let mut rect = Element::new("rect", 0.0, 0.0);
        rect.id = "card".into();
        (rect.w, rect.h) = (120.0, 80.0);
        rect.style.corner_radius = 16.0;
        rect.style.effect = Some(Effect {
            kind: EffectKind::Glow,
            trigger: EffectTrigger::Always,
            delay: 0.4,
            ..Effect::default()
        });
        doc.elements.push(rect);

        let mut spiral = Element::new("freehand", 200.0, 0.0);
        spiral.id = "spiral".into();
        (spiral.w, spiral.h) = (80.0, 80.0);
        spiral.points = (0..18)
            .map(|i| {
                let a = i as f32 * 0.6;
                let r = 4.0 + i as f32 * 2.0;
                [40.0 + a.cos() * r, 40.0 + a.sin() * r]
            })
            .collect();
        spiral.style.effect = Some(Effect {
            kind: EffectKind::Trace,
            trigger: EffectTrigger::Enter,
            delay: 0.25,
            ..Effect::default()
        });
        doc.elements.push(spiral);

        let plan = ReplayPlan::new(&doc, Some(4.0), None);
        let card_drawn = plan.drawn_at().get("card").copied().expect("card reveal");
        let spiral_drawn = plan
            .drawn_at()
            .get("spiral")
            .copied()
            .expect("spiral reveal");
        assert!(card_drawn > 0.0, "card should have a positive reveal time");
        assert!(
            spiral_drawn > card_drawn,
            "spiral reveals after card: {spiral_drawn} <= {card_drawn}"
        );

        let clock = EffectClock::Replay {
            drawn_at: plan.drawn_at(),
        };
        let card_effect = doc.elements[0].style.effect.as_ref().expect("card effect");
        assert_eq!(
            effect_time_for("card", card_effect, &[], &clock, card_drawn + 0.39),
            None
        );
        let card_sample = effect_time_for("card", card_effect, &[], &clock, card_drawn + 0.4)
            .expect("card effect active at drawn_at + delay");
        assert!((card_sample.local_seconds - 0.0).abs() < 1e-4);
        let card_later = effect_time_for("card", card_effect, &[], &clock, card_drawn + 1.4)
            .expect("card effect running");
        assert!((card_later.local_seconds - 1.0).abs() < 1e-4);

        let spiral_effect = doc.elements[1]
            .style
            .effect
            .as_ref()
            .expect("spiral effect");
        assert_eq!(
            effect_time_for("spiral", spiral_effect, &[], &clock, spiral_drawn + 0.24),
            None
        );
        assert!(
            effect_time_for("spiral", spiral_effect, &[], &clock, spiral_drawn + 0.25).is_some(),
            "spiral effect starts at drawn_at + delay"
        );
    }
}
