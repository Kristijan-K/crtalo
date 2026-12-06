//! Turns a chart's plan into ordinary elements. Each part becomes the element it would be drawn as on
//! its own, placed in the chart's own coordinates. Charts ignore rotation, as timelines do.
use super::layout::{Plan, Shape};
use super::reveal;
use super::{Chart, Look, effective_look};
use crate::geometry::Point;
use crate::scene::{Align, Dash, Element, FillStyle, Style};

const ERROR: &str = "#e03131";

/// The elements a chart's plan draws. `reveal` (0 to 1) is how far through its replay the chart is: a
/// part is drawn as far as the replay has got with it, and a part not yet reached is left out. None draws
/// every part whole. A plan with no time at all is drawn whole whatever the reveal.
pub(super) fn children(
    owner: &Element,
    chart: &Chart,
    plan: &Plan,
    reveal: Option<f32>,
) -> Vec<Element> {
    let look = effective_look(owner, chart);
    let seconds = plan.seconds();
    let now = match reveal {
        Some(p) if seconds > 0.0 => Some(p.clamp(0.0, 1.0) * seconds),
        Some(_) => Some(f32::MAX),
        None => None,
    };
    plan.parts
        .iter()
        .enumerate()
        .filter_map(|(n, part)| {
            let drawn = match now {
                Some(t) => reveal::shape_at(part, t),
                None => Some(part.shape.clone()),
            };
            drawn.and_then(|shape| element_for(owner, look, n, shape))
        })
        .collect()
}

/// The elements a chart's plan draws, in the order a pen would trace them: axes first, then its
/// data as the clock reaches each part (so a bar chart goes category by category, bottom segment
/// to top), and the titles, axis titles and legend last. This is `grow`'s own chronology, with
/// nothing hidden; `children`'s insertion order serves ordinary rendering instead, built for
/// stable ids and stacking, not for a pen to follow.
pub(super) fn children_in_pen_order(owner: &Element, chart: &Chart, plan: &Plan) -> Vec<Element> {
    let look = effective_look(owner, chart);
    let mut order: Vec<usize> = (0..plan.parts.len()).collect();
    order.sort_by(|&a, &b| plan.parts[a].start.total_cmp(&plan.parts[b].start));
    order
        .into_iter()
        .filter_map(|n| element_for(owner, look, n, plan.parts[n].shape.clone()))
        .collect()
}

/// One child element for one part of a chart's plan, in the chart's own coordinates. `n` numbers it
/// within the chart, for a stable id.
fn element_for(owner: &Element, look: Look, n: usize, shape: Shape) -> Option<Element> {
    let backdrop = matches!(shape, Shape::Backdrop { .. });
    let made = match &shape {
        Shape::Box { rect, colour, fill } => Some(base(
            owner,
            n,
            "rect",
            *rect,
            box_style(look, colour, *fill),
        )),
        Shape::Backdrop { rect } => {
            let mut style = fill_only("auto", FillStyle::Solid);
            style.corner_radius = 3.0;
            Some(base(owner, n, "rect", *rect, style))
        }
        Shape::Poly {
            points,
            closed,
            stroke,
            width,
            dash,
            fill,
        } => {
            if points.len() < 2 {
                None
            } else {
                let (lo, hi) = bounds(points);
                let fill = fill
                    .as_ref()
                    .map(|(colour, style)| (colour.as_str(), look_fill(look, *style)));
                // Under the hand look, a closed filled shape's outline is traced in its own colour,
                // as a bar's is, so a pie or donut slice is no different: its clean-look white
                // separator becomes the slice's own colour instead. A line or an open area keeps its
                // own stroke colour either way, since that stroke already is the colour of the series.
                let stroke = match (look, closed, fill) {
                    (Look::Hand, true, Some((colour, _))) => colour,
                    _ => stroke.as_str(),
                };
                let mut e = base(
                    owner,
                    n,
                    if !closed && points.len() == 2 {
                        "line"
                    } else {
                        "freehand"
                    },
                    [lo[0], lo[1], hi[0], hi[1]],
                    outline(stroke, *width, *dash, fill),
                );
                e.points = points
                    .iter()
                    .map(|p| [p[0] - lo[0], p[1] - lo[1]])
                    .collect();
                e.closed = *closed;
                Some(e)
            }
        }
        Shape::Dot {
            centre,
            radius,
            colour,
        } => {
            let rect = [
                centre[0] - radius,
                centre[1] - radius,
                centre[0] + radius,
                centre[1] + radius,
            ];
            let style = Style {
                stroke: colour.clone(),
                fill: colour.clone(),
                stroke_width: 1.0,
                corner_radius: 0.0,
                ..Style::default()
            };
            Some(base(owner, n, "ellipse", rect, style))
        }
        Shape::Text {
            rect,
            text,
            size,
            align,
            colour,
        } => {
            let mut e = base(
                owner,
                n,
                "text",
                *rect,
                text_style(*size, *align, colour.as_deref()),
            );
            e.label = Some(text.clone());
            Some(e)
        }
    };
    made.map(|mut e| {
        if look == Look::Hand && !backdrop {
            e.hand = owner.hand;
            e.brush = owner.brush;
        }
        e
    })
}

