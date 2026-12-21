//! The `uml_sequence` element: a Mermaid `sequenceDiagram` source rendered as native UML.
//! Participants, lifelines, activation bars, messages, notes, fragments and frames expand into
//! ordinary elements through the source-element dispatcher, so render, export, replay, inspect,
//! search and marks all work without extra hooks.
use crate::geometry::{self, Point};
use crate::import::colour::{self, Swatch};
use crate::import::graph::Role;
use crate::import::mermaid;
use crate::import::mermaid::sequence::{Event, Message, Sequence};
use crate::render::text::{self as typeset, Type};
use crate::scene::{Align, Arrowhead, Dash, Element, FillStyle, Font, Hand, SequenceData, Style};
use crate::source_element::{Ctx, SourceError, SourceKind};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Characters of Mermaid source one sequence element may hold.
pub const MAX_CHARS: usize = 100_000;
/// Most participants one sequence may draw.
pub const MAX_PARTICIPANTS: usize = 100;
/// Most messages one sequence may draw.
pub const MAX_MESSAGES: usize = 2_000;

/// The source a new `uml_sequence` element starts with.
pub const EXAMPLE: &str = "sequenceDiagram
participant A as Alice
participant B as Bob
A->>B: Hello
alt ok
B-->>A: Hi
end
";

const BODY: f32 = 14.0;
/// Message label text size in world units.
pub const LABEL_SIZE: f32 = 12.0;
const NOTE_SIZE: f32 = 13.0;
const BAR_WIDTH: f32 = 12.0;
const BAR_OFFSET: f32 = 6.0;
const HEAD_GAP: f32 = 32.0;
const ROW: f32 = 36.0;
const MIRROR_MIN_HEIGHT: f32 = 600.0;
const LOOP_DROP: f32 = 22.0;

fn look(size: f32, weight: f32) -> Type {
    Type {
        font: Font::Sans,
        size,
        weight,
        italic: false,
    }
}

pub fn sample_data() -> SequenceData {
    SequenceData {
        text: EXAMPLE.into(),
        reveal: None,
    }
}

fn text_style(size: f32, weight: f32, align: Align, color: Option<&str>, opacity: f32) -> Style {
    Style {
        stroke: color.map(str::to_owned).unwrap_or_else(|| "auto".into()),
        fill: "transparent".into(),
        stroke_width: 0.0,
        font: Some(Font::Sans),
        font_size: Some(size),
        align: Some(align),
        bold: weight >= 600.0,
        text_color: color.map(str::to_owned),
        opacity,
        corner_radius: 0.0,
        fill_style: FillStyle::None,
        ..Style::default()
    }
}

fn box_style(
    swatch: Swatch,
    width: f32,
    radius: f32,
    opacity: f32,
    font_size: Option<f32>,
) -> Style {
    Style {
        stroke: swatch.stroke.into(),
        fill: swatch.fill.into(),
        stroke_width: width,
        corner_radius: radius,
        opacity,
        font: Some(Font::Sans),
        font_size,
        align: Some(Align::Center),
        ..Style::default()
    }
}

fn path_style(stroke: &str, width: f32, dash: Dash, fill: &str, opacity: f32) -> Style {
    Style {
        stroke: stroke.into(),
        fill: fill.into(),
        stroke_width: width,
        corner_radius: 0.0,
        dash,
        opacity,
        fill_style: if fill == "transparent" {
            FillStyle::None
        } else {
            FillStyle::Solid
        },
        ..Style::default()
    }
}

fn wrap_lines(content: &str, size: f32, weight: f32, max: f32) -> Vec<String> {
    if content.trim().is_empty() {
        return Vec::new();
    }
    typeset::wrap(content, look(size, weight), max.max(1.0), 8).lines
}

fn lines_width(lines: &[String], size: f32, weight: f32) -> f32 {
    let t = look(size, weight);
    lines
        .iter()
        .map(|line| typeset::advance(line, t))
        .fold(0.0_f32, f32::max)
}

fn line_height(size: f32) -> f32 {
    size * typeset::LINE
}

#[allow(clippy::too_many_arguments)]
fn text_child(
    id: String,
    rect: [f32; 4],
    content: &str,
    size: f32,
    weight: f32,
    align: Align,
    color: Option<&str>,
    opacity: f32,
) -> Element {
    Element {
        id,
        kind: "text".into(),
        x: rect[0],
        y: rect[1],
        w: rect[2].max(1.0),
        h: rect[3].max(1.0),
        label: Some(content.to_owned()),
        style: text_style(size, weight, align, color, opacity),
        ..Element::default()
    }
}

