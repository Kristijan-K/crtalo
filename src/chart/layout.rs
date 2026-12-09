//! Where everything in a chart goes. `plan` works out the scales, the "nice" ticks, the legend and
//! every shape, in the element's own coordinates, as plain data. `draw` turns that into ordinary
//! elements. The plan depends only on the source and the box, so a replay that is part way through
//! never moves anything.
use super::{Axis, Chart, Kind, Labels, Legend, Stack, slug};
use crate::geometry::Point;
use crate::scene::{Align, Dash, FillStyle};
use std::collections::BTreeSet;

/// The gap between the box and the chart's content.
pub const PAD: f32 = 12.0;
const TITLE_H: f32 = 22.0;
const SUBTITLE_H: f32 = 18.0;
/// One line of text, as tall as a tick or a category label.
pub const ROW_H: f32 = 18.0;
const TITLE_SIZE: f32 = 16.0;
const SUBTITLE_SIZE: f32 = 12.0;
const TEXT_SIZE: f32 = 12.0;
const TICK_SIZE: f32 = 11.0;
const SWATCH: f32 = 10.0;
const ENTRY_GAP: f32 = 18.0;
/// The least height a label written inside a stacked segment needs: one line of the tick text, with room to spare.
const LABEL_FIT: f32 = 16.0;
const GRID: &str = "#dee2e6";
const AXIS: &str = "#495057";
const WHITE: &str = "#ffffff";
/// Samples per function: about two per pixel of width, within these bounds.
const MIN_SAMPLES: usize = 32;
const MAX_SAMPLES: usize = crate::chart::MAX_SAMPLES;
/// The widest a slice or axis step may make the plan (a guard against silly steps).
const MAX_TICKS: usize = 1_000;
/// Tick values beyond this many steps from zero are not drawn: the arithmetic would lose the step.
const TICK_LIMIT: f64 = 1e15;
/// The most decimal places a number label is written with.
const MAX_DECIMALS: usize = 15;

/// The axis range and its tick values. `share` maps a value into 0..1 along the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub lo: f64,
    pub hi: f64,
    pub log: bool,
}

impl Scale {
    /// Where a value sits as a fraction of the axis. NaN when a log axis cannot show it.
    pub fn share(&self, v: f64) -> f64 {
        if self.log {
            if v <= 0.0 {
                return f64::NAN;
            }
            (v.log10() - self.lo.log10()) / (self.hi.log10() - self.lo.log10())
        } else {
            (v - self.lo) / (self.hi - self.lo)
        }
    }
}

/// The tick values of a range, rounded to 1-2-5 steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticks {
    pub lo: f64,
    pub hi: f64,
    pub values: Vec<f64>,
    pub step: f64,
}

/// Rounds to 1-2-5 × 10^n steps covering lo..hi, with about `target` steps. A range that cannot be
/// stepped, or whose ticks would sit more than 1e15 steps from zero, gets no tick values, so the
/// axis keeps its range and draws no labels.
pub fn nice_ticks(lo: f64, hi: f64, target: usize) -> Ticks {
    let target = target.max(1) as f64;
    let (mut lo, mut hi) = if hi > lo { (lo, hi) } else { widen(lo, hi) };
    let mut raw = (hi - lo) / target;
    if !(raw.is_finite() && raw > 0.0) {
        (lo, hi) = widen(lo, hi);
        raw = (hi - lo) / target;
    }
    let step = nice_step(raw);
    if !(step.is_finite() && step > 0.0) {
        return Ticks {
            lo,
            hi,
            values: Vec::new(),
            step: 0.0,
        };
    }
    let first = (lo / step).floor();
    let last = (hi / step).ceil();
    if !(first.abs() < TICK_LIMIT && last.abs() < TICK_LIMIT) {
        return Ticks {
            lo,
            hi,
            values: Vec::new(),
            step,
        };
    }
    let last = last.min(first + MAX_TICKS as f64);
    let values = (first as i64..=last as i64)
        .map(|k| round(k as f64 * step))
        .collect();
    Ticks {
        lo: round(first * step),
        hi: round(last * step),
        values,
        step,
    }
}

/// The 1-2-5 step just above a raw step size. The raw size must be positive and finite.
fn nice_step(raw: f64) -> f64 {
    let magnitude = 10f64.powf(raw.log10().floor());
    let norm = raw / magnitude;
    let factor = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    magnitude * factor
}

/// Widens a flat or unusable range by a tenth of its size (by one when it sits at zero), so that it can be stepped.
fn widen(lo: f64, hi: f64) -> (f64, f64) {
    let size = lo.abs().max(hi.abs());
    let pad = if size.is_finite() && size > 1e-300 {
        size * 0.1
    } else {
        1.0
    };
    (lo - pad, hi + pad)
}

fn round(v: f64) -> f64 {
    let scaled = v * 1e9;
    if scaled.is_finite() {
        scaled.round() / 1e9
    } else {
        v
    }
}

/// The scale and tick values of one value axis. Its own min and max win over the data's range.
/// A log axis puts ticks at powers of ten.
pub fn axis_scale(axis: &Axis, lo: f64, hi: f64) -> (Scale, Vec<f64>, f64) {
    if axis.log {
        // The limits keep the decades within 1e-12 to 1e300, so a silly range cannot make billions of ticks.
        // Not clamp: a NaN minimum must fall back to the bound rather than stay NaN.
        #[allow(clippy::manual_clamp)]
        let lo = axis.min.unwrap_or(lo).max(1e-12).min(1e299);
        let hi = axis.max.unwrap_or(hi).max(lo * 10.0).min(1e300);
        let first = lo.log10().floor() as i32;
        let last = hi.log10().ceil() as i32;
        let values = (first..=last).map(|k| 10f64.powi(k)).collect();
        let scale = Scale {
            lo: 10f64.powi(first),
            hi: 10f64.powi(last),
            log: true,
        };
        return (scale, values, 10.0);
    }
    let (lo, hi) = bound_range(axis, lo, hi);
    let ticks = nice_ticks(axis.min.unwrap_or(lo), axis.max.unwrap_or(hi), 5);
    let scale = Scale {
        lo: axis.min.unwrap_or(ticks.lo),
        hi: axis.max.unwrap_or(ticks.hi),
        log: false,
    };
    let values = ticks
        .values
        .iter()
        .copied()
        .filter(|v| *v >= scale.lo - 1e-9 && *v <= scale.hi + 1e-9)
        .collect();
    (scale, values, ticks.step)
}

/// The data's range as an axis with user bounds sees it. A minimum at or above the data's top, or a
/// maximum at or below its bottom, would leave the axis with no range (or an inverted one), so the far
/// end moves out by a tenth of the bound (at least one). The bound itself stays the end it sets.
fn bound_range(axis: &Axis, lo: f64, hi: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (lo, hi);
    if let Some(min) = axis.min.filter(|min| *min >= hi) {
        hi = min + (min.abs() * 0.1).max(1.0);
    }
    if let Some(max) = axis.max.filter(|max| *max <= lo) {
        lo = max - (max.abs() * 0.1).max(1.0);
    }
    (lo, hi)
}

/// Ticks at every multiple of `step` inside from..to, for a plot's x axis. A step that is not
/// positive, or a range more than 1e15 steps from zero, gets no ticks.
fn stepped(from: f64, to: f64, step: f64) -> (Scale, Vec<f64>, f64) {
    let scale = Scale {
        lo: from,
        hi: to,
        log: false,
    };
    if !(step.is_finite() && step > 0.0) {
        return (scale, Vec::new(), step);
    }
    let first = (from / step).ceil();
    let last = (to / step).floor();
    if !(first.abs() < TICK_LIMIT && last.abs() < TICK_LIMIT) || last < first {
        return (scale, Vec::new(), step);
    }
    let last = last.min(first + MAX_TICKS as f64);
    let values = (first as i64..=last as i64)
        .map(|k| round(k as f64 * step))
        .filter(|v| *v >= from && *v <= to)
        .collect();
    (scale, values, step)
}

/// Formats a tick: a number pattern such as `0`, `0.0`, `#,##0`, `€0.00` or `0%` (the characters
/// after the digits are added as they are, so `0k` writes k). Without a pattern the decimals
/// follow the step.
pub fn format_number(v: f64, pattern: Option<&str>, step: f64) -> String {
    let Some(pattern) = pattern else {
        return trim_minus(format!("{v:.decimals$}", decimals = step_decimals(step)));
    };
    let start = pattern.find(['0', '#']).unwrap_or(pattern.len());
    let (prefix, rest) = pattern.split_at(start);
    let end = rest
        .find(|c: char| !"0#,.".contains(c))
        .unwrap_or(rest.len());
    let (digits, suffix) = rest.split_at(end);
    let decimals = digits
        .split_once('.')
        .map_or(0, |(_, d)| d.len())
        .min(MAX_DECIMALS);
    let body = trim_minus(format!("{:.*}", decimals, v));
    let body = if digits.contains(',') {
        group(&body)
    } else {
        body
    };
    format!("{prefix}{body}{suffix}")
}

/// The decimals ticks are written with: those of the step, up to three places, so 1.57 reads with two. A
/// step too fine for that gets as many places as it needs.
fn step_decimals(step: f64) -> usize {
    if !(step.is_finite() && step > 0.0) {
        return 0;
    }
    for d in 0..=3 {
        let scaled = step * 10f64.powi(d);
        if (scaled - scaled.round()).abs() <= 1e-9 * scaled.max(1.0) {
            return d as usize;
        }
    }
    if step >= 1.0 {
        2
    } else {
        ((-step.log10()).ceil() as usize).min(MAX_DECIMALS)
    }
}

/// Drops a minus sign from a zero, so -0.0 prints as 0.
fn trim_minus(text: String) -> String {
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// Puts thousands separators in the whole part of a formatted number.
fn group(text: &str) -> String {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (rest, None),
    };
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match fraction {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

/// The estimated width of one line of text, in the element's units.
pub fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.6
}

/// Places items in rows across `width`. Returns each item's top-left corner and the height of the rows.
pub fn flow(widths: &[f32], width: f32, row: f32) -> (Vec<Point>, f32) {
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut out = Vec::new();
    for w in widths {
        if x > 0.0 && x + w > width {
            x = 0.0;
            y += row;
        }
        out.push([x, y]);
        x += w;
    }
    let height = if widths.is_empty() { 0.0 } else { y + row };
    (out, height)
}

/// The rectangle that a chart's content is laid out in: `l, t, r, b` in the element's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Frame {
    fn w(&self) -> f32 {
        self.r - self.l
    }

    fn h(&self) -> f32 {
        self.b - self.t
    }
}