/// The card drawn in place of a chart that does not parse, or is linked to a missing table.
pub(super) fn error_card(owner: &Element, message: &str) -> Vec<Element> {
    let (w, h) = (owner.w, owner.h);
    let frame = base(
        owner,
        0,
        "rect",
        [0.0, 0.0, w, h],
        outline(ERROR, 1.0, Dash::Solid, None),
    );
    let text = format!("Chart error: {message}");
    let rect = [12.0, 12.0, (w - 12.0).max(24.0), (h - 12.0).max(24.0)];
    let mut label = base(
        owner,
        1,
        "text",
        rect,
        text_style(14.0, Align::Left, Some(ERROR)),
    );
    label.label = Some(text);
    vec![frame, label]
}

/// A bar's outline under the hand look: its series colour, a little heavier than a hairline. The pen traces
/// it, then lays the bar's fill, before it moves on to the next bar. The clean look draws no outline.
const BAR_OUTLINE: f32 = 1.2;

fn box_style(look: Look, colour: &str, fill: FillStyle) -> Style {
    match look {
        Look::Clean => fill_only(colour, FillStyle::Solid),
        Look::Hand => Style {
            stroke: colour.into(),
            stroke_width: BAR_OUTLINE,
            ..fill_only(colour, fill)
        },
    }
}

/// Fills are solid under a clean look, whatever the series asked for.
fn look_fill(look: Look, fill: FillStyle) -> FillStyle {
    match look {
        Look::Clean => FillStyle::Solid,
        Look::Hand => fill,
    }
}

/// A child element at a local box, numbered within its chart.
fn base(owner: &Element, n: usize, kind: &str, [l, t, r, b]: [f32; 4], style: Style) -> Element {
    Element {
        id: format!("{}::ch{n}", owner.id),
        kind: kind.into(),
        x: owner.x + l,
        y: owner.y + t,
        w: r - l,
        h: b - t,
        style: Style {
            opacity: owner.style.opacity,
            ..style
        },
        ..Element::default()
    }
}

fn bounds(points: &[Point]) -> (Point, Point) {
    points
        .iter()
        .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        })
}

fn fill_only(colour: &str, fill: FillStyle) -> Style {
    Style {
        stroke: "transparent".into(),
        fill: colour.into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        fill_style: fill,
        ..Style::default()
    }
}

fn outline(stroke: &str, width: f32, dash: Dash, fill: Option<(&str, FillStyle)>) -> Style {
    let (fill, fill_style) = match fill {
        Some((colour, style)) => (colour.to_owned(), style),
        None => ("transparent".to_owned(), FillStyle::None),
    };
    Style {
        stroke: stroke.into(),
        fill,
        stroke_width: width,
        corner_radius: 0.0,
        dash,
        fill_style,
        ..Style::default()
    }
}

fn text_style(size: f32, align: Align, colour: Option<&str>) -> Style {
    Style {
        stroke: "auto".into(),
        fill: "transparent".into(),
        stroke_width: 0.0,
        font_size: Some(size),
        align: Some(align),
        text_color: colour.map(str::to_owned),
        ..Style::default()
    }
}