fn bounds_of(points: &[Point]) -> ([f32; 4], Vec<[f32; 2]>) {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in points {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    if points.is_empty() || b[0] > b[2] {
        return ([0.0; 4], Vec::new());
    }
    let local = points.iter().map(|p| [p[0] - b[0], p[1] - b[1]]).collect();
    ([b[0], b[1], b[2] - b[0], b[3] - b[1]], local)
}

fn path_child(id: String, kind: &str, points: &[Point], closed: bool, mut style: Style) -> Element {
    let (rect, local) = bounds_of(points);
    style.fill_style = if style.fill == "transparent" {
        FillStyle::None
    } else {
        FillStyle::Solid
    };
    Element {
        id,
        kind: kind.into(),
        x: rect[0],
        y: rect[1],
        w: rect[2],
        h: rect[3],
        points: local,
        closed,
        style,
        ..Element::default()
    }
}

/// Parses a `uml_sequence` source, returning its sequence and parse warnings.
pub fn parse_text(text: &str) -> Result<(Sequence, Vec<String>), SourceError> {
    if text.chars().count() > MAX_CHARS {
        return Err(SourceError::new(format!(
            "the sequence source is longer than {MAX_CHARS} characters"
        )));
    }
    let source = mermaid::open(text)
        .ok_or_else(|| SourceError::new("This is not a Mermaid sequence diagram"))?;
    if source.kind != mermaid::Kind::Sequence {
        return Err(SourceError::new(format!(
            "This is not a Mermaid sequence diagram (found {})",
            source.kind.name()
        )));
    }
    let sequence = mermaid::sequence::parse(&source);
    if sequence.people.is_empty() {
        return Err(SourceError::new(
            "This Mermaid sequence diagram has nothing to draw",
        ));
    }
    if sequence.people.len() > MAX_PARTICIPANTS {
        return Err(SourceError::new(format!(
            "a sequence may have at most {MAX_PARTICIPANTS} participants"
        )));
    }
    let messages = sequence
        .events
        .iter()
        .filter(|event| matches!(event, Event::Message(_)))
        .count();
    if messages > MAX_MESSAGES {
        return Err(SourceError::new(format!(
            "a sequence may have at most {MAX_MESSAGES} messages"
        )));
    }
    let warnings = sequence.warnings.clone();
    Ok((sequence, warnings))
}

fn parse_data(data: &SequenceData) -> Result<(Sequence, Vec<String>), SourceError> {
    parse_text(&data.text)
}

fn parse_element(e: &Element) -> Result<(Sequence, Vec<String>), SourceError> {
    let data = e
        .uml_sequence
        .as_ref()
        .ok_or_else(|| SourceError::new("this element is not a UML sequence"))?;
    parse_data(data)
}

fn mirror_actors(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !(lower.contains("\"mirroractors\": false")
        || lower.contains("\"mirroractors\":false")
        || lower.contains("mirroractors: false")
        || lower.contains("mirroractors:false"))
}

/// The source text of the element as `&str`.
pub fn source_text(e: &Element) -> &str {
    e.uml_sequence
        .as_ref()
        .map(|s| s.text.as_str())
        .unwrap_or("")
}

/// The mark id of a participant.
pub fn participant_mark(id: &str) -> String {
    format!("p:{id}")
}

/// The mark id of a message, numbered from 1 in event order.
pub fn message_mark(index: usize) -> String {
    format!("m:{index}")
}

fn message_count(sequence: &Sequence) -> usize {
    sequence
        .events
        .iter()
        .filter(|event| matches!(event, Event::Message(_)))
        .count()
}

struct LabelMetrics {
    lines: Vec<String>,
    width: f32,
    height: f32,
}

fn measure_label(m: &Message) -> LabelMetrics {
    let lines = wrap_lines(&m.text, LABEL_SIZE, 500.0, 240.0);
    LabelMetrics {
        width: lines_width(&lines, LABEL_SIZE, 500.0),
        height: lines.len() as f32 * line_height(LABEL_SIZE),
        lines,
    }
}

fn note_metrics(text: &str, max_width: f32) -> (Vec<String>, [f32; 2]) {
    let lines = wrap_lines(text, NOTE_SIZE, 450.0, max_width);
    let w = (lines_width(&lines, NOTE_SIZE, 450.0) + 24.0).max(48.0);
    let h = (lines.len().max(1) as f32 * line_height(NOTE_SIZE) + 16.0).max(28.0);
    (lines, [w, h])
}

struct Natural {
    size: [f32; 2],
    children: Vec<Element>,
}

struct Bar {
    person: usize,
    depth: usize,
    top: f32,
    bottom: Option<f32>,
}

struct Frame {
    kind: String,
    text: String,
    fill: Option<String>,
    top: f32,
    bottom: f32,
    depth: usize,
    first: Option<usize>,
    last: Option<usize>,
    reach: [f32; 2],
    parts: Vec<(f32, String)>,
}

fn touch_frames(frames: &mut [Frame], open: &[usize], a: usize, b: usize, reach: [f32; 2]) {
    for &fi in open {
        let frame = &mut frames[fi];
        match frame.first {
            None => {
                frame.first = Some(a);
                frame.reach[0] = reach[0];
            }
            Some(first) if a < first => {
                frame.first = Some(a);
                frame.reach[0] = reach[0];
            }
            Some(first) if a == first => frame.reach[0] = frame.reach[0].max(reach[0]),
            _ => {}
        }
        match frame.last {
            None => {
                frame.last = Some(b);
                frame.reach[1] = reach[1];
            }
            Some(last) if b > last => {
                frame.last = Some(b);
                frame.reach[1] = reach[1];
            }
            Some(last) if b == last => frame.reach[1] = frame.reach[1].max(reach[1]),
            _ => {}
        }
    }
}

fn participant_swatch(p: &mermaid::sequence::Person) -> Swatch {
    if p.actor {
        colour::GREEN
    } else {
        Role::guess(&p.label).unwrap_or_default().swatch()
    }
}

fn frame_extent(frame: &Frame, frames: &[Frame], x: &[f32], n: usize) -> (f32, f32) {
    let (first, last) = match (frame.first, frame.last) {
        (Some(a), Some(b)) => (a.min(n.saturating_sub(1)), b.min(n.saturating_sub(1))),
        _ => (0, n.saturating_sub(1)),
    };
    let inner = frames
        .iter()
        .filter(|g| g.top > frame.top && g.bottom < frame.bottom)
        .map(|g| g.depth)
        .max();
    let pad = inner.map_or(0.0, |d| 10.0 * (d - frame.depth) as f32);
    let mut lo = x[first] - frame.reach[0].max(24.0) - pad - 12.0;
    let mut hi = x[last] + frame.reach[1].max(24.0) + pad + 12.0;
    for g in frames
        .iter()
        .filter(|g| g.top > frame.top && g.bottom < frame.bottom)
    {
        if let (Some(a), Some(b)) = (g.first, g.last) {
            let a = a.min(n.saturating_sub(1));
            let b = b.min(n.saturating_sub(1));
            lo = lo.min(x[a] - g.reach[0].max(24.0) - 12.0 * (1 + g.depth - frame.depth) as f32);
            hi = hi.max(x[b] + g.reach[1].max(24.0) + 12.0 * (1 + g.depth - frame.depth) as f32);
        }
    }
    let mut needed = if frame.kind.is_empty() {
        40.0
    } else {
        let tag = typeset::advance(&frame.kind, look(12.0, 700.0)) + 24.0;
        let guard = if frame.text.is_empty() {
            0.0
        } else {
            typeset::advance(&format!("[{}]", frame.text), look(12.0, 450.0)) + 12.0
        };
        let parts = frame
            .parts
            .iter()
            .filter(|(_, t)| !t.is_empty())
            .map(|(_, t)| typeset::advance(&format!("[{t}]"), look(12.0, 450.0)) + 24.0)
            .fold(0.0_f32, f32::max);
        tag + guard + 18.0 + parts
    };
    needed = needed.min(760.0);
    hi = hi.max(lo + needed);
    (lo, hi)
}

fn natural_layout(
    sequence: &Sequence,
    owner: &Element,
    hand: Hand,
    mirror_enabled: bool,
    theme: &crate::render::Theme,
) -> Natural {
    let opacity = owner.style.opacity;
    let n = sequence.people.len();
    let label_look = look(BODY, 500.0);
    let box_w: Vec<f32> = sequence
        .people
        .iter()
        .map(|p| (typeset::advance(&p.label, label_look) + 24.0).max(64.0))
        .collect();
    let box_h = (line_height(BODY) + 20.0).max(40.0);
    let title = sequence
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let origin_y = if title.is_some() { 36.0 } else { 0.0 };

    let message_count = message_count(sequence);
    let mut label_metrics: Vec<LabelMetrics> = Vec::with_capacity(message_count);
    for event in &sequence.events {
        if let Event::Message(m) = event {
            label_metrics.push(measure_label(m));
        }
    }

    // Column centres and gaps: box edges stay at least 40 apart, and every label fits between the
    // lifelines it spans with room for the arrowheads.
    let mut gaps: Vec<f32> = (1..n)
        .map(|i| (box_w[i - 1] + box_w[i]) / 2.0 + 40.0)
        .collect();
    let need = |gaps: &mut Vec<f32>, a: usize, b: usize, room: f32| {
        if a >= b || b >= n {
            return;
        }
        let span = b - a;
        let have: f32 = gaps[a..b].iter().sum();
        if have < room {
            let each = (room - have) / span as f32;
            for gap in &mut gaps[a..b] {
                *gap += each;
            }
        }
    };
    let mut msg_i = 0usize;
    for event in &sequence.events {
        match event {
            Event::Message(m) => {
                let metrics = &label_metrics[msg_i];
                msg_i += 1;
                if m.from != m.to {
                    let (a, b) = (m.from.min(m.to), m.from.max(m.to));
                    need(&mut gaps, a, b, metrics.width + 32.0);
                } else {
                    let loop_w = (metrics.width + 24.0).max(60.0);
                    if m.from + 1 < n {
                        need(&mut gaps, m.from, m.from + 1, loop_w + 30.0);
                    }
                }
            }
            Event::Note {
                first,
                last,
                side,
                text,
            } => {
                let (_, size) = note_metrics(text, 220.0);
                let w = size[0];
                match side {
                    -1 if *first > 0 => need(&mut gaps, first - 1, *first, w + 32.0),
                    -1 => {}
                    1 if last + 1 < n => need(&mut gaps, *last, last + 1, w + 32.0),
                    1 => {}
                    _ if first == last => {
                        let half = w / 2.0 + 16.0;
                        if *first > 0 {
                            need(&mut gaps, first - 1, *first, half + 20.0);
                        }
                        if last + 1 < n {
                            need(&mut gaps, *last, last + 1, half + 20.0);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut x = Vec::with_capacity(n);
    let mut at = box_w.first().map_or(0.0, |w| w / 2.0);
    for i in 0..n {
        if i > 0 {
            at += gaps[i - 1];
        }
        x.push(at);
    }

    // Walk the events once, recording every child's geometry in natural coordinates.
    let mut children: Vec<Element> = Vec::new();
    let mut bars: Vec<Bar> = Vec::new();
    let mut open_bars: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut frames: Vec<Frame> = Vec::new();
    let mut open_frames: Vec<usize> = Vec::new();
    let mut notes: Vec<(usize, [f32; 4], Vec<String>, String)> = Vec::new();
    let mut born = vec![None; n];
    let mut died: Vec<Option<f32>> = vec![None; n];
    let mut creating: Vec<usize> = Vec::new();
    let mut dying: Vec<usize> = Vec::new();
    let mut destroyed_at: Vec<Option<f32>> = vec![None; n];

    let mut y = origin_y + box_h + HEAD_GAP;
    let mut msg_i = 0usize;
    let mut last_arrow_y: Option<f32> = None;
    let mut had_event = false;

    let bar_x = |person: usize, depth: usize| -> f32 {
        x[person] - BAR_WIDTH / 2.0 + BAR_OFFSET * depth as f32
    };
    // Where a message end meets its lifeline at `y`, accounting for an open activation bar.
    let meet =
        |person: usize, open_bars: &[Vec<usize>], bars: &[Bar], right: bool, y: f32| -> f32 {
            if let Some(&bi) = open_bars[person].last() {
                let b = &bars[bi];
                if y >= b.top - 0.5 && y <= b.bottom.unwrap_or(f32::INFINITY) + 0.5 {
                    let left = bar_x(person, b.depth);
                    return if right { left + BAR_WIDTH } else { left };
                }
            }
            x[person]
        };

    for event in &sequence.events {
        match event {
            Event::Message(m) => {
                let metrics = &label_metrics[msg_i];
                let index = msg_i + 1;
                msg_i += 1;
                had_event = true;
                let creates = creating.contains(&m.to);
                let lines = metrics.lines.len();
                let label_h = metrics.height;
                let is_self = m.from == m.to;
                let (row_h, arrow_y) = if is_self {
                    let top = if lines > 0 {
                        y + 2.0 + label_h + 4.0
                    } else {
                        y + 12.0
                    };
                    let row_h = ((top + LOOP_DROP + 12.0) - y).max(ROW);
                    (row_h, top)
                } else {
                    let extra = lines.saturating_sub(1) as f32 * line_height(LABEL_SIZE);
                    let row_h = ROW + extra;
                    let arrow_y = if lines > 0 {
                        y + row_h - 12.0
                    } else {
                        y + 18.0
                    };
                    (row_h, arrow_y)
                };
                if creates {
                    creating.retain(|v| *v != m.to);
                    born[m.to] = Some(arrow_y);
                }
                let start_bar = if m.activate {
                    let depth = open_bars[m.to].len();
                    let idx = bars.len();
                    bars.push(Bar {
                        person: m.to,
                        depth,
                        top: arrow_y,
                        bottom: None,
                    });
                    open_bars[m.to].push(idx);
                    true
                } else {
                    false
                };
                let _ = start_bar;
                let start_x = meet(m.from, &open_bars, &bars, x[m.to] >= x[m.from], arrow_y);
                let mut label_rect = None;
                if is_self {
                    let loop_w = (metrics.width + 24.0).max(60.0);
                    let right = (x[m.from] + loop_w).max(start_x + 20.0);
                    let end_x = meet(m.from, &open_bars, &bars, true, arrow_y + LOOP_DROP);
                    let points = vec![
                        [start_x, arrow_y],
                        [right, arrow_y],
                        [right, arrow_y + LOOP_DROP],
                        [end_x, arrow_y + LOOP_DROP],
                    ];
                    let lost = m.head == Arrowhead::Bar;
                    let mut style = path_style(
                        "auto",
                        1.75,
                        if m.dashed { Dash::Dashed } else { Dash::Solid },
                        "transparent",
                        opacity,
                    );
                    style.arrow_start = m.both.then_some(Arrowhead::Arrow);
                    style.arrow_end = if lost {
                        Some(Arrowhead::None)
                    } else {
                        match m.head {
                            Arrowhead::Arrow => None,
                            other => Some(other),
                        }
                    };
                    style.font_size = Some(LABEL_SIZE);
                    children.push(path_child(
                        format!("{}/m/{}", owner.id, index),
                        "arrow",
                        &points,
                        false,
                        style,
                    ));
                    if lost {
                        let (cx, cy) = (end_x - 2.0, arrow_y + LOOP_DROP);
                        for (k, dir) in [1.0_f32, -1.0_f32].iter().enumerate() {
                            let mut cross =
                                path_style("auto", 1.75, Dash::Solid, "transparent", opacity);
                            cross.corner_radius = 0.0;
                            children.push(path_child(
                                format!("{}/m/{}/lost{k}", owner.id, index),
                                "line",
                                &[[cx - 5.0 * dir, cy - 5.0], [cx + 5.0 * dir, cy + 5.0]],
                                false,
                                cross,
                            ));
                        }
                    }
                    if !metrics.lines.is_empty() {
                        let w = metrics.width + 8.0;
                        let left = (x[m.from] + loop_w / 2.0 - w / 2.0).max(x[m.from] + 4.0);
                        let rect = [left, y + 2.0, w, label_h + 2.0];
                        label_rect = Some(rect);
                        children.push(text_child(
                            format!("{}/m/{}/label", owner.id, index),
                            rect,
                            &metrics.lines.join("\n"),
                            LABEL_SIZE,
                            500.0,
                            Align::Center,
                            None,
                            opacity,
                        ));
                    }
                    let _ = &label_rect;
                    let reach = [24.0, (right - x[m.from]).max(24.0) + 16.0];
                    touch_frames(&mut frames, &open_frames, m.from, m.from, reach);
                } else {
                    let right = x[m.to] > x[m.from];
                    let end_x = if creates {
                        x[m.to]
                            + if right {
                                -box_w[m.to] / 2.0
                            } else {
                                box_w[m.to] / 2.0
                            }
                    } else {
                        meet(m.to, &open_bars, &bars, !right, arrow_y)
                    };
                    let points = vec![[start_x, arrow_y], [end_x, arrow_y]];
                    let lost = m.head == Arrowhead::Bar;
                    let mut style = path_style(
                        "auto",
                        1.75,
                        if m.dashed { Dash::Dashed } else { Dash::Solid },
                        "transparent",
                        opacity,
                    );
                    style.arrow_start = m.both.then_some(Arrowhead::Arrow);
                    style.arrow_end = if lost {
                        Some(Arrowhead::None)
                    } else {
                        match m.head {
                            Arrowhead::Arrow => None,
                            other => Some(other),
                        }
                    };
                    style.font_size = Some(LABEL_SIZE);
                    children.push(path_child(
                        format!("{}/m/{}", owner.id, index),
                        "arrow",
                        &points,
                        false,
                        style,
                    ));
                    if lost {
                        let dir = if end_x >= start_x { 1.0_f32 } else { -1.0_f32 };
                        let cx = end_x - 2.0 * dir;
                        let cy = arrow_y;
                        for (k, lean) in [1.0_f32, -1.0_f32].iter().enumerate() {
                            let mut cross =
                                path_style("auto", 1.75, Dash::Solid, "transparent", opacity);
                            cross.corner_radius = 0.0;
                            children.push(path_child(
                                format!("{}/m/{}/lost{k}", owner.id, index),
                                "line",
                                &[[cx - 5.0, cy - 5.0 * lean], [cx + 5.0, cy + 5.0 * lean]],
                                false,
                                cross,
                            ));
                        }
                    }
                    if !metrics.lines.is_empty() {
                        let center = (x[m.from] + x[m.to]) / 2.0;
                        let w = metrics.width + 8.0;
                        let rect = [center - w / 2.0, y + 2.0, w, label_h + 2.0];
                        label_rect = Some(rect);
                        children.push(text_child(
                            format!("{}/m/{}/label", owner.id, index),
                            rect,
                            &metrics.lines.join("\n"),
                            LABEL_SIZE,
                            500.0,
                            Align::Center,
                            None,
                            opacity,
                        ));
                    }
                    let (a, b) = (m.from.min(m.to), m.from.max(m.to));
                    touch_frames(&mut frames, &open_frames, a, b, [24.0, 24.0]);
                    let _ = &label_rect;
                }
                if m.deactivate
                    && let Some(bi) = open_bars[m.from].pop()
                {
                    bars[bi].bottom = Some(arrow_y.max(bars[bi].top + 14.0));
                }
                for v in [m.from, m.to] {
                    if dying.contains(&v) {
                        dying.retain(|d| *d != v);
                        died[v] = Some(arrow_y);
                        for bi in open_bars[v].drain(..) {
                            bars[bi].bottom = Some(arrow_y.max(bars[bi].top + 14.0));
                        }
                    }
                }
                last_arrow_y = Some(arrow_y);
                y += row_h;
            }
            Event::Note {
                first,
                last,
                side,
                text,
            } => {
                had_event = true;
                let (_lines, size) = note_metrics(text, 220.0);
                let span = x[*last] - x[*first];
                let mut w = size[0];
                let mut h = size[1];
                if *side == 0 && first != last {
                    let _ = span;
                    let (lines2, size2) = note_metrics(text, (span + 24.0).max(220.0));
                    w = size2[0].max(span + 40.0);
                    h = size2[1];
                    let _ = lines2;
                } else if *side == 0 {
                    w = w.max(80.0);
                }
                let left = match side {
                    -1 => x[*first] - w - 14.0,
                    1 => x[*last] + 14.0,
                    _ => {
                        let w = w.max(if first == last { 0.0 } else { span + 56.0 });
                        (x[*first] + x[*last] - w) / 2.0
                    }
                };
                let lines = wrap_lines(text, NOTE_SIZE, 450.0, w - 24.0);
                let top = y - 6.0;
                let rect = [left, top, w, h];
                let reach = [
                    (x[*first] - left + 10.0).max(24.0),
                    (left + w - x[*last] + 10.0).max(24.0),
                ];
                touch_frames(&mut frames, &open_frames, *first, *last, reach);
                notes.push((notes.len(), rect, lines, text.clone()));
                y += h + 18.0;
            }
            Event::Activate(v) => {
                let top = last_arrow_y.unwrap_or(y - 12.0);
                let depth = open_bars[*v].len();
                let idx = bars.len();
                bars.push(Bar {
                    person: *v,
                    depth,
                    top,
                    bottom: None,
                });
                open_bars[*v].push(idx);
            }
            Event::Deactivate(v) => {
                if let Some(bi) = open_bars[*v].pop() {
                    let end = last_arrow_y.unwrap_or(y - 14.0);
                    bars[bi].bottom = Some(end.max(bars[bi].top + 14.0));
                }
            }
            Event::Create(v) => creating.push(*v),
            Event::Destroy(v) => {
                dying.push(*v);
                destroyed_at[*v] = Some(y - 4.0);
            }
            Event::Open { kind, text, fill } => {
                had_event = true;
                if open_frames.len() >= crate::import::graph::MAX_DEPTH {
                    continue;
                }
                let depth = open_frames.len();
                let top = if kind.is_empty() { y - 6.0 } else { y - 8.0 };
                open_frames.push(frames.len());
                frames.push(Frame {
                    kind: kind.clone(),
                    text: text.clone(),
                    fill: fill.clone(),
                    top,
                    bottom: y,
                    depth,
                    first: None,
                    last: None,
                    reach: [24.0, 24.0],
                    parts: Vec::new(),
                });
                y += if kind.is_empty() { 10.0 } else { 30.0 };
            }
            Event::Else(text) => {
                if let Some(&fi) = open_frames.last() {
                    let sep = y;
                    frames[fi].parts.push((sep, text.clone()));
                    y += 28.0;
                }
            }
            Event::End => {
                if let Some(fi) = open_frames.pop() {
                    frames[fi].bottom = (y - 8.0).max(frames[fi].top + 18.0);
                    y += 14.0;
                }
            }
        }
    }
    let content_bottom = if had_event {
        (y - 4.0).max(origin_y + box_h + 16.0)
    } else {
        origin_y + box_h + 10.0
    };
    for v in dying.drain(..) {
        let death_y = destroyed_at[v].unwrap_or(content_bottom - 4.0);
        died[v] = Some(death_y);
        for bi in open_bars[v].drain(..) {
            bars[bi].bottom = Some(death_y.max(bars[bi].top + 14.0));
        }
    }
    for bar in &mut bars {
        let bottom = bar
            .bottom
            .get_or_insert((content_bottom - 6.0).max(bar.top + 14.0));
        *bottom = (*bottom).max(bar.top + 14.0);
    }

    let mirror = mirror_enabled && (content_bottom - origin_y) > MIRROR_MIN_HEIGHT;
    let footer_top = content_bottom + 22.0;
    let lifeline_bottom = if mirror { footer_top } else { content_bottom };

    // Title placeholder (added after the extent shift, centred on the final width).
    if title.is_some() {
        // The top space is already reserved by `origin_y`.
    }

    // Group backgrounds first.
    let groups_len = sequence.groups.len();
    let mut spans: Vec<Option<(f32, f32)>> = vec![None; groups_len];
    for (i, p) in sequence.people.iter().enumerate() {
        if let Some(g) = p.group.filter(|&g| g < groups_len) {
            let lo = x[i] - box_w[i] / 2.0;
            let hi = x[i] + box_w[i] / 2.0;
            spans[g] = Some(match spans[g] {
                Some((a, b)) => (a.min(lo), b.max(hi)),
                None => (lo, hi),
            });
        }
    }
    let mut group_children = Vec::new();
    for (g, span) in spans.iter().enumerate() {
        let Some((lo, hi)) = span else { continue };
        let (group_title, fill) = &sequence.groups[g];
        let head = if group_title.is_empty() { 14.0 } else { 30.0 };
        let fill = fill.clone().unwrap_or_else(|| colour::CLUSTER.fill.into());
        let alpha = if fill.trim().len() == 7 { 0.35 } else { 1.0 };
        let mut style = box_style(
            Swatch {
                stroke: colour::CLUSTER.stroke,
                fill: colour::CLUSTER.fill,
            },
            1.0,
            0.0,
            opacity,
            None,
        );
        style.fill = colour::fade(&fill, alpha);
        group_children.push(Element {
            id: format!("{}/g/{}", owner.id, g),
            kind: "rect".into(),
            x: *lo - 14.0,
            y: origin_y - head,
            w: hi - lo + 28.0,
            h: (content_bottom + 12.0 + head) - origin_y,
            style,
            ..Element::default()
        });
        if !group_title.is_empty() {
            group_children.push(text_child(
                format!("{}/g/{}/title", owner.id, g),
                [
                    *lo - 2.0,
                    origin_y - head + 6.0,
                    (hi - lo).max(40.0),
                    line_height(13.0),
                ],
                group_title,
                13.0,
                500.0,
                Align::Left,
                None,
                opacity,
            ));
        }
    }

    // Frames (highlight rects and fragment frames with pentagon operator tags and guards).
    let mut frame_children = Vec::new();
    for (fi, frame) in frames.iter().enumerate() {
        let (lo, hi) = frame_extent(frame, &frames, &x, n);
        let top = frame.top;
        let height = (frame.bottom - frame.top).max(18.0);
        if frame.kind.is_empty() {
            let fill = frame
                .fill
                .clone()
                .unwrap_or_else(|| colour::CLUSTER.fill.into());
            let alpha = if fill.trim().len() == 7 { 0.45 } else { 1.0 };
            let mut style = path_style("transparent", 0.0, Dash::Solid, "transparent", opacity);
            style.fill = colour::fade(&fill, alpha);
            style.corner_radius = 4.0;
            frame_children.push(Element {
                id: format!("{}/f/{}", owner.id, fi),
                kind: "rect".into(),
                x: lo,
                y: top,
                w: hi - lo,
                h: height,
                style,
                ..Element::default()
            });
            continue;
        }
        let mut style = box_style(colour::CLUSTER, 1.25, 2.0, opacity, None);
        style.fill = colour::CLUSTER.fill.into();
        frame_children.push(Element {
            id: format!("{}/f/{}", owner.id, fi),
            kind: "rect".into(),
            x: lo,
            y: top,
            w: hi - lo,
            h: height,
            style,
            ..Element::default()
        });
        let tag_h = 20.0;
        let tag_w = typeset::advance(&frame.kind, look(12.0, 700.0)) + 16.0;
        // UML operator pentagon: a rectangle with its bottom-right corner cut off.
        let cut = 6.0;
        let pentagon = vec![
            [lo, top],
            [lo + tag_w, top],
            [lo + tag_w, top + tag_h - cut],
            [lo + tag_w - cut, top + tag_h],
            [lo, top + tag_h],
        ];
        let tag_fill_color = theme.panel.mix(theme.wash, 0.45);
        let tag_fill = crate::contrast::color_to_hex(tag_fill_color);
        let tag_ink = crate::contrast::color_to_hex(theme.on(tag_fill_color));
        let mut tag_style =
            path_style(colour::CLUSTER.stroke, 1.25, Dash::Solid, &tag_fill, opacity);
        tag_style.corner_radius = 0.0;
        frame_children.push(path_child(
            format!("{}/f/{}/tag", owner.id, fi),
            "freehand",
            &pentagon,
            true,
            tag_style,
        ));
        frame_children.push(text_child(
            format!("{}/f/{}/tag-text", owner.id, fi),
            [lo + 6.0, top + 2.0, tag_w - 10.0, line_height(12.0)],
            &frame.kind,
            12.0,
            700.0,
            Align::Left,
            Some(&tag_ink),
            opacity,
        ));
        if !frame.text.is_empty() {
            frame_children.push(text_child(
                format!("{}/f/{}/guard", owner.id, fi),
                [
                    lo + tag_w + 8.0,
                    top + 2.0,
                    (hi - lo - tag_w - 16.0).max(24.0),
                    line_height(12.0),
                ],
                &format!("[{}]", frame.text),
                12.0,
                450.0,
                Align::Left,
                None,
                opacity,
            ));
        }
        for (k, (sep_y, text)) in frame.parts.iter().enumerate() {
            let mut line_style = path_style(
                colour::CLUSTER.stroke,
                1.25,
                Dash::Dashed,
                "transparent",
                opacity,
            );
            line_style.corner_radius = 0.0;
            frame_children.push(path_child(
                format!("{}/f/{}/sep/{}/line", owner.id, fi, k),
                "line",
                &[[lo, *sep_y], [hi, *sep_y]],
                false,
                line_style,
            ));
            if !text.is_empty() {
                frame_children.push(text_child(
                    format!("{}/f/{}/sep/{}/text", owner.id, fi, k),
                    [
                        lo + 12.0,
                        sep_y + 3.0,
                        (hi - lo - 24.0).max(24.0),
                        line_height(12.0),
                    ],
                    &format!("[{text}]"),
                    12.0,
                    450.0,
                    Align::Left,
                    None,
                    opacity,
                ));
            }
        }
    }

    // Participants, lifelines and mirrored footer boxes.
    let mut people_children = Vec::new();
    let mut lifeline_children = Vec::new();
    for (i, p) in sequence.people.iter().enumerate() {
        let swatch = participant_swatch(p);
        let w = box_w[i];
        let header_top = match born[i] {
            Some(create_y) => create_y - box_h / 2.0,
            None => origin_y,
        };
        let header_rect = [x[i] - w / 2.0, header_top, w, box_h];
        let style = box_style(
            swatch,
            1.25,
            if p.actor { box_h / 2.0 } else { 8.0 },
            opacity,
            Some(BODY),
        );
        let header = Element {
            id: format!("{}/p/{}", owner.id, p.id),
            kind: "rect".into(),
            x: header_rect[0],
            y: header_rect[1],
            w: header_rect[2],
            h: header_rect[3],
            label: Some(p.label.clone()),
            style,
            ..Element::default()
        };
        let base = header_rect[1] + header_rect[3];
        let end = died[i].unwrap_or(lifeline_bottom).max(base + 1.0);
        let mut life_style = path_style(
            colour::CLUSTER.stroke,
            1.25,
            Dash::Dashed,
            "transparent",
            opacity,
        );
        life_style.corner_radius = 0.0;
        lifeline_children.push(path_child(
            format!("{}/life/{}", owner.id, p.id),
            "line",
            &[[x[i], base], [x[i], end]],
            false,
            life_style,
        ));
        if let Some(die_y) = died[i] {
            let mut cross_style = path_style(
                colour::RED.stroke,
                1.25,
                Dash::Solid,
                "transparent",
                opacity,
            );
            cross_style.corner_radius = 0.0;
            for (k, flip) in [-1.0_f32, 1.0_f32].iter().enumerate() {
                lifeline_children.push(path_child(
                    format!("{}/life/{}/x{k}", owner.id, p.id),
                    "line",
                    &[
                        [x[i] - 7.0, die_y - 7.0 * flip],
                        [x[i] + 7.0, die_y + 7.0 * flip],
                    ],
                    false,
                    cross_style.clone(),
                ));
            }
        }
        people_children.push(header);
        if mirror && died[i].is_none() {
            let mut foot_style = box_style(
                swatch,
                1.25,
                if p.actor { box_h / 2.0 } else { 8.0 },
                opacity,
                Some(BODY),
            );
            foot_style.align = Some(Align::Center);
            people_children.push(Element {
                id: format!("{}/footer/{}", owner.id, p.id),
                kind: "rect".into(),
                x: x[i] - w / 2.0,
                y: footer_top,
                w,
                h: box_h,
                label: Some(p.label.clone()),
                style: foot_style,
                ..Element::default()
            });
        }
    }

    // Activation bars.
    let mut bar_children = Vec::new();
    for (bi, bar) in bars.iter().enumerate() {
        let top = bar.top;
        let bottom = bar.bottom.unwrap_or(top + 14.0).max(top + 14.0);
        let style = box_style(colour::PURPLE, 1.25, 2.0, opacity, None);
        bar_children.push(Element {
            id: format!("{}/a/{}", owner.id, bi),
            kind: "rect".into(),
            x: bar_x(bar.person, bar.depth),
            y: top,
            w: BAR_WIDTH,
            h: bottom - top,
            style,
            ..Element::default()
        });
    }

    // Notes: a folded-corner rectangle and its wrapped text.
    let mut note_children = Vec::new();
    for (index, rect, lines, _raw) in &notes {
        let mut style = box_style(colour::STICKY, 1.25, 0.0, opacity, Some(NOTE_SIZE));
        style.fill_style = FillStyle::Solid;
        note_children.push(Element {
            id: format!("{}/note/{}", owner.id, index),
            kind: "rect".into(),
            x: rect[0],
            y: rect[1],
            w: rect[2],
            h: rect[3],
            style,
            ..Element::default()
        });
        let fold = 10.0;
        let fold_points = vec![
            [rect[0] + rect[2] - fold, rect[1]],
            [rect[0] + rect[2] - fold, rect[1] + fold],
            [rect[0] + rect[2], rect[1] + fold],
        ];
        let mut fold_style = path_style(
            colour::STICKY.stroke,
            1.0,
            Dash::Solid,
            "transparent",
            opacity,
        );
        fold_style.corner_radius = 0.0;
        note_children.push(path_child(
            format!("{}/note/{}/fold", owner.id, index),
            "freehand",
            &fold_points,
            false,
            fold_style,
        ));
        note_children.push(text_child(
            format!("{}/note/{}/text", owner.id, index),
            [
                rect[0] + 10.0,
                rect[1] + 7.0,
                (rect[2] - 20.0).max(20.0),
                (rect[3] - 12.0).max(line_height(NOTE_SIZE)),
            ],
            &lines.join("\n"),
            NOTE_SIZE,
            450.0,
            Align::Left,
            Some(colour::INK),
            opacity,
        ));
    }

    // Title drawn last; the rest of the children are stacked in paint order.
    let mut all = Vec::new();
    all.extend(group_children);
    all.extend(frame_children);
    all.extend(lifeline_children);
    all.extend(people_children);
    all.extend(bar_children);
    all.extend(note_children);
    all.extend(children);

    // Shift the natural drawing to start at (0, 0). When a title is shown, the top space it
    // reserved stays part of the box.
    if !all.is_empty() {
        let mut min_x = f32::INFINITY;
        let mut min_y = if title.is_some() { 0.0 } else { f32::INFINITY };
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for e in &all {
            min_x = min_x.min(e.x);
            min_y = min_y.min(e.y);
            max_x = max_x.max(e.x + e.w);
            max_y = max_y.max(e.y + e.h);
        }
        let dx = -min_x;
        let dy = -min_y;
        for e in &mut all {
            e.x += dx;
            e.y += dy;
        }
        let width = (max_x - min_x).max(40.0);
        let height = (max_y - min_y).max(40.0);
        if let Some(title_text) = title {
            all.push(text_child(
                format!("{}/title", owner.id),
                [0.0, 4.0, width, line_height(18.0) + 4.0],
                &title_text,
                18.0,
                700.0,
                Align::Center,
                None,
                opacity,
            ));
        }
        for child in &mut all {
            child.hand = Some(hand);
        }
        Natural {
            size: [width, height.max(40.0)],
            children: all,
        }
    } else {
        Natural {
            size: [40.0, 40.0],
            children: all,
        }
    }
}

const EXPAND_CACHE_LIMIT: usize = 256;

#[derive(Default)]
struct ExpandCache {
    map: HashMap<u64, Rc<Vec<Element>>>,
    order: VecDeque<u64>,
}

thread_local! {
    static EXPAND_CACHE: RefCell<ExpandCache> = RefCell::default();
}

fn expand_cache_key(e: &Element, theme: &crate::render::Theme) -> Option<u64> {
    let data = e.uml_sequence.as_ref()?;
    let mut h = DefaultHasher::new();
    e.id.hash(&mut h);
    [e.x, e.y, e.w, e.h, e.style.opacity]
        .map(f32::to_bits)
        .hash(&mut h);
    e.hand.map(|hand| std::mem::discriminant(&hand)).hash(&mut h);
    data.text.hash(&mut h);
    data.reveal.map(f32::to_bits).hash(&mut h);
    theme.hash(&mut h);
    Some(h.finish())
}

fn expand_cached(e: &Element, ctx: &Ctx) -> Option<Rc<Vec<Element>>> {
    let theme = ctx.resolved_theme();
    let key = expand_cache_key(e, &theme)?;
    if let Some(found) = EXPAND_CACHE.with_borrow(|c| c.map.get(&key).cloned()) {
        return Some(found);
    }
    let built = Rc::new(expand(e, ctx, None).ok()?);
    EXPAND_CACHE.with_borrow_mut(|c| {
        if !c.map.contains_key(&key) {
            if c.map.len() >= EXPAND_CACHE_LIMIT {
                let drop_n = EXPAND_CACHE_LIMIT / 2;
                for _ in 0..drop_n {
                    if let Some(old) = c.order.pop_front() {
                        c.map.remove(&old);
                    }
                }
            }
            c.order.push_back(key);
            c.map.insert(key, built.clone());
        }
    });
    Some(built)
}

/// The natural `[width, height]` of a sequence element at scale 1.
pub fn natural_size(e: &Element) -> Option<[f32; 2]> {
    let (sequence, _) = parse_element(e).ok()?;
    let hand = e.hand.unwrap_or(Hand::Clean);
    let mirror = mirror_actors(source_text(e));
    let theme = crate::render::Theme::on_paper(None, false);
    Some(natural_layout(&sequence, e, hand, mirror, &theme).size)
}

/// Resizes an element's box to its source's natural size, keeping its top-left corner.
pub fn sync_size(e: &mut Element) {
    if let Some([w, h]) = natural_size(e) {
        e.w = w.max(40.0);
        e.h = h.max(40.0);
    }
}

/// Expands a sequence element into ordinary elements in world coordinates, scaling uniformly to
/// fit its box.
pub fn expand(e: &Element, ctx: &Ctx, _reveal: Option<f32>) -> Result<Vec<Element>, SourceError> {
    let data = e
        .uml_sequence
        .as_ref()
        .ok_or_else(|| SourceError::new("this element is not a UML sequence"))?;
    let (sequence, _) = parse_data(data)?;
    let hand = e.hand.unwrap_or(Hand::Clean);
    let mirror = mirror_actors(&data.text);
    let theme = ctx.resolved_theme();
    let mut natural = natural_layout(&sequence, e, hand, mirror, &theme);
    let nw = natural.size[0].max(1.0);
    let nh = natural.size[1].max(1.0);
    let bw = if e.w.is_finite() && e.w > 0.0 {
        e.w
    } else {
        nw
    };
    let bh = if e.h.is_finite() && e.h > 0.0 {
        e.h
    } else {
        nh
    };
    let k = (bw / nw).min(bh / nh).max(0.01);
    let ox = e.x + (bw - nw * k) / 2.0;
    let oy = e.y + (bh - nh * k) / 2.0;
    for child in &mut natural.children {
        child.x = ox + child.x * k;
        child.y = oy + child.y * k;
        child.w *= k;
        child.h *= k;
        for p in &mut child.points {
            p[0] *= k;
            p[1] *= k;
        }
        child.style.stroke_width *= k;
        child.style.corner_radius *= k;
        if let Some(size) = child.style.font_size.as_mut() {
            *size *= k;
        }
        child.style.opacity = e.style.opacity;
        child.hand = Some(hand);
    }
    crate::contrast::adapt_imported_elements(&mut natural.children, &theme);
    Ok(natural.children)
}

fn error_parts(e: &Element, err: &SourceError) -> Vec<Element> {
    let opacity = e.style.opacity;
    let frame = Element {
        id: format!("{}/error", e.id),
        kind: "rect".into(),
        x: e.x,
        y: e.y,
        w: e.w,
        h: e.h,
        style: Style {
            stroke: "#c92a2a".into(),
            fill: "transparent".into(),
            stroke_width: 1.5,
            corner_radius: 6.0,
            opacity,
            ..Style::default()
        },
        ..Element::default()
    };
    let text = Element {
        id: format!("{}/error-text", e.id),
        kind: "text".into(),
        x: e.x + 10.0,
        y: e.y + 10.0,
        w: (e.w - 20.0).max(24.0),
        h: (e.h - 20.0).max(24.0),
        label: Some(format!("Sequence error: {}", err.full())),
        style: Style {
            stroke: "#c92a2a".into(),
            fill: "transparent".into(),
            stroke_width: 0.0,
            font_size: Some(13.0),
            align: Some(Align::Left),
            text_color: Some("#c92a2a".into()),
            opacity,
            ..Style::default()
        },
        ..Element::default()
    };
    vec![frame, text]
}

fn with_progress(e: &Element, progress: f32) -> Element {
    let mut e = e.clone();
    if let Some(data) = e.uml_sequence.as_mut() {
        data.reveal = Some(progress);
    }
    e
}

fn mark_ids_for(e: &Element) -> Vec<String> {
    let Ok((sequence, _)) = parse_element(e) else {
        return Vec::new();
    };
    let mut out: Vec<String> = sequence
        .people
        .iter()
        .map(|p| participant_mark(&p.id))
        .collect();
    for i in 1..=message_count(&sequence) {
        out.push(message_mark(i));
    }
    out
}

fn child_rect_by_id(children: &[Element], id: &str) -> Option<[f32; 4]> {
    children
        .iter()
        .find(|c| c.id == id)
        .map(|c| [c.x, c.y, c.w, c.h])
}

fn arrow_midpoint(children: &[Element], id: &str) -> Option<Point> {
    let child = children.iter().find(|c| c.id == id)?;
    if child.points.len() < 2 {
        return Some([child.x + child.w / 2.0, child.y + child.h / 2.0]);
    }
    let first = child.points[0];
    let second = child.points[1];
    Some([
        child.x + (first[0] + second[0]) / 2.0,
        child.y + (first[1] + second[1]) / 2.0,
    ])
}

fn mark_point_in_children(e: &Element, children: &[Element], id: &str) -> Option<Point> {
    if let Some(person_id) = id.strip_prefix("p:") {
        let rect = child_rect_by_id(children, &format!("{}/p/{}", e.id, person_id))?;
        return Some([rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0]);
    }
    if let Some(index) = id.strip_prefix("m:").and_then(|n| n.parse::<usize>().ok()) {
        if index == 0 {
            return None;
        }
        let arrow_id = format!("{}/m/{}", e.id, index);
        if let Some(point) = arrow_midpoint(children, &arrow_id) {
            return Some(point);
        }
        let rect = child_rect_by_id(children, &format!("{}/m/{}/label", e.id, index))?;
        return Some([rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0]);
    }
    None
}

fn mark_point(e: &Element, id: &str) -> Option<Point> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    mark_point_in_children(e, &children, id)
}

fn mark_toward(e: &Element, id: &str, towards: Point) -> Option<Point> {
    if let Some(person_id) = id.strip_prefix("p:") {
        let children = expand_cached(e, &Ctx::new(None, false))?;
        let child = children
            .iter()
            .find(|c| c.id == format!("{}/p/{}", e.id, person_id))?;
        return Some(geometry::edge(child, towards));
    }
    mark_point(e, id)
}

fn nearest_mark(e: &Element, at: Point, within: f32) -> Option<String> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    mark_ids_for(e)
        .into_iter()
        .filter_map(|id| {
            let p = mark_point_in_children(e, &children, &id)?;
            let d = (p[0] - at[0]).hypot(p[1] - at[1]);
            (d <= within).then_some((d, id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// The participant whose box or lifeline is under `point`, for the sequence bar's message picker.
pub fn participant_at(e: &Element, point: Point) -> Option<String> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    let prefix = format!("{}/p/", e.id);
    let life_prefix = format!("{}/life/", e.id);
    let mut best: Option<(f32, String)> = None;
    for child in children.iter() {
        if let Some(pid) = child.id.strip_prefix(&prefix)
            && !pid.contains('/')
        {
            let pad = 6.0;
            if point[0] >= child.x - pad
                && point[0] <= child.x + child.w + pad
                && point[1] >= child.y - pad
                && point[1] <= child.y + child.h + pad
            {
                let d = 0.0;
                if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best = Some((d, pid.to_owned()));
                }
            }
        }
        if let Some(pid) = child.id.strip_prefix(&life_prefix)
            && !pid.contains('/')
        {
            let dx = (point[0] - (child.x + child.w / 2.0)).abs();
            if dx <= 16.0
                && point[1] >= child.y - 4.0
                && point[1] <= child.y + child.h + 4.0
                && best.as_ref().is_none_or(|(bd, _)| dx < *bd)
            {
                best = Some((dx, pid.to_owned()));
            }
        }
    }
    best.map(|(_, pid)| pid)
}

fn distance_to_polyline(points: &[Point], p: Point) -> f32 {
    if points.len() == 1 {
        return (points[0][0] - p[0]).hypot(points[0][1] - p[1]);
    }
    let mut best = f32::INFINITY;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 1e-6 {
            0.0
        } else {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
        };
        let q = [a[0] + dx * t, a[1] + dy * t];
        best = best.min((q[0] - p[0]).hypot(q[1] - p[1]));
    }
    best
}

/// The message (1-based index) whose arrow or label is nearest `point` within `tolerance`.
pub fn message_hit(e: &Element, point: Point, tolerance: f32) -> Option<usize> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    let prefix = format!("{}/m/", e.id);
    let mut best: Option<(f32, usize)> = None;
    for child in children.iter() {
        let Some(rest) = child.id.strip_prefix(&prefix) else {
            continue;
        };
        let (number, suffix) = match rest.split_once('/') {
            Some((n, s)) => (n, Some(s)),
            None => (rest, None),
        };
        let Ok(index) = number.parse::<usize>() else {
            continue;
        };
        if suffix.is_some() && suffix != Some("label") {
            continue;
        }
        let distance = if suffix.is_none() {
            if child.points.len() >= 2 {
                let world: Vec<Point> = child
                    .points
                    .iter()
                    .map(|p| [child.x + p[0], child.y + p[1]])
                    .collect();
                distance_to_polyline(&world, point) - tolerance
            } else {
                f32::INFINITY
            }
        } else if point[0] >= child.x - tolerance
            && point[0] <= child.x + child.w + tolerance
            && point[1] >= child.y - tolerance
            && point[1] <= child.y + child.h + tolerance
        {
            0.0
        } else {
            f32::INFINITY
        };
        if distance <= 0.0 && best.as_ref().is_none_or(|(d, _)| distance < *d) {
            best = Some((distance, index));
        }
    }
    best.map(|(_, index)| index)
}

/// The message (1-based) whose label is under `point`, within `tolerance`.
pub fn message_label_hit(e: &Element, point: Point, tolerance: f32) -> Option<usize> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    let prefix = format!("{}/m/", e.id);
    let mut best: Option<(f32, usize)> = None;
    for child in children.iter() {
        let Some(rest) = child.id.strip_prefix(&prefix) else {
            continue;
        };
        let Some(number) = rest.strip_suffix("/label") else {
            continue;
        };
        let Ok(index) = number.parse::<usize>() else {
            continue;
        };
        if point[0] >= child.x - tolerance
            && point[0] <= child.x + child.w + tolerance
            && point[1] >= child.y - tolerance
            && point[1] <= child.y + child.h + tolerance
        {
            let centre = [
                child.x + child.w / 2.0 - point[0],
                child.y + child.h / 2.0 - point[1],
            ];
            let d = centre[0].abs() + centre[1].abs();
            if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, index));
            }
        }
    }
    best.map(|(_, index)| index)
}

/// The label rectangle of a message in world coordinates.
pub fn message_label_rect(e: &Element, index: usize) -> Option<[f32; 4]> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    child_rect_by_id(&children, &format!("{}/m/{}/label", e.id, index))
}

/// The message index nearest `point` vertically, for reordering while dragging.
pub fn message_index_at_point(e: &Element, point: Point) -> Option<usize> {
    let children = expand_cached(e, &Ctx::new(None, false))?;
    let prefix = format!("{}/m/", e.id);
    let mut best: Option<(f32, usize)> = None;
    for child in children.iter() {
        let Some(rest) = child.id.strip_prefix(&prefix) else {
            continue;
        };
        if rest.contains('/') {
            continue;
        }
        let Ok(index) = rest.parse::<usize>() else {
            continue;
        };
        let centre_y = child.y + child.h / 2.0;
        let d = (point[1] - centre_y).abs();
        if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, index));
        }
    }
    best.map(|(_, index)| index)
}