/// One thing to draw, in the element's own coordinates. The replay draws it from `start` to `end`
/// seconds (see `Reveal`). A part with `end == start` is complete the moment it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub start: f32,
    pub end: f32,
    pub reveal: Reveal,
    pub shape: Shape,
}

/// How a part is drawn while its window is open.
#[derive(Clone, Debug, PartialEq)]
pub enum Reveal {
    /// Whole from its start. With a window of its own, the pen rests on its place meanwhile.
    Pop,
    /// Traced along its points, by their length.
    Trace,
    /// A filled area, cut off at the head of its top edge, which is the points given here.
    Sweep(Vec<Point>),
    /// A filled box that grows out of one of its edges.
    Rise(Grow),
}

/// The edge a box grows out of: a bar rises from its baseline, or falls from the zero line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grow {
    Up,
    Down,
    Right,
    Left,
}

/// The phases of a replay, in order: the axes, the data, then the titles and the legend.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Axes,
    Data,
    Labels,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A filled rectangle without an outline.
    Box {
        rect: [f32; 4],
        colour: String,
        fill: FillStyle,
    },
    /// An opaque, theme-aware surface under a line's value label.
    Backdrop { rect: [f32; 4] },
    /// An open or closed line, optionally filled.
    Poly {
        points: Vec<Point>,
        closed: bool,
        stroke: String,
        width: f32,
        dash: Dash,
        fill: Option<(String, FillStyle)>,
    },
    /// A filled circle.
    Dot {
        centre: Point,
        radius: f32,
        colour: String,
    },
    /// One line of text in a box.
    Text {
        rect: [f32; 4],
        text: String,
        size: f32,
        align: Align,
        colour: Option<String>,
    },
}

/// A data point that callouts, pins and arrows can attach to. `point` is its anchor, `rect` its area.
#[derive(Clone, Debug, PartialEq)]
pub struct Datum {
    pub id: String,
    pub point: Point,
    pub rect: [f32; 4],
    /// The datum's value as the hover shows it.
    pub value: String,
}

/// Seconds the axes take to draw, before the data. A pie has no axes.
const AXES_SECONDS: f32 = 0.6;
/// Seconds the data takes for each category, and at most `DATA_MAX_SECONDS` in all.
const CATEGORY_SECONDS: f32 = 0.25;
const DATA_MAX_SECONDS: f32 = 4.0;
/// Seconds a scatter takes to pop its points in, whatever their number.
const SCATTER_SECONDS: f32 = 1.5;
/// The share of a plot's time that one of its points takes. A function takes one whole share.
const POINT_WEIGHT: f32 = 0.25;
/// Seconds the titles, the axis titles and the legend take to appear, after the data.
const LABELS_SECONDS: f32 = 0.4;

/// A chart laid out in its own coordinates, with the data points it has and how long each phase of
/// its replay takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub parts: Vec<Part>,
    pub datums: Vec<Datum>,
    /// Line value labels are painted after all data, even when a later series crosses them.
    pub(super) value_labels: Vec<Part>,
    pub(super) axes: f32,
    pub(super) data: f32,
    pub(super) labels: f32,
}

/// Seconds the data takes to draw: a quarter second for each category, four at most. A scatter takes
/// 1.5 s whatever its size. A plot's time is shared by its functions and points.
fn data_seconds(chart: &Chart) -> f32 {
    match chart.kind {
        Kind::Scatter if chart.xs.is_empty() => 0.0,
        Kind::Scatter => SCATTER_SECONDS,
        Kind::Plot => plot_weight(chart).min(DATA_MAX_SECONDS),
        _ => (CATEGORY_SECONDS * chart.categories.len() as f32).min(DATA_MAX_SECONDS),
    }
}

/// A plot's whole share of time: each function is one share, and each point is `POINT_WEIGHT` of one.
fn plot_weight(chart: &Chart) -> f32 {
    chart.functions.len() as f32 + POINT_WEIGHT * chart.points.len() as f32
}

/// A straight run of the axes or gridlines, traced in turn during the axes phase.
struct Line {
    points: Vec<Point>,
    colour: &'static str,
    width: f32,
}

impl Plan {
    /// How long the whole replay of the chart takes, in seconds.
    pub fn seconds(&self) -> f32 {
        self.axes + self.data + self.labels
    }

    /// The time, in seconds, at which a share (0 to 1) of a phase is reached.
    fn when(&self, phase: Phase, share: f32) -> f32 {
        let (start, len) = match phase {
            Phase::Axes => (0.0, self.axes),
            Phase::Data => (self.axes, self.data),
            Phase::Labels => (self.axes + self.data, self.labels),
        };
        start + len * share.clamp(0.0, 1.0)
    }

    /// The window of a span of a phase, from one share to another, in seconds.
    fn span(&self, phase: Phase, from: f32, to: f32) -> (f32, f32) {
        (self.when(phase, from), self.when(phase, to))
    }

    /// A part that appears whole at `at` seconds.
    fn push(&mut self, at: f32, shape: Shape) {
        self.grow(at, at, Reveal::Pop, shape);
    }

    /// A part drawn from `start` to `end` seconds, as `reveal` says.
    fn grow(&mut self, start: f32, end: f32, reveal: Reveal, shape: Shape) {
        if finite_shape(&shape) {
            self.parts.push(Part {
                start,
                end,
                reveal,
                shape,
            });
        }
    }

    /// One line of text that appears at `at` seconds.
    fn text(&mut self, at: f32, rect: [f32; 4], text: &str, size: f32, align: Align) {
        self.push(
            at,
            Shape::Text {
                rect,
                text: text.to_owned(),
                size,
                align,
                colour: None,
            },
        );
    }

    /// Put a small surface behind a line value. Both appear together in grow replay. Deferring
    /// them keeps later series from painting across the value in the final picture.
    fn line_value(&mut self, at: f32, rect: [f32; 4], text: &str) {
        let parts = [
            Shape::Backdrop { rect },
            Shape::Text {
                rect,
                text: text.to_owned(),
                size: TICK_SIZE,
                align: Align::Center,
                colour: None,
            },
        ];
        for shape in parts {
            if finite_shape(&shape) {
                self.value_labels.push(Part {
                    start: at,
                    end: at,
                    reveal: Reveal::Pop,
                    shape,
                });
            }
        }
    }

    /// The axes and gridlines, each traced in turn through the axes phase.
    fn trace_axes(&mut self, lines: Vec<Line>) {
        let total = lines.len().max(1) as f32;
        for (k, line) in lines.into_iter().enumerate() {
            let (start, end) = self.span(Phase::Axes, k as f32 / total, (k + 1) as f32 / total);
            self.grow(
                start,
                end,
                Reveal::Trace,
                Shape::Poly {
                    points: line.points,
                    closed: false,
                    stroke: line.colour.to_owned(),
                    width: line.width,
                    dash: Dash::Solid,
                    fill: None,
                },
            );
        }
    }
}

/// Where a legend sits: its top-left corner and each entry's offset from it.
struct Placed {
    at: Point,
    offsets: Vec<Point>,
}

pub fn plan(chart: &Chart, w: f32, h: f32) -> Plan {
    let mut plan = Plan::default();
    let mut frame = Frame {
        l: PAD,
        t: PAD,
        r: w - PAD,
        b: h - PAD,
    };
    if frame.w() < 40.0 || frame.h() < 40.0 {
        return plan;
    }
    plan.axes = if chart.kind.is_pie() {
        0.0
    } else {
        AXES_SECONDS
    };
    plan.data = data_seconds(chart);
    plan.labels = LABELS_SECONDS;
    title_block(chart, &mut plan, &mut frame);
    let items = legend_items(chart);
    let placed = reserve_legend(chart, &items, &mut frame);
    if frame.w() < 40.0 || frame.h() < 40.0 {
        // A long legend can leave too little room for the chart, so the box draws nothing.
        return Plan::default();
    }
    match chart.kind {
        Kind::Pie | Kind::Donut => pie(chart, &mut plan, frame),
        Kind::Scatter | Kind::Plot => numeric(chart, &mut plan, frame),
        Kind::Bar | Kind::Line | Kind::Area => cartesian(chart, &mut plan, frame),
    }
    plan.parts.append(&mut plan.value_labels);
    if let Some(placed) = placed {
        for ((name, colour), offset) in items.iter().zip(&placed.offsets) {
            let (x, y) = (placed.at[0] + offset[0], placed.at[1] + offset[1]);
            // The legend appears in the middle of the labels phase.
            let at = plan.when(Phase::Labels, 0.5);
            plan.push(
                at,
                Shape::Box {
                    rect: [x, y + 4.0, x + SWATCH, y + 4.0 + SWATCH],
                    colour: colour.clone(),
                    fill: FillStyle::Solid,
                },
            );
            let width = text_width(name, TEXT_SIZE) + 8.0;
            plan.text(
                at,
                [x + SWATCH + 6.0, y, x + SWATCH + 6.0 + width, y + ROW_H],
                name,
                TEXT_SIZE,
                Align::Left,
            );
        }
    }
    plan.datums.retain(|d| finite_point(d.point));
    unique_ids(&mut plan.datums);
    plan
}

/// Whether a point has two real coordinates.
fn finite_point(p: Point) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

/// Whether every coordinate of a shape is a real number. Shapes that are not are never drawn.
fn finite_shape(shape: &Shape) -> bool {
    match shape {
        Shape::Box { rect, .. } | Shape::Backdrop { rect } | Shape::Text { rect, .. } => {
            rect.iter().all(|v| v.is_finite())
        }
        Shape::Poly { points, .. } => points.iter().all(|p| finite_point(*p)),
        Shape::Dot { centre, radius, .. } => finite_point(*centre) && radius.is_finite(),
    }
}

/// Gives each data point its own id. A repeated id gets -2, -3 and so on, so a mark or arrow names one point.
fn unique_ids(datums: &mut [Datum]) {
    let original: BTreeSet<String> = datums.iter().map(|d| d.id.clone()).collect();
    let mut used = BTreeSet::new();
    for d in datums.iter_mut() {
        if used.insert(d.id.clone()) {
            continue;
        }
        let base = d.id.clone();
        let fresh = (2..)
            .map(|k| format!("{base}-{k}"))
            .find(|c| !original.contains(c) && !used.contains(c));
        if let Some(fresh) = fresh {
            used.insert(fresh.clone());
            d.id = fresh;
        }
    }
}

