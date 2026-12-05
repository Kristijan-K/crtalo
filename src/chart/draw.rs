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
    let mut out: Vec<Element> = Vec::new();
    for (n, part) in plan.parts.iter().enumerate() {
        let drawn = match now {
            Some(t) => reveal::shape_at(part, t),
            None => Some(part.shape.clone()),
        };
        let Some(shape) = drawn else {
            continue;
        };
        let made = match &shape {
            Shape::Box { rect, colour, fill } => Some(base(
                owner,
                n,
                "rect",
                *rect,
                box_style(look, colour, *fill),
            )),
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
        if let Some(mut e) = made {
            if look == Look::Hand {
                e.hand = owner.hand;
                e.brush = owner.brush;
            }
            out.push(e);
        }
    }
    out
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