fn raw_line_ranges(text: &str) -> Vec<(usize, usize)> {
    mermaid::sequence::source_message_ranges(text)
}

fn line_slice<'a>(lines: &'a [&'a str], range: (usize, usize)) -> Option<&'a str> {
    let start = range.0;
    if start >= lines.len() {
        return None;
    }
    let end = range.1.clamp(start + 1, lines.len());
    let _ = end;
    lines.get(start).copied()
}

fn split_raw_label(line: &str) -> (&str, Option<&str>) {
    match line.split_once(':') {
        Some((head, label)) => (head, Some(label.trim())),
        None => (line, None),
    }
}

/// The raw, un-autonumbered label of message `index` (1-based) from the saved source.
pub fn message_source_label(text: &str, index: usize) -> Option<String> {
    let raw: Vec<&str> = text.split('\n').collect();
    let ranges = raw_line_ranges(text);
    let range = *ranges.get(index.checked_sub(1)?)?;
    let line = line_slice(&raw, range)?;
    Some(split_raw_label(line).1.unwrap_or("").to_owned())
}

/// Reorders message `from` (1-based) to position `to` (1-based) by moving its source line. Lines
/// for fragments and guards stay in place, so the moved message adopts the target row's fragment
/// membership. The rest of the source is preserved byte for byte.
pub fn reorder_text(text: &str, from: usize, to: usize) -> Result<String, SourceError> {
    let (sequence, _) = parse_text(text)?;
    let count = message_count(&sequence);
    if from == 0 || to == 0 || from > count || to > count {
        return Err(SourceError::new("message index is out of range"));
    }
    if from == to {
        return Ok(text.to_owned());
    }
    let ranges = raw_line_ranges(text);
    let source_range = *ranges
        .get(from - 1)
        .ok_or_else(|| SourceError::new("could not find that message line in the source"))?;
    let target_range = *ranges
        .get(to - 1)
        .ok_or_else(|| SourceError::new("could not find the target message line in the source"))?;
    let raw: Vec<&str> = text.split_inclusive('\n').collect();
    let line_range = |r: (usize, usize)| -> Result<(usize, usize), SourceError> {
        if r.0 >= raw.len() {
            return Err(SourceError::new("message line is outside the source"));
        }
        let start = r.0;
        let end = r.1.clamp(start + 1, raw.len());
        Ok((start, end))
    };
    let (src_start, src_end) = line_range(source_range)?;
    let (tgt_start, tgt_end) = line_range(target_range)?;
    let mut out: Vec<String> = Vec::new();
    let mut target_new_start = None;
    for (i, line) in raw.iter().enumerate() {
        if i >= src_start && i < src_end {
            continue;
        }
        if i == tgt_start {
            target_new_start = Some(out.len());
        }
        out.push((*line).to_owned());
    }
    let target_pos = target_new_start
        .ok_or_else(|| SourceError::new("could not find the target message line"))?;
    let target_lines = tgt_end - tgt_start;
    let insert_at = if from < to {
        target_pos + target_lines
    } else {
        target_pos
    }
    .min(out.len());
    let mut moved = raw[src_start..src_end].concat();
    let moved_was_final_without_newline = src_end == raw.len() && !text.ends_with('\n');
    if moved_was_final_without_newline && insert_at < out.len() {
        moved.push('\n');
    }
    if insert_at > 0 && !out[insert_at - 1].ends_with('\n') && !moved.starts_with('\n') {
        // The line before the insertion was the original final line without a newline.
        out[insert_at - 1].push('\n');
    }
    if insert_at == out.len() && !out.is_empty() {
        // Keep the original trailing-newline state when the moved line becomes the last line.
        if text.ends_with('\n') && !moved.ends_with('\n') {
            moved.push('\n');
        }
    }
    out.insert(insert_at, moved);
    let result = out.concat();
    parse_text(&result)?;
    Ok(result)
}

/// Replaces only the saved label text of message `index` (1-based). The arrow, sender, receiver
/// and every other line are untouched.
pub fn set_message_label(text: &str, index: usize, label: &str) -> Result<String, SourceError> {
    let (sequence, _) = parse_text(text)?;
    let count = message_count(&sequence);
    if index == 0 || index > count {
        return Err(SourceError::new("message index is out of range"));
    }
    let ranges = raw_line_ranges(text);
    let range = *ranges
        .get(index - 1)
        .ok_or_else(|| SourceError::new("could not find that message line in the source"))?;
    let raw: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    let start = range.0;
    let end = range.1.clamp(start + 1, raw.len()).min(raw.len());
    if start >= raw.len() || start >= end {
        return Err(SourceError::new("message line is outside the source"));
    }
    let first = &raw[start];
    let ending = if first.ends_with("\r\n") {
        "\r\n"
    } else if first.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let body = first.trim_end_matches(['\n', '\r']);
    let label = label.replace(['\r', '\n'], " ");
    let label = label.trim();
    let new_line = match body.split_once(':') {
        Some((head, _)) => {
            if label.is_empty() {
                format!("{}{}", head.trim_end(), ending)
            } else {
                format!("{}: {}{}", head, label, ending)
            }
        }
        None => {
            if label.is_empty() {
                format!("{}{}", body.trim_end(), ending)
            } else {
                format!("{}: {}{}", body.trim_end(), label, ending)
            }
        }
    };
    let mut out = String::new();
    for (i, line) in raw.iter().enumerate() {
        if i == start {
            out.push_str(&new_line);
        } else if i > start && i < end {
            // Continuation lines of a multi-line quoted label are folded into the edited label.
        } else {
            out.push_str(line);
        }
    }
    parse_text(&out)?;
    Ok(out)
}

fn quote_id(id: &str) -> String {
    if !id.is_empty()
        && !id.contains(char::is_whitespace)
        && !id.contains(['"', ':', ';'])
        && !id.contains("->")
    {
        id.to_owned()
    } else {
        format!("\"{}\"", id.replace('"', ""))
    }
}

fn ensure_trailing_newline(text: &mut String) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
}