fn title_block(chart: &Chart, plan: &mut Plan, frame: &mut Frame) {
    let at = plan.when(Phase::Labels, 0.0);
    if let Some(title) = &chart.title {
        let rect = [frame.l, frame.t, frame.r, frame.t + TITLE_H];
        plan.text(at, rect, title, TITLE_SIZE, Align::Left);
        frame.t += TITLE_H;
    }
    if let Some(subtitle) = &chart.subtitle {
        let rect = [frame.l, frame.t, frame.r, frame.t + SUBTITLE_H];
        plan.text(at, rect, subtitle, SUBTITLE_SIZE, Align::Left);
        frame.t += SUBTITLE_H;
    }
}

/// The legend's entries: a pie's slices, a plot's labelled functions, or each visible series.
fn legend_items(chart: &Chart) -> Vec<(String, String)> {
    if chart.kind.is_pie() {
        return chart
            .categories
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), chart.colour(i)))
            .collect();
    }
    if chart.kind == Kind::Plot {
        return chart
            .functions
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                f.label
                    .clone()
                    .map(|name| (name, f.colour.clone().unwrap_or_else(|| chart.colour(i))))
            })
            .collect();
    }
    chart
        .visible()
        .into_iter()
        .map(|s| {
            let name = chart.series[s].name.clone();
            let label = if chart.style(&name).is_some_and(|st| st.right) {
                format!("{name} (right)")
            } else {
                name
            };
            (label, chart.series_colour(s))
        })
        .collect()
}

/// The series a legend entry under `world` (local to the chart's box) names: None outside every
/// entry, or on a chart whose legend does not list series (a pie or a plot). Reuses the exact
/// shapes `plan` draws, so a hit always matches what is on screen.
pub fn legend_hit(chart: &Chart, w: f32, h: f32, world: [f32; 2]) -> Option<String> {
    if chart.kind.is_pie() || chart.kind == Kind::Plot {
        return None;
    }
    let names: BTreeSet<String> = chart
        .visible()
        .into_iter()
        .map(|s| chart.series[s].name.clone())
        .collect();
    plan(chart, w, h)
        .parts
        .into_iter()
        .find_map(|part| match part.shape {
            Shape::Text { rect, text, .. } if names.contains(&text) => (world[0] >= rect[0]
                && world[0] <= rect[2]
                && world[1] >= rect[1]
                && world[1] <= rect[3])
                .then_some(text),
            _ => None,
        })
}

/// Which axis's title text a world point (local to the chart's box) lands on, and the box it
/// draws in: `"x_title"` or `"y_title"`, the same keys `chart_source`'s `SetOption` takes.
/// None if neither axis has a title there, or the point misses both.
pub fn axis_title_hit(
    chart: &Chart,
    w: f32,
    h: f32,
    world: [f32; 2],
) -> Option<(&'static str, [f32; 4])> {
    let inside = |rect: [f32; 4]| {
        world[0] >= rect[0] && world[0] <= rect[2] && world[1] >= rect[1] && world[1] <= rect[3]
    };
    plan(chart, w, h)
        .parts
        .into_iter()
        .find_map(|part| match part.shape {
            Shape::Text { rect, text, .. } if inside(rect) => {
                if chart.y.title.as_deref() == Some(text.as_str()) {
                    Some(("y_title", rect))
                } else if chart.x.title.as_deref() == Some(text.as_str()) {
                    Some(("x_title", rect))
                } else {
                    None
                }
            }
            _ => None,
        })
}

/// Reserves room for the legend at its position and says where its entries go.
fn reserve_legend(chart: &Chart, items: &[(String, String)], frame: &mut Frame) -> Option<Placed> {
    let mode = match chart.legend {
        Legend::Auto if chart.kind.is_pie() => Legend::Right,
        Legend::Auto if items.len() > 1 => Legend::Bottom,
        Legend::Auto => Legend::Off,
        set => set,
    };
    if items.is_empty() || mode == Legend::Off {
        return None;
    }
    let widths: Vec<f32> = items
        .iter()
        .map(|(name, _)| SWATCH + 6.0 + text_width(name, TEXT_SIZE) + 8.0 + ENTRY_GAP / 2.0)
        .collect();
    Some(match mode {
        Legend::Right => {
            let column = widths.iter().copied().fold(0.0, f32::max);
            frame.r -= column + PAD;
            Placed {
                at: [frame.r + PAD, frame.t],
                offsets: (0..items.len()).map(|i| [0.0, i as f32 * ROW_H]).collect(),
            }
        }
        Legend::Top => {
            let (offsets, height) = flow(&widths, frame.w(), ROW_H);
            let at = [frame.l, frame.t];
            frame.t += height + 6.0;
            Placed { at, offsets }
        }
        Legend::Bottom | Legend::Auto | Legend::Off => {
            let (offsets, height) = flow(&widths, frame.w(), ROW_H);
            frame.b -= height + 6.0;
            Placed {
                at: [frame.l, frame.b + 6.0],
                offsets,
            }
        }
    })
}

/// The values of each visible series, as shares of 100 when the chart is a percent stack.
fn plotted(chart: &Chart, visible: &[usize]) -> Vec<Vec<Option<f64>>> {
    let raw: Vec<Vec<Option<f64>>> = visible
        .iter()
        .map(|&s| chart.series[s].values.clone())
        .collect();
    if chart.stack != Stack::Percent {
        return raw;
    }
    let totals = totals(&raw, chart.categories.len());
    raw.iter()
        .map(|column| {
            column
                .iter()
                .enumerate()
                .map(|(c, v)| v.and_then(|v| (totals[c] > 0.0).then(|| v / totals[c] * 100.0)))
                .collect()
        })
        .collect()
}

/// The sum of the positive values in each category.
fn totals(columns: &[Vec<Option<f64>>], rows: usize) -> Vec<f64> {
    (0..rows)
        .map(|c| {
            columns
                .iter()
                .filter_map(|column| column.get(c).copied().flatten())
                .filter(|v| *v > 0.0)
                .sum()
        })
        .collect()
}

/// A datum's value as the hover shows it: its number, or `no value` for a gap.
fn value_text(value: Option<f64>) -> String {
    value.map_or_else(|| "no value".to_owned(), label_text)
}

/// The text of a value label: the value, or with percent labels its share of the category's total.
fn value_text_label(labels: Labels, v: f64, total: f64) -> String {
    match labels {
        Labels::Percent => format!("{:.0}%", v / total.max(f64::MIN_POSITIVE) * 100.0),
        _ => label_text(v),
    }
}