/// Appends a new participant declaration for the bar's **+ Participant** control.
pub fn append_participant(text: &str, id: &str, label: &str) -> String {
    let mut out = text.to_owned();
    ensure_trailing_newline(&mut out);
    let label = label.replace(['\r', '\n'], " ");
    out.push_str(&format!(
        "participant {} as {}\n",
        quote_id(id),
        label.trim()
    ));
    out
}

/// Picks a fresh `P1`, `P2`, … id not used in the source.
pub fn next_participant_id(text: &str) -> String {
    let Ok((sequence, _)) = parse_text(text) else {
        return "P1".into();
    };
    let taken: std::collections::HashSet<&str> =
        sequence.people.iter().map(|p| p.id.as_str()).collect();
    (1..)
        .map(|n| format!("P{n}"))
        .find(|id| !taken.contains(id.as_str()))
        .unwrap_or_else(|| "P1".into())
}

/// Appends a synchronous `->>` message line.
pub fn append_message(text: &str, from: &str, to: &str, label: &str) -> String {
    let mut out = text.to_owned();
    ensure_trailing_newline(&mut out);
    let label = label.replace(['\r', '\n'], " ");
    let label = label.trim();
    if label.is_empty() {
        out.push_str(&format!("{}->>{}:\n", quote_id(from), quote_id(to)));
    } else {
        out.push_str(&format!(
            "{}->>{}: {}\n",
            quote_id(from),
            quote_id(to),
            label
        ));
    }
    out
}

/// Whether the source has an active `autonumber` line.
pub fn autonumber_enabled(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("autonumber") else {
            return false;
        };
        if rest.is_empty() {
            true
        } else {
            rest.starts_with(char::is_whitespace) && rest.trim() != "off"
        }
    })
}

/// Toggles an `autonumber` line in the source. Removing it takes out every autonumber control
/// line; adding it puts `autonumber` directly after the `sequenceDiagram` header.
pub fn toggle_autonumber(text: &str) -> String {
    if autonumber_enabled(text) {
        let mut out = String::new();
        for line in text.split_inclusive('\n') {
            let trimmed = line.trim();
            if trimmed == "autonumber"
                || (trimmed.starts_with("autonumber")
                    && trimmed
                        .strip_prefix("autonumber")
                        .is_some_and(|r| r.starts_with(char::is_whitespace)))
            {
                continue;
            }
            out.push_str(line);
        }
        return out;
    }
    let mut out = String::new();
    let mut inserted = false;
    let mut in_front = false;
    let mut seen_first = false;
    for line in text.split_inclusive('\n') {
        out.push_str(line);
        let trimmed = line.trim();
        if !seen_first {
            if trimmed.is_empty() {
                continue;
            }
            if !in_front && trimmed == "---" {
                in_front = true;
                continue;
            }
            seen_first = true;
            if trimmed.starts_with("sequenceDiagram") {
                if !line.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("autonumber\n");
                inserted = true;
            }
            continue;
        }
        let _ = in_front;
    }
    if !inserted {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.insert_str(0, "sequenceDiagram\nautonumber\n");
    }
    out
}