/// A number written for a value label: whole numbers without decimals, others to two places.
fn label_text(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        let text = format!("{v:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn tick_labels(values: &[f64], format: Option<&str>, step: f64) -> Vec<String> {
    values
        .iter()
        .map(|v| format_number(*v, format, step))
        .collect()
}

/// The widest of some texts, in the element's units.
fn widest(texts: &[String], size: f32) -> f32 {
    texts
        .iter()
        .map(|t| text_width(t, size))
        .fold(0.0, f32::max)
}

/// Bar, line and area charts: categories along one side, values along the other.
fn cartesian(chart: &Chart, plan: &mut Plan, mut frame: Frame) {
    let horizontal = chart.kind == Kind::Bar && chart.horizontal;
    let (value_axis, cat_axis) = if horizontal {
        (&chart.x, &chart.y)
    } else {
        (&chart.y, &chart.x)
    };
    let visible = chart.visible();
    let rows = chart.categories.len();
    // A series with its own `trace` word draws as a different kind than the chart's; one on `axis
    // right` (vertical charts only) is scaled on y2 instead of y. Either makes it an overlay, drawn
    // after the main group once it has settled. A plain series keeps the old, single-group behaviour.
    let right_of = |s: usize| -> bool {
        !horizontal
            && chart
                .style(&chart.series[s].name)
                .is_some_and(|st| st.right)
    };
    let trace_of = |s: usize| -> Kind {
        match chart
            .style(&chart.series[s].name)
            .and_then(|st| st.trace.as_deref())
        {
            Some("bar") => Kind::Bar,
            Some("line") => Kind::Line,
            Some("area") => Kind::Area,
            _ => chart.kind,
        }
    };
    let main: Vec<usize> = visible
        .iter()
        .copied()
        .filter(|&s| trace_of(s) == chart.kind && !right_of(s))
        .collect();
    let overlay: Vec<(usize, Kind, bool)> = visible
        .iter()
        .copied()
        .filter(|&s| !(trace_of(s) == chart.kind && !right_of(s)))
        .map(|s| (s, trace_of(s), right_of(s)))
        .collect();
    let columns = plotted(chart, &main);
    let include_zero = matches!(chart.kind, Kind::Bar | Kind::Area);
    let (mut lo, mut hi) = if include_zero {
        (0.0, 0.0)
    } else {
        (f64::MAX, f64::MIN)
    };
    if chart.stack == Stack::Percent {
        (lo, hi) = (0.0, 100.0);
    } else if chart.stack != Stack::Off {
        let positive = totals(&columns, rows);
        hi = positive.iter().copied().fold(hi, f64::max);
        for c in 0..rows {
            let negative: f64 = columns
                .iter()
                .filter_map(|col| col.get(c).copied().flatten())
                .filter(|v| *v < 0.0)
                .sum();
            lo = lo.min(negative);
        }
    } else {
        for v in columns.iter().flatten().flatten() {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    if lo > hi || !lo.is_finite() || !hi.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    let percent = chart.stack == Stack::Percent;
    let format = value_axis
        .format
        .clone()
        .or(percent.then(|| "0%".to_owned()));
    let (scale, values, step) = axis_scale(value_axis, lo, hi);
    let labels = tick_labels(&values, format.as_deref(), step);
    let tick_w = widest(&labels, TICK_SIZE);
    let cat_names = chart.categories.clone();
    let cat_w = widest(&cat_names, TEXT_SIZE);

    // The right axis (y2): the series that read it, their range, and its ticks. Only a vertical chart
    // draws one, since `right_of` is always false for a horizontal bar.
    let right_idxs: Vec<usize> = overlay
        .iter()
        .filter(|(_, _, right)| *right)
        .map(|&(s, _, _)| s)
        .collect();
    let right_axis_active = !right_idxs.is_empty();
    let right_zero = overlay
        .iter()
        .any(|(_, kind, right)| *right && matches!(kind, Kind::Bar | Kind::Area));
    let (mut rlo, mut rhi) = if right_zero {
        (0.0, 0.0)
    } else {
        (f64::MAX, f64::MIN)
    };
    for &s in &right_idxs {
        for v in chart.series[s].values.iter().flatten() {
            rlo = rlo.min(*v);
            rhi = rhi.max(*v);
        }
    }
    if rlo > rhi || !rlo.is_finite() || !rhi.is_finite() {
        (rlo, rhi) = (0.0, 1.0);
    }
    let (right_scale, right_values, right_step) = axis_scale(&chart.y2, rlo, rhi);
    let right_labels = tick_labels(&right_values, chart.y2.format.as_deref(), right_step);
    let right_tick_w = widest(&right_labels, TICK_SIZE);

    // The band above the plot holds the axis title that sits at the top (the y title, or the category title of a
    // horizontal chart). It is reserved when a title, a subtitle or that axis title is there, so the top tick
    // label never reaches the title. Untitled charts keep the whole box for the plot.
    let title_top = frame.t;
    let top_title = if horizontal {
        &cat_axis.title
    } else {
        &value_axis.title
    };
    if chart.title.is_some()
        || chart.subtitle.is_some()
        || top_title.is_some()
        || (right_axis_active && chart.y2.title.is_some())
    {
        frame.t += ROW_H;
    }
    // Room for the tick labels, the category labels and the axis titles.
    let mut below = 0.0;
    if horizontal {
        if rows > 0 {
            frame.l += cat_w + 8.0;
        }
        if !labels.is_empty() {
            below += ROW_H;
        }
        if value_axis.title.is_some() {
            below += ROW_H;
        }
    } else {
        if !labels.is_empty() {
            frame.l += tick_w + 8.0;
        }
        if rows > 0 {
            below += ROW_H;
        }
        if cat_axis.title.is_some() {
            below += ROW_H;
        }
    }
    if right_axis_active {
        frame.r -= right_tick_w + 8.0;
    }
    frame.b -= below + 4.0;
    let value_row = frame.b + 4.0;
    let cat_row = frame.b + 4.0;

    let n = rows.max(1) as f32;
    let cat_centre = |c: usize| -> f32 {
        let share = (c as f32 + 0.5) / n;
        if horizontal {
            frame.t + frame.h() * share
        } else {
            frame.l + frame.w() * share
        }
    };
    let value_at = |v: f64| -> f32 {
        let share = scale.share(v) as f32;
        if horizontal {
            frame.l + frame.w() * share
        } else {
            frame.b - frame.h() * share
        }
    };

    // A log axis has no zero: a bar or area that starts at zero starts at the axis floor instead.
    let floor = |v: f64| if scale.log && v <= 0.0 { scale.lo } else { v };
    let right_at = |v: f64| -> f32 { frame.b - frame.h() * right_scale.share(v) as f32 };
    let right_floor = |v: f64| {
        if right_scale.log && v <= 0.0 {
            right_scale.lo
        } else {
            v
        }
    };
    // The share of a category's width one bar (plain or an overlaid combo bar) takes.
    let band = (if horizontal { frame.h() } else { frame.w() }) / n;
    let mut lines = gridlines(chart, frame, &values, &value_at, horizontal);
    lines.extend(axes(frame));
    if right_axis_active {
        lines.push(Line {
            points: vec![[frame.r, frame.t], [frame.r, frame.b]],
            colour: AXIS,
            width: 1.2,
        });
    }
    plan.trace_axes(lines);
    tick_texts(
        plan, frame, &values, &labels, &value_at, horizontal, tick_w, value_row,
    );
    if right_axis_active {
        let at_end = plan.when(Phase::Axes, 1.0);
        for (v, text) in right_values.iter().zip(&right_labels) {
            let at = right_at(*v);
            plan.text(
                at_end,
                [
                    frame.r + 6.0,
                    at - 8.0,
                    frame.r + 8.0 + right_tick_w,
                    at + 8.0,
                ],
                text,
                TICK_SIZE,
                Align::Left,
            );
        }
    }
    category_texts(
        plan,
        frame,
        &cat_names,
        &cat_centre,
        horizontal,
        cat_row,
        cat_w,
        n,
    );
    if let Some(title) = &value_axis.title {
        let (rect, align) = if horizontal {
            (
                [
                    frame.l,
                    frame.b + 4.0 + if labels.is_empty() { 0.0 } else { ROW_H },
                    frame.r,
                    frame.b + 4.0 + if labels.is_empty() { 0.0 } else { ROW_H } + ROW_H,
                ],
                Align::Center,
            )
        } else {
            (
                [frame.l, title_top, frame.r, title_top + ROW_H],
                Align::Left,
            )
        };
        let at = plan.when(Phase::Labels, 0.0);
        plan.text(at, rect, title, TEXT_SIZE, align);
    }
    if let Some(title) = &cat_axis.title {
        let (rect, align) = if horizontal {
            (
                [frame.l, title_top, frame.r, title_top + ROW_H],
                Align::Left,
            )
        } else {
            let top = frame.b + 4.0 + if rows > 0 { ROW_H } else { 0.0 };
            ([frame.l, top, frame.r, top + ROW_H], Align::Center)
        };
        let at = plan.when(Phase::Labels, 0.0);
        plan.text(at, rect, title, TEXT_SIZE, align);
    }
    if right_axis_active && let Some(title) = &chart.y2.title {
        let at = plan.when(Phase::Labels, 0.0);
        plan.text(
            at,
            [frame.l, title_top, frame.r, title_top + ROW_H],
            title,
            TEXT_SIZE,
            Align::Right,
        );
    }

    let stacked = chart.stack != Stack::Off;
    let totals_now = totals(&columns, rows);
    // The main group shares the data phase with the overlay series; it alone when there are none, so
    // existing charts time exactly as before.
    let main_frac = if overlay.is_empty() {
        1.0
    } else {
        main.len() as f32 / (main.len() + overlay.len()) as f32
    };
    // The series take turns within each category's share of the data, so the bars rise one at a time.
    let series = main.len().max(1) as f32;
    match chart.kind {
        Kind::Bar => {
            let mut cum_pos = vec![0.0f64; rows];
            let mut cum_neg = vec![0.0f64; rows];
            let group = band * if stacked { 0.6 } else { 0.8 };
            let width = if stacked {
                group
            } else {
                group / main.len().max(1) as f32
            };
            for (i, &s) in main.iter().enumerate() {
                let colour = chart.series_colour(s);
                let fill = chart.series_fill(s);
                for c in 0..rows {
                    let Some(v) = columns[i][c] else { continue };
                    let (start, end) = if stacked {
                        if v >= 0.0 {
                            let start = cum_pos[c];
                            cum_pos[c] += v;
                            (start, cum_pos[c])
                        } else {
                            let start = cum_neg[c];
                            cum_neg[c] += v;
                            (start, cum_neg[c])
                        }
                    } else {
                        (0.0, v)
                    };
                    let (a, b) = (value_at(floor(start)), value_at(end));
                    let centre = cat_centre(c);
                    let offset = if stacked { 0.0 } else { i as f32 * width };
                    let base = centre - group / 2.0 + offset;
                    let rect = if horizontal {
                        [a.min(b), base, a.max(b), base + width]
                    } else {
                        [base, a.min(b), base + width, a.max(b)]
                    };
                    let rect = if stacked {
                        let mid = centre - width / 2.0;
                        if horizontal {
                            [rect[0], mid, rect[2], mid + width]
                        } else {
                            [mid, rect[1], mid + width, rect[3]]
                        }
                    } else {
                        rect
                    };
                    let rect = clip_bar(rect, &frame, horizontal);
                    if !rect.iter().all(|v| v.is_finite()) {
                        continue;
                    }
                    if (rect[2] - rect[0]).abs() < 0.05 || (rect[3] - rect[1]).abs() < 0.05 {
                        continue;
                    }
                    let (from, to) = plan.span(
                        Phase::Data,
                        main_frac * (c as f32 + i as f32 / series) / n,
                        main_frac * (c as f32 + (i as f32 + 1.0) / series) / n,
                    );
                    // A bar rises from the zero line: up or right when positive, down or left when not.
                    let grow = match (horizontal, v >= 0.0) {
                        (false, true) => Grow::Up,
                        (false, false) => Grow::Down,
                        (true, true) => Grow::Right,
                        (true, false) => Grow::Left,
                    };
                    plan.grow(
                        from,
                        to,
                        Reveal::Rise(grow),
                        Shape::Box {
                            rect,
                            colour: colour.clone(),
                            fill,
                        },
                    );
                    let id = datum_id(chart, &visible, s, c);
                    let point = if horizontal {
                        [rect[2], (rect[1] + rect[3]) / 2.0]
                    } else {
                        [(rect[0] + rect[2]) / 2.0, rect[1]]
                    };
                    plan.datums.push(Datum {
                        id: id.clone(),
                        value: value_text(chart.series[s].values[c]),
                        point,
                        rect,
                    });
                    if chart.labels != Labels::Off {
                        let text = value_text_label(chart.labels, v, totals_now[c]);
                        // A label sits at the bar's top: above a bar that rises, below one that falls. Inside a
                        // stacked segment it is written only when the segment has room for it.
                        // Set when a label at the top of the plot is written inside its bar, so it stays clear of the title band.
                        let mut inside = false;
                        let placed = if stacked {
                            let (along, across) = if horizontal {
                                (rect[2] - rect[0], rect[3] - rect[1])
                            } else {
                                (rect[3] - rect[1], rect[2] - rect[0])
                            };
                            let fits =
                                along >= text_width(&text, TICK_SIZE) + 4.0 && across >= LABEL_FIT;
                            let mid = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
                            fits.then(|| {
                                (
                                    [mid[0] - 30.0, mid[1] - 8.0, mid[0] + 30.0, mid[1] + 8.0],
                                    Align::Center,
                                )
                            })
                        } else if horizontal {
                            let mid = (rect[1] + rect[3]) / 2.0;
                            Some(if v >= 0.0 {
                                (
                                    [rect[2] + 4.0, mid - 8.0, rect[2] + 70.0, mid + 8.0],
                                    Align::Left,
                                )
                            } else {
                                (
                                    [rect[0] - 70.0, mid - 8.0, rect[0] - 4.0, mid + 8.0],
                                    Align::Right,
                                )
                            })
                        } else {
                            let mid = (rect[0] + rect[2]) / 2.0;
                            Some(if v >= 0.0 {
                                let above = rect[1] - ROW_H - 2.0;
                                if above >= frame.t {
                                    (
                                        [mid - 30.0, above, mid + 30.0, rect[1] - 2.0],
                                        Align::Center,
                                    )
                                } else if rect[3] - rect[1] >= ROW_H + 4.0 {
                                    // Just inside the top of the bar, in white.
                                    inside = true;
                                    (
                                        [
                                            mid - 30.0,
                                            rect[1] + 2.0,
                                            mid + 30.0,
                                            rect[1] + 2.0 + ROW_H,
                                        ],
                                        Align::Center,
                                    )
                                } else {
                                    // A bar too short to hold its label is labelled at the top of the plot, clear of the title.
                                    (
                                        [mid - 30.0, frame.t, mid + 30.0, frame.t + ROW_H],
                                        Align::Center,
                                    )
                                }
                            } else {
                                (
                                    [mid - 30.0, rect[3] + 2.0, mid + 30.0, rect[3] + 2.0 + ROW_H],
                                    Align::Center,
                                )
                            })
                        };
                        // A value label is written when its bar is finished.
                        if let Some((label_rect, align)) = placed {
                            let colour = inside.then(|| WHITE.to_owned());
                            plan.push(
                                to,
                                Shape::Text {
                                    rect: label_rect,
                                    text: text.clone(),
                                    size: TICK_SIZE,
                                    align,
                                    colour,
                                },
                            );
                        }
                    }
                }
            }
        }
        Kind::Line | Kind::Area => {
            let mut prev = vec![0.0f64; rows];
            for (i, &s) in main.iter().enumerate() {
                let colour = chart.series_colour(s);
                let mut runs: Vec<Vec<(usize, Point, f64)>> = Vec::new();
                let mut run: Vec<(usize, Point, f64)> = Vec::new();
                for c in 0..rows {
                    // The stack is built from the values, whether or not they are drawn.
                    let tops = columns[i][c].map(|v| if stacked { prev[c] + v } else { v });
                    if let (true, Some(top)) = (stacked, tops) {
                        prev[c] = top;
                    }
                    // A point a log axis cannot show, or one outside the frame, ends the run, as a
                    // missing value does.
                    let point = tops.and_then(|top| {
                        let p = [cat_centre(c), value_at(top)];
                        (finite_point(p) && inside(p, &frame)).then_some((top, p))
                    });
                    match point {
                        Some((top, p)) => run.push((c, p, top)),
                        None => {
                            if !run.is_empty() {
                                runs.push(std::mem::take(&mut run));
                            }
                        }
                    }
                }
                if !run.is_empty() {
                    runs.push(run);
                }
                let dash = chart.series_dash(s);
                // A series takes its turn in the data, and its runs share that turn by their points.
                let points_of_series: usize = runs.iter().map(Vec::len).sum();
                let mut drawn = 0;
                for run in &runs {
                    let share = |count: usize| {
                        (i as f32 + count as f32 / points_of_series.max(1) as f32) / series
                    };
                    let (from, to) = plan.span(
                        Phase::Data,
                        main_frac * share(drawn),
                        main_frac * share(drawn + run.len()),
                    );
                    drawn += run.len();
                    let points: Vec<Point> = run.iter().map(|(_, p, _)| *p).collect();
                    let sampled = if chart.smooth {
                        smooth(&points)
                    } else {
                        points.clone()
                    };
                    // Markers are placed along the line only when they are drawn: the pen reaches each one.
                    let draws_markers = chart.markers || chart.kind == Kind::Line && run.len() == 1;
                    let marker_shares = match (draws_markers, chart.smooth) {
                        (false, _) => Vec::new(),
                        (true, true) => arc_shares(&sampled, &points),
                        (true, false) => vertex_shares(&sampled),
                    };
                    if chart.kind == Kind::Area && run.len() > 1 {
                        let mut outline = sampled.clone();
                        for (c, _, _) in run.iter().rev() {
                            let base = if stacked {
                                prev_base(&columns, i, *c, stacked)
                            } else {
                                0.0
                            };
                            outline.push([cat_centre(*c), value_at(floor(base))]);
                        }
                        plan.grow(
                            from,
                            to,
                            Reveal::Sweep(sampled.clone()),
                            Shape::Poly {
                                points: outline,
                                closed: true,
                                stroke: colour.clone(),
                                width: 1.0,
                                dash: Dash::Solid,
                                fill: Some((colour.clone(), chart.series_fill(s))),
                            },
                        );
                    }
                    if chart.kind == Kind::Line || run.len() == 1 {
                        plan.grow(
                            from,
                            to,
                            Reveal::Trace,
                            Shape::Poly {
                                points: sampled.clone(),
                                closed: false,
                                stroke: colour.clone(),
                                width: 2.5,
                                dash,
                                fill: None,
                            },
                        );
                    }
                    if draws_markers {
                        // A marker pops as the head passes it, so it waits until the trace reaches its place.
                        for (share, (_, p, _)) in marker_shares.iter().zip(run.iter()) {
                            let at = from + (to - from) * share;
                            plan.push(
                                at,
                                Shape::Dot {
                                    centre: *p,
                                    radius: 3.5,
                                    colour: colour.clone(),
                                },
                            );
                        }
                    }
                    for (idx, (c, p, _)) in run.iter().enumerate() {
                        if let (Labels::Values | Labels::Percent, Some(v)) =
                            (chart.labels, columns[i][*c])
                        {
                            // Its own value (or share) written when the line reaches it, above the point
                            // at a peak, below at a trough, and otherwise on whichever side has more room
                            // clear of the segments leaving it.
                            let text = value_text_label(chart.labels, v, totals_now[*c]);
                            let half = label_half_width(&text, &frame);
                            let prev = idx
                                .checked_sub(1)
                                .and_then(|j| run.get(j))
                                .map(|(_, pp, _)| *pp);
                            let next = run.get(idx + 1).map(|(_, pp, _)| *pp);
                            let rect = label_rect(prev, *p, next, &sampled, half, &frame);
                            plan.line_value(to, rect, &text);
                        }
                        let id = datum_id(chart, &visible, s, *c);
                        plan.datums.push(Datum {
                            id,
                            value: value_text(chart.series[s].values[*c]),
                            point: *p,
                            rect: [p[0] - 6.0, p[1] - 6.0, p[0] + 6.0, p[1] + 6.0],
                        });
                    }
                }
            }
        }
        _ => {}
    }
    if !overlay.is_empty() {
        overlay_series(
            chart,
            plan,
            frame,
            &overlay,
            &cat_centre,
            &value_at,
            &right_at,
            &floor,
            &right_floor,
            horizontal,
            rows,
            band,
            main_frac,
            &totals_now,
            &visible,
        );
    }
}

/// Which side of a line's point its value label prefers, and why: a peak or a trough has its side
/// picked without weighing room against the line (both neighbours sit to the far side of it on the
/// page), as does an open run end with just the one neighbour to lean away from; only a point on a
/// monotonic slope, between two neighbours, picks its side by comparing the room each leaves.
enum LabelSide {
    Peak,
    Trough,
    Edge(bool),
    Slope(bool),
}

/// Where a line's value label at `p` prefers to sit, from its neighbours on the same run (if any). A
/// peak (both neighbours lower on the page) prefers above; a trough (both higher) prefers below, since
/// that keeps the label off the line that meets the point from both sides. An open end leans away from
/// its one neighbour. A slope point leans towards whichever side its two neighbours leave more room:
/// away from whichever sits closer to the point's own height.
fn label_side(prev: Option<Point>, p: Point, next: Option<Point>) -> LabelSide {
    match (prev, next) {
        (Some(a), Some(b)) => {
            let (lo, hi) = (a[1].min(b[1]), a[1].max(b[1]));
            if p[1] < lo {
                LabelSide::Peak
            } else if p[1] > hi {
                LabelSide::Trough
            } else {
                LabelSide::Slope((p[1] - lo) >= (hi - p[1]))
            }
        }
        (Some(n), None) | (None, Some(n)) => LabelSide::Edge(n[1] > p[1]),
        (None, None) => LabelSide::Peak,
    }
}

/// A label's estimated text width, with breathing room on both sides. Never wider than the plot.
fn label_half_width(text: &str, frame: &Frame) -> f32 {
    ((text_width(text, TICK_SIZE) + 8.0) / 2.0).min(frame.w() / 2.0)
}

/// Space kept between a label and a line's centreline, including the line's stroke.
const LABEL_CLEARANCE: f32 = 3.0;

/// Whether a segment touches the rectangle. Padding gives both the stroke and text some air.
fn line_touches_rect(a: Point, b: Point, rect: [f32; 4]) -> bool {
    let [l, t, r, bottom] = [
        rect[0] - LABEL_CLEARANCE,
        rect[1] - LABEL_CLEARANCE,
        rect[2] + LABEL_CLEARANCE,
        rect[3] + LABEL_CLEARANCE,
    ];
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-dx, a[0] - l),
        (dx, r - a[0]),
        (-dy, a[1] - t),
        (dy, bottom - a[1]),
    ] {
        if p.abs() < f32::EPSILON {
            if q < 0.0 {
                return false;
            }
        } else {
            let u = q / p;
            if p < 0.0 {
                lo = lo.max(u);
            } else {
                hi = hi.min(u);
            }
            if lo > hi {
                return false;
            }
        }
    }
    true
}

/// A category line runs left to right, including its smoothed samples. Only segments whose x
/// ranges meet the label can touch it; binary search avoids scanning the whole line per label.
fn trace_collisions(points: &[Point], rect: [f32; 4]) -> usize {
    if points.len() < 2 {
        return 0;
    }
    let first = points
        .partition_point(|p| p[0] < rect[0] - LABEL_CLEARANCE)
        .saturating_sub(1);
    let last = points
        .partition_point(|p| p[0] <= rect[2] + LABEL_CLEARANCE)
        .min(points.len() - 1);
    if first >= last {
        return 0;
    }
    points[first..=last]
        .windows(2)
        .filter(|s| line_touches_rect(s[0], s[1], rect))
        .count()
}

/// Places a line value inside the plot, away from its sampled segments. A peak prefers above and a
/// trough below. If a centred label touches a steep line, try the other side or move it sideways.
/// In an exceptionally crowded plot the least-obstructed candidate keeps its opaque backing.
fn label_rect(
    prev: Option<Point>,
    p: Point,
    next: Option<Point>,
    trace: &[Point],
    half: f32,
    frame: &Frame,
) -> [f32; 4] {
    let side = label_side(prev, p, next);
    let above = matches!(
        side,
        LabelSide::Peak | LabelSide::Edge(true) | LabelSide::Slope(true)
    );
    const GAP: f32 = 5.0;
    let ys = if above {
        [p[1] - ROW_H - GAP, p[1] + GAP]
    } else {
        [p[1] + GAP, p[1] - ROW_H - GAP]
    };
    let xs = [
        p[0],
        p[0] - half - GAP,
        p[0] + half + GAP,
        p[0] - 2.0 * half - GAP,
        p[0] + 2.0 * half + GAP,
        frame.l + half,
        frame.r - half,
    ];
    let mut best: Option<(usize, [f32; 4])> = None;
    for raw_y in ys {
        let top = raw_y.clamp(frame.t, (frame.b - ROW_H).max(frame.t));
        for raw_x in xs {
            let x = raw_x.clamp(frame.l + half, frame.r - half);
            let rect = [x - half, top, x + half, top + ROW_H];
            let collisions =
                usize::from(line_touches_rect(p, p, rect)) + trace_collisions(trace, rect);
            if collisions == 0 {
                return rect;
            }
            if best.as_ref().is_none_or(|(count, _)| collisions < *count) {
                best = Some((collisions, rect));
            }
        }
    }
    best.map(|(_, rect)| rect)
        .unwrap_or([frame.l, frame.t, frame.l, frame.t + ROW_H])
}

/// A combo series' points, drawn after the main group so bars settle before an overlaid line traces over
/// them (or an overlaid bar rises after a main line is drawn). `overlay` holds, for each such series, its
/// index into `chart.series`, the kind it is actually drawn as, and whether it reads the right axis.
/// Overlay series are never stacked, whatever the chart's `stack` setting.
#[allow(clippy::too_many_arguments)]
fn overlay_series(
    chart: &Chart,
    plan: &mut Plan,
    frame: Frame,
    overlay: &[(usize, Kind, bool)],
    cat_centre: &dyn Fn(usize) -> f32,
    value_at: &dyn Fn(f64) -> f32,
    right_at: &dyn Fn(f64) -> f32,
    floor: &dyn Fn(f64) -> f64,
    right_floor: &dyn Fn(f64) -> f64,
    horizontal: bool,
    rows: usize,
    band: f32,
    main_frac: f32,
    totals_now: &[f64],
    visible: &[usize],
) {
    let n = rows.max(1) as f32;
    let series = overlay.len().max(1) as f32;
    // The overlay's whole share of the data phase starts once the main group's share ends: when there
    // is no main group (every series is an overlay), that is the start of the data phase itself.
    let data_span = |from: f32, to: f32| -> (f32, f32) {
        (
            main_frac + (1.0 - main_frac) * from,
            main_frac + (1.0 - main_frac) * to,
        )
    };
    for (k, &(s, kind, right)) in overlay.iter().enumerate() {
        let colour = chart.series_colour(s);
        let at = |v: f64| if right { right_at(v) } else { value_at(v) };
        let fl = |v: f64| if right { right_floor(v) } else { floor(v) };
        match kind {
            Kind::Bar => {
                let width = band * 0.35;
                for c in 0..rows {
                    let Some(v) = chart.series[s].values[c] else {
                        continue;
                    };
                    let (a, b) = (at(fl(0.0)), at(v));
                    let centre = cat_centre(c);
                    let base = centre - width / 2.0;
                    let rect = if horizontal {
                        [a.min(b), base, a.max(b), base + width]
                    } else {
                        [base, a.min(b), base + width, a.max(b)]
                    };
                    let rect = clip_bar(rect, &frame, horizontal);
                    if !rect.iter().all(|x| x.is_finite()) {
                        continue;
                    }
                    if (rect[2] - rect[0]).abs() < 0.05 || (rect[3] - rect[1]).abs() < 0.05 {
                        continue;
                    }
                    let (local_from, local_to) = (
                        (c as f32 + k as f32 / series) / n,
                        (c as f32 + (k as f32 + 1.0) / series) / n,
                    );
                    let (share_from, share_to) = data_span(local_from, local_to);
                    let (from, to) = plan.span(Phase::Data, share_from, share_to);
                    let grow = match (horizontal, v >= 0.0) {
                        (false, true) => Grow::Up,
                        (false, false) => Grow::Down,
                        (true, true) => Grow::Right,
                        (true, false) => Grow::Left,
                    };
                    plan.grow(
                        from,
                        to,
                        Reveal::Rise(grow),
                        Shape::Box {
                            rect,
                            colour: colour.clone(),
                            fill: chart.series_fill(s),
                        },
                    );
                    let id = datum_id(chart, visible, s, c);
                    let point = if horizontal {
                        [rect[2], (rect[1] + rect[3]) / 2.0]
                    } else {
                        [(rect[0] + rect[2]) / 2.0, rect[1]]
                    };
                    plan.datums.push(Datum {
                        id,
                        value: value_text(chart.series[s].values[c]),
                        point,
                        rect,
                    });
                }
            }
            Kind::Line | Kind::Area => {
                let mut runs: Vec<Vec<(usize, Point)>> = Vec::new();
                let mut run: Vec<(usize, Point)> = Vec::new();
                for (c, value) in chart.series[s].values.iter().enumerate().take(rows) {
                    let point = value.and_then(|v| {
                        let p = [cat_centre(c), at(v)];
                        (finite_point(p) && inside(p, &frame)).then_some(p)
                    });
                    match point {
                        Some(p) => run.push((c, p)),
                        None => {
                            if !run.is_empty() {
                                runs.push(std::mem::take(&mut run));
                            }
                        }
                    }
                }
                if !run.is_empty() {
                    runs.push(run);
                }
                let dash = chart.series_dash(s);
                let points_of_series: usize = runs.iter().map(Vec::len).sum();
                let mut drawn = 0;
                for run in &runs {
                    let share = |count: usize| {
                        (k as f32 + count as f32 / points_of_series.max(1) as f32) / series
                    };
                    let (local_from, local_to) = (share(drawn), share(drawn + run.len()));
                    drawn += run.len();
                    let (share_from, share_to) = data_span(local_from, local_to);
                    let (from, to) = plan.span(Phase::Data, share_from, share_to);
                    let points: Vec<Point> = run.iter().map(|(_, p)| *p).collect();
                    if kind == Kind::Area && points.len() > 1 {
                        let mut outline = points.clone();
                        for (c, _) in run.iter().rev() {
                            outline.push([cat_centre(*c), at(fl(0.0))]);
                        }
                        plan.grow(
                            from,
                            to,
                            Reveal::Sweep(points.clone()),
                            Shape::Poly {
                                points: outline,
                                closed: true,
                                stroke: colour.clone(),
                                width: 1.0,
                                dash: Dash::Solid,
                                fill: Some((colour.clone(), chart.series_fill(s))),
                            },
                        );
                    }
                    if kind == Kind::Line || points.len() == 1 {
                        plan.grow(
                            from,
                            to,
                            Reveal::Trace,
                            Shape::Poly {
                                points: points.clone(),
                                closed: false,
                                stroke: colour.clone(),
                                width: 2.5,
                                dash,
                                fill: None,
                            },
                        );
                    }
                    for (idx, (c, p)) in run.iter().enumerate() {
                        if let (Labels::Values | Labels::Percent, Some(v)) =
                            (chart.labels, chart.series[s].values[*c])
                        {
                            let text = value_text_label(chart.labels, v, totals_now[*c]);
                            let half = label_half_width(&text, &frame);
                            let prev = idx
                                .checked_sub(1)
                                .and_then(|j| run.get(j))
                                .map(|(_, pp)| *pp);
                            let next = run.get(idx + 1).map(|(_, pp)| *pp);
                            let rect = label_rect(prev, *p, next, &points, half, &frame);
                            plan.line_value(to, rect, &text);
                        }
                        let id = datum_id(chart, visible, s, *c);
                        plan.datums.push(Datum {
                            id,
                            value: value_text(chart.series[s].values[*c]),
                            point: *p,
                            rect: [p[0] - 6.0, p[1] - 6.0, p[0] + 6.0, p[1] + 6.0],
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

/// Where each point lies along a polyline, as a share of the line's length. A point sits at its nearest
/// place on the line, which is where the pen head is when it passes the point. Shares never go back,
/// so markers pop in the order the line is traced.
fn arc_shares(line: &[Point], points: &[Point]) -> Vec<f32> {
    let mut cumulative = vec![0.0_f32];
    for pair in line.windows(2) {
        let last = cumulative.last().copied().unwrap_or(0.0);
        cumulative.push(last + (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]));
    }
    let total = cumulative.last().copied().unwrap_or(0.0);
    let mut latest = 0.0_f32;
    points
        .iter()
        .map(|&p| {
            let share = if total > 0.0 {
                nearest_along(line, &cumulative, p) / total
            } else {
                0.0
            };
            latest = latest.max(share);
            latest
        })
        .collect()
}

/// Where each vertex of an unsmoothed polyline lies along it, as a share of its length. The vertices are
/// the line itself, so no nearest point needs looking for.
fn vertex_shares(line: &[Point]) -> Vec<f32> {
    let mut cumulative = vec![0.0_f32];
    for pair in line.windows(2) {
        let last = cumulative.last().copied().unwrap_or(0.0);
        cumulative.push(last + (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]));
    }
    let total = cumulative.last().copied().unwrap_or(0.0);
    cumulative
        .iter()
        .map(|&d| if total > 0.0 { d / total } else { 0.0 })
        .collect()
}

/// The distance along a polyline to the point on it nearest `p`. `cumulative` holds the distance to
/// the start of each segment.
fn nearest_along(line: &[Point], cumulative: &[f32], p: Point) -> f32 {
    let mut best = (f32::INFINITY, 0.0_f32);
    for (i, pair) in line.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length_sq = dx * dx + dy * dy;
        let f = if length_sq > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let miss = (p[0] - (a[0] + dx * f)).hypot(p[1] - (a[1] + dy * f));
        if miss < best.0 {
            best = (miss, cumulative[i] + f * length_sq.sqrt());
        }
    }
    best.1
}

/// Whether a point is inside the frame, with half a unit of slack for rounding at the edges.
fn inside(p: Point, frame: &Frame) -> bool {
    p[0] >= frame.l - 0.5 && p[0] <= frame.r + 0.5 && p[1] >= frame.t - 0.5 && p[1] <= frame.b + 0.5
}

/// A bar's rectangle held inside the frame along the value direction, so a bar that runs past the
/// axis limits stops at the frame's edge. A bar wholly outside collapses, and the caller skips it.
fn clip_bar(rect: [f32; 4], frame: &Frame, horizontal: bool) -> [f32; 4] {
    if horizontal {
        [
            rect[0].clamp(frame.l, frame.r),
            rect[1],
            rect[2].clamp(frame.l, frame.r),
            rect[3],
        ]
    } else {
        [
            rect[0],
            rect[1].clamp(frame.t, frame.b),
            rect[2],
            rect[3].clamp(frame.t, frame.b),
        ]
    }
}

/// The base a stacked area sits on at a category: the sum of the series below it.
fn prev_base(columns: &[Vec<Option<f64>>], upto: usize, c: usize, stacked: bool) -> f64 {
    if !stacked {
        return 0.0;
    }
    columns[..upto]
        .iter()
        .filter_map(|col| col.get(c).copied().flatten())
        .sum()
}

/// Samples per segment of a Catmull-Rom curve.
const SMOOTH_STEPS: usize = 8;

/// A Catmull-Rom curve through the points, sampled a few times per segment.
fn smooth(points: &[Point]) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut out = Vec::new();
    for i in 0..points.len() - 1 {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(points.len() - 1)];
        for k in 0..SMOOTH_STEPS {
            let t = k as f32 / SMOOTH_STEPS as f32;
            let mut point = [0.0f32; 2];
            for d in 0..2 {
                point[d] = 0.5
                    * (2.0 * p1[d]
                        + (-p0[d] + p2[d]) * t
                        + (2.0 * p0[d] - 5.0 * p1[d] + 4.0 * p2[d] - p3[d]) * t * t
                        + (-p0[d] + 3.0 * p1[d] - 3.0 * p2[d] + p3[d]) * t * t * t);
            }
            out.push(point);
        }
    }
    out.push(points[points.len() - 1]);
    out
}

/// The id of one data point: its category, prefixed by the series name when there is more than one series.
fn datum_id(chart: &Chart, visible: &[usize], series: usize, category: usize) -> String {
    let cat = slug(chart.categories.get(category).map_or("", String::as_str));
    if visible.len() <= 1 {
        cat
    } else {
        format!("{}/{cat}", slug(&chart.series[series].name))
    }
}

/// The gridlines of the value axis: one line across the frame for each tick.
fn gridlines(
    chart: &Chart,
    frame: Frame,
    values: &[f64],
    value_at: &dyn Fn(f64) -> f32,
    horizontal: bool,
) -> Vec<Line> {
    if !chart.grid {
        return Vec::new();
    }
    values
        .iter()
        .map(|v| {
            let at = value_at(*v);
            let points = if horizontal {
                vec![[at, frame.t], [at, frame.b]]
            } else {
                vec![[frame.l, at], [frame.r, at]]
            };
            Line {
                points,
                colour: GRID,
                width: 0.75,
            }
        })
        .collect()
}

/// The two axis lines, along the left and the bottom of the frame.
fn axes(frame: Frame) -> Vec<Line> {
    vec![
        Line {
            points: vec![[frame.l, frame.t], [frame.l, frame.b]],
            colour: AXIS,
            width: 1.2,
        },
        Line {
            points: vec![[frame.l, frame.b], [frame.r, frame.b]],
            colour: AXIS,
            width: 1.2,
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn tick_texts(
    plan: &mut Plan,
    frame: Frame,
    values: &[f64],
    labels: &[String],
    value_at: &dyn Fn(f64) -> f32,
    horizontal: bool,
    tick_w: f32,
    row: f32,
) {
    // The tick labels appear once the axes are drawn.
    let at_end = plan.when(Phase::Axes, 1.0);
    for (v, text) in values.iter().zip(labels) {
        let at = value_at(*v);
        if horizontal {
            plan.text(
                at_end,
                [at - 40.0, row, at + 40.0, row + ROW_H],
                text,
                TICK_SIZE,
                Align::Center,
            );
        } else {
            plan.text(
                at_end,
                [frame.l - tick_w - 8.0, at - 8.0, frame.l - 6.0, at + 8.0],
                text,
                TICK_SIZE,
                Align::Right,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn category_texts(
    plan: &mut Plan,
    frame: Frame,
    names: &[String],
    centre: &dyn Fn(usize) -> f32,
    horizontal: bool,
    row: f32,
    cat_w: f32,
    n: f32,
) {
    if names.is_empty() {
        return;
    }
    let at_end = plan.when(Phase::Axes, 1.0);
    let band = if horizontal { frame.h() } else { frame.w() } / n;
    let needed = if horizontal {
        ROW_H
    } else {
        widest(names, TEXT_SIZE) + 6.0
    };
    let every = (needed / band).ceil().max(1.0) as usize;
    for (c, name) in names.iter().enumerate() {
        if c % every != 0 {
            continue;
        }
        let at = centre(c);
        if horizontal {
            plan.text(
                at_end,
                [frame.l - cat_w - 8.0, at - 8.0, frame.l - 6.0, at + 8.0],
                name,
                TEXT_SIZE,
                Align::Right,
            );
        } else {
            plan.text(
                at_end,
                [at - band / 2.0, row, at + band / 2.0, row + ROW_H],
                name,
                TEXT_SIZE,
                Align::Center,
            );
        }
    }
}

fn numeric(chart: &Chart, plan: &mut Plan, mut frame: Frame) {
    let visible = chart.visible();
    let is_plot = chart.kind == Kind::Plot;
    let (x_lo, x_hi, y_lo, y_hi) = if is_plot {
        let samples = ((frame.w() / 2.0) as usize).clamp(MIN_SAMPLES, MAX_SAMPLES);
        let (x_lo, x_hi) = plot_x_range(chart);
        let mut ys: Vec<f64> = chart
            .functions
            .iter()
            .flat_map(|f| {
                (0..samples).filter_map(|i| f.expr.value(sample_x(x_lo, x_hi, i, samples)))
            })
            .collect();
        ys.extend(chart.points.iter().map(|p| p.y));
        let (lo, hi) = extent(&ys).unwrap_or((-1.0, 1.0));
        (x_lo, x_hi, lo, hi)
    } else {
        let xs: Vec<f64> = chart.xs.iter().flatten().copied().collect();
        let (x_lo, x_hi) = extent(&xs).unwrap_or((0.0, 1.0));
        let ys: Vec<f64> = visible
            .iter()
            .flat_map(|&s| chart.series[s].values.iter().flatten().copied())
            .collect();
        let (y_lo, y_hi) = extent(&ys).unwrap_or((0.0, 1.0));
        if chart.kind == Kind::Scatter {
            let (x_lo, x_hi) = margin(&chart.x, x_lo, x_hi);
            let (y_lo, y_hi) = margin(&chart.y, y_lo, y_hi);
            (x_lo, x_hi, y_lo, y_hi)
        } else {
            (x_lo, x_hi, y_lo, y_hi)
        }
    };
    // A plot's x range is exactly its from and to, so its ticks sit inside it: at its step, or at nice steps.
    let (x_scale, x_values, x_step) = if is_plot {
        match chart.x.step {
            Some(step) => stepped(x_lo, x_hi, step),
            None => axis_scale(
                &Axis {
                    min: Some(x_lo),
                    max: Some(x_hi),
                    ..chart.x.clone()
                },
                x_lo,
                x_hi,
            ),
        }
    } else {
        axis_scale(&chart.x, x_lo, x_hi)
    };
    // A plot's y range is its from and to (or min and max), as its x range is; the data sets it only without them.
    let y_axis = if is_plot {
        Axis {
            min: chart.y.from.or(chart.y.min),
            max: chart.y.to.or(chart.y.max),
            ..chart.y.clone()
        }
    } else {
        chart.y.clone()
    };
    let (y_scale, y_values, y_step) = axis_scale(&y_axis, y_lo, y_hi);
    let y_labels = tick_labels(&y_values, chart.y.format.as_deref(), y_step);
    let x_labels = tick_labels(&x_values, chart.x.format.as_deref(), x_step);
    let tick_w = widest(&y_labels, TICK_SIZE);

    frame.l += tick_w + 8.0;
    // The band above the plot holds the y title, as for the bars. It is reserved only when a title, a subtitle
    // or the y title is written there.
    let title_top = frame.t;
    if chart.title.is_some() || chart.subtitle.is_some() || chart.y.title.is_some() {
        frame.t += ROW_H;
    }
    let below = ROW_H + if chart.x.title.is_some() { ROW_H } else { 0.0 } + 4.0;
    frame.b -= below;
    let x_at = |v: f64| -> f32 { frame.l + frame.w() * x_scale.share(v) as f32 };
    let y_at = |v: f64| -> f32 { frame.b - frame.h() * y_scale.share(v) as f32 };
    let mut lines = Vec::new();
    if chart.grid {
        for v in &y_values {
            lines.push(Line {
                points: vec![[frame.l, y_at(*v)], [frame.r, y_at(*v)]],
                colour: GRID,
                width: 0.75,
            });
        }
        for v in &x_values {
            lines.push(Line {
                points: vec![[x_at(*v), frame.t], [x_at(*v), frame.b]],
                colour: GRID,
                width: 0.75,
            });
        }
    }
    if is_plot {
        let origin_y = if y_scale.share(0.0) >= 0.0 && y_scale.share(0.0) <= 1.0 {
            y_at(0.0)
        } else {
            frame.b
        };
        let origin_x = if x_scale.share(0.0) >= 0.0 && x_scale.share(0.0) <= 1.0 {
            x_at(0.0)
        } else {
            frame.l
        };
        lines.push(Line {
            points: vec![[frame.l, origin_y], [frame.r, origin_y]],
            colour: AXIS,
            width: 1.2,
        });
        lines.push(Line {
            points: vec![[origin_x, frame.t], [origin_x, frame.b]],
            colour: AXIS,
            width: 1.2,
        });
    } else {
        lines.extend(axes(frame));
    }
    plan.trace_axes(lines);
    // The tick labels appear once the axes are drawn, and the titles with the labels.
    let ticks = plan.when(Phase::Axes, 1.0);
    for (v, text) in y_values.iter().zip(&y_labels) {
        let at = y_at(*v);
        plan.text(
            ticks,
            [frame.l - tick_w - 8.0, at - 8.0, frame.l - 6.0, at + 8.0],
            text,
            TICK_SIZE,
            Align::Right,
        );
    }
    for (v, text) in x_values.iter().zip(&x_labels) {
        let at = x_at(*v);
        plan.text(
            ticks,
            [at - 30.0, frame.b + 4.0, at + 30.0, frame.b + 4.0 + ROW_H],
            text,
            TICK_SIZE,
            Align::Center,
        );
    }
    let titles = plan.when(Phase::Labels, 0.0);
    if let Some(title) = &chart.y.title {
        plan.text(
            titles,
            [frame.l, title_top, frame.r, title_top + ROW_H],
            title,
            TEXT_SIZE,
            Align::Left,
        );
    }
    if let Some(title) = &chart.x.title {
        let top = frame.b + 4.0 + ROW_H;
        plan.text(
            titles,
            [frame.l, top, frame.r, top + ROW_H],
            title,
            TEXT_SIZE,
            Align::Center,
        );
    }
    if is_plot {
        plot_functions(chart, plan, frame, &x_at, &y_at, (x_lo, x_hi), &y_scale);
        // The points pop in after the functions, one share of the plot's time each.
        let weight = plot_weight(chart).max(f32::EPSILON);
        let functions = chart.functions.len() as f32;
        for (i, spot) in chart.points.iter().enumerate() {
            let p = [x_at(spot.x), y_at(spot.y)];
            if !inside(p, &frame) {
                continue;
            }
            let (from, to) = plan.span(
                Phase::Data,
                (functions + POINT_WEIGHT * i as f32) / weight,
                (functions + POINT_WEIGHT * (i as f32 + 1.0)) / weight,
            );
            let colour = spot.colour.clone().unwrap_or_else(|| chart.colour(i));
            plan.grow(
                from,
                to,
                Reveal::Pop,
                Shape::Dot {
                    centre: p,
                    radius: 4.0,
                    colour,
                },
            );
            let id = match &spot.label {
                Some(label) => slug(label),
                None => format!("p{}", i + 1),
            };
            if let Some(label) = &spot.label {
                plan.text(
                    to,
                    [p[0] + 8.0, p[1] - 18.0, p[0] + 160.0, p[1] - 2.0],
                    label,
                    TEXT_SIZE,
                    Align::Left,
                );
            }
            plan.datums.push(Datum {
                id,
                value: format!("{}, {}", spot.x, spot.y),
                point: p,
                rect: [p[0] - 6.0, p[1] - 6.0, p[0] + 6.0, p[1] + 6.0],
            });
        }
    } else {
        // Points pop in row by row, the series taking turns within a row, so the data takes 1.5 s.
        let series = visible.len().max(1) as f32;
        let rows = chart.xs.len().max(1) as f32;
        for (k, &s) in visible.iter().enumerate() {
            let colour = chart.series_colour(s);
            for (r, (x, y)) in chart.xs.iter().zip(&chart.series[s].values).enumerate() {
                let (Some(x), Some(y)) = (x, y) else { continue };
                let p = [x_at(*x), y_at(*y)];
                if !inside(p, &frame) {
                    continue;
                }
                let (from, to) = plan.span(
                    Phase::Data,
                    (r as f32 + k as f32 / series) / rows,
                    (r as f32 + (k as f32 + 1.0) / series) / rows,
                );
                plan.grow(
                    from,
                    to,
                    Reveal::Pop,
                    Shape::Dot {
                        centre: p,
                        radius: 4.0,
                        colour: colour.clone(),
                    },
                );
                let id = if visible.len() <= 1 {
                    format!("#{}", r + 1)
                } else {
                    format!("{}/#{}", slug(&chart.series[s].name), r + 1)
                };
                plan.datums.push(Datum {
                    id,
                    value: format!("{x}, {y}"),
                    point: p,
                    rect: [p[0] - 6.0, p[1] - 6.0, p[0] + 6.0, p[1] + 6.0],
                });
            }
        }
    }
}

/// The x range a plot is drawn over: from/to, or min/max, or -10 to 10.
fn plot_x_range(chart: &Chart) -> (f64, f64) {
    let lo = chart.x.from.or(chart.x.min).unwrap_or(-10.0);
    let hi = chart.x.to.or(chart.x.max).unwrap_or(10.0);
    if hi > lo { (lo, hi) } else { (lo, lo + 1.0) }
}

fn sample_x(lo: f64, hi: f64, i: usize, samples: usize) -> f64 {
    lo + (hi - lo) * i as f64 / (samples - 1).max(1) as f64
}

/// The share of a scatter's span that its range gives on each side of its points. A side the axis bounds itself
/// keeps its bound. A flat range gets a tenth of its size, at least one, so its points sit inside the frame.
const SCATTER_MARGIN: f64 = 0.05;

fn margin(axis: &Axis, lo: f64, hi: f64) -> (f64, f64) {
    let span = hi - lo;
    let pad = if span > 0.0 {
        span * SCATTER_MARGIN
    } else {
        (lo.abs() * 0.1).max(1.0)
    };
    (
        if axis.min.is_some() { lo } else { lo - pad },
        if axis.max.is_some() { hi } else { hi + pad },
    )
}

/// The smallest and largest finite values, or None when there are none.
fn extent(values: &[f64]) -> Option<(f64, f64)> {
    let finite = values.iter().copied().filter(|v| v.is_finite());
    let (lo, hi) = finite.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (lo <= hi).then_some((lo, hi))
}

/// Draws each function as runs of pen strokes, breaking where the function is undefined or leaves the view.
/// Each function takes one share of a plot's time, and its runs take turns within it.
#[allow(clippy::too_many_arguments)]
fn plot_functions(
    chart: &Chart,
    plan: &mut Plan,
    frame: Frame,
    x_at: &dyn Fn(f64) -> f32,
    y_at: &dyn Fn(f64) -> f32,
    (x_lo, x_hi): (f64, f64),
    y_scale: &Scale,
) {
    let count = (frame.w() / 2.0) as usize;
    let count = count.clamp(MIN_SAMPLES, MAX_SAMPLES);
    let weight = plot_weight(chart).max(f32::EPSILON);
    for (k, f) in chart.functions.iter().enumerate() {
        let colour = f.colour.clone().unwrap_or_else(|| chart.colour(k));
        let dash = f.dash.unwrap_or(Dash::Solid);
        let mut runs: Vec<Vec<Point>> = Vec::new();
        let mut run: Vec<Point> = Vec::new();
        for i in 0..count {
            let x = sample_x(x_lo, x_hi, i, count);
            match f.expr.value(x) {
                Some(y) if y >= y_scale.lo && y <= y_scale.hi => run.push([x_at(x), y_at(y)]),
                _ => {
                    if run.len() > 1 {
                        runs.push(std::mem::take(&mut run));
                    } else {
                        run.clear();
                    }
                }
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
        let runs_of_function = runs.len().max(1) as f32;
        for (r, points) in runs.iter().enumerate() {
            let from = (k as f32 + r as f32 / runs_of_function) / weight;
            let to = (k as f32 + (r as f32 + 1.0) / runs_of_function) / weight;
            let (start, end) = plan.span(Phase::Data, from, to);
            plan.grow(
                start,
                end,
                Reveal::Trace,
                Shape::Poly {
                    points: points.clone(),
                    closed: false,
                    stroke: colour.clone(),
                    width: 2.0,
                    dash,
                    fill: None,
                },
            );
        }
        let mid = (x_lo + x_hi) / 2.0;
        let at = match f.expr.value(mid) {
            Some(y) => [x_at(mid), y_at(y)],
            None => [(frame.l + frame.r) / 2.0, (frame.t + frame.b) / 2.0],
        };
        plan.datums.push(Datum {
            id: format!("fn{}", k + 1),
            value: f
                .expr
                .value(mid)
                .map_or_else(String::new, |y| format!("y = {}", label_text(y))),
            point: at,
            rect: [at[0] - 6.0, at[1] - 6.0, at[0] + 6.0, at[1] + 6.0],
        });
        if let Some(label) = &f.label
            && let Some(last) = runs.last().and_then(|r| r.last())
        {
            // A function's label is written when its curve is finished.
            let done = plan.when(Phase::Data, (k as f32 + 1.0) / weight);
            plan.text(
                done,
                [last[0] - 60.0, last[1] - 20.0, last[0] + 4.0, last[1] - 4.0],
                label,
                TEXT_SIZE,
                Align::Right,
            );
        }
    }
}

/// A pie or donut: slices from 12 o'clock, clockwise, in the order of the categories. Each slice
/// sweeps in turn through the data, and its percentage is written when it closes.
fn pie(chart: &Chart, plan: &mut Plan, frame: Frame) {
    let Some(first) = chart.series.first() else {
        return;
    };
    let values: Vec<f64> = first
        .values
        .iter()
        .map(|v| v.unwrap_or(0.0).max(0.0))
        .collect();
    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        return;
    }
    let centre = [(frame.l + frame.r) / 2.0, (frame.t + frame.b) / 2.0];
    let radius = frame.w().min(frame.h()) / 2.0 - 4.0;
    let inner = if chart.kind == Kind::Donut || chart.hole > 0.0 {
        radius * chart.hole.clamp(0.0, 0.9)
    } else {
        0.0
    };
    let mut start = -std::f64::consts::FRAC_PI_2;
    let mut done = 0.0f32;
    for (c, &v) in values.iter().enumerate() {
        if v <= 0.0 {
            continue;
        }
        let share = v / total;
        let sweep = share * std::f64::consts::TAU;
        let steps = ((sweep / 0.05).ceil() as usize).max(2);
        let mut outline: Vec<Point> = (0..=steps)
            .map(|k| arc_point(centre, radius, start + sweep * k as f64 / steps as f64))
            .collect();
        if inner > 0.0 {
            outline.extend(
                (0..=steps)
                    .rev()
                    .map(|k| arc_point(centre, inner, start + sweep * k as f64 / steps as f64)),
            );
        } else {
            outline.push(centre);
        }
        let colour = chart.colour(c);
        let (from, to) = plan.span(Phase::Data, done, done + share as f32);
        plan.grow(
            from,
            to,
            Reveal::Trace,
            Shape::Poly {
                points: outline.clone(),
                closed: true,
                stroke: WHITE.into(),
                width: 1.5,
                dash: Dash::Solid,
                fill: Some((colour.clone(), FillStyle::Solid)),
            },
        );
        let mid = start + sweep / 2.0;
        let label_r = (radius + inner) / 2.0;
        let label_at = arc_point(centre, label_r.max(radius * 0.6), mid);
        let text = match chart.labels {
            Labels::Percent => Some(format!("{:.0}%", share * 100.0)),
            Labels::Values => Some(label_text(v)),
            Labels::Off => None,
        };
        if let Some(text) = text {
            let white = Some(WHITE.to_owned());
            plan.push(
                to,
                Shape::Text {
                    rect: [
                        label_at[0] - 30.0,
                        label_at[1] - 8.0,
                        label_at[0] + 30.0,
                        label_at[1] + 8.0,
                    ],
                    text,
                    size: TEXT_SIZE,
                    align: Align::Center,
                    colour: white,
                },
            );
        }
        let (min, max) = outline
            .iter()
            .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| {
                (
                    [lo[0].min(p[0]), lo[1].min(p[1])],
                    [hi[0].max(p[0]), hi[1].max(p[1])],
                )
            });
        plan.datums.push(Datum {
            id: slug(chart.categories.get(c).map_or("", String::as_str)),
            value: label_text(v),
            point: label_at,
            rect: [min[0], min[1], max[0], max[1]],
        });
        start += sweep;
        done += share as f32;
    }
}

fn arc_point(centre: Point, radius: f32, angle: f64) -> Point {
    [
        centre[0] + radius * angle.cos() as f32,
        centre[1] + radius * angle.sin() as f32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vertex_sits_at_its_share_of_the_length() {
        assert_eq!(
            vertex_shares(&[[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]]),
            vec![0.0, 3.0 / 7.0, 1.0]
        );
        assert_eq!(vertex_shares(&[[1.0, 1.0]]), vec![0.0]);
    }
}