/// Refuses a source edit that removes a participant or message mark an arrow or pin still binds to.
pub fn check_removed_marks(
    document: &crate::scene::Document,
    host: &str,
    before: &[String],
    after: &[String],
) -> Result<(), String> {
    let after: std::collections::HashSet<&str> = after.iter().map(String::as_str).collect();
    for mark in before {
        if after.contains(mark.as_str()) {
            continue;
        }
        let noun = if mark.starts_with("p:") {
            "participant"
        } else {
            "message"
        };
        match crate::timeline::attached_to(document, host, mark) {
            Some(crate::timeline::Attachment::Arrow(arrow)) => {
                return Err(format!(
                    "{noun} {mark:?} is the end of arrow {arrow}; keep that {noun}, or detach the arrow first"
                ));
            }
            Some(crate::timeline::Attachment::Pin(pin)) => {
                return Err(format!(
                    "{noun} {mark:?} has pin {pin} on it; keep that {noun}, or move the pin first"
                ));
            }
            None => {}
        }
    }
    Ok(())
}

/// Applies a new source text to sequence `id`, refusing removal of a bound mark and resizing the
/// box to the new natural size.
pub fn apply_text(
    document: &mut crate::scene::Document,
    id: &str,
    text: String,
) -> Result<(), String> {
    let index = document
        .elements
        .iter()
        .position(|e| e.id == id && e.kind == "uml_sequence")
        .ok_or_else(|| "The sequence no longer exists.".to_owned())?;
    let before_marks = mark_ids_for(&document.elements[index]);
    parse_text(&text).map_err(|err| err.full())?;
    let after_marks = {
        let mut probe = document.elements[index].clone();
        if let Some(data) = probe.uml_sequence.as_mut() {
            data.text = text.clone();
        }
        mark_ids_for(&probe)
    };
    check_removed_marks(document, id, &before_marks, &after_marks)?;
    let element = &mut document.elements[index];
    if let Some(data) = element.uml_sequence.as_mut() {
        data.text = text;
    }
    sync_size(element);
    Ok(())
}

/// Reorders the dragged message towards the row under `point`, returning a new document when the
/// drop position changed the message's order.
pub fn reorder_for_point(
    before: &crate::scene::Document,
    id: &str,
    from: usize,
    point: Point,
) -> Option<crate::scene::Document> {
    let index = before
        .elements
        .iter()
        .position(|e| e.id == id && e.kind == "uml_sequence")?;
    let element = &before.elements[index];
    let target = message_index_at_point(element, point)?;
    if target == from {
        return None;
    }
    let text = element.uml_sequence.as_ref()?.text.clone();
    let next_text = reorder_text(&text, from, target).ok()?;
    if next_text == text {
        return None;
    }
    let mut next = before.clone();
    if let Some(data) = next.elements[index].uml_sequence.as_mut() {
        data.text = next_text;
    }
    sync_size(&mut next.elements[index]);
    Some(next)
}

/// Replay order: participants (and frame/note context) first, then each message's arrow followed
/// by its label, with activation bars growing in fill-only segments as their messages arrive.
fn replay_parts(e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
    let Ok(children) = expand(e, ctx, None) else {
        return Vec::new();
    };
    let Ok((sequence, _)) = parse_element(e) else {
        return Vec::new();
    };
    let count = message_count(&sequence);
    let msg_prefix = format!("{}/m/", e.id);
    let bar_prefix = format!("{}/a/", e.id);
    let mut prelude = Vec::new();
    let mut messages: Vec<(usize, Option<Element>, Option<Element>)> =
        (1..=count).map(|i| (i, None, None)).collect();
    let mut extras: Vec<Vec<Element>> = vec![Vec::new(); count];
    let mut bars = Vec::new();
    for child in children {
        if let Some(rest) = child.id.strip_prefix(&msg_prefix) {
            let (number, suffix) = match rest.split_once('/') {
                Some((n, s)) => (n, Some(s)),
                None => (rest, None),
            };
            if let Ok(index) = number.parse::<usize>()
                && index >= 1
                && index <= count
            {
                let slot = &mut messages[index - 1];
                if suffix.is_none() {
                    slot.1 = Some(child);
                } else if suffix == Some("label") {
                    slot.2 = Some(child);
                } else if let Some(rest) = suffix
                    && rest.starts_with("lost")
                {
                    extras[index - 1].push(child);
                } else {
                    prelude.push(child);
                }
                continue;
            }
        }
        if child.id.starts_with(&bar_prefix) {
            bars.push(child);
            continue;
        }
        prelude.push(child);
    }
    let mut ordered: Vec<Element> = prelude;
    let arrow_ys: Vec<f32> = messages
        .iter()
        .map(|(_, arrow, label)| {
            arrow
                .as_ref()
                .or(label.as_ref())
                .map(|c| c.y)
                .unwrap_or(0.0)
        })
        .collect();
    let mut bar_segments: Vec<(usize, Element)> = Vec::new();
    for (bi, bar) in bars.iter().enumerate() {
        let top = bar.y;
        let bottom = bar.y + bar.h;
        if bottom <= top + 0.5 {
            continue;
        }
        let mut cuts = vec![top];
        for y in &arrow_ys {
            if *y > top + 0.5 && *y < bottom - 0.5 {
                cuts.push(*y);
            }
        }
        cuts.push(bottom);
        cuts.sort_by(|a, b| a.total_cmp(b));
        cuts.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        for pair in cuts.windows(2) {
            let (seg_top, seg_bottom) = (pair[0], pair[1]);
            if seg_bottom <= seg_top + 0.5 {
                continue;
            }
            let mut segment = bar.clone();
            segment.id = format!("{}/seg{}-{}", bar.id, bi, bar_segments.len());
            segment.y = seg_top;
            segment.h = seg_bottom - seg_top;
            segment.style.stroke = "transparent".into();
            segment.style.stroke_width = 0.0;
            segment.style.corner_radius = 0.0;
            segment.style.fill_style = FillStyle::Solid;
            let row = arrow_ys
                .iter()
                .enumerate()
                .filter(|(_, y)| **y <= seg_top + 0.5)
                .map(|(i, _)| i + 1)
                .max()
                .unwrap_or(0);
            bar_segments.push((row, segment));
        }
    }
    bar_segments.sort_by_key(|(row, _)| *row);
    for (row, segment) in &bar_segments {
        if *row == 0 {
            ordered.push(segment.clone());
        }
    }
    for (index, arrow, label) in messages {
        if let Some(arrow) = arrow {
            ordered.push(arrow);
        }
        if let Some(label) = label {
            ordered.push(label);
        }
        for extra in &extras[index.saturating_sub(1)] {
            ordered.push(extra.clone());
        }
        for (row, segment) in &bar_segments {
            if *row == index {
                ordered.push(segment.clone());
            }
        }
    }
    let n = ordered.len().max(1) as f32;
    ordered.into_iter().map(|c| (c, 1.0 / n)).collect()
}

/// Marks and replay for the registered source kind.
pub struct SequenceKind;
pub const KIND: SequenceKind = SequenceKind;

impl SourceKind for SequenceKind {
    fn kind(&self) -> &'static str {
        "uml_sequence"
    }

    fn title(&self) -> &'static str {
        "UML sequence"
    }

    fn source<'e>(&self, e: &'e Element) -> Option<&'e str> {
        e.uml_sequence.as_ref().map(|s| s.text.as_str())
    }

    fn source_mut<'e>(&self, e: &'e mut Element) -> Option<&'e mut String> {
        e.uml_sequence.as_mut().map(|s| &mut s.text)
    }

    fn set_source(&self, e: &mut Element, text: String) -> Result<Vec<String>, SourceError> {
        let (_, warnings) = parse_text(&text)?;
        let data = e.uml_sequence.get_or_insert_with(SequenceData::default);
        data.text = text;
        sync_size(e);
        Ok(warnings)
    }

    fn clear(&self, e: &mut Element) {
        e.uml_sequence = None;
    }

    fn reveal(&self, e: &Element) -> Option<f32> {
        e.uml_sequence.as_ref().and_then(|s| s.reveal)
    }

    fn with_progress(&self, e: &Element, progress: f32) -> Element {
        with_progress(e, progress)
    }

    fn uses_own_fill(&self) -> bool {
        false
    }

    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError> {
        expand(e, ctx, reveal)
    }

    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element> {
        error_parts(e, err)
    }

    fn mark_ids(&self, e: &Element, _ctx: &Ctx) -> Vec<String> {
        mark_ids_for(e)
    }

    fn mark_point(&self, e: &Element, _ctx: &Ctx, id: &str) -> Option<Point> {
        mark_point(e, id)
    }

    fn mark_toward(&self, e: &Element, _ctx: &Ctx, id: &str, towards: Point) -> Option<Point> {
        mark_toward(e, id, towards)
    }

    fn nearest_mark(&self, e: &Element, _ctx: &Ctx, at: Point, within: f32) -> Option<String> {
        nearest_mark(e, at, within)
    }

    fn mark_noun(&self) -> &'static str {
        "mark"
    }

    fn searchable(&self, e: &Element) -> Vec<String> {
        let Some(data) = e.uml_sequence.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![data.text.clone()];
        if let Ok((sequence, _)) = parse_element(e) {
            if let Some(title) = sequence.title.as_ref().filter(|t| !t.trim().is_empty()) {
                out.push(title.clone());
            }
            for person in &sequence.people {
                out.push(person.label.clone());
            }
            for event in &sequence.events {
                match event {
                    Event::Message(m) => out.push(m.text.clone()),
                    Event::Note { text, .. } | Event::Open { text, .. } | Event::Else(text)
                        if !text.is_empty() =>
                    {
                        out.push(text.clone());
                    }
                    _ => {}
                }
            }
        }
        out
    }

    fn replay_parts(&self, e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
        replay_parts(e, ctx)
    }

    fn max_chars(&self) -> usize {
        MAX_CHARS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Anchor, Bindings, Document};
    use crate::source_element::KINDS;

    fn sequence_element(id: &str, text: &str) -> Element {
        let mut e = Element::new("uml_sequence", 100.0, 80.0);
        e.id = id.into();
        if let Some(data) = e.uml_sequence.as_mut() {
            data.text = text.into();
        }
        e.uml_sequence.as_mut().unwrap().reveal = None;
        sync_size(&mut e);
        e
    }

    #[test]
    fn sequence_kind_is_registered_and_expands_to_native_children() {
        assert!(KINDS.iter().any(|k| k.kind() == "uml_sequence"));
        let e = Element::new("uml_sequence", 0.0, 0.0);
        assert_eq!(e.kind, "uml_sequence");
        assert!(e.uml_sequence.is_some());
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(children.iter().any(|c| c.kind == "arrow"));
        assert!(
            children
                .iter()
                .any(|c| c.kind == "rect" && c.label.is_some())
        );
        assert!(children.iter().any(|c| c.kind == "text"));
        assert!(children.iter().all(|c| c.hand == Some(Hand::Clean)));
    }

    #[test]
    fn sequence_text_round_trips_and_rejects_bad_source() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\nB-->>A: Hi\n";
        let e = sequence_element("s1", text);
        assert_eq!(source_text(&e), text);
        let mut doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        doc.validate().unwrap();
        let saved = serde_json::to_string(&doc).unwrap();
        assert!(saved.contains("\"uml_sequence\""), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.elements[0].uml_sequence.as_ref().unwrap().text, text);
        assert_eq!(
            loaded.elements[0].uml_sequence,
            doc.elements[0].uml_sequence
        );
        let mut e = doc.elements.pop().unwrap();
        let kind = &KIND;
        assert!(
            kind.set_source(&mut e, "flowchart LR\nA-->B".into())
                .is_err()
        );
        assert_eq!(
            source_text(&e),
            text,
            "a bad source leaves the element unchanged"
        );
        kind.set_source(&mut e, "sequenceDiagram\nparticipant X\nX->>X: hi\n".into())
            .unwrap();
        assert!(source_text(&e).contains("X->>X"));
    }

    #[test]
    fn marks_cover_participants_and_numbered_messages() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nB-->>A: two\nA->>B: three\n";
        let e = sequence_element("s1", text);
        let ctx = Ctx::new(None, false);
        let kind = &KIND;
        assert_eq!(
            kind.mark_ids(&e, &ctx),
            vec!["p:A", "p:B", "m:1", "m:2", "m:3"]
        );
        let alice = kind.mark_point(&e, &ctx, "p:A").unwrap();
        let bob = kind.mark_point(&e, &ctx, "p:B").unwrap();
        assert!(alice[0] < bob[0], "participants sit left to right");
        let one = kind.mark_point(&e, &ctx, "m:1").unwrap();
        let two = kind.mark_point(&e, &ctx, "m:2").unwrap();
        assert!(one[1] < two[1], "messages sit top to bottom");
        let far = [alice[0] + 500.0, alice[1]];
        let edge = kind.mark_toward(&e, &ctx, "p:A", far).unwrap();
        assert!(edge[0] > alice[0]);
        assert_eq!(
            kind.nearest_mark(&e, &ctx, [one[0] + 2.0, one[1]], 10.0),
            Some("m:1".into())
        );
    }

    #[test]
    fn arrows_bind_to_sequence_marks_and_are_refused_when_the_mark_is_removed() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\n";
        let e = sequence_element("s1", text);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("s1".into()),
            start_anchor: Some(Anchor::Mark("p:A".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        let mut doc = Document {
            elements: vec![e, arrow],
            ..Document::default()
        };
        doc.validate().unwrap();
        let kind = &KIND;
        let ctx = Ctx::new(Some(&doc), false);
        let target = kind.mark_point(&doc.elements[0], &ctx, "p:A").unwrap();
        let resolved =
            geometry::anchor_point(&doc.elements[0], Some(Anchor::Mark("p:A".into())), None)
                .unwrap();
        assert_eq!(resolved, target);

        let before = kind.mark_ids(&doc.elements[0], &ctx);
        let err = apply_text(
            &mut doc,
            "s1",
            "sequenceDiagram\nparticipant B as Bob\nB->>B: x\n".into(),
        )
        .unwrap_err();
        assert!(err.contains("a1"), "{err}");
        assert!(err.contains("p:A"), "{err}");
        assert_eq!(source_text(&doc.elements[0]), text);
        let _ = before;
    }

    #[test]
    fn editor_text_round_trips_and_reorders_keep_the_rest_byte_for_byte() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: one\nalt ok\nB-->>A: two\nelse bad\nA->>B: three\nend\nNote over A,B: done\n";
        let mut e = sequence_element("s1", text);
        assert_eq!(source_text(&e), text);
        let moved = reorder_text(text, 1, 3).unwrap();
        let (after_move, _) = parse_text(&moved).unwrap();
        let order: Vec<String> = after_move
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Message(m) => Some(m.text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["two", "three", "one"]);
        assert!(moved.contains("alt ok"));
        assert!(moved.contains("else bad"));
        assert!(moved.contains("Note over A,B: done"));
        // Moving a message into a fragment adopts the target row's membership; moving it back
        // to the target message inside the fragment keeps it there.
        let back = reorder_text(&moved, 3, 1).unwrap();
        let (after_back, _) = parse_text(&back).unwrap();
        let open = after_back
            .events
            .iter()
            .position(|event| matches!(event, Event::Open { .. }))
            .unwrap();
        let one = after_back
            .events
            .iter()
            .position(|event| matches!(event, Event::Message(m) if m.text == "one"))
            .unwrap();
        assert!(one > open, "the target row's fragment membership is kept");
        assert!(back.contains("else bad") && back.contains("Note over A,B: done"));
        let into_fragment = reorder_text(text, 1, 2).unwrap();
        let (sequence, _) = parse_text(&into_fragment).unwrap();
        let open = sequence
            .events
            .iter()
            .position(|event| matches!(event, Event::Open { .. }))
            .unwrap();
        let one = sequence
            .events
            .iter()
            .position(|event| matches!(event, Event::Message(m) if m.text == "one"))
            .unwrap();
        assert!(one > open, "the moved message now sits inside alt");

        // A simple sequence round-trips byte for byte when moved and moved back.
        let plain = "sequenceDiagram\nparticipant A\nparticipant B\nA->>B: one\nB-->>A: two\nA->>B: three\n";
        let moved = reorder_text(plain, 1, 3).unwrap();
        assert_eq!(reorder_text(&moved, 3, 1).unwrap(), plain);

        let relabeled = set_message_label(text, 2, "renamed").unwrap();
        assert!(relabeled.contains("B-->>A: renamed\n"), "{relabeled}");
        assert!(
            relabeled.contains("A->>B: one\n"),
            "other lines stay untouched"
        );
        let restored = set_message_label(&relabeled, 2, "two").unwrap();
        assert_eq!(restored, text);
        assert_eq!(message_source_label(text, 2).as_deref(), Some("two"));

        let mut doc = Document::default();
        assert!(apply_text(&mut doc, "missing", text.into()).is_err());
        let _ = &mut e;
    }

    #[test]
    fn bar_helpers_append_edit_and_toggle_without_losing_source() {
        let text = "sequenceDiagram\nparticipant A as Alice\nA->>A: ping\n";
        let with_part = append_participant(text, "P1", "Participant 1");
        assert!(with_part.contains("participant P1 as Participant 1\n"));
        let with_msg = append_message(&with_part, "P1", "A", "pong");
        assert!(with_msg.contains("P1->>A: pong\n"));
        let (sequence, _) = parse_text(&with_msg).unwrap();
        assert_eq!(sequence.people.len(), 2);
        assert_eq!(message_count(&sequence), 2);
        assert_eq!(next_participant_id(&with_msg), "P2");

        assert!(!autonumber_enabled(with_msg.as_str()));
        let numbered = toggle_autonumber(&with_msg);
        assert!(autonumber_enabled(&numbered));
        assert!(
            numbered.starts_with("sequenceDiagram\nautonumber\n"),
            "{numbered}"
        );
        assert_eq!(toggle_autonumber(&numbered), with_msg);

        let existing = "sequenceDiagram\nautonumber\nA->>B: hi\n";
        assert!(autonumber_enabled(existing));
        let off = toggle_autonumber(existing);
        assert!(!autonumber_enabled(&off));
        assert!(!off.contains("autonumber"));
        let (sequence, _) = parse_text(&off).unwrap();
        assert!(matches!(&sequence.events[0], Event::Message(m) if m.text == "hi"));
    }

    #[test]
    fn replay_parts_put_participants_first_then_messages_with_labels_and_grow_bars() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>+B: one\nB-->>-A: two\n";
        let e = sequence_element("s1", text);
        let ctx = Ctx::new(None, false);
        let parts = KIND.replay_parts(&e, &ctx);
        let ids: Vec<&str> = parts.iter().map(|(child, _)| child.id.as_str()).collect();
        let pos = |needle: &str| {
            ids.iter()
                .position(|id| id.contains(needle))
                .unwrap_or_else(|| panic!("{needle} missing in {ids:?}"))
        };
        let alice = pos("/p/A");
        let one_arrow = pos("/m/1");
        let one_label = pos("/m/1/label");
        let two_arrow = pos("/m/2");
        let two_label = pos("/m/2/label");
        assert!(alice < one_arrow);
        assert!(one_arrow < one_label);
        assert!(one_label < two_arrow);
        assert!(two_arrow < two_label);
        let bar = ids
            .iter()
            .position(|id| id.contains("/a/"))
            .expect("activation bar replay segments");
        assert!(bar > one_arrow, "the bar grows with its messages");
        let plan = crate::replay::ReplayPlan::new(
            &Document {
                elements: vec![e],
                ..Document::default()
            },
            Some(4.0),
            None,
        );
        assert!(plan.ink_duration() > 0.0);
    }

    #[test]
    fn natural_layout_fits_long_labels_and_mirrors_tall_diagrams() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: a fairly long message label that needs room between the lifelines\n";
        let e = sequence_element("s1", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        let arrow = children
            .iter()
            .find(|c| c.id.ends_with("/m/1"))
            .expect("message arrow");
        assert!(arrow.w > 100.0);
        let label = children
            .iter()
            .find(|c| c.id.ends_with("/m/1/label"))
            .expect("message label");
        assert!(label.w > 100.0);

        let mut tall = String::from("sequenceDiagram\nparticipant A\nparticipant B\n");
        for i in 0..20 {
            tall.push_str(&format!("A->>B: m{i}\n"));
        }
        let e = sequence_element("s2", &tall);
        assert!(e.h > 600.0, "tall sequence height {}", e.h);
        let children = expand(&e, &Ctx::new(None, false), None).unwrap();
        assert!(
            children.iter().any(|c| c.id.ends_with("/footer/A")),
            "tall diagrams repeat participants at the bottom"
        );
    }
    #[test]
    fn lost_messages_draw_a_cross_and_destroyed_lifelines_end_at_the_destroy_row() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: start\nB-->>A: lost\nA-xB: dropped\ndestroy B\nA->>A: after\n";
        let e = sequence_element("s1", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(
            children.iter().any(|c| c.id.ends_with("/m/3/lost0"))
                && children.iter().any(|c| c.id.ends_with("/m/3/lost1")),
            "a lost message draws its cross head"
        );
        let life = |pid: &str| {
            let id = format!("s1/life/{pid}");
            children
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.y + c.h)
                .unwrap_or(0.0)
        };
        assert!(
            life("B") < life("A"),
            "the destroyed participant's lifeline stops at the destroy row"
        );
        let replayed = KIND.replay_parts(&e, &ctx);
        let ids: Vec<&str> = replayed.iter().map(|(c, _)| c.id.as_str()).collect();
        let arrow = ids.iter().position(|id| id.ends_with("/m/3")).unwrap();
        let cross = ids
            .iter()
            .position(|id| id.ends_with("/m/3/lost0"))
            .unwrap();
        assert!(arrow < cross);
    }

    #[test]
    fn fragment_tag_follows_ctx_theme_and_keeps_contrast() {
        let text = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nalt ok\nA->>B: yes\nend\n";
        let e = sequence_element("s1", text);
        let custom = crate::render::Theme::on_paper(Some("#1d2636"), true);
        let ctx = Ctx::new(None, true).with_theme(&custom);
        let children = expand(&e, &ctx, None).unwrap();
        let tag = children
            .iter()
            .find(|c| c.id.ends_with("/f/0/tag"))
            .expect("fragment tag");
        let tag_text = children
            .iter()
            .find(|c| c.id.ends_with("/f/0/tag-text"))
            .expect("fragment tag text");
        let expected_fill = crate::contrast::color_to_hex(custom.panel.mix(custom.wash, 0.45));
        assert_eq!(tag.style.fill, expected_fill);
        let bg = rune::color::hex(&tag.style.fill).unwrap();
        let fg = rune::color::hex(tag_text.style.text_color.as_deref().unwrap()).unwrap();
        assert!(crate::render::Theme::contrast_ratio(fg, bg) >= 4.5);
    }
}
